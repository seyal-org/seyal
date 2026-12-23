//! The handover path with stand-in agents (shell loops, not real agent programs): the default
//! wait deadline, delivery confirmation, inferred and bound results, readiness for every kind
//! and children that need a person. One test per behaviour; each fails without its change.
mod common;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const STANDIN: &str =
    "echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
const BUSY: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tab(name: &str, script: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": ["/bin/sh","-c",script], "placement": "tab"})
}
#[allow(dead_code)]
fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    r.call("agent.read", json!({"agent": agent, "redact": false}))
        .ok()
        .and_then(|v| v["text"].as_str().map(String::from))
        .unwrap_or_default()
}

#[test]
fn a_handover_to_a_busy_agent_times_out_at_the_setting_and_the_work_is_left_alone() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", tab("busy", BUSY));
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.task_wait_secs", "value": 2}),
    );
    let started = Instant::now();
    // No delivery_timeout_secs: the setting is the deadline.
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "busy", "task": "never taken"}),
    );
    let row = until("the handover timed out", || {
        let v = ok(&r, "agent.handovers", json!({"task": h["task"]}));
        (v["status"] == "undelivered").then_some(v)
    });
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(row["delivery"], "timed_out");
    assert_eq!(row["timed_out"], true, "{row}");
    // The agent was not touched: it is still the one busy loop, not stopped.
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "busy"}))["state"],
        "working"
    );
    // An await on it says timed_out too, with the task's state.
    let w = ok(
        &r,
        "agent.await",
        json!({"tasks": [h["task"]], "timeout_ms": 100}),
    );
    assert_eq!(w["done"][0]["timed_out"], true, "{w}");
}

#[test]
fn a_task_says_whether_its_text_was_delivered_and_why_not() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", tab("worker", STANDIN));
    ok(&r, "agent.start", tab("busy", BUSY));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "line one\nline two"}),
    );
    let view = until("delivered", || {
        let v = ok(
            &r,
            "agent.await",
            json!({"tasks": [t["task"]], "timeout_ms": 50}),
        );
        let row = v["pending"][0].clone();
        (row["delivered"]["delivered"] == true).then_some(row)
    });
    assert_eq!(view["delivered"]["reason"], Value::Null);
    // A target that never goes idle: not delivered, and the reason is the time running out.
    let h = ok(
        &r,
        "agent.handover",
        json!({"from": "boss", "to": "busy", "task": "x", "delivery_timeout_secs": 1}),
    );
    let row = until("timed out", || {
        let v = ok(&r, "agent.handovers", json!({"task": h["task"]}));
        (v["status"] == "undelivered").then_some(v)
    });
    assert_eq!(
        row["delivered"],
        json!({"delivered": false, "reason": "timed_out"})
    );
}
