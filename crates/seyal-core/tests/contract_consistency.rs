//! The wire contract held at both boundaries of the service: the embedded adapter
//! (`Runtime::call`, in process) and the daemon (frames over the Unix socket). The checked-in
//! fixture corpus (`crates/seyal-protocol/tests/fixtures`) runs against both and must give the same typed
//! outcome; frame-level rejection, version negotiation failure and event resume are proven on the
//! daemon and on a client that reads from a hostile or restarted peer.
mod common;

use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::Arc,
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::{
    client::Client,
    proto::{ErrorBody, Frame, read_frame, write_frame},
    runtime::Runtime,
    server,
};
use seyal_protocol::{Cursor, ErrorCode, EventPoll, GapReason};

fn fixture(name: &str) -> Vec<Value> {
    let path = format!(
        "{}/../seyal-protocol/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn runtime(name: &str) -> Arc<Runtime> {
    Runtime::with_state(Some(common::unique_dir(name).join("layout.json")))
}

fn daemon(rt: Arc<Runtime>) -> PathBuf {
    server::set_frame_timeout(Duration::from_millis(2000));
    let sock = common::unique_socket("consistency");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

type Outcome = Result<Value, ErrorBody>;

/// One side of the contract: a place an action call can be sent.
trait Boundary {
    fn call(&mut self, method: &str, params: Value) -> Outcome;
}

struct Embedded(Arc<Runtime>);
impl Boundary for Embedded {
    fn call(&mut self, method: &str, params: Value) -> Outcome {
        self.0.call(method, params)
    }
}

/// The daemon; every call uses a fresh connection because a failed negotiation ends one.
struct Daemon(PathBuf);
impl Boundary for Daemon {
    fn call(&mut self, method: &str, params: Value) -> Outcome {
        let mut c = Client::connect(&self.0).unwrap();
        c.call_checked(method, params)
            .expect("a fresh connection answers")
    }
}

fn subset(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| subset(v, x))),
        _ => want == got,
    }
}

