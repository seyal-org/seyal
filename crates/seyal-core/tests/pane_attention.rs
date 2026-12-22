//! #143: a pane's `attention` class in `panel.state`, from real shell marks, agent reports,
//! screen text and process exits. Ground truth here is our own PTY processes and reports; real
//! provider CLIs are not part of it.
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn row_when(rt: &Arc<Runtime>, pane: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = rt.call("panel.state", json!({})).unwrap();
        let rows = state["rows"].as_array().unwrap();
        if let Some(row) = rows.iter().find(|r| r["pane"] == pane)
            && ok(&row["attention"])
        {
            return row["attention"].clone();
        }
        assert!(
            Instant::now() < deadline,
            "pane {pane} never matched: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn is(class: &'static str) -> impl Fn(&Value) -> bool {
    move |a| a["class"] == class
}

#[test]
fn shell_marks_give_idle_running_failed_then_exited_never_a_guessed_success() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "S"})).unwrap()["workspace"].clone();
    let script = r#"printf '\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D;7\007\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D;0\007\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D\007\033]133;A\007'; read -r _"#;
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let shell = rt.session(tab["session"].as_str().unwrap()).unwrap();
    let a = row_when(&rt, pane, is("idle"));
    assert_eq!(
        (a["inferred"].as_bool(), a["source"].as_str()),
        (Some(false), Some("shell_integration"))
    );
    for class in [
        "running", "failed", "running", "success", "running", "exited",
    ] {
        shell.write_raw(vec![b'\n']);
        let a = row_when(&rt, pane, is(class));
        assert_eq!(a["source"], "shell_integration", "{class}");
        assert!(a["text"].as_str().is_some_and(|t| !t.is_empty()));
    }
}

#[test]
fn an_agent_is_running_asks_or_succeeds_only_as_it_reports() {
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name": "worker", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "printf '%s\\n' 'allow this'; read -r _"]}),
        )
        .unwrap();
    let pane = agent["pane"].as_str().unwrap();
    // Only the screen says anything yet: a guess at a question, labelled as one.
    let a = row_when(&rt, pane, is("needs_input"));
    assert_eq!(a["inferred"], true, "{a}");
    assert_eq!(a["source"], "screen_observation");

    for (reported, class) in [
        ("working", "running"),
        ("blocked", "needs_input"),
        ("done", "success"),
        ("failed", "failed"),
    ] {
        rt.call(
            "agent.report",
            json!({"agent": "worker", "state": reported}),
        )
        .unwrap();
        let a = row_when(&rt, pane, is(class));
        assert_eq!(a["inferred"], false, "{reported}: {a}");
        assert_eq!(a["source"], "agent_report");
    }
}

#[test]
fn a_pane_with_no_evidence_is_unknown() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "U"})).unwrap()["workspace"].clone();
    let tab = rt
        .call("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]}))
        .unwrap();
    let a = row_when(&rt, tab["pane"].as_str().unwrap(), is("unknown"));
    assert_eq!(a["inferred"], false);
    assert_eq!(a["text"], "Unknown");
}

#[test]
fn asking_again_after_a_reconnect_gives_the_present_state_not_an_old_success() {
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name": "w2", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "read -r _"]}),
        )
        .unwrap();
    let pane = agent["pane"].as_str().unwrap();
    rt.call("agent.report", json!({"agent": "w2", "state": "done"}))
        .unwrap();
    row_when(&rt, pane, is("success"));
    rt.call("agent.report", json!({"agent": "w2", "state": "working"}))
        .unwrap();
    // A client that comes back asks for the snapshot: it sees working, not the earlier done.
    for _ in 0..3 {
        let state = rt.call("panel.state", json!({})).unwrap();
        let row = state["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane)
            .unwrap();
        assert_eq!(row["attention"]["class"], "running", "{row}");
    }
}

#[test]
fn jumping_to_a_pane_in_another_workspace_lands_focus_on_that_pane() {
    let rt = Runtime::new();
    let first = rt
        .call("workspace.create", json!({"name": "One", "focus": true}))
        .unwrap()["workspace"]
        .clone();
    let origin = rt
        .call(
            "tab.create",
            json!({"workspace": first, "argv": ["/bin/sh"]}),
        )
        .unwrap();
    let other = rt
        .call("workspace.create", json!({"name": "Two", "focus": true}))
        .unwrap()["workspace"]
        .clone();
    rt.call(
        "tab.create",
        json!({"workspace": other, "argv": ["/bin/sh"]}),
    )
    .unwrap();
    let state = rt.call("panel.state", json!({})).unwrap();
    let row = state["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == origin["pane"])
        .unwrap();
    assert_ne!(state["tab"], row["tab"], "starts in the other workspace");
    // The steps the Term takes for an attention row's origin (`goto_actions`).
    rt.call("workspace.activate", json!({"workspace": row["workspace"]}))
        .unwrap();
    rt.call("tab.activate", json!({"tab": row["tab"]})).unwrap();
    rt.call("pane.reveal", json!({"pane": row["pane"]}))
        .unwrap();
    let after = rt.call("panel.state", json!({})).unwrap();
    assert_eq!(after["tab"], row["tab"]);
    assert_eq!(
        after["focused"]["pane"], origin["pane"],
        "focus is on the origin pane"
    );
}
