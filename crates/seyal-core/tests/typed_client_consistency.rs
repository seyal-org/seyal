//! The fixture corpus through the typed client (`seyal_client::Calls`) at both boundaries: the
//! embedded adapter and the daemon socket must give the same typed outcomes, the same typed
//! errors, and the same event semantics.
mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_client::{Calls, Client, ClientError, EventSubscription};
use seyal_core::{embedded::Embedded, runtime::Runtime, server};
use seyal_protocol::{Cursor, ErrorCode, Hello};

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
    let sock = common::unique_socket("typed");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn subset(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| subset(v, x))),
        _ => want == got,
    }
}

/// One boundary, as the typed client sees it. A daemon connection ends after a failed hello, so
/// each call gets a fresh one.
enum Side {
    Embedded(Embedded),
    Daemon(PathBuf),
}

impl Side {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        match self {
            Side::Embedded(e) => e.call(method, params),
            Side::Daemon(p) => Client::connect(p).unwrap().call(method, params),
        }
    }
}

fn sides(name: &str) -> [Side; 2] {
    [
        Side::Embedded(Embedded(runtime(&format!("{name}-e")))),
        Side::Daemon(daemon(runtime(&format!("{name}-d")))),
    ]
}

#[test]
fn every_call_fixture_gives_the_same_typed_outcome_through_the_typed_client() {
    let mut outcomes: Vec<Vec<Result<(), String>>> = vec![];
    for mut side in sides("corpus") {
        let mut out = vec![];
        for c in fixture("calls.json") {
            let name = c["name"].as_str().unwrap();
            let got = side.call(c["method"].as_str().unwrap(), c["params"].clone());
            match (c.get("error"), got) {
                (Some(code), Err(e)) => {
                    assert!(matches!(e, ClientError::Service(_)), "{name}: {e}");
                    assert_eq!(e.kind().unwrap().as_str(), code.as_str().unwrap(), "{name}");
                    out.push(Err(e.kind().unwrap().as_str().to_string()));
                }
                (None, Ok(v)) => {
                    if let Some(w) = c.get("result_subset") {
                        assert!(subset(w, &v), "{name}: {v}");
                    }
                    out.push(Ok(()));
                }
                (want, got) => panic!("{name}: wanted {want:?}, got {got:?}"),
            }
        }
        outcomes.push(out);
    }
    assert_eq!(outcomes[0], outcomes[1]);
    assert!(outcomes[0].len() >= 10);
}

