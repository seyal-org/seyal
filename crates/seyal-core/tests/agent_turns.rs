//! A prompt wait and the reply thread accept only reports stamped for the submitted turn.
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
fn submission(r: &Arc<Runtime>, agent: &str, previous: &Value) -> Value {
    let mut current = Value::Null;
    until("the new prompt submission", || {
        current = ok(r, "agent.get", json!({"agent": agent}))["submission"].clone();
        !current.is_null() && current != *previous
    });
    current
}

fn report(r: &Arc<Runtime>, state: &str, stamp: &Value, reply: Option<&str>) {
    ok(
        r,
        "agent.report",
        json!({
            "agent": "late", "state": state, "submission": stamp, "reply": reply,
        }),
    );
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
    let previous = ok(
        &r,
        "agent.prompt",
        json!({"agent": "late", "text": "first task"}),
    )["submission"]
        .clone();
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
    let current = submission(&r, "late", &previous);
    assert!(current["generation"].as_u64() > previous["generation"].as_u64());
    report(&r, "done", &previous, Some("old done"));
    thread::sleep(Duration::from_millis(250));
    assert!(
        !waiter.is_finished(),
        "a stale done started and ended the turn"
    );
    report(&r, "working", &current, None);
    thread::sleep(Duration::from_millis(250));
    report(&r, "idle", &previous, Some("old idle"));
    report(&r, "idle", &Value::Null, Some("unattributed idle"));
    thread::sleep(Duration::from_millis(250));
    assert!(!waiter.is_finished(), "a stale idle ended the new turn");
    report(&r, "idle", &current, Some("current reply"));
    until("the wait to end", || waiter.is_finished());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    assert_eq!(done["reply"]["text"], "current reply", "{done}");
    let thread = ok(&r, "thread.get", json!({"agent": "late", "role": "reply"}));
    let replies = thread["entries"].as_array().unwrap();
    assert_eq!(replies.len(), 1, "{thread}");
    assert_eq!(replies[0]["text"], "current reply", "{thread}");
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
    let stamp = submission(&r, "rep", &Value::Null);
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
        json!({"agent": "rep", "state": "idle", "reply": long, "submission": stamp}),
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
    let thread_view = ok(&r, "thread.get", json!({"agent": "rep", "role": "reply"}));
    let last = thread_view["entries"]
        .as_array()
        .and_then(|e| e.last())
        .cloned()
        .unwrap_or_else(|| panic!("no reply entries: {thread_view}"));
    assert_eq!(last["source"], "reported", "{last}");
}

#[test]
fn an_earlier_done_report_cannot_start_a_later_turn() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({
            "name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", "sleep 60"],
        }),
    );
    let earlier = ok(
        &r,
        "agent.prompt",
        json!({"agent": "late", "text": "first"}),
    )["submission"]
        .clone();
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({
                    "agent": "late", "text": "second", "wait": true, "timeout_ms": 1500,
                }),
            )
        })
    };
    submission(&r, "late", &earlier);
    report(&r, "done", &earlier, Some("earlier reply"));
    let outcome = waiter.join().unwrap();
    assert_eq!(
        outcome["outcome"], "uncertain_no_activity_seen",
        "{outcome}"
    );
    assert_eq!(outcome["started"], false, "{outcome}");
    assert!(outcome.get("reply").is_none(), "{outcome}");
}
