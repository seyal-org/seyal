//! The live daemon against the shared pre-send check. The typed client refuses an unsendable request
//! before it reaches the socket, so the daemon never sees those requests through it. This test writes
//! each corpus request to a running daemon as raw bytes, the way a peer that skips the check would, and
//! asserts the daemon refuses it exactly as `seyal_protocol::screen_request` predicts. Corpus:
//! `crates/seyal-protocol/tests/fixtures/bad_requests.json`.
mod common;

use std::{io::Write, os::unix::net::UnixStream, path::PathBuf, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};
use seyal_protocol::{ErrorBody, Frame, Unsent, read_frame, screen_request};

fn fixture() -> Vec<Value> {
    let path = format!(
        "{}/../seyal-protocol/tests/fixtures/bad_requests.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["cases"].as_array().unwrap().clone()
}

/// The params a case describes (same construction as the typed-client suite).
fn params_of(c: &Value) -> Value {
    let mut p = c.get("params").cloned().unwrap_or_else(|| json!({}));
    if let Some(n) = c["params_nest"].as_u64() {
        let mut v = Value::Null;
        for _ in 0..n {
            v = Value::Array(vec![v]);
        }
        p["x"] = v;
    }
    if let Some(n) = c["params_text_bytes"].as_u64() {
        p[c["text_key"].as_str().unwrap()] = Value::String("x".repeat(n as usize));
    }
    p
}

fn daemon() -> PathBuf {
    server::set_frame_timeout(Duration::from_millis(2000));
    let rt = Runtime::with_state(Some(common::unique_dir("parity").join("layout.json")));
    let sock = common::unique_socket("parity");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

/// Writes `{id, method, params}` as a frame with no client-side check, and returns the reply.
fn send_raw(sock: &PathBuf, method: &str, params: &Value) -> (u64, Result<Value, ErrorBody>) {
    let body = serde_json::to_vec(&json!({"id": 1, "method": method, "params": params})).unwrap();
    let mut conn = UnixStream::connect(sock).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut wire = (body.len() as u32).to_be_bytes().to_vec();
    wire.extend_from_slice(&body);
    // The daemon may close after refusing an oversized header, before the body is written
    // (EPIPE). What it said is judged from the reply.
    let _ = conn.write_all(&wire);
    let _ = conn.flush();
    match read_frame(&mut conn) {
        Ok(Some(Frame::Response(r))) => {
            let outcome = match r.error {
                Some(e) if !r.ok => Err(e),
                _ => Ok(r.result),
            };
            (r.id, outcome)
        }
        other => panic!("{method}: no response frame, got {other:?}"),
    }
}

#[test]
fn the_live_daemon_refuses_every_corpus_request_as_the_shared_check_predicts() {
    let sock = daemon();
    let mut checked = 0;
    for c in fixture() {
        let name = c["name"].as_str().unwrap();
        let method = c["method"].as_str().unwrap();
        let params = params_of(&c);
        let (id, reply) = send_raw(&sock, method, &params);
        match screen_request(method, &params) {
            // The frame is sound: the daemon reads it and answers the request itself (id 1).
            Ok(()) => assert_eq!(id, 1, "{name}: the daemon refused a sound frame: {reply:?}"),
            // Over the control frame: the daemon's frame reader refuses it (id 0), with the same code.
            // Its message reports the real size, the sender's reports where it crossed the limit.
            Err(Unsent::TooLarge(_)) => {
                assert_eq!(id, 0, "{name}: {reply:?}");
                assert_eq!(reply.unwrap_err().code, "too_large", "{name}");
            }
            Err(Unsent::Refused(want)) => {
                if want.code == "too_large" {
                    // The frame is sound: the service refuses the input in its call path, as a reply
                    // to the request (id 1).
                    assert_eq!(id, 1, "{name}: {reply:?}");
                } else {
                    // Nesting too deep: the frame reader refuses it (id 0).
                    assert_eq!(id, 0, "{name}: {reply:?}");
                }
                assert_eq!(reply.unwrap_err(), want, "{name}");
            }
        }
        checked += 1;
        // The daemon still serves the next peer.
        let mut ok = Client::connect(&sock).unwrap();
        assert_eq!(
            ok.call("core.info", json!({})).unwrap()["protocol"],
            1,
            "{name}"
        );
    }
    assert!(checked >= 10, "the corpus is not trivially small");
}