#[test]
fn negotiation_fixtures_agree_through_typed_hello() {
    let [mut e, d] = sides("neg");
    let Side::Daemon(path) = d else {
        unreachable!()
    };
    let Side::Embedded(emb) = &mut e else {
        unreachable!()
    };
    for c in fixture("negotiation.json") {
        let name = c["name"].as_str().unwrap();
        // The typed `hello` takes a typed Hello, so shapes the type forbids are raw calls.
        let Ok(h) = serde_json::from_value::<Hello>(c["params"].clone()) else {
            let a = emb.call("core.hello", c["params"].clone()).unwrap_err();
            let b = Client::connect(&path)
                .unwrap()
                .call("core.hello", c["params"].clone())
                .unwrap_err();
            assert_eq!(
                (a.kind(), b.kind()),
                (
                    Some(ErrorCode::InvalidParams),
                    Some(ErrorCode::InvalidParams)
                ),
                "{name}"
            );
            continue;
        };
        let a = emb.hello(&h);
        let b = Client::connect(&path).unwrap().hello(&h);
        match (c.get("error"), a, b) {
            (Some(code), Err(a), Err(b)) => {
                assert_eq!(a.kind().unwrap().as_str(), code.as_str().unwrap(), "{name}");
                assert_eq!(b.kind(), a.kind(), "{name}");
            }
            (None, Ok(a), Ok(b)) => assert_eq!((a, b), (1, 1), "{name}"),
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn info_is_typed_and_equal_at_both_boundaries() {
    let [mut e, d] = sides("info");
    let Side::Embedded(emb) = &mut e else {
        unreachable!()
    };
    let Side::Daemon(path) = d else {
        unreachable!()
    };
    let a = emb.info().unwrap();
    let b = Client::connect(&path).unwrap().info().unwrap();
    assert_eq!(
        (a.name.as_str(), a.protocol, a.min_protocol),
        ("seyal-core", 1, 1)
    );
    assert_eq!(a, b);
    assert!(a.features.iter().any(|f| f == "resume-events"));
}

#[test]
fn hello_with_an_extra_field_and_after_restrict_negotiates_through_the_daemon() {
    let sock = daemon(runtime("restrict"));
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.restrict", json!({"scopes": ["read"]}))
        .unwrap();
    assert_eq!(
        c.hello(&Hello::new(1, 1)).unwrap(),
        1,
        "hello stays open to a narrowed connection"
    );
    let raw = c
        .call(
            "core.hello",
            json!({"protocol": 1, "from_the_future": true}),
        )
        .unwrap();
    assert_eq!(raw["negotiated"], 1);
}

#[test]
fn events_poll_reads_the_same_events_from_the_bare_list_and_the_object_form() {
    let (re, rd) = (runtime("ev-e"), runtime("ev-d"));
    let sock = daemon(rd.clone());
    for rt in [&re, &rd] {
        for i in 0..4 {
            rt.emit("test.tick", json!({"i": i}));
        }
    }
    let mut emb = Embedded(re);
    let mut conn = Client::connect(&sock).unwrap();
    let kinds = |p: seyal_protocol::EventPoll| {
        p.events
            .iter()
            .filter(|e| e.kind == "test.tick")
            .map(|e| e.data["i"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let (a, b) = (
        emb.events_poll(&Cursor::default(), 0, None).unwrap(),
        conn.events_poll(&Cursor::default(), 0, None).unwrap(),
    );
    assert!(!a.gap && !b.gap);
    assert_eq!((kinds(a), kinds(b)), (vec![0, 1, 2, 3], vec![0, 1, 2, 3]));
    // Invalid payloads are the same typed error at both boundaries.
    for p in [json!({"after": "x"}), json!({"after": 0, "nope": 1})] {
        let a = emb.call("events.poll", p.clone()).unwrap_err().kind();
        let b = conn.call("events.poll", p).unwrap_err().kind();
        assert_eq!(
            (a, b),
            (
                Some(ErrorCode::InvalidParams),
                Some(ErrorCode::InvalidParams)
            )
        );
    }
}

#[test]
fn a_subscription_over_the_real_daemon_resumes_without_loss_across_a_drop() {
    let rt = runtime("sub");
    let sock = daemon(rt.clone());
    let mut sub = EventSubscription::new(&sock, 1, 1);
    let mut seen = vec![];
    let mut take = |sub: &mut EventSubscription| {
        let b = sub.poll(0).unwrap();
        assert!(!b.gap);
        seen.extend(
            b.events
                .iter()
                .filter(|e| e.kind == "test.tick")
                .map(|e| e.data["i"].as_i64().unwrap()),
        );
        b.reconnected
    };
    for i in 0..3 {
        rt.emit("test.tick", json!({"i": i}));
    }
    assert!(take(&mut sub));
    sub.disconnect();
    for i in 3..9 {
        rt.emit("test.tick", json!({"i": i}));
    }
    assert!(take(&mut sub), "the poll reconnected");
    assert!(!take(&mut sub), "and stays on that connection");
    assert_eq!(seen, (0..9).collect::<Vec<_>>());
}

/// The params of a `bad_requests.json` case, built as the fixture describes.
fn bad_request_params(c: &Value) -> Value {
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

/// What the typed client got for a bad request, in a form both boundaries can be compared on.
#[derive(Debug, PartialEq)]
enum Refusal {
    /// Not sent: refused by the sender's frame limit (code, limit).
    NotSent(&'static str, usize),
    /// Answered by the service: stable code and message.
    Service(String, String),
}

#[test]
fn every_bad_request_is_refused_the_same_way_at_both_boundaries() {
    let mut outcomes: Vec<Vec<(String, Refusal)>> = vec![];
    for mut side in sides("badreq") {
        let mut out = vec![];
        for c in fixture("bad_requests.json") {
            let name = c["name"].as_str().unwrap().to_string();
            let got = side.call(c["method"].as_str().unwrap(), bad_request_params(&c));
            let refusal = match got {
                Err(ClientError::Frame(seyal_protocol::FrameError::TooLarge { len, max })) => {
                    assert!(len > max, "{name}: {len} {max}");
                    Refusal::NotSent("too_large", max)
                }
                Err(ClientError::Service(e)) => Refusal::Service(e.code, e.message),
                other => panic!("{name}: neither refused nor a service error: {other:?}"),
            };
            match (&refusal, c.get("refused"), c.get("error")) {
                (Refusal::NotSent(code, max), Some(want), None) => {
                    assert_eq!(code, want, "{name}");
                    assert_eq!(*max, seyal_protocol::limits::CONTROL_FRAME_BYTES, "{name}");
                }
                (Refusal::Service(code, message), None, Some(want)) => {
                    assert_eq!(code, want, "{name}: {message}");
                    if let Some(part) = c["message_contains"].as_str() {
                        assert!(message.contains(part), "{name}: {message}");
                    }
                }
                _ => panic!("{name}: wanted {c}, got {refusal:?}"),
            }
            // The boundary still serves the next caller.
            assert_eq!(
                side.call("core.info", json!({})).unwrap()["protocol"],
                1,
                "{name}"
            );
            out.push((name, refusal));
        }
        outcomes.push(out);
    }
    assert_eq!(outcomes[0], outcomes[1], "embedded and daemon refuse alike");
    assert!(outcomes[0].len() >= 10, "the corpus is not trivially empty");
}

/// The window's local backend (`Runtime::call_within_class`) refuses an oversized or too deep
/// request with the stable code the socket gives, before the action runs.
#[test]
fn the_local_backend_refuses_what_the_socket_cannot_deliver_before_running_it() {
    let rt = runtime("badreq-local");
    let big =
        json!({"session": "s404", "name": "x".repeat(seyal_protocol::limits::CONTROL_FRAME_BYTES)});
    let e = rt.call_within_class("session.rename", big).unwrap_err();
    assert_eq!(e.kind(), ErrorCode::TooLarge, "{e}");
    let mut deep = Value::Null;
    for _ in 0..63 {
        deep = Value::Array(vec![deep]);
    }
    let e = rt
        .call_within_class("core.info", json!({ "x": deep }))
        .unwrap_err();
    assert_eq!(e.kind(), ErrorCode::InvalidParams, "{e}");
    assert!(e.message.contains("nesting deeper than 64"), "{e}");
    // A refused request never reached the action: the session still does not exist, and an
    // in-limit request with the same intent is answered by the action itself.
    let e = rt
        .call_within_class("session.rename", json!({"session": "s404", "name": "x"}))
        .unwrap_err();
    assert_eq!(e.code, "not_found", "{e}");
}

/// One connection and one adapter, kept across every refusal: nothing over a limit is sent, so
/// a refused request costs neither boundary its link, and both refuse with the same outcome.
#[test]
fn a_refused_request_keeps_the_same_connection_serving_at_both_boundaries() {
    let [e, d] = sides("keep");
    let Side::Daemon(path) = d else {
        unreachable!()
    };
    let Side::Embedded(mut emb) = e else {
        unreachable!()
    };
    let mut conn = Client::connect(&path).unwrap();
    let mut deep = Value::Null;
    for _ in 0..63 {
        deep = Value::Array(vec![deep]);
    }
    let big = "x".repeat(seyal_protocol::limits::CONTROL_FRAME_BYTES);
    let cases = [
        ("core.info", json!({ "x": deep })),
        ("session.rename", json!({"session": "s404", "name": big})),
        ("session.paste", json!({"session": "s1", "text": big})),
    ];
    for (method, params) in cases {
        let a = format!("{:?}", conn.call_checked(method, params.clone()));
        let b = format!("{:?}", emb.call_checked(method, params));
        assert_eq!(a, b, "{method}");
        assert_eq!(
            conn.info().unwrap().protocol,
            1,
            "{method}: same connection"
        );
        assert_eq!(emb.info().unwrap().protocol, 1, "{method}");
    }
}

/// An oversized input refused at the in-process boundary, before `Runtime::call`, is still counted
/// in `core.health`, as it is when a socket peer sends it. The counter is process-wide and other
/// tests in this binary refuse inputs too, so only an increase is asserted.
#[test]
fn a_refused_input_is_counted_at_the_embedded_boundary() {
    let rt = runtime("counted");
    let count = |rt: &Arc<Runtime>| {
        rt.call("core.health", json!({})).unwrap()["limits"]["inputs_too_large"]
            .as_u64()
            .unwrap()
    };
    let before = count(&rt);
    let refused = Embedded(rt.clone())
        .call_checked(
            "session.paste",
            json!({"session": "s1", "text": "x".repeat(20_000)}),
        )
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, "too_large");
    assert!(count(&rt) > before, "the refusal was not counted");
}
