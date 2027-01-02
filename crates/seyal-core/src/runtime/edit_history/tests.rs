use crate::access::{Caller, with_caller};

use super::*;

mod joined_move_tests;

fn person<T>(f: impl FnOnce() -> T) -> T {
    with_caller(Some(Caller::full()), f)
}

fn call(rt: &Arc<Runtime>, method: &str, params: Value) -> Value {
    person(|| rt.call(method, params)).unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

fn history(rt: &Arc<Runtime>) -> Value {
    call(rt, "edit.history", json!({}))
}

#[test]
fn saved_host_teardown_can_wait_while_other_edits_continue() {
    use std::sync::mpsc::channel;

    let rt = Runtime::new();
    let w = call(&rt, "workspace.create", json!({"name":"Old"}))["workspace"].clone();
    let (started, waiting) = channel();
    let (release, finish) = channel();
    let bound = Duration::from_secs(5);
    let saved_host = rt.clone();
    let teardown = std::thread::spawn(move || {
        let _gate = saved_host.guard_saved_host_edit();
        saved_host.after_saved_host_edit(move || {
            started.send(()).unwrap();
            finish.recv_timeout(bound).unwrap();
        });
    });
    waiting.recv_timeout(bound).unwrap();
    let (wrote, written) = channel();
    let editor = std::thread::spawn(move || {
        call(&rt, "workspace.rename", json!({"workspace":w,"name":"New"}));
        wrote.send(history(&rt)["undo"]["label"].clone()).unwrap();
    });
    let result = written.recv_timeout(bound);
    let _ = release.send(());
    teardown.join().unwrap();
    editor.join().unwrap();
    assert_eq!(result.unwrap(), "Undo Rename Workspace");
}

const SHELL: &[&str] = &["/bin/sh", "-c", "read line"];

#[test]
fn renames_and_settings_redo_in_global_order() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let w = &ws["workspace"];
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":w,"name":"Tab","argv":SHELL}),
    );
    let (tab, pane) = (&tab["tab"], &tab["pane"]);
    call(
        &rt,
        "workspace.rename",
        json!({"workspace":w,"name":"New Work"}),
    );
    call(&rt, "tab.rename", json!({"tab":tab,"name":"New Tab"}));
    call(&rt, "pane.title", json!({"pane":pane,"title":"New Pane"}));
    call(
        &rt,
        "settings.set",
        json!({"key":"term.font_size","value":18}),
    );
    for label in [
        "Change Setting",
        "Rename Pane",
        "Rename Tab",
        "Rename Workspace",
    ] {
        assert_eq!(history(&rt)["undo"]["label"], format!("Undo {label}"));
        call(&rt, "edit.undo", json!({}));
    }
    assert_eq!(
        call(&rt, "workspace.get", json!({"workspace":w}))["workspace"]["name"],
        "Work"
    );
    assert_eq!(
        call(&rt, "tab.get", json!({"tab":tab}))["tab"]["name"],
        "Tab"
    );
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .find(|p| p.id == pane.as_str().unwrap())
            .unwrap()
            .title_override
            .is_none()
    );
    for label in [
        "Rename Workspace",
        "Rename Tab",
        "Rename Pane",
        "Change Setting",
    ] {
        assert_eq!(history(&rt)["redo"]["label"], format!("Redo {label}"));
        call(&rt, "edit.redo", json!({}));
    }
    assert_eq!(
        call(&rt, "settings.get", json!({"key":"term.font_size"}))["value"],
        18
    );
    assert!(history(&rt)["redo"].is_null());
}

#[test]
fn internal_edit_is_not_recorded_and_a_stale_edit_changes_nothing() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let w = &ws["workspace"];
    call(
        &rt,
        "workspace.rename",
        json!({"workspace":w,"name":"After"}),
    );
    rt.call("workspace.rename", json!({"workspace":w,"name":"Internal"}))
        .unwrap();
    let before = history(&rt)["revision"].as_u64().unwrap();
    let e = person(|| rt.call("edit.undo", json!({}))).unwrap_err();
    assert_eq!(e.code, "edit_conflict");
    assert!(history(&rt)["undo"].is_null());
    assert_eq!(history(&rt)["revision"], before + 1);
    assert_eq!(
        call(&rt, "workspace.get", json!({"workspace":w}))["workspace"]["name"],
        "Internal"
    );

    let mut limited = Caller::full();
    limited.scopes = vec!["read".into(), "control".into()];
    with_caller(Some(limited), || {
        rt.call("workspace.rename", json!({"workspace":w,"name":"Agent"}))
            .unwrap();
        assert_eq!(
            rt.call("edit.history", json!({})).unwrap_err().code,
            "denied"
        );
        assert_eq!(rt.call("edit.undo", json!({})).unwrap_err().code, "denied");
    });
    assert!(history(&rt)["undo"].is_null());
}

