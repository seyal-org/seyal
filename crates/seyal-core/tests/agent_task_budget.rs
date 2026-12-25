//! The usage ledger's budget decides whether a task, handover or delegation may start new work:
//! warn goes ahead with a warning, ask becomes a request to a person, stop refuses. Work that
//! already runs is never touched.
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const STANDIN: &str =
    "echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn child(name: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab"})
}

fn agents(r: &Arc<Runtime>) -> Vec<String> {
    ok(r, "agent.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["agent"].as_str().map(String::from))
        .collect()
}

/// A team budget of 100 tokens with `enforce`, already used up (the sender here is `client`).
fn over_budget(enforce: &str) -> Arc<Runtime> {
    let r = Runtime::new();
    ok(
        &r,
        "usage.budget.set",
        json!({"level": "team", "tokens": 100, "enforce": enforce}),
    );
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "team": "client",
            "input_tokens": 150, "output_tokens": 0}),
    );
    r
}

#[test]
fn with_no_budget_a_task_starts_and_the_reply_is_unchanged() {
    let r = Runtime::new();
    let t = ok(&r, "agent.task", json!({"new": child("a"), "task": "x"}));
    assert!(t.get("budget").is_none(), "{t}");
}

#[test]
fn warn_starts_the_task_and_says_so_in_the_reply() {
    let r = over_budget("warn");
    let t = ok(&r, "agent.task", json!({"new": child("a"), "task": "x"}));
    assert_eq!(t["budget"]["decision"], "warn", "{t}");
    assert!(t["budget"]["message"].as_str().unwrap().contains("team"));
    assert!(agents(&r).contains(&"a".to_string()));
}

#[test]
fn stop_refuses_the_start_with_the_reason_and_never_touches_running_work() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.task",
        json!({"new": child("running"), "task": "x"}),
    );
    ok(
        &r,
        "usage.budget.set",
        json!({"level": "team", "tokens": 100, "enforce": "stop"}),
    );
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "team": "client",
            "input_tokens": 150, "output_tokens": 0}),
    );
    let e = r
        .call("agent.task", json!({"new": child("more"), "task": "y"}))
        .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert!(e.message.contains("budget reached"), "{}", e.message);
    assert!(e.message.contains("Running work is not affected"));
    let a = agents(&r);
    assert!(a.contains(&"running".to_string()) && !a.contains(&"more".to_string()));
    // Handover and delegation are held to the same budget.
    let e = r
        .call("agent.handover", json!({"new": child("h"), "task": "z"}))
        .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    // A delegation's team is its parent's root agent.
    ok(
        &r,
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "team": "running",
            "input_tokens": 150, "output_tokens": 0}),
    );
    let e = r
        .call(
            "agent.delegate",
            json!({"parent": "running", "name": "d", "kind": "standin"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
}

#[test]
fn ask_makes_a_request_for_a_person_and_a_yes_lets_the_same_call_through_once() {
    let r = over_budget("ask");
    let call = json!({"new": child("a"), "task": "x"});
    let e = r.call("agent.task", call.clone()).unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
    assert!(agents(&r).is_empty(), "nothing started before the yes");
    let req = e
        .message
        .split("request ")
        .nth(1)
        .and_then(|x| x.split([' ', ',', ';', ')']).next())
        .unwrap()
        .to_string();
    ok(&r, "request.answer", json!({"id": req, "approve": true}));
    let t = ok(&r, "agent.task", call);
    assert_eq!(t["budget"]["decision"], "ask");
    assert_eq!(t["budget"]["approved"], true);
    // The yes was spent: the next start asks again.
    let e = r
        .call("agent.task", json!({"new": child("b"), "task": "y"}))
        .unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
}
