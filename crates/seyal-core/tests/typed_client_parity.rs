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
        "{}/../crates/seyal-protocol/tests/fixtures/{name}",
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
