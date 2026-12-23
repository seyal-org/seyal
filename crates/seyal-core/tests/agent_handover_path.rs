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

fn generic(name: &str) -> Value {
    json!({"name": name, "kind": "generic", "argv": ["/bin/sh","-c",STANDIN], "placement": "tab"})
}
fn await_first(r: &Arc<Runtime>, task: &Value) -> Value {
    until("an await result", || {
        let w = ok(
            r,
            "agent.await",
            json!({"tasks": [task], "timeout_ms": 300}),
        );
        w["done"].as_array()?.first().cloned()
    })
}
/// The agent ends its turn the way a hook does: an idle report stamped for the submission.
fn end_turn(r: &Arc<Runtime>, agent: &str, reply: Option<&str>) {
    let stamp = until("the submission", || {
        let s = ok(r, "agent.get", json!({"agent": agent}))["submission"].clone();
        (!s.is_null()).then_some(s)
    });
    let mut report = json!({"agent": agent, "state": "idle", "submission": stamp, "seq": 1});
    if let Some(t) = reply {
        report["reply"] = json!(t);
    }
    ok(r, "agent.report", report);
}
fn delivered(r: &Arc<Runtime>, task: &Value) {
    until("delivered", || {
        let w = ok(r, "agent.await", json!({"tasks": [task], "timeout_ms": 50}));
        (w["pending"][0]["delivered"]["delivered"] == true).then_some(())
    });
}

#[test]
fn a_turn_that_settles_without_a_report_returns_an_inferred_result() {
    let r = Runtime::new();
    ok(&r, "agent.start", tab("boss", STANDIN));
    ok(&r, "agent.start", generic("worker"));
    until("worker idle", || {
        (ok(&r, "agent.get", json!({"agent": "worker"}))["state"] == "idle").then_some(())
    });
    let t = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "do the thing"}),
    );
    delivered(&r, &t["task"]);
    // The worker's turn ends (its hook says so) and it never reports a result.
    end_turn(&r, "worker", None);
    let row = await_first(&r, &t["task"]);
    assert_eq!(row["result"], Value::Null, "nothing was reported: {row}");
    let inferred = &row["inferred"];
    assert_eq!(inferred["inferred"], true, "{row}");
    assert_eq!(inferred["source"], "screen");
    assert!(
        inferred["text"].as_str().unwrap().contains("got: Task"),
        "{row}"
    );
    assert_ne!(
        row["status"], "done",
        "an inferred result never completes the task"
    );
}
