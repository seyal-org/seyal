//! Cmd-Z on the settings page, against a real Core and two windows on it.

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::*;
use crate::app::cx::view::tests::{manage, named, press_key, primary_mod, select_host};

/// Two windows on one Core, with hosts `a` and `b` saved; the first shows host `a`.
fn windows() -> (App, App, String, String) {
    let rt = Runtime::new();
    let mut first = App::with_runtime(None, rt.clone());
    let other = App::with_runtime(None, rt);
    first.viewport_size = (1488, 846);
    first.cell = (8.0, 16.0);
    first.reduced_motion = true;
    first.window_focused = true;
    let id = |label: &str| {
        first.call(
            "host.add",
            json!({"label": label, "host": "h.example", "managed_control": false}),
        )["host_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (a, b) = (id("aaa"), id("bbb"));
    first.cx_show(manage());
    select_host(&mut first, &a);
    super::super::switch_tab(&mut first, super::super::SETTINGS);
    (first, other, a, b)
}

fn host(app: &App, id: &str) -> Value {
    app.call("host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["host_id"] == id)
        .cloned()
        .unwrap()
}

fn save_port(app: &mut App, port: &str) {
    retype(app, Field::Port, port);
    named(app, NamedKey::Enter);
}

fn offers_undo(app: &App) -> bool {
    drawn(app).iter().any(|t| t.ends_with(" undoes it"))
}

fn undo_chord(app: &mut App) {
    super::super::view::set_focus(app, super::super::Column::Panel);
    press_key(app, primary_mod(), WinitKey::Character("z".into()), None);
}

#[test]
fn undo_after_a_star_on_another_host_changes_neither_host() {
    let (mut app, other, a, b) = windows();
    save_port(&mut app, "2222");
    assert_eq!(host(&app, &a)["port"], 2222);
    // The star on B is the newest edit; the page is back on A.
    other.call("host.edit", json!({"host_id": b, "favorite": true}));
    undo_chord(&mut app);
    assert_eq!(host(&app, &b)["favorite"], true, "B keeps its star");
    assert_eq!(host(&app, &a)["port"], 2222, "A is not silently changed");
    assert!(!offers_undo(&app));
    assert!(app.announcement_now().contains("not undone"));
}

#[test]
fn undo_is_refused_when_another_window_edited_the_same_host_after() {
    let (mut app, other, a, _) = windows();
    save_port(&mut app, "2222");
    other.call("host.edit", json!({"host_id": a, "port": 2300}));
    undo_chord(&mut app);
    assert_eq!(host(&app, &a)["port"], 2300);
}

#[test]
fn undo_takes_back_exactly_this_windows_save() {
    let (mut app, _other, a, _) = windows();
    save_port(&mut app, "2222");
    assert!(offers_undo(&app));
    undo_chord(&mut app);
    assert_ne!(host(&app, &a)["port"], 2222);
}

#[test]
fn a_save_that_changed_nothing_offers_no_undo_and_undoes_nothing_older() {
    let (mut app, other, a, b) = windows();
    other.call("host.edit", json!({"host_id": b, "favorite": true}));
    save_port(&mut app, "2222");
    // The same value again, which Core answers without a revision: the older save is not
    // offered either.
    super::super::set(&mut app, &a, Field::Port, json!({"port": 2222}));
    assert_eq!(host(&app, &a)["port"], 2222);
    assert!(!offers_undo(&app));
    undo_chord(&mut app);
    assert_eq!(host(&app, &a)["port"], 2222);
    assert_eq!(host(&app, &b)["favorite"], true);
}

#[test]
fn switching_agent_forwarding_offers_no_undo() {
    let (mut app, _other, a, _) = windows();
    save_port(&mut app, "2222");
    super::super::set(
        &mut app,
        &a,
        Field::ForwardAgent,
        json!({"forward_agent": true}),
    );
    assert!(!offers_undo(&app));
}
