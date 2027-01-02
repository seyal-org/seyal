//! `agent.human_grace_secs`: how long automation waits after a person last typed in an agent's
//! pane. The setting, not a built-in number, decides.
use std::{sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn refused_as_typing(r: &Arc<Runtime>, session: &Value) -> bool {
    ok(
        r,
        "session.send_key",
        json!({"session": session, "key": "x"}),
    );
    r.call("agent.keys", json!({"agent": "typer", "keys": ["y"]}))
        .err()
        .is_some_and(|e| e.code == "human_active")
}

#[test]
fn the_wait_after_a_person_types_follows_the_setting() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "typer", "kind": "fake", "argv": ["/bin/sh", "-c", "exec cat"]}),
    );
    let session = ok(&r, "agent.get", json!({"agent": "typer"}))["session"].clone();
    assert!(refused_as_typing(&r, &session), "default: three seconds");

    ok(
        &r,
        "settings.set",
        json!({"key": "agent.human_grace_secs", "value": 0}),
    );
    assert!(!refused_as_typing(&r, &session), "zero: no wait");

    ok(
        &r,
        "settings.set",
        json!({"key": "agent.human_grace_secs", "value": 2}),
    );
    assert!(refused_as_typing(&r, &session), "two seconds: waits");
    thread::sleep(Duration::from_millis(2300));
    assert!(
        r.call("agent.keys", json!({"agent": "typer", "keys": ["y"]}))
            .err()
            .is_none_or(|e| e.code != "human_active"),
        "two seconds have passed"
    );
    let _ = r.call("agent.close", json!({"agent": "typer"}));
}
