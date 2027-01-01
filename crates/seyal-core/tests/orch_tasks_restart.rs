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
    // The first run owns the directory; it is gone before the second starts.
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    first.call("agent.start", tab("boss")).unwrap();
    let done = first
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w1"), "task": "one", "access":"read"}),
        )
        .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_string();
    let flying = first
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w2"), "task": "two", "access":"read"}),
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
    let _ = first.shutdown(Duration::from_secs(2));
    drop(first);
    // The restart.
    let second = Runtime::try_with_state(Some(state)).unwrap();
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

#[test]
fn active_agent_task_erasure_is_refused_and_request_retry_keeps_original_id() {
    let dir = common::root().join("request-tombstone-erase");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let request = json!({
        "new": tab("once-only-child"),
        "task":"opaque private task text",
        "request_id":"privacy-erase-key-1"
    });
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    let created = first.call("agent.task", request.clone()).unwrap();
    let original = created["task"].as_str().unwrap().to_owned();
    let erased = first
        .call(
            "privacy.delete",
            json!({"what":[],"confirm":"delete","agent_tasks":true}),
        )
        .unwrap();
    assert_eq!(erased["complete"], false);
    assert_eq!(erased["failed"][0]["what"], "agent_tasks");
    first
        .call(
            "agent.close",
            json!({"agent":"once-only-child","confirm":true}),
        )
        .unwrap();
    until("task to settle after close", || {
        let result = first
            .call("agent.await", json!({"tasks":[original],"timeout_ms":100}))
            .ok()?;
        (result["done"]
            .as_array()?
            .iter()
            .any(|row| row["task"] == original))
        .then_some(())
    });
    let file = dir.join("runs/tasks.jsonl");
    let stored = std::fs::read_to_string(&file).unwrap();
    // With Save Text off (the default) the journal keeps the receipt, never the words.
    assert!(stored.contains(&original));
    assert!(!stored.contains("opaque private task text"));
    let _ = first.shutdown(Duration::from_secs(2));
    drop(first);

    let second = Runtime::try_with_state(Some(state)).unwrap();
    let replay = second.call("agent.task", request).unwrap();
    assert_eq!(replay["task"], original);
    assert_eq!(replay["status"], "existing");
    assert_eq!(replay["replayed"], true);
    assert!(
        second
            .call("agent.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .all(|agent| agent["agent"] != "once-only-child")
    );
    let _ = second.shutdown(Duration::from_secs(2));
}

#[test]
fn erased_task_ids_stay_reserved_across_restart_and_keyed_replay_is_archived() {
    let dir = common::root().join("erased-task-id-watermark");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let first = Runtime::try_with_state(Some(state.clone())).unwrap();
    first.call("agent.start", tab("boss")).unwrap();
    let keyed = json!({
        "from":"boss", "new":tab("keyed-child"), "task":"keyed first task",
        "access":"read", "request_id":"erased-id-watermark-key"
    });
    let first_id = first.call("agent.task", keyed.clone()).unwrap()["task"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(first_id, "t1");
    let mut old_ids = vec![first_id.clone()];
    for index in 2..=4 {
        let child = format!("unkeyed-child-{index}");
        let id = first.call("agent.task", json!({
            "from":"boss", "new":tab(&child), "task":format!("unkeyed task {index}"), "access":"read"
        })).unwrap()["task"].as_str().unwrap().to_owned();
        old_ids.push(id);
        first
            .call("agent.close", json!({"agent":child,"confirm":true}))
            .unwrap();
    }
    first
        .call("agent.close", json!({"agent":"keyed-child","confirm":true}))
        .unwrap();
    until("all original tasks to settle", || {
        let settled = first
            .call("agent.await", json!({"tasks":old_ids,"timeout_ms":200}))
            .ok()?;
        (settled["done"].as_array()?.len() == old_ids.len()).then_some(())
    });
    let erased = first
        .call(
            "privacy.delete",
            json!({
                "what":[], "confirm":"delete", "agent_tasks":true
            }),
        )
        .unwrap();
    assert_eq!(erased["complete"], true, "{erased}");
    let _ = first.shutdown(Duration::from_secs(2));
    drop(first);

    let second = Runtime::try_with_state(Some(state.clone())).unwrap();
    second.call("agent.start", tab("boss")).unwrap();
    let fresh = second.call("agent.task", json!({
        "from":"boss", "new":tab("fresh-child"), "task":"new task after erase", "access":"read"
    })).unwrap()["task"].as_str().unwrap().to_owned();
    let fresh_number: u64 = fresh.strip_prefix('t').unwrap().parse().unwrap();
    let old_max = old_ids
        .iter()
        .map(|id| id[1..].parse::<u64>().unwrap())
        .max()
        .unwrap();
    assert!(
        fresh_number > old_max,
        "fresh {fresh} reused an erased identity from {old_ids:?}"
    );
    let replay = second.call("agent.task", keyed).unwrap();
    assert_eq!(replay["task"], first_id);
    assert_eq!(replay["status"], "archived");
    assert_eq!(replay["replayed"], true);
    for old_id in &old_ids {
        let unresolved = second
            .call("agent.await", json!({"tasks":[old_id],"timeout_ms":100}))
            .unwrap_err();
        assert_eq!(
            unresolved.code, "not_found",
            "erased ID resolved after restart: {old_id}"
        );
    }
    assert!(
        second
            .call("agent.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .all(|agent| agent["agent"] != "keyed-child")
    );
    let _ = second.shutdown(Duration::from_secs(2));
}

#[test]
fn a_runtime_that_does_not_own_the_state_directory_neither_restores_nor_writes_tasks() {
    let dir = common::root().join("restart-nonowner");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state.json");
    let owner = Runtime::try_with_state(Some(state.clone())).unwrap();
    owner.call("agent.start", tab("boss")).unwrap();
    owner
        .call(
            "agent.task",
            json!({"from":"boss","new": tab("w1"), "task": "one"}),
        )
        .unwrap();
    let file = dir.join("runs").join("tasks.jsonl");
    until("the owner wrote its task", || {
        std::fs::metadata(&file).ok().map(|_| ())
    });
    let before = std::fs::read_to_string(&file).unwrap();
    // A second runtime on the same files (no claim: the owner is alive) reads nothing back as its
    // own and leaves the file alone, even for a task of its own.
    let other = Runtime::with_state(Some(state));
    other.call("agent.start", tab("boss2")).unwrap();
    other
        .call(
            "agent.task",
            json!({"from":"boss2","new": tab("w9"), "task": "nine"}),
        )
        .unwrap();
    // Its t1 is its own task (the owner's t1 was not read back as its own).
    let mine = other
        .call("agent.await", json!({"tasks":["t1"],"timeout_ms":10}))
        .unwrap();
    let row = mine["done"][0].clone();
    let row = if row.is_null() {
        mine["pending"][0].clone()
    } else {
        row
    };
    assert_eq!(row["to"], "w9", "{mine}");
    std::thread::sleep(Duration::from_millis(600));
    // The owner's own driver may append to its records meanwhile; the other runtime's task and
    // agents must appear in none of them, and the owner's earlier lines stay as they were.
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(
        after.starts_with(&before),
        "earlier records are not rewritten"
    );
    for line in after.lines() {
        assert!(
            !["w9", "boss2", "nine"].iter().any(|n| line.contains(n)),
            "the non-owner wrote: {line}"
        );
    }
}