#[test]
fn delete_layout_roundtrips_and_new_edit_clears_redo() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":SHELL}),
    );
    call(
        &rt,
        "layout.template.save",
        json!({"tab":tab["tab"],"name":"pair"}),
    );
    let tree = rt.model.locked().templates["pair"].clone();
    call(&rt, "layout.template.delete", json!({"name":"pair"}));
    assert_eq!(history(&rt)["undo"]["label"], "Undo Delete Layout");
    call(&rt, "edit.undo", json!({}));
    assert_eq!(rt.model.locked().templates["pair"], tree);
    call(&rt, "edit.redo", json!({}));
    assert!(!rt.model.locked().templates.contains_key("pair"));
    call(&rt, "edit.undo", json!({}));
    call(
        &rt,
        "workspace.rename",
        json!({"workspace":ws["workspace"],"name":"Changed"}),
    );
    assert!(history(&rt)["redo"].is_null());
}

#[test]
fn reset_settings_group_reverses_and_respects_connection_protection() {
    let rt = Runtime::new();
    call(
        &rt,
        "settings.set",
        json!({"key":"term.font_size","value":20,"client":"window"}),
    );
    call(
        &rt,
        "settings.set",
        json!({"key":"term.line_height","value":130,"client":"window"}),
    );
    call(
        &rt,
        "settings.reset",
        json!({"section":"term","confirm":true,"client":"window"}),
    );
    assert_eq!(history(&rt)["undo"]["label"], "Undo Reset Settings");
    call(&rt, "edit.undo", json!({}));
    for (key, value) in [
        ("term.font_size", json!(20)),
        ("term.line_height", json!(130)),
    ] {
        assert_eq!(
            call(&rt, "settings.get", json!({"key":key,"client":"window"}))["value"],
            value
        );
    }
    let e = person(|| rt.call("edit.redo", json!({}))).unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    assert_eq!(rt.settings.locked().per_client["window"].len(), 2);
    call(&rt, "edit.redo", json!({"confirm":true}));
    assert!(rt.settings.locked().per_client["window"].is_empty());

    call(
        &rt,
        "settings.set",
        json!({"key":"connections.protection","value":false}),
    );
    call(
        &rt,
        "settings.set",
        json!({"key":"connections.protection","value":true}),
    );
    let e = person(|| rt.call("edit.undo", json!({"confirm":true}))).unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(rt.protection_on());
}

#[test]
fn the_windows_own_zoom_base_is_never_an_edit_to_undo() {
    let rt = Runtime::new();
    call(
        &rt,
        "settings.set",
        json!({"key":"ui.zoom_base_font","value":14}),
    );
    assert!(
        history(&rt)["undo"].is_null(),
        "a fresh profile has nothing to undo"
    );

    call(
        &rt,
        "settings.set",
        json!({"key":"term.font_size","value":24}),
    );
    call(&rt, "settings.reset", json!({"all":true,"confirm":true}));
    // The window records its base again after the reset.
    call(
        &rt,
        "settings.set",
        json!({"key":"ui.zoom_base_font","value":14}),
    );
    assert_eq!(history(&rt)["undo"]["label"], "Undo Reset Settings");
    call(&rt, "edit.undo", json!({"confirm":true}));
    assert_eq!(
        call(&rt, "settings.get", json!({"key":"term.font_size"}))["value"],
        24
    );
}

