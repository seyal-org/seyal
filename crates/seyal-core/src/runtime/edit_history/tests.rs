use crate::access::{Caller, with_caller};

use super::*;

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
    call(&rt, "edit.redo", json!({}));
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
    call(&rt, "edit.redo", json!({}));
    assert!(
        rt.model
            .locked()
            .tab_ref(tab2["tab"].as_str().unwrap())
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
    call(&rt, "edit.redo", json!({}));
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

#[test]
fn typed_move_stand_in_checks_the_place_and_returns_the_opposite_move() {
    use layout::{MovePlace, Movement};

    let place_a = MovePlace::Tab {
        workspace: "w1".into(),
        index: 0,
    };
    let place_b = MovePlace::Tab {
        workspace: "w2".into(),
        index: 3,
    };
    let mut current = place_b.clone();
    let mut move_at = |id: &str, expected: &MovePlace, target: &MovePlace| {
        assert_eq!(id, "t1");
        if &current != expected {
            return Err(stale("The tab's location"));
        }
        current = target.clone();
        Ok(())
    };
    let inverse = Movement {
        id: "t1".into(),
        expected: place_b.clone(),
        restore: place_a.clone(),
    };
    assert!(
        inverse
            .clone()
            .replay(|_, _, _| Err(stale("The tab's location")))
            .is_err()
    );
    let opposite = inverse.replay(&mut move_at).unwrap();
    assert_eq!(opposite.expected, place_a);
    assert_eq!(opposite.restore, place_b);
    let original = opposite.replay(&mut move_at).unwrap();
    assert_eq!(current, original.expected);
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
