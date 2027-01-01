use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};
use std::sync::Arc;

fn call(rt: &Arc<Runtime>, method: &str, args: Value) -> Value {
    with_caller(Some(Caller::full()), || rt.call(method, args))
        .unwrap_or_else(|error| panic!("{method}: {} {}", error.code, error.message))
}

fn four() -> (Arc<Runtime>, Value, Vec<String>) {
    let rt = Runtime::new();
    let ws = call(&rt, "workspace.create", json!({"name":"layout test"}));
    let tab = call(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"], "argv":["/bin/sh","-c","exec sleep 30"]}),
    );
    let mut sessions = vec![tab["session"].as_str().unwrap().into()];
    for _ in 0..3 {
        let pane = call(
            &rt,
            "pane.split",
            json!({"pane":tab["pane"],"dir":"right","argv":["/bin/sh","-c","exec sleep 30"]}),
        );
        sessions.push(pane["session"].as_str().unwrap().into());
    }
    (rt, tab["tab"].clone(), sessions)
}

fn open(rt: &Arc<Runtime>, tab: &Value, columns: u16) -> Value {
    call(
        rt,
        "layout.choose",
        json!({"operation":"open", "tab":tab, "columns":columns}),
    )
}

fn step(rt: &Arc<Runtime>, open: &Value, operation: &str, preset: &str) -> Value {
    call(
        rt,
        "layout.choose",
        json!({"operation":operation, "lease":open["lease"], "preset":preset}),
    )
}

#[test]
fn preview_cancel_leaves_the_layout_exactly_as_it_was() {
    let (rt, tab, _) = four();
    let before = call(&rt, "layout.get", json!({}));
    let history = call(&rt, "edit.history", json!({}));
    let lease = open(&rt, &tab, 160);
    let preview = step(&rt, &lease, "preview", "two_by_two");
    assert_eq!(preview["rects"].as_array().unwrap().len(), 4);
    assert_ne!(preview["rects"], before["rects"][tab.as_str().unwrap()]);
    assert_eq!(call(&rt, "layout.get", json!({})), before);
    call(
        &rt,
        "layout.choose",
        json!({"operation":"cancel","lease":lease["lease"]}),
    );
    assert_eq!(call(&rt, "layout.get", json!({})), before);
    assert_eq!(call(&rt, "edit.history", json!({})), history);
    assert!(
        rt.call(
            "layout.choose",
            json!({"operation":"apply","lease":lease["lease"],"preset":"two_by_two"})
        )
        .is_err()
    );
}