#[test]
fn resetting_one_section_keeps_the_recorded_zoom_base() {
    let rt = Runtime::new();
    call(
        &rt,
        "settings.set",
        json!({"key":"ui.zoom_base_font","value":18}),
    );
    call(
        &rt,
        "settings.set",
        json!({"key":"ui.text_size","value":14}),
    );
    call(
        &rt,
        "settings.reset",
        json!({"section":"ui","confirm":true}),
    );
    assert_eq!(
        call(&rt, "settings.get", json!({"key":"ui.zoom_base_font"}))["value"],
        18
    );
}

#[test]
fn saved_host_history_keeps_checks_and_never_reuses_a_retired_id() {
    let rt = Runtime::new();
    let added = call(
        &rt,
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false}),
    );
    let old_id = added["host_id"].as_str().unwrap();
    let uid = rt.host(old_id).unwrap().uid;
    call(&rt, "host.edit", json!({"host_id":old_id,"favorite":true}));
    call(&rt, "host.remove", json!({"host_id":old_id}));
    assert_eq!(history(&rt)["undo"]["label"], "Undo Delete Saved Host");

    call(&rt, "edit.undo", json!({}));
    let current = rt.rx().hosts.locked().profiles[0].clone();
    assert_eq!(current.uid, uid);
    assert_ne!(current.id, old_id);
    assert!(current.favorite);
    call(&rt, "edit.undo", json!({}));
    assert!(!rt.host(&current.id).unwrap().favorite);
    call(&rt, "edit.undo", json!({}));
    assert!(rt.rx().hosts.locked().profiles.is_empty());
    for _ in 0..3 {
        call(&rt, "edit.redo", json!({}));
    }
    assert!(rt.rx().hosts.locked().profiles.is_empty());
}

#[test]
fn saved_host_undo_cannot_remove_current_protection() {
    let rt = Runtime::new();
    let added = call(
        &rt,
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false}),
    );
    let id = added["host_id"].as_str().unwrap();
    call(&rt, "host.edit", json!({"host_id":id,"environment":"prod"}));
    let e = person(|| rt.call("edit.undo", json!({"confirm": true}))).unwrap_err();
    assert_eq!(e.code, "denied");
    assert_eq!(rt.host(id).unwrap().environment.as_deref(), Some("prod"));
}

#[test]
fn saved_host_undo_and_redo_never_turn_agent_forwarding_on() {
    let rt = Runtime::new();
    let id = call(
        &rt,
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false,"forward_agent":true}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &rt,
        "host.edit",
        json!({"host_id":id,"forward_agent":false}),
    );
    // Undo would turn forwarding back on, which asks first when a person does it.
    let e = person(|| rt.call("edit.undo", json!({"confirm": true}))).unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(e.message.contains("agent forwarding"), "{}", e.message);
    assert!(!rt.host(&id).unwrap().forward_agent);
    // The same for redo: turn it on with the ordinary edit, undo that, then redo is refused.
    call(&rt, "host.edit", json!({"host_id":id,"forward_agent":true}));
    call(&rt, "edit.undo", json!({"confirm": true}));
    assert!(!rt.host(&id).unwrap().forward_agent);
    let e = person(|| rt.call("edit.redo", json!({"confirm": true}))).unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(!rt.host(&id).unwrap().forward_agent);
}

#[test]
fn settings_undo_and_redo_never_raise_a_consent_setting() {
    let rt = Runtime::new();
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.enabled","value":true,"confirm":true}),
    );
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.enabled","value":false}),
    );
    // Undo would turn it back on without the question a person is asked.
    let e = person(|| rt.call("edit.undo", json!({"confirm": true}))).unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    assert_eq!(
        call(&rt, "settings.get", json!({"key":"runs.enabled"}))["value"],
        false
    );
}

