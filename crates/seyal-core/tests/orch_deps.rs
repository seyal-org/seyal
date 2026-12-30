//! When a task that waits on others (`after`) is released: an ordinary task's dependency has
//! finished (verification included), a handover's has reported, and one that ended any other way
//! fails its dependents, whatever is reported later.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// A stand-in agent that shows its result token and echoes what it is given.
const STANDIN: &str = "printf 'TOK=%s\n' \"$SEYAL_AGENT_TOKEN\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

fn tab_child(name: &str) -> Value {
    json!({"name": name, "kind": "generic", "placement": "tab", "argv": ["/bin/sh", "-c", STANDIN]})
}

/// The child's own report, made with its result token.
fn report(rt: &Arc<Runtime>, method: &str, agent: &str, task: &str, text: &str) {
    let token = until("token printed", || {
        let v = ok(rt, "agent.read", json!({"agent": agent, "redact": false}));
        let text = v["text"].as_str()?.split("TOK=").nth(1)?;
        text.split_whitespace().next().map(String::from)
    });
    until("report accepted", || {
        rt.call(
            method,
            json!({"task": task, "token": token, "result": text}),
        )
        .ok()
    });
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    // `agent.get` masks tokens in the screen text; a test that needs the raw text asks to read it.
    r.call("agent.read", json!({"agent": agent, "redact": false}))
        .ok()
        .and_then(|v| v["text"].as_str().map(String::from))
        .unwrap_or_default()
}
fn idle(r: &Arc<Runtime>, agent: &str) {
    until("agent idle", || {
        (screen(r, agent).contains("standin-ready")
            && ok(r, "agent.get", json!({"agent": agent}))["state"] == "idle")
            .then_some(())
    });
}
fn start(rt: &Arc<Runtime>, name: &str) {
    ok(rt, "agent.start", tab_child(name));
    idle(rt, name);
}

/// A task for a new agent that waits on `after`.
fn downstream(rt: &Arc<Runtime>, after: &str) -> String {
    let p = json!({"from": "boss", "new": tab_child("down"), "task": "combine", "after": [after]});
    ok(rt, "agent.task", p)["task"]
        .as_str()
        .unwrap()
        .to_string()
}

fn status(rt: &Arc<Runtime>, task: &str) -> String {
    let r = ok(
        rt,
        "agent.await",
        json!({"tasks": [task], "timeout_ms": 100}),
    );
    let row = r["done"].get(0).or_else(|| r["pending"].get(0));
    row.and_then(|x| x["status"].as_str())
        .unwrap_or("?")
        .to_string()
}

fn released(rt: &Arc<Runtime>, task: &str) {
    until("dependent released", || {
        (!["waiting", "?"].contains(&status(rt, task).as_str())).then_some(())
    });
}

fn task_for(rt: &Arc<Runtime>, agent: &str, verify: Option<&str>) -> String {
    let mut p = json!({"from": "boss", "new": tab_child(agent), "task": "upstream"});
    if let Some(command) = verify {
        p["verify"] = json!({"command": command});
        p["new"]["cwd"] = json!(common::root());
    }
    let id = ok(rt, "agent.task", p)["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(rt, agent).contains("got: ").then_some(())
    });
    id
}

#[test]
fn a_cancelled_dependency_stays_failed_however_late_it_reports() {
    let rt = Runtime::new();
    start(&rt, "boss");
    let up = task_for(&rt, "up", None);
    ok(&rt, "agent.task_cancel", json!({"task": up}));
    until("cancelled", || {
        (status(&rt, &up) == "cancelled").then_some(())
    });
    report(&rt, "agent.result", "up", &up, "half done, then stopped");
    let down = downstream(&rt, &up);
    until("dependency refused", || {
        (status(&rt, &down) == "dependency_failed").then_some(())
    });
    assert!(!screen(&rt, "down").contains("combine"));
}

#[test]
fn a_dependent_waits_for_the_verification_of_an_ordinary_task() {
    let rt = Runtime::new();
    start(&rt, "boss");
    let dir = common::root().join("deps-verify");
    std::fs::create_dir_all(&dir).unwrap();
    let go = dir.join("go");
    let wait = format!("while [ ! -e '{}' ]; do sleep 0.1; done", go.display());
    let up = task_for(&rt, "up", Some(&wait));
    report(&rt, "agent.result", "up", &up, "ready to check");
    let down = downstream(&rt, &up);
    thread::sleep(Duration::from_secs(3));
    assert_eq!(
        status(&rt, &down),
        "waiting",
        "released before verification ended"
    );
    std::fs::write(&go, "").unwrap();
    released(&rt, &down);
    assert_eq!(status(&rt, &up), "done");
    assert_ne!(status(&rt, &down), "dependency_failed");
}

#[test]
fn a_dependent_is_released_once_a_handover_reports() {
    let rt = Runtime::new();
    start(&rt, "boss");
    start(&rt, "worker");
    let up = ok(
        &rt,
        "agent.handover",
        json!({"from": "boss", "to": "worker", "task": "look into it"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let down = downstream(&rt, &up);
    thread::sleep(Duration::from_secs(2));
    assert_eq!(status(&rt, &down), "waiting");
    until("delivered", || {
        screen(&rt, "worker").contains("got: ").then_some(())
    });
    report(&rt, "agent.delegation_result", "worker", &up, "found it");
    released(&rt, &down);
    assert_ne!(status(&rt, &down), "dependency_failed");
}
