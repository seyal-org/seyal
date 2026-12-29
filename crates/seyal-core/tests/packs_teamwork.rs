//! The Teamwork pack: on behaves as before, off refuses and runs nothing of its own, live work is
//! reported and needs a confirm to switch off, and its data stays on disk.

mod common;

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    packs,
    runtime::Runtime,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn state_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sytw-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runtime(name: &str) -> Arc<Runtime> {
    Runtime::try_with_state(Some(state_dir(name).join("layout.json"))).unwrap()
}

fn set(r: &Arc<Runtime>, v: &str, confirm: bool) -> Result<Value, seyal_core::proto::ErrorBody> {
    r.call(
        "settings.set",
        json!({"key": "packs.teamwork", "value": v, "confirm": confirm}),
    )
}

fn row(r: &Arc<Runtime>) -> Value {
    ok(r, "packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "teamwork")
        .cloned()
        .unwrap()
}

#[test]
fn individual_start_and_first_prompt_work_with_teamwork_off() {
    let r = runtime("solo");
    // Device-policy runs can start with the pack locked off. Keep that path intact and still
    // exercise a user-selected transition in ordinary runs.
    if row(&r)["state"] != "off" && row(&r)["state"] != "locked" {
        set(&r, "off", false).unwrap();
    }
    assert!(matches!(row(&r)["state"].as_str(), Some("off" | "locked")));
    let started = ok(
        &r,
        "agent.start",
        json!({
            "name":"solo-test","kind":"standin","prompt":"solo-first-prompt",
            "argv":["/bin/sh","-c","printf 'standin-ready\\n> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done"]
        }),
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let screen = ok(&r, "session.read", json!({"session":started["session"]}));
        if screen["text"]
            .as_str()
            .unwrap_or_default()
            .contains("got: solo-first-prompt")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < end,
            "individual prompt was lost: {screen}"
        );
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    ok(
        &r,
        "agent.close",
        json!({"agent":"solo-test","confirm":true}),
    );
}

#[test]
fn core_agent_wait_tracks_reports_with_teamwork_off() {
    let r = runtime("wait-off");
    if row(&r)["state"] != "off" && row(&r)["state"] != "locked" {
        set(&r, "off", false).unwrap();
    }
    assert!(matches!(row(&r)["state"].as_str(), Some("off" | "locked")));
    ok(
        &r,
        "agent.start",
        json!({
            "name":"wait-off-agent","kind":"standin","prompt":"ready",
            "argv":["/bin/sh","-c","printf 'ready\\n> '; while IFS= read -r l; do printf '> '; done"]
        }),
    );
    let waiting = Arc::clone(&r);
    let waiter = std::thread::spawn(move || {
        waiting.call(
            "agent.wait",
            json!({"agents":["wait-off-agent"],"until":["failed"],"timeout_ms":2000}),
        )
    });
    std::thread::sleep(std::time::Duration::from_millis(80));
    ok(
        &r,
        "agent.report",
        json!({"agent":"wait-off-agent","state":"failed","message":"fixture done"}),
    );
    let waited = waiter.join().unwrap().unwrap();
    assert_eq!(waited["satisfied"], true, "{waited}");
    assert_eq!(waited["agents"][0]["source"], "reported", "{waited}");
    ok(
        &r,
        "agent.close",
        json!({"agent":"wait-off-agent","confirm":true}),
    );
}

#[test]
fn with_the_pack_on_tasks_the_ledger_and_mail_policy_work_as_before() {
    let r = runtime("on");
    set(&r, "on", false).unwrap();
    assert_eq!(row(&r)["state"], "idle");
    let t = ok(&r, "task.create", json!({"title": "a"}));
    assert!(t.is_object());
    assert!(ok(&r, "task.list", json!({})).is_array());
    assert!(ok(&r, "usage.summary", json!({})).is_object());
    assert!(ok(&r, "dispatch.status", json!({})).is_object());
}

#[test]
fn with_the_pack_off_its_actions_refuse_and_the_data_stays() {
    let r = runtime("off");
    ok(&r, "task.create", json!({"title": "keep"}));
    set(&r, "off", false).unwrap();
    assert_eq!(row(&r)["state"], "off");
    for (m, p) in [
        ("task.list", json!({})),
        ("usage.summary", json!({})),
        ("agent.task", json!({})),
        ("agent.handover", json!({})),
        ("agent.mail_read", json!({})),
        ("dispatch.status", json!({})),
        ("fan.status", json!({})),
        ("thread.get", json!({"agent":"solo"})),
    ] {
        let e = r.call(m, p).unwrap_err();
        assert_eq!(e.code, "disabled", "{m}: {}", e.message);
        assert_eq!(
            packs::refusal_detail(&e).unwrap()["pack"],
            "teamwork",
            "{m}"
        );
    }
    // Core's own agent actions are untouched by the switch.
    assert!(ok(&r, "agent.list", json!({})).is_array());
    set(&r, "on", false).unwrap();
    assert!(
        ok(&r, "task.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["title"] == "keep")
    );
}

#[test]
fn agent_task_erasure_reaches_off_teamwork_and_preserves_review_tasks() {
    let dir = state_dir("agent-erase-off");
    let r = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
    let review = ok(&r, "task.create", json!({"title":"review task retained"}));
    std::fs::create_dir_all(dir.join("runs")).unwrap();
    std::fs::write(dir.join("runs/tasks.jsonl.v1.bak"), "old task journal").unwrap();
    set(&r, "off", false).unwrap();

    let mut grant = Caller::full();
    grant.actions = Some(vec!["privacy.delete".into()]);
    let denied = with_caller(Some(grant), || {
        r.call(
            "privacy.delete",
            json!({"what":[],"confirm":"delete","agent_tasks":true}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    let mixed = r
        .call(
            "privacy.delete",
            json!({"what":["settings"],"confirm":"delete","agent_tasks":true}),
        )
        .unwrap_err();
    assert_eq!(mixed.code, "invalid_params");

    let deleted = ok(
        &r,
        "privacy.delete",
        json!({"what":[],"confirm":"delete","agent_tasks":true}),
    );
    assert_eq!(deleted["deleted"], json!(["agent_tasks"]));
    assert!(!dir.join("runs/tasks.jsonl.v1.bak").exists());
    set(&r, "on", false).unwrap();
    assert!(
        ok(&r, "task.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|task| task["id"] == review["id"])
    );
}

#[test]
fn a_task_in_flight_is_a_live_object_and_switching_off_needs_confirm() {
    let r = runtime("live");
    let delayed = "sleep 1; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
    let t = ok(
        &r,
        "agent.task",
        json!({"new": {"name": "w1", "kind": "standin",
            "argv": ["/bin/sh", "-c", delayed], "placement": "tab"}, "task": "work"}),
    );
    let id = t["task"].as_str().unwrap().to_string();
    assert_eq!(row(&r)["state"], "running");
    assert_eq!(row(&r)["live"][0]["kind"], "task");
    assert_eq!(row(&r)["live"][0]["id"], id.as_str());
    let e = set(&r, "off", false).unwrap_err();
    assert_eq!(e.code, "confirm_required", "{}", e.message);
    set(&r, "off", true).unwrap();
    assert_eq!(row(&r)["state"], "off");
    // Coordination stopped, the agent did not.
    assert!(
        ok(&r, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["agent"] == "w1")
    );
    std::thread::sleep(std::time::Duration::from_millis(1500));
    set(&r, "on", false).unwrap();
    let suspended = r
        .call("agent.await", json!({"tasks": [id], "timeout_ms": 4000}))
        .unwrap();
    assert_eq!(suspended["done"][0]["status"], "suspended", "{suspended}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let before_recovery = r.call("agent.get", json!({"agent": "w1"})).unwrap();
    assert!(
        !before_recovery["text"]
            .as_str()
            .unwrap_or("")
            .contains("Task t1 from"),
        "a suspended task must not be redispatched"
    );
    let followup = ok(
        &r,
        "agent.task",
        json!({"thread": id, "task": "explicit recovery follow-up"}),
    );
    assert_ne!(followup["task"], id);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let after_recovery = r.call("agent.get", json!({"agent": "w1"})).unwrap();
    assert!(
        after_recovery["text"]
            .as_str()
            .unwrap_or("")
            .contains("explicit recovery follow-up"),
        "the explicit follow-up is delivered"
    );
}