#[test]
fn close_pane_and_tab_undo_and_redo_follow_their_own_records() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":SHELL}),
    );
    let extra = call(
        &rt,
        "pane.split",
        json!({"pane":tab["pane"],"dir":"right","argv":SHELL}),
    );
    call(
        &rt,
        "pane.close",
        json!({"pane":extra["pane"],"confirm":true}),
    );
    assert_eq!(history(&rt)["undo"]["label"], "Undo Close Pane");
    call(&rt, "edit.undo", json!({}));
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .any(|p| p.id == extra["pane"])
    );
    call(&rt, "edit.redo", json!({"confirm": true}));
    assert!(
        !rt.model
            .locked()
            .panes
            .iter()
            .any(|p| p.id == extra["pane"])
    );
    let tab2 = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":SHELL}),
    );
    call(&rt, "tab.close", json!({"tab":tab2["tab"],"confirm":true}));
    assert_eq!(history(&rt)["undo"]["label"], "Undo Close Tab");
    call(&rt, "edit.undo", json!({}));
    assert!(
        rt.model
            .locked()
            .tab_ref(tab2["tab"].as_str().unwrap())
            .is_ok()
    );
    call(&rt, "edit.redo", json!({"confirm": true}));
    assert!(
        rt.model
            .locked()
            .tab_ref(tab2["tab"].as_str().unwrap())
            .is_err()
    );
}

fn running_in(rt: &Arc<Runtime>, pane: &str) -> bool {
    !call(
        rt,
        "session.running",
        json!({"pane":pane,"include_ignored":true}),
    )["items"]
        .as_array()
        .unwrap()
        .is_empty()
}

/// A pane closed and reopened by undo, with a program started in it afterwards.
fn closed_undone_and_busy(retention: Option<u64>) -> (Arc<Runtime>, Value, String) {
    let rt = Runtime::new();
    if let Some(secs) = retention {
        call(
            &rt,
            "settings.set",
            json!({"key":"mux.undo_close_secs","value":secs}),
        );
    }
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let tab = call(&rt, "tab.create", json!({"workspace":ws["workspace"]}));
    let extra = call(&rt, "pane.split", json!({"pane":tab["pane"],"dir":"right"}));
    call(
        &rt,
        "pane.close",
        json!({"pane":extra["pane"],"confirm":true}),
    );
    let base = tab["pane"].as_str().unwrap().to_owned();
    (rt, extra, base)
}

#[test]
fn redo_close_pane_asks_only_when_something_runs_there() {
    redo_close_pane_asks(None);
}

#[test]
fn redo_close_pane_asks_with_undo_off_too() {
    redo_close_pane_asks(Some(0));
}

fn redo_close_pane_asks(retention: Option<u64>) {
    let (rt, _, base) = closed_undone_and_busy(retention);
    let other = |rt: &Arc<Runtime>| {
        rt.model
            .locked()
            .panes
            .iter()
            .find(|p| p.id != base)
            .map(|p| p.id.clone())
    };
    call(&rt, "edit.undo", json!({}));
    let pane = other(&rt).unwrap();
    let pane = pane.as_str();
    // Idle shell: redo closes as before, with no question.
    call(&rt, "edit.redo", json!({}));
    assert!(!rt.model.locked().panes.iter().any(|p| p.id == pane));
    call(&rt, "edit.undo", json!({}));
    let pane = other(&rt).unwrap();
    let pane = pane.as_str();
    // A program started after the undo: redo asks and changes nothing.
    let session = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|p| p.id == pane)
        .unwrap()
        .session
        .clone();
    call(
        &rt,
        "session.send_text",
        json!({"session":session,"text":"sleep 60\r"}),
    );
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !running_in(&rt, pane) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(running_in(&rt, pane), "the program never showed as running");
    let e = person(|| rt.call("edit.redo", json!({}))).unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    assert!(e.message.contains("sleep"), "{}", e.message);
    assert!(rt.model.locked().panes.iter().any(|p| p.id == pane));
    // The same redo, confirmed, closes it.
    call(&rt, "edit.redo", json!({"confirm":true}));
    assert!(!rt.model.locked().panes.iter().any(|p| p.id == pane));
}

#[test]
fn redo_close_pane_asks_when_an_agent_is_working_there() {
    let (rt, _e, base) = closed_undone_and_busy(None);
    call(&rt, "edit.undo", json!({}));
    let pane = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|p| p.id != base)
        .unwrap()
        .id
        .clone();
    call(&rt, "pane.report", json!({"pane":pane,"state":"working"}));
    let e = person(|| rt.call("edit.redo", json!({}))).unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    assert!(e.message.contains("agent"), "{}", e.message);
    assert!(rt.model.locked().panes.iter().any(|p| p.id == pane));
}