/// Runs every call fixture on `b`; returns the typed outcome of each (error code, or Ok).
fn run_corpus(b: &mut dyn Boundary) -> Vec<(String, Result<(), String>)> {
    fixture("calls.json")
        .iter()
        .map(|c| {
            let name = c["name"].as_str().unwrap().to_string();
            let got = b.call(c["method"].as_str().unwrap(), c["params"].clone());
            if let Some(code) = c.get("error") {
                let e = got.as_ref().expect_err(&format!("{name}: must fail"));
                assert_eq!(&e.code, code.as_str().unwrap(), "{name}: {e}");
                return (name, Err(e.code.clone()));
            }
            let v = got.unwrap_or_else(|e| panic!("{name}: {e}"));
            if let Some(want) = c.get("result_subset") {
                assert!(subset(want, &v), "{name}: {v} lacks {want}");
            }
            if c.get("events_poll").is_some() {
                // The in-process call returns the bare list; the wire adds boot and gap fields.
                // Both must read as a poll result without a gap.
                let p = EventPoll::from_wire(&v, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(!p.gap, "{name}");
            }
            (name, Ok(()))
        })
        .collect()
}

#[test]
fn embedded_and_daemon_give_the_same_typed_outcome_for_every_fixture() {
    let rt = runtime("consistency-a");
    let embedded = run_corpus(&mut Embedded(rt));
    let rt = runtime("consistency-b");
    let sock = daemon(rt);
    let wire = run_corpus(&mut Daemon(sock));
    assert_eq!(embedded, wire);
    assert!(embedded.len() >= 10, "the corpus is not trivially empty");
}

#[test]
fn negotiation_fixtures_agree_at_both_boundaries() {
    let rt = runtime("neg-a");
    let sock = daemon(runtime("neg-b"));
    for c in fixture("negotiation.json") {
        let name = c["name"].as_str().unwrap();
        let mut outcomes = vec![];
        let mut d = Daemon(sock.clone());
        for b in [&mut Embedded(rt.clone()) as &mut dyn Boundary, &mut d] {
            let got = b.call("core.hello", c["params"].clone());
            match (&got, c.get("error")) {
                (Err(e), Some(code)) => assert_eq!(&e.code, code.as_str().unwrap(), "{name}"),
                (Ok(v), None) => assert!(subset(&c["result_subset"], v), "{name}: {v}"),
                other => panic!("{name}: {other:?}"),
            }
            outcomes.push(got.map_err(|e| e.code));
        }
        assert_eq!(outcomes[0].is_ok(), outcomes[1].is_ok(), "{name}");
    }
}

#[test]
fn unknown_methods_are_errors_never_empty_successes() {
    let sock = daemon(runtime("unk"));
    let mut d = Daemon(sock);
    let mut e = Embedded(runtime("unk-e"));
    for m in [
        "no.such.method",
        "core.info.",
        "SESSION.LIST",
        " ",
        "session",
    ] {
        for b in [&mut e as &mut dyn Boundary, &mut d] {
            let err = b.call(m, json!({})).expect_err(m);
            assert_eq!(err.kind(), ErrorCode::UnknownMethod, "{m}: {err}");
        }
    }
}

// ---- frame rejection on the daemon ----------------------------------------------------------

fn stream_for(c: &Value) -> Vec<u8> {
    let body = c["body"].as_str().unwrap().as_bytes();
    if c["no_header"] == json!(true) {
        return vec![];
    }
    let len = c["len"].as_u64().unwrap_or(body.len() as u64) as u32;
    let mut v = len.to_be_bytes().to_vec();
    v.extend_from_slice(body);
    if let Some(n) = c["header_bytes"].as_u64() {
        v.truncate(n as usize);
    }
    v
}

#[test]
fn the_daemon_rejects_every_bad_frame_with_a_typed_error_and_keeps_serving() {
    let sock = daemon(runtime("badframes"));
    for c in fixture("bad_frames.json") {
        let name = c["name"].as_str().unwrap();
        let mut conn = UnixStream::connect(&sock).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        // The daemon may reject an oversized or malformed frame and close before the rest is
        // written or the write side is shut down (EPIPE, ENOTCONN on macOS); what it said is
        // judged from the reply read below, so a send that lost that race is not a failure.
        let _ = conn.write_all(&stream_for(&c));
        let _ = conn.shutdown(std::net::Shutdown::Write);
        let reply = read_frame(&mut conn);
        match c["expect"].as_str().unwrap() {
            // Nothing was said: the peer closed cleanly, so the daemon just closes.
            "clean_close" => assert!(matches!(reply, Ok(None)), "{name}: {reply:?}"),
            want => {
                let Ok(Some(Frame::Response(r))) = reply else {
                    panic!("{name}: no typed error, got {reply:?}");
                };
                assert!(!r.ok && r.id == 0, "{name}");
                let code = r.error.unwrap().code;
                let want_code = if want == "too_large" {
                    "too_large"
                } else {
                    "invalid_params"
                };
                assert_eq!(code, want_code, "{name}");
                // And then the connection is closed.
                assert!(
                    matches!(read_frame(&mut conn), Ok(None)),
                    "{name}: stays open"
                );
            }
        }
        // The daemon is still healthy for the next peer.
        let mut ok = Client::connect(&sock).unwrap();
        assert_eq!(
            ok.call("core.info", json!({})).unwrap()["protocol"],
            1,
            "{name}"
        );
    }
}

#[test]
fn a_stalled_partial_frame_times_out_without_blocking_other_peers() {
    server::set_frame_timeout(Duration::from_millis(300));
    let sock = common::unique_socket("stall");
    let (rt, s) = (runtime("stall"), sock.clone());
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let mut slow = UnixStream::connect(&sock).unwrap();
    slow.write_all(&[0, 0, 0, 40, b'{']).unwrap(); // promises 40 bytes, sends 1
    slow.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut other = Client::connect(&sock).unwrap();
    assert_eq!(other.call("core.info", json!({})).unwrap()["protocol"], 1);
    let mut buf = [0u8; 1];
    assert!(
        matches!(slow.read(&mut buf), Ok(0) | Err(_)),
        "the stalled connection is closed"
    );
    server::set_frame_timeout(Duration::from_millis(2000));
}

#[test]
fn an_incompatible_major_ends_the_connection_instead_of_proceeding() {
    let sock = daemon(runtime("major"));
    let mut c = Client::connect(&sock).unwrap();
    let e = c
        .call_checked("core.hello", json!({"protocol": 9, "min_protocol": 4}))
        .unwrap()
        .unwrap_err();
    assert_eq!(e.kind(), ErrorCode::IncompatibleProtocol);
    // The same connection cannot carry on as if it had negotiated.
    assert!(c.call_checked("core.info", json!({})).is_err());
    // A compatible hello keeps the connection open.
    let mut ok = Client::connect(&sock).unwrap();
    ok.call("core.hello", json!({"protocol": 1})).unwrap();
    assert_eq!(ok.call("core.info", json!({})).unwrap()["protocol"], 1);
}

// ---- the client rejects a hostile or broken service -----------------------------------------

/// A one-shot service that answers the first connection with `bytes`, then closes.
fn hostile_service(bytes: Vec<u8>) -> PathBuf {
    let sock = common::unique_socket("hostile");
    let listener = UnixListener::bind(&sock).unwrap();
    thread::spawn(move || {
        if let Ok((mut conn, _)) = listener.accept() {
            let _ = read_frame(&mut conn); // the request
            let _ = conn.write_all(&bytes);
        }
    });
    sock
}

#[test]
fn the_client_rejects_malformed_truncated_and_oversized_replies() {
    for c in fixture("bad_frames.json") {
        if c["expect"] == "clean_close" {
            continue;
        }
        let name = c["name"].as_str().unwrap();
        let mut c1 = Client::connect(&hostile_service(stream_for(&c))).unwrap();
        assert!(c1.call_checked("core.info", json!({})).is_err(), "{name}");
    }
    // Valid frames of the wrong shape: a reply that is both ok and an error, or failed with no body.
    for shape in [
        json!({"id": 1, "ok": true, "result": 1, "error": {"code": "x", "message": "y"}}),
        json!({"id": 1, "ok": false}),
    ] {
        let mut wire = vec![];
        write_frame(&mut wire, &shape).unwrap();
        let mut c2 = Client::connect(&hostile_service(wire)).unwrap();
        assert!(c2.call_checked("core.info", json!({})).is_err(), "{shape}");
    }
}

// ---- events: resume, gaps, no silent loss --------------------------------------------------

fn poll(c: &mut Client, cur: &Cursor) -> EventPoll {
    let v = c.call("events.poll", cur.resume_params(0, None)).unwrap();
    EventPoll::from_wire(&v, cur.last).unwrap()
}

#[test]
fn a_reconnect_resumes_from_the_acknowledged_sequence_without_losing_events() {
    let rt = runtime("resume");
    let sock = daemon(rt.clone());
    let mut cur = Cursor::default();
    let mut seen = vec![];
    for i in 0..5 {
        rt.emit("test.tick", json!({"i": i}));
    }
    let mut conn = Client::connect(&sock).unwrap();
    let a = cur.apply_poll(&poll(&mut conn, &cur)).unwrap();
    assert!(!a.gap);
    seen.extend(
        a.fresh
            .iter()
            .filter(|e| e.kind == "test.tick")
            .map(|e| e.data["i"].as_i64().unwrap()),
    );
    let acknowledged = cur.clone();
    drop(conn); // the connection drops
    for i in 5..12 {
        rt.emit("test.tick", json!({"i": i}));
    }
    let mut conn = Client::connect(&sock).unwrap();
    let a = cur.apply_poll(&poll(&mut conn, &cur)).unwrap();
    assert!(!a.gap, "nothing was dropped, so no gap");
    assert!(
        a.fresh.first().unwrap().seq == acknowledged.last + 1,
        "resumes right after the ack"
    );
    seen.extend(
        a.fresh
            .iter()
            .filter(|e| e.kind == "test.tick")
            .map(|e| e.data["i"].as_i64().unwrap()),
    );
    assert_eq!(
        seen,
        (0..12).collect::<Vec<_>>(),
        "every event once, in order"
    );
    // Polling again from the same position delivers nothing twice.
    assert!(
        cur.apply_poll(&poll(&mut conn, &cur))
            .unwrap()
            .fresh
            .is_empty()
    );
}

#[test]
fn an_unavailable_replay_window_is_an_explicit_gap_never_a_partial_replay() {
    let rt = runtime("evict");
    let sock = daemon(rt.clone());
    let mut conn = Client::connect(&sock).unwrap();
    rt.emit("test.tick", json!({"i": 0}));
    let mut cur = Cursor::default();
    cur.apply_poll(&poll(&mut conn, &cur)).unwrap();
    let held = cur.last;
    for i in 0..9000 {
        rt.emit("test.tick", json!({"i": i}));
    }
    let p = poll(&mut conn, &cur);
    assert_eq!((p.gap, p.gap_reason), (true, Some(GapReason::Evicted)));
    assert!(p.events.is_empty(), "no partial replay");
    let a = cur.apply_poll(&p).unwrap();
    assert!(
        a.gap && cur.last > held,
        "the consumer is told to resnapshot, then resumes at last_seq"
    );
    rt.emit("test.tick", json!({"i": "after"}));
    let next = cur.apply_poll(&poll(&mut conn, &cur)).unwrap();
    assert!(!next.gap && next.fresh.len() == 1);
}

#[test]
fn a_restarted_service_is_a_restart_gap_and_the_cursor_cannot_silently_rewind() {
    let first = runtime("boot1");
    let sock1 = daemon(first.clone());
    for i in 0..6 {
        first.emit("test.tick", json!({"i": i}));
    }
    let mut cur = Cursor::default();
    let mut c1 = Client::connect(&sock1).unwrap();
    cur.apply_poll(&poll(&mut c1, &cur)).unwrap();
    let before = cur.clone();
    assert!(before.last >= 6);
    // A new service process (new boot id, sequence restarts low).
    let second = runtime("boot2");
    let sock2 = daemon(second);
    let mut c2 = Client::connect(&sock2).unwrap();
    let p = poll(&mut c2, &cur);
    assert_eq!((p.gap, p.gap_reason), (true, Some(GapReason::Restarted)));
    // The same answer without the gap marker would be a silent rewind: refused, cursor unchanged.
    let mut lie = p.clone();
    lie.gap = false;
    lie.gap_reason = None;
    lie.boot = before.boot.clone();
    assert!(cur.apply_poll(&lie).is_err());
    assert_eq!(cur, before);
    // Applied honestly, the rewind is explicit.
    assert!(cur.apply_poll(&p).unwrap().gap);
    assert_ne!(cur.boot, before.boot);
}

#[test]
fn the_daemon_ignores_unknown_envelope_fields_but_not_unknown_params() {
    let sock = daemon(runtime("additive"));
    let mut conn = UnixStream::connect(&sock).unwrap();
    // A newer client adds envelope fields: the daemon reads the request and answers it.
    write_frame(
        &mut conn,
        &json!({"id": 7, "method": "core.info", "params": {}, "trace": "t-1", "future": {"a": [1]}}),
    )
    .unwrap();
    let Ok(Some(Frame::Response(r))) = read_frame(&mut conn) else {
        panic!("no reply")
    };
    assert_eq!((r.id, r.ok), (7, true));
    // Results may grow fields too: the typed reply reader ignores them.
    assert!(r.result.get("protocol").is_some());
    // A request with no `params` at all is a call with empty params.
    write_frame(&mut conn, &json!({"id": 8, "method": "core.info"})).unwrap();
    let Ok(Some(Frame::Response(r))) = read_frame(&mut conn) else {
        panic!("no reply")
    };
    assert_eq!((r.id, r.ok), (8, true));
}

#[test]
fn hello_with_an_extra_field_negotiates_at_both_boundaries() {
    let sock = daemon(runtime("hello-extra"));
    let mut d = Daemon(sock);
    let mut e = Embedded(runtime("hello-extra-e"));
    let params = json!({"protocol": 1, "min_protocol": 1, "added_by_a_newer_client": {"x": [1]}});
    for b in [&mut e as &mut dyn Boundary, &mut d] {
        assert_eq!(
            b.call("core.hello", params.clone()).unwrap()["negotiated"],
            1
        );
        // Known fields are still type-checked.
        let bad = b
            .call("core.hello", json!({"protocol": "1", "added": 1}))
            .unwrap_err();
        assert_eq!(bad.kind(), ErrorCode::InvalidParams);
        // Every other method stays strict.
        let strict = b
            .call("events.poll", json!({"after": 0, "added": 1}))
            .unwrap_err();
        assert_eq!(strict.kind(), ErrorCode::InvalidParams);
    }
}

#[test]
fn any_failed_hello_ends_the_connection_but_other_errors_do_not() {
    let sock = daemon(runtime("hello-close"));
    for bad in [
        json!({}),
        json!({"protocol": 1, "require": ["teleport"]}),
        json!({"protocol": 9, "min_protocol": 4}),
    ] {
        let mut c = Client::connect(&sock).unwrap();
        assert!(
            c.call_checked("core.hello", bad.clone()).unwrap().is_err(),
            "{bad}"
        );
        assert!(
            c.call_checked("core.info", json!({})).is_err(),
            "{bad}: connection should be closed"
        );
    }
    let mut c = Client::connect(&sock).unwrap();
    assert!(
        c.call_checked("no.such.method", json!({}))
            .unwrap()
            .is_err()
    );
    assert!(
        c.call_checked("core.info", json!({})).unwrap().is_ok(),
        "other errors keep it open"
    );
}
