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

fn inbox_keys(rt: &Arc<Runtime>, hidden: bool) -> Vec<Value> {
    rt.call("inbox.list", json!({"include_hidden": hidden}))
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "pane")
        .cloned()
        .collect()
}

fn listed(rt: &Arc<Runtime>, key: &Value) -> Option<Value> {
    inbox_keys(rt, false).into_iter().find(|i| i["key"] == *key)
}

#[test]
fn clearing_a_failed_pane_hides_it_until_new_evidence_brings_it_back() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "C"})).unwrap()["workspace"].clone();
    let script = r#"printf '\033]133;A\007\033]133;C\007\033]133;D;7\007\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D;3\007\033]133;A\007'; read -r _"#;
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let shell = rt.session(tab["session"].as_str().unwrap()).unwrap();
    let first = row_when(&rt, pane, is("failed"));
    assert_eq!(first["code"], 7, "{first}");
    let key = first["key"].clone();
    assert!(key.as_str().is_some_and(|k| !k.is_empty()), "{first}");
    assert!(first["hidden"].is_null());
    let item = listed(&rt, &key).expect("a failed pane is an inbox item");
    assert_eq!(
        (
            item["group"].as_str(),
            item["dismissible"].as_bool(),
            item["id"].as_str()
        ),
        (Some("failed"), Some(true), Some(pane))
    );

    rt.call("inbox.dismiss", json!({"key": key})).unwrap();
    let cleared = row_when(&rt, pane, |a| !a["hidden"].is_null());
    assert_eq!(
        cleared["key"], key,
        "the class and its evidence are unchanged"
    );
    assert!(cleared["hidden"]["until_ms"].is_null(), "{cleared}");
    assert!(
        listed(&rt, &key).is_none(),
        "a cleared item leaves the inbox"
    );
    assert!(
        inbox_keys(&rt, true).iter().any(|i| i["key"] == key),
        "and is still there with include_hidden"
    );

    // The same command fails again: new evidence, a new key, shown again.
    shell.write_raw(vec![b'\n']);
    row_when(&rt, pane, is("running"));
    shell.write_raw(vec![b'\n']);
    let again = row_when(&rt, pane, |a| a["class"] == "failed" && a["key"] != key);
    assert_eq!(again["code"], 3);
    assert!(again["hidden"].is_null(), "{again}");
    assert!(listed(&rt, &again["key"]).is_some());

    // Undo is the inbox's own restore.
    rt.call("inbox.restore", json!({"key": key})).unwrap();
    assert!(
        inbox_keys(&rt, true)
            .iter()
            .all(|i| i["key"] != key || i["hidden"].is_null())
    );
}

#[test]
fn a_snooze_expires_quietly_with_the_same_key() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "Z"})).unwrap()["workspace"].clone();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "exit 4"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let ended = row_when(&rt, pane, is("failed"));
    assert_eq!(ended["source"], "session_exit");
    assert_eq!(ended["code"], 4);
    let key = ended["key"].clone();
    assert!(key.is_string(), "{ended}");
    rt.call("inbox.snooze", json!({"key": key, "snooze_ms": 400}))
        .unwrap();
    let snoozed = row_when(&rt, pane, |a| !a["hidden"].is_null());
    assert!(
        snoozed["hidden"]["until_ms"].as_u64().is_some(),
        "{snoozed}"
    );
    assert!(listed(&rt, &key).is_none());
    // When it runs out the item is back as it was: same key, so a client sees nothing new.
    let back = row_when(&rt, pane, |a| a["hidden"].is_null());
    assert_eq!(back["key"], key);
    assert!(listed(&rt, &key).is_some());
    // Asking again, as a client that reconnects does, gives the same answer.
    assert_eq!(row_when(&rt, pane, |_| true), back);
}

#[test]
fn an_agent_success_is_keyed_by_its_report_and_questions_cannot_be_cleared() {
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name": "w3", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "read -r _"]}),
        )
        .unwrap();
    let pane = agent["pane"].as_str().unwrap();
    rt.call("agent.report", json!({"agent": "w3", "state": "blocked"}))
        .unwrap();
    let asking = row_when(&rt, pane, is("needs_input"));
    assert!(
        asking["key"].is_null(),
        "needs-you is never clearable: {asking}"
    );
    rt.call("agent.report", json!({"agent": "w3", "state": "done"}))
        .unwrap();
    let done = row_when(&rt, pane, is("success"));
    let key = done["key"].clone();
    let item = listed(&rt, &key).unwrap_or_else(|| {
        panic!(
            "{done} not in {:?}",
            rt.call("inbox.list", json!({"include_hidden": true}))
        )
    });
    assert_eq!(item["group"], "done");
    rt.call("inbox.dismiss", json!({"key": key})).unwrap();
    row_when(&rt, pane, |a| !a["hidden"].is_null());
    // The same state reported again (a hook that fires twice, or a report kept alive) is not
    // new evidence: the key is unchanged, so what the person cleared stays cleared.
    rt.call("agent.report", json!({"agent": "w3", "state": "done"}))
        .unwrap();
    let repeated = row_when(&rt, pane, is("success"));
    assert_eq!(repeated["key"], key, "{repeated}");
    assert!(!repeated["hidden"].is_null(), "{repeated}");
    assert!(listed(&rt, &key).is_none());
    // Another turn that ends is: a new key, shown again.
    rt.call("agent.report", json!({"agent": "w3", "state": "working"}))
        .unwrap();
    row_when(&rt, pane, is("running"));
    rt.call("agent.report", json!({"agent": "w3", "state": "done"}))
        .unwrap();
    let next = row_when(&rt, pane, |a| a["class"] == "success" && a["key"] != key);
    assert!(next["hidden"].is_null());
    assert!(listed(&rt, &next["key"]).is_some());
    // A pane key that does not exist is refused, never invented.
    let e = rt
        .call("inbox.dismiss", json!({"key": "pane:nope:failed:exit"}))
        .unwrap_err();
    assert_eq!(e.code, "not_found");
}

#[test]
fn a_shell_command_that_succeeds_is_keyed_but_adds_nothing_to_the_inbox() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "Q"})).unwrap()["workspace"].clone();
    let script =
        r#"printf '\033]133;A\007\033]133;C\007\033]133;D;0\007\033]133;A\007'; read -r _"#;
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let ok = row_when(&rt, pane, is("success"));
    assert_eq!(ok["source"], "shell_integration");
    let key = ok["key"].clone();
    assert!(key.is_string(), "{ok}");
    // An idle shell after a command that worked is nothing a person needs to see.
    assert!(
        inbox_keys(&rt, true).iter().all(|i| i["id"] != pane),
        "{:?}",
        inbox_keys(&rt, true)
    );
    // A client that holds the key can still clear it.
    rt.call("inbox.dismiss", json!({"key": key})).unwrap();
    row_when(&rt, pane, |a| !a["hidden"].is_null());
}

#[test]
fn a_snooze_without_a_length_lasts_the_configured_minutes() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "ui.attention_snooze_minutes", "value": 2}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "L"})).unwrap()["workspace"].clone();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "exit 5"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let key = row_when(&rt, pane, is("failed"))["key"].clone();
    let before = now_ms();
    rt.call("inbox.snooze", json!({"key": key})).unwrap();
    let after = now_ms();
    let until = row_when(&rt, pane, |a| !a["hidden"].is_null())["hidden"]["until_ms"]
        .as_u64()
        .unwrap();
    assert!(
        (before + 120_000..=after + 120_000).contains(&until),
        "{before} {until} {after}"
    );
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