#[test]
fn redo_close_tab_asks_when_a_program_started_after_the_undo() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let keep = call(&rt, "tab.create", json!({"workspace":ws["workspace"]}));
    let tab = call(&rt, "tab.create", json!({"workspace":ws["workspace"]}));
    let _ = keep;
    call(&rt, "tab.close", json!({"tab":tab["tab"],"confirm":true}));
    call(&rt, "edit.undo", json!({}));
    let pane = tab["pane"].as_str().unwrap();
    let session = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|p| p.id == pane)
        .unwrap()
        .session
        .clone();
    call(
        &rt,
        "session.send_text",
        json!({"session":session,"text":"sleep 60\r"}),
    );
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !running_in(&rt, pane) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let e = person(|| rt.call("edit.redo", json!({}))).unwrap_err();
    assert_eq!(e.code, "confirmation_required");
    assert!(
        rt.model
            .locked()
            .tab_ref(tab["tab"].as_str().unwrap())
            .is_ok()
    );
    call(&rt, "edit.redo", json!({"confirm":true}));
    assert!(
        rt.model
            .locked()
            .tab_ref(tab["tab"].as_str().unwrap())
            .is_err()
    );
}

#[test]
fn closing_the_empty_tab_keeps_undo_and_reopening_elsewhere_clears_it() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":SHELL}),
    );
    call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":SHELL}),
    );
    call(
        &rt,
        "workspace.rename",
        json!({"workspace":ws["workspace"],"name":"Renamed"}),
    );
    call(
        &rt,
        "pane.close",
        json!({"pane":tab["pane"],"confirm":true}),
    );
    call(&rt, "tab.close", json!({"tab":tab["tab"],"confirm":true}));

    call(&rt, "edit.undo", json!({}));
    assert_eq!(history(&rt)["redo"]["label"], "Redo Close Pane");
    call(&rt, "edit.redo", json!({"confirm": true}));
    call(&rt, "closed.reopen_last", json!({}));
    assert_eq!(history(&rt)["undo"]["label"], "Undo Rename Workspace");
}

#[test]
fn undoing_both_pane_closes_keeps_the_original_split_and_tab() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"], "argv":SHELL}),
    );
    let extra = call(
        &rt,
        "pane.split",
        json!({"pane":tab["pane"], "dir":"down", "argv":SHELL}),
    );
    call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"], "argv":SHELL}),
    );
    for pane in [&tab["pane"], &extra["pane"]] {
        call(&rt, "pane.close", json!({"pane":pane,"confirm":true}));
    }
    call(&rt, "tab.close", json!({"tab":tab["tab"],"confirm":true}));
    call(&rt, "edit.undo", json!({}));
    call(&rt, "edit.undo", json!({}));
    let model = rt.model.locked();
    let tab = model.tab_ref(tab["tab"].as_str().unwrap()).unwrap();
    let mut panes = Vec::new();
    tab.root.as_ref().unwrap().panes(&mut panes);
    assert_eq!(panes.len(), 2);
}

fn move_fixture(rt: &Runtime) -> (String, String, String, String, String) {
    let mut model = rt.model.locked();
    let from = model.create_workspace("Source").unwrap();
    let to = model.create_workspace("Destination").unwrap();
    let (tab, pane) = model
        .create_tab_with_default(&from, None, "Source tab", "s1")
        .unwrap();
    let (other, _) = model
        .create_tab_with_default(&to, None, "Destination tab", "s2")
        .unwrap();
    (from, to, tab, other, pane)
}

