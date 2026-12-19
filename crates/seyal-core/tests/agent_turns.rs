//! A prompt's wait ends on this turn's own evidence (#388, #134). A late `Stop` from the previous
//! turn that arrives after the next prompt was submitted is not the new turn's completion; only
//! work seen for this turn, followed by idle, is. The agent is a stand-in whose screen shows work.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn report(r: &Arc<Runtime>, agent: &str, state: &str) {
    ok(r, "agent.report", json!({"agent": agent, "state": state}));
}
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

/// The screen shows work the whole time, as an agent in the middle of a turn does.
const WORKING: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

#[test]
fn a_late_stop_from_the_previous_turn_does_not_complete_the_new_one() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
    );
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "late", "text": "next task", "wait": true, "timeout_ms": 40_000}),
            )
        })
    };
    // Give the prompt time to be submitted, then deliver the previous turn's `Stop`.
    thread::sleep(Duration::from_millis(600));
    report(&r, "late", "idle");
    thread::sleep(Duration::from_millis(1500));
    assert!(
        !waiter.is_finished(),
        "a late idle report ended a turn that had shown no work of its own"
    );
    // The new turn starts and ends: work, then idle.
    report(&r, "late", "working");
    thread::sleep(Duration::from_millis(300));
    report(&r, "late", "idle");
    until("the wait to end", || waiter.is_finished());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    assert_eq!(done["source"], "reported", "{done}");
}

#[test]
fn a_reported_reply_is_masked_bounded_kept_and_returned_by_the_wait() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "rep", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
    );
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "rep", "text": "go", "wait": true, "timeout_ms": 40_000}),
            )
        })
    };
    thread::sleep(Duration::from_millis(600));
    report(&r, "rep", "working");
    thread::sleep(Duration::from_millis(300));
    // A reply belongs to a finished turn: it is refused with working.
    let e = r
        .call(
            "agent.report",
            json!({"agent": "rep", "state": "working", "reply": "early"}),
        )
        .expect_err("a reply with working");
    assert_eq!(e.code, "invalid_params");
    let secret = "api_key=sk-abcdefghijklmnopqrstuvwxyz0123456789";
    let long = format!("done: {secret} {}", "x".repeat(20_000));
    ok(
        &r,
        "agent.report",
        json!({"agent": "rep", "state": "idle", "reply": long}),
    );
    until("the wait to end", || waiter.is_finished());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    let text = done["reply"]["text"].as_str().expect("a reply");
    assert_eq!(done["reply"]["source"], "reported");
    assert!(text.len() <= 8192, "bounded: {}", text.len());
    assert!(text.starts_with("done: "), "{text}");
    assert!(!text.contains("abcdefghijklmnopqrstuvwxyz0123"), "masked");
    // The reply is also a reported entry of the agent's thread.
    let thread_view = ok(&r, "thread.get", json!({"agent": "rep"}));
    let last = thread_view["entries"]
        .as_array()
        .and_then(|e| e.last())
        .cloned()
        .unwrap_or_else(|| panic!("no thread entries: {thread_view}"));
    assert_eq!(last["role"], "reply", "{last}");
    assert_eq!(last["source"], "reported", "{last}");
}
