//! Tasks survive a restart: what ended is still listed, what was in flight reads orphaned, and a
//! new task never reuses an old id.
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

#[test]
fn finished_tasks_are_listed_after_a_restart_and_in_flight_ones_read_orphaned() {
    let dir = common::root().join("restart-state");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let first = Runtime::with_state(Some(state.clone()));
    first.call("agent.start", tab("boss")).unwrap();
    let done = first
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w1"), "task": "one"}),
        )
        .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_string();
    let flying = first
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w2"), "task": "two"}),
        )
        .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_string();
    // Let the first one end the way a task ends: its agent is closed after it reported through
    // the runtime (the report arrives as a result on the task).
    until("delivered", || {
        let v = first.call("agent.get", json!({"agent": "w1"})).ok()?;
        v["text"].as_str()?.contains("got: Task").then_some(())
    });
    first
        .call("agent.close", json!({"agent": "w1", "confirm": true}))
        .unwrap();
    let ended = until("task ended", || {
        let r = first
            .call("agent.await", json!({"tasks":[done],"timeout_ms":200}))
            .ok()?;
        r["done"].as_array()?.first().cloned()
    });
    assert_eq!(ended["status"], "orphaned");
    until("second delivered", || {
        let v = first.call("agent.get", json!({"agent": "w2"})).ok()?;
        v["text"].as_str()?.contains("got: Task").then_some(())
    });
    // A task an earlier run finished with a result, as that run wrote it.
    let file = dir.join("runs").join("tasks.jsonl");
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&format!(
        "{}\n",
        json!({"id":"t90","parent":"boss","child":"gone","status":"done","depth":1,"created_ms":1,
            "summary":"earlier","result":{"text":"earlier result","at_ms":2},"source":"result"})
    ));
    std::fs::write(&file, text).unwrap();
    // The restart.
    let second = Runtime::with_state(Some(state));
    let r = second
        .call(
            "agent.await",
            json!({"tasks":[done, flying],"timeout_ms":100}),
        )
        .unwrap();
    let done_rows = r["done"].as_array().unwrap();
    assert_eq!(
        done_rows.len(),
        2,
        "both are listed and neither is left pending: {r}"
    );
    let by = |id: &str| done_rows.iter().find(|d| d["task"] == id).unwrap().clone();
    assert_eq!(by(&done)["status"], "orphaned");
    assert_eq!(by(&flying)["status"], "orphaned");
    assert!(
        by(&flying)["why"].as_str().unwrap().contains("restarted"),
        "{}",
        by(&flying)
    );
    let old = second
        .call("agent.await", json!({"tasks":["t90"],"timeout_ms":100}))
        .unwrap();
    assert_eq!(old["done"][0]["status"], "done", "{old}");
    assert_eq!(old["done"][0]["result"]["text"], "earlier result");
    assert_eq!(old["done"][0]["result"]["source"], "result");
    // A new task gets a fresh id.
    second.call("agent.start", tab("boss")).unwrap();
    let fresh = second
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w3"), "task": "three"}),
        )
        .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(fresh != done && fresh != flying, "{fresh}");
    let n: u64 = fresh[1..].parse().unwrap();
    assert!(
        n > 90,
        "ids continue after the highest one on disk: {fresh}"
    );
}