#[test]
fn a_typed_move_undo_removes_its_new_tab_and_redo_restores_it() {
    let rt = Runtime::new();
    let (_, to, tab, other, pane) = move_fixture(&rt);
    let original = rt.model.locked().workspaces.clone();

    let moved = call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":pane},
               "destination":{"kind":"new_tab","workspace":to,"index":0}}),
    );
    let created = moved["tab"].as_str().unwrap();
    assert!(moved["undo"].is_u64());
    assert!(rt.model.locked().tab_ref(&tab).is_err());
    let after_first = rt.model.locked().workspaces.clone();

    // The next move supersedes the immediate receipt. Both inverses remain in edit history.
    call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"tab","tab":created},"destination":{"kind":"tab","tab":other}}),
    );
    let after_second = rt.model.locked().workspaces.clone();
    assert_eq!(history(&rt)["undo"]["label"], "Undo Move Tab");
    call(&rt, "edit.undo", json!({}));
    assert_eq!(rt.model.locked().workspaces, after_first);
    assert_eq!(history(&rt)["undo"]["label"], "Undo Move Pane");
    call(&rt, "edit.undo", json!({}));
    assert!(rt.model.locked().tab_ref(created).is_err());
    assert_eq!(rt.model.locked().workspaces, original);
    assert_eq!(history(&rt)["redo"]["label"], "Redo Move Pane");

    call(&rt, "edit.redo", json!({}));
    assert_eq!(rt.model.locked().workspaces, after_first);
    assert_eq!(history(&rt)["redo"]["label"], "Redo Move Tab");
    call(&rt, "edit.redo", json!({}));
    assert_eq!(rt.model.locked().workspaces, after_second);
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .any(|p| p.id == pane && p.session == "s1")
    );
    assert!(rt.closed_store.list().is_empty());
}

#[test]
fn legacy_pane_and_tab_moves_keep_their_replies_and_join_history() {
    let rt = Runtime::new();
    let (from, _, tab, other, pane) = move_fixture(&rt);
    let original = rt.model.locked().workspaces.clone();
    assert!(call(&rt, "pane.move", json!({"pane":pane,"tab":other})).is_null());
    assert!(rt.model.locked().tab_ref(&tab).unwrap().root.is_none());
    assert_eq!(history(&rt)["undo"]["label"], "Undo Move Pane");
    assert!(call(&rt, "tab.move", json!({"tab":other,"workspace":from})).is_null());
    let moved = rt.model.locked().workspaces.clone();
    assert_eq!(history(&rt)["undo"]["label"], "Undo Move Tab");

    call(&rt, "edit.undo", json!({}));
    call(&rt, "edit.undo", json!({}));
    assert_eq!(rt.model.locked().workspaces, original);
    call(&rt, "edit.redo", json!({}));
    call(&rt, "edit.redo", json!({}));
    assert_eq!(rt.model.locked().workspaces, moved);
}

#[test]
fn pane_drag_moves_are_undoable_after_the_window_follows_the_pane() {
    let rt = Runtime::new();
    let (_, _, tab, other, pane) = move_fixture(&rt);
    call(&rt, "tab.activate", json!({"tab":tab}));
    let original = rt.model.locked().workspaces.clone();

    call(&rt, "pane.multifocus", json!({"pane":pane,"selected":true}));
    // The window follows a drag to another tab with its own activation and focus calls.
    call(&rt, "pane.move", json!({"pane":pane,"tab":other}));
    call(&rt, "tab.activate", json!({"tab":other}));
    call(&rt, "pane.focus", json!({"pane":pane}));
    let landed = rt.model.locked().clone();
    call(&rt, "edit.undo", json!({}));
    assert_eq!(rt.model.locked().workspaces, original);
    assert!(rt.model.locked().panes.iter().all(|p| !p.selected));
    call(&rt, "edit.redo", json!({}));
    assert_eq!(rt.model.locked().workspaces, landed.workspaces);
    assert_eq!(
        rt.model.locked().tab_history_snapshot(),
        landed.tab_history_snapshot()
    );

    let reply = call(&rt, "pane.break_out", json!({"pane":pane}));
    let created = reply["tab"].as_str().unwrap();
    assert!(reply.get("revision").is_none());
    call(&rt, "pane.focus", json!({"pane":pane}));
    assert_eq!(history(&rt)["undo"]["label"], "Undo Move Pane");
    call(&rt, "edit.undo", json!({}));
    assert!(rt.model.locked().tab_ref(created).is_err());
    assert_eq!(rt.model.locked().workspaces, landed.workspaces);
    call(&rt, "edit.redo", json!({}));
    assert!(rt.model.locked().tab_ref(created).is_ok());
    assert!(rt.closed_store.list().is_empty());
}