#[test]
fn narrow_three_columns_reports_cells_but_remains_selectable() {
    let (rt, tab, _) = four();
    let lease = open(&rt, &tab, 108);
    let option = &lease["presets"][6];
    assert_eq!(option["id"], "three_columns");
    assert_eq!(option["columns"], 36);
    assert_eq!(option["narrow"], true);
    assert_eq!(
        step(&rt, &lease, "preview", "three_columns")["rects"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(step(&rt, &lease, "apply", "three_columns")["tab"], tab);
}

#[test]
fn one_pane_keeps_four_programs_running_and_undo_restores_the_arrangement() {
    let (rt, tab, sessions) = four();
    let before = call(&rt, "layout.get", json!({}));
    let lease = open(&rt, &tab, 160);
    let applied = step(&rt, &lease, "apply", "one_pane");
    assert_eq!(applied["overflow_tabs"].as_array().unwrap().len(), 3);
    let live = call(&rt, "layout.get", json!({}));
    assert_eq!(
        live["model"]["workspaces"][0]["tabs"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    for session in sessions {
        assert!(!rt.session(&session).unwrap().has_exited());
        assert!(
            live["model"]["panes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["session"] == session)
        );
    }
    call(&rt, "edit.undo", json!({}));
    let mut restored = call(&rt, "layout.get", json!({}));
    let mut before = before;
    // A committed edit allocated tab IDs. Undo restores their placement, and those IDs stay spent.
    assert!(
        restored["model"]["next"].as_u64().unwrap() > before["model"]["next"].as_u64().unwrap()
    );
    restored["model"].as_object_mut().unwrap().remove("next");
    before["model"].as_object_mut().unwrap().remove("next");
    assert_eq!(restored["model"], before["model"]);
    assert_eq!(restored["rects"], before["rects"]);
}

#[test]
fn saved_layouts_can_be_chosen_renamed_deleted_and_restored() {
    let (rt, tab, _) = four();
    call(
        &rt,
        "layout.choose",
        json!({"operation":"save","tab":tab, "name":"pair"}),
    );
    let lease = open(&rt, &tab, 200);
    assert_eq!(lease["saved"][0]["name"], "pair");
    call(
        &rt,
        "layout.choose",
        json!({"operation":"apply","lease":lease["lease"],"saved":"pair"}),
    );
    call(
        &rt,
        "layout.choose",
        json!({"operation":"rename_saved","saved":"pair","name":"review"}),
    );
    assert_eq!(
        call(&rt, "layout.template.list", json!({})),
        json!(["review"])
    );
    let deleted = call(&rt, "layout.template.delete", json!({"name":"review"}));
    call(
        &rt,
        "edit.undo",
        json!({"expected_revision":deleted["undo_revision"]}),
    );
    assert_eq!(
        call(&rt, "layout.template.list", json!({})),
        json!(["review"])
    );
}

#[test]
fn opening_a_layout_in_a_new_tab_keeps_the_existing_tab() {
    let (rt, tab, _) = four();
    let before = call(&rt, "layout.get", json!({}));
    let lease = open(&rt, &tab, 160);
    let opened = call(
        &rt,
        "layout.choose",
        json!({"operation":"apply","lease":lease["lease"],"preset":"side_by_side","new_tab":true}),
    );
    assert_ne!(opened["tab"], tab);
    let after = call(&rt, "layout.get", json!({}));
    assert_eq!(
        before["model"]["workspaces"][0]["tabs"][0],
        after["model"]["workspaces"][0]["tabs"][0]
    );
    assert_eq!(
        after["rects"][opened["tab"].as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let permission = call(&rt, "edit.undo", json!({}));
    assert_eq!(permission["layout_close_confirmation"], true);
    assert_eq!(call(&rt, "layout.get", json!({})), after);
    call(
        &rt,
        "edit.undo",
        json!({"confirm":true,"expected_revision":permission["revision"]}),
    );
    let undone = call(&rt, "layout.get", json!({}));
    assert_eq!(undone["model"]["workspaces"], before["model"]["workspaces"]);
}

#[test]
fn a_preview_cannot_replace_a_source_tab_changed_from_another_window() {
    let (rt, tab, _) = four();
    let lease = open(&rt, &tab, 180);
    step(&rt, &lease, "preview", "two_by_two");
    call(
        &rt,
        "tab.rename",
        json!({"tab":tab,"name":"other window edited this"}),
    );
    let after = call(&rt, "layout.get", json!({}));
    let refused = with_caller(Some(Caller::full()), || {
        rt.call(
            "layout.choose",
            json!({"operation":"apply","lease":lease["lease"],"preset":"two_by_two"}),
        )
    })
    .unwrap_err();
    assert_eq!(refused.code, "conflict");
    assert_eq!(call(&rt, "layout.get", json!({})), after);
}

#[test]
fn a_new_tab_can_fill_saved_slots_that_do_not_fit_the_source_tab() {
    let (rt, tab, _) = four();
    call(
        &rt,
        "layout.choose",
        json!({"operation":"save", "tab":tab, "name":"Four"}),
    );
    let choice = open(&rt, &tab, 200);
    step(&rt, &choice, "apply", "one_pane");
    let choice = open(&rt, &tab, 200);
    assert!(choice["saved"][0]["unavailable"].is_string());
    let opened = call(
        &rt,
        "layout.choose",
        json!({
            "operation":"apply", "lease":choice["lease"], "saved":"Four", "new_tab":true,
        }),
    );
    let layout = call(&rt, "layout.get", json!({}));
    assert_eq!(
        layout["rects"][tab.as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        layout["rects"][opened["tab"].as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}
