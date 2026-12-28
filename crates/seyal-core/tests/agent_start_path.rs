//! One path starts work on an agent: `agent.handover` and `agent.delegate` build a task request
//! and run it through the same code as `agent.task`. Their replies, fields and statuses stay what
//! they were; what changes is that they are now recorded like every other task, so a restart
//! still lists them.
mod common;

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const STANDIN: &str =
    "echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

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
fn tab(name: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": ["/bin/sh","-c",STANDIN], "placement": "tab"})
}
fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[test]
fn handover_and_delegate_replies_are_unchanged_and_both_are_recorded_like_tasks() {
    let dir = common::root().join("start-path-state");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    first.call("agent.start", tab("boss")).unwrap();
    first.call("agent.start", tab("kid")).unwrap();
    until("kid idle", || {
        (first.call("agent.get", json!({"agent": "kid"})).ok()?["state"] == "idle").then_some(())
    });
    let h = first
        .call(
            "agent.handover",
            json!({"from":"boss","to":"kid","access":"read","task":"hand this over","context":{"notes":"n"}}),
        )
        .unwrap();
    assert_eq!(
        keys(&h),
        [
            "created", "delivery", "depth", "excluded", "from", "included", "next", "redacted",
            "task", "to"
        ]
    );
    assert_eq!(h["delivery"], "queued");
    assert_eq!(h["created"], false);
    until("handover delivered", || {
        let r = first
            .call("agent.handovers", json!({"task": h["task"]}))
            .ok()?;
        (r["delivery"] == "delivered").then_some(())
    });
    let row = first
        .call("agent.handovers", json!({"task": h["task"]}))
        .unwrap();
    assert_eq!(row["status"], "running");
    // A delegation with a prompt: the reply waits for the prompt to be taken.
    let d = first
        .call(
            "agent.delegate",
            json!({"parent":"boss","name":"sub","kind":"standin","argv":["/bin/sh","-c",STANDIN],
                "prompt":"delegated work"}),
        )
        .unwrap();
    assert_eq!(
        keys(&d),
        [
            "child",
            "depth",
            "limits",
            "parent",
            "prompt_submitted",
            "return_channel",
            "task"
        ]
    );
    assert_eq!(d["prompt_submitted"], true, "{d}");
    assert_eq!(
        first
            .call("agent.delegation", json!({"task": d["task"]}))
            .unwrap()["status"],
        "running"
    );
    // Both are in the task record, tagged with what asked for them.
    let file = dir.join("runs").join("tasks.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    let kind_of = |id: &Value| {
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|r| r["id"] == *id)
            .map(|r| r["kind"].clone())
            .next_back()
    };
    assert_eq!(kind_of(&h["task"]), Some(json!("handover")), "{text}");
    assert_eq!(kind_of(&d["task"]), Some(json!("delegate")), "{text}");
    let _ = first.shutdown(Duration::from_secs(2));
    drop(first);
    // After a restart the handover is still a handover, no longer in flight.
    let second = Runtime::try_with_state(Some(state)).unwrap();
    let again = second
        .call("agent.handovers", json!({"task": h["task"]}))
        .unwrap();
    assert_eq!(again["status"], "orphaned", "{again}");
}