#[test]
fn move_undo_respects_a_later_broadcast_deselection() {
    let rt = Runtime::new();
    let (from, _, tab, _, pane) = move_fixture(&rt);
    call(&rt, "tab.activate", json!({"tab":tab}));
    call(&rt, "pane.multifocus", json!({"pane":pane,"selected":true}));
    call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":pane},
               "destination":{"kind":"new_tab","workspace":from,"index":0}}),
    );
    call(
        &rt,
        "pane.multifocus",
        json!({"pane":pane,"selected":false}),
    );
    let after_clear = rt.model.locked().clone();
    let error = person(|| rt.call("edit.undo", json!({}))).unwrap_err();
    assert_eq!(error.code, "edit_conflict");
    assert!(error.message.contains("broadcast selection"));
    assert_eq!(*rt.model.locked(), after_clear);
}

#[test]
fn an_agents_move_is_not_recorded_and_a_stale_move_leaves_layout_untouched() {
    let rt = Runtime::new();
    let (from, to, tab, _, _) = move_fixture(&rt);
    call(&rt, "tab.move", json!({"tab":tab,"workspace":to}));
    let before = history(&rt);

    let mut agent = Caller::full();
    agent.scopes = vec!["control".into()];
    with_caller(Some(agent), || {
        rt.call(
            "layout.move",
            json!({"source":{"kind":"tab","tab":tab},
                   "destination":{"kind":"new_tab","workspace":from,"index":0}}),
        )
    })
    .unwrap();
    assert_eq!(history(&rt), before);
    let snapshot = rt.model.locked().clone();
    let revision = rt.layout_revision();
    let error = person(|| rt.call("edit.undo", json!({}))).unwrap_err();
    assert_eq!(error.code, "edit_conflict");
    assert!(error.message.contains("changed since this edit"));
    assert_eq!(*rt.model.locked(), snapshot);
    assert_eq!(rt.layout_revision(), revision);
    assert!(history(&rt)["undo"].is_null());
}

#[test]
fn stored_person_created_edits_do_not_enter_history() {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"Work"}));
    let creator = Some(Caller::full());
    crate::events::sched::run_as(
        &rt,
        &creator,
        "workspace.rename",
        json!({"workspace": ws["workspace"], "name": "Scheduled"}),
    )
    .unwrap();
    assert!(history(&rt)["undo"].is_null());
    assert_eq!(
        call(&rt, "workspace.get", json!({"workspace": ws["workspace"]}))["workspace"]["name"],
        "Scheduled"
    );
    let denied = crate::events::sched::run_as(&rt, &creator, "edit.undo", json!({})).unwrap_err();
    assert_eq!(denied.code, "denied");
}

#[test]
fn local_client_records_an_edit_without_changing_existing_caller_authority() {
    let rt = Runtime::new();
    let ws = rt
        .call_within_class("workspace.create", json!({"name": "Work"}))
        .unwrap();
    rt.call_within_class(
        "workspace.rename",
        json!({"workspace": ws["workspace"], "name": "Local"}),
    )
    .unwrap();
    assert_eq!(
        rt.call_within_class("edit.history", json!({})).unwrap()["undo"]["label"],
        "Undo Rename Workspace"
    );
    let limited = Caller {
        scopes: vec!["read".into()],
        ..Caller::full()
    };
    with_caller(Some(limited), || {
        assert_eq!(
            rt.call_within_class("edit.history", json!({}))
                .unwrap_err()
                .code,
            "denied"
        );
    });
    assert_eq!(
        rt.call("edit.history", json!({})).unwrap_err().code,
        "denied"
    );
}

#[test]
fn undo_close_refuses_when_the_original_workspace_was_removed_afterward() {
    let rt = Runtime::new();
    let first = call(&rt, "workspace.create", json!({"name":"Work"}));
    let _other = call(&rt, "workspace.create", json!({"name":"Other"}));
    let w = &first["workspace"];
    let tab = call(&rt, "tab.create", json!({"workspace":w,"argv":SHELL}));
    call(&rt, "tab.create", json!({"workspace":w,"argv":SHELL}));
    call(&rt, "tab.close", json!({"tab":tab["tab"],"confirm":true}));
    rt.call("workspace.close", json!({"workspace":w,"confirm":true}))
        .unwrap();
    let e = person(|| rt.call("edit.undo", json!({}))).unwrap_err();
    assert_eq!(e.code, "edit_conflict");
    assert!(history(&rt)["undo"].is_null());
    assert!(rt.model.locked().panes.is_empty());
}

#[test]
fn a_saved_host_edit_reports_the_undo_revision_of_that_very_save() {
    let rt = Runtime::new();
    let add = |label: &str| {
        call(
            &rt,
            "host.add",
            json!({"label":label,"host":"h.example","managed_control":false}),
        )
    };
    let a = add("a")["host_id"].as_str().unwrap().to_owned();
    let b = add("b")["host_id"].as_str().unwrap().to_owned();
    let saved_a = call(&rt, "host.edit", json!({"host_id":a,"port":2222}));
    let revision_a = saved_a["undo_revision"].as_u64().expect("a revision");
    let saved_b = call(&rt, "host.edit", json!({"host_id":b,"favorite":true}));
    let revision_b = saved_b["undo_revision"].as_u64().expect("a revision");
    assert!(revision_b > revision_a);
    // A's own revision is stale once B was saved: Core refuses and changes nothing.
    let refused = person(|| rt.call("edit.undo", json!({"expected_revision": revision_a})));
    assert_eq!(refused.unwrap_err().code, "conflict");
    assert!(rt.host(&b).unwrap().favorite);
    assert_eq!(rt.host(&a).unwrap().port, Some(2222));
    call(&rt, "edit.undo", json!({"expected_revision": revision_b}));
    assert!(!rt.host(&b).unwrap().favorite);
    assert_eq!(rt.host(&a).unwrap().port, Some(2222));
}

#[test]
fn a_saved_host_edit_that_changed_nothing_reports_no_undo_revision() {
    let rt = Runtime::new();
    let a = call(
        &rt,
        "host.add",
        json!({"label":"a","host":"h.example","managed_control":false}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(&rt, "host.edit", json!({"host_id":a,"port":2222}));
    let again = call(&rt, "host.edit", json!({"host_id":a,"port":2222}));
    assert!(again.get("undo_revision").is_none(), "{again}");
}

#[test]
fn undoing_a_removed_saved_host_brings_back_every_saved_field() {
    let rt = Runtime::new();
    let id = call(
        &rt,
        "host.add",
        json!({"label":"orders-db","host":"orders.example","user":"ops","port":2200,
            "identity_file":"/home/ops/.ssh/id_orders","identities_only":true,
            "proxy_jump":"bastion","keepalive_secs":30,"managed_control":false,
            "group":"Production","tags":["db","eu"],"favorite":true,
            "environment":"prod","upload_dir":"~/drop"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &rt,
        "forward.rule_add",
        json!({"host_id":id,"kind":"local","listen_port":5432,"target_host":"db",
            "target_port":5432,"label":"db","auto_start":true}),
    );
    let mut before = rt.host(&id).unwrap();
    assert_eq!(before.forward_rules.len(), 1);
    let removed = call(&rt, "host.remove", json!({"host_id":id}));
    assert_eq!(removed["label"], "orders-db", "{removed}");
    assert!(removed["undo_revision"].as_u64().is_some(), "{removed}");
    call(&rt, "edit.undo", json!({}));
    let mut after = rt.rx().hosts.locked().profiles[0].clone();
    // A new short id keeps grants to the old one inert; recency is Core's own.
    before.id = String::new();
    after.id = String::new();
    before.last_opened_ms = None;
    after.last_opened_ms = None;
    assert_eq!(after, before, "every saved field comes back");
    assert_eq!(
        after.forward_rules[0].auto_start,
        before.forward_rules[0].auto_start
    );
}

#[test]
fn host_list_says_when_a_connection_is_being_made() {
    let rt = Runtime::new();
    let id = call(
        &rt,
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let row = |rt: &Arc<Runtime>| call(rt, "host.list", json!({}))[0].clone();
    assert_eq!(row(&rt)["connecting"], false);
    assert_eq!(row(&rt)["state"], "disconnected");
    rt.rx()
        .hosts
        .locked()
        .connects
        .running
        .entry(id)
        .or_default()
        .push(1);
    assert_eq!(
        row(&rt)["connecting"],
        true,
        "a running attempt is reported"
    );
    assert_eq!(
        row(&rt)["state"],
        "disconnected",
        "it is not a state of its own"
    );
}
