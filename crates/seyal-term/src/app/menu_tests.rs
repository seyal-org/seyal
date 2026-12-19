//! The window side of the menu bar: what each action does to the window, the state the menus are
//! built from, and the settings and events that feed them. (The real menu bar cannot be clicked
//! by a test; `menu_model.rs` tests the model and `docs/menu-bar-checks.md` lists the manual checks.)

use super::menu_model::MenuAction;
use super::*;

fn app() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app
}

#[test]
fn settings_in_the_menu_opens_the_same_sheet_as_the_palette() {
    let mut app = app();
    app.apply_menu_action(MenuAction::OpenSettings);
    assert!(app.settings_open());
}

#[test]
fn the_menu_state_follows_the_window() {
    let app = app();
    let state = app.menu_state();
    assert!(state.has_pane);
    assert!(state.tabs >= 1 && state.workspaces >= 1);
    assert_eq!((state.notices, state.unseen_notices), (0, 0));
    assert_eq!(state.keep_awake, None);
}

#[test]
fn mark_all_read_and_clear_all_change_what_the_notification_menu_counts() {
    let mut app = app();
    app.notices.push(
        notices::Level::Error,
        "Something failed",
        None,
        Instant::now(),
    );
    assert_eq!(app.menu_state().notices, 1);
    assert_eq!(app.menu_state().unseen_notices, 1);
    app.apply_menu_action(MenuAction::MarkAllRead);
    assert_eq!(app.menu_state().unseen_notices, 0);
    assert_eq!(app.menu_state().notices, 1);
    app.apply_menu_action(MenuAction::ClearAllNotices);
    assert_eq!(app.menu_state().notices, 0);
}

#[test]
fn the_icon_and_the_app_menu_count_who_needs_you_the_same_way() {
    let mut app = app();
    app.agent_status.insert(
        "p1".into(),
        ("alpha".into(), "blocked".into(), "claimed".into()),
    );
    app.agent_status.insert(
        "p2".into(),
        ("beta".into(), "done".into(), "claimed".into()),
    );
    let menu = app.menu_state();
    let icon = app.status_state();
    assert_eq!(icon.blocked_agents, menu.blocked_agents);
    assert_eq!(icon.blocked_agents, 1);
    assert_eq!(icon.needs_you, app.attention_count());
    // A finished agent is in the inbox's Done group, not on the needs-you count.
    assert_eq!(icon.needs_you, 1);
}

#[test]
fn the_status_item_setting_is_read_from_core_and_on_by_default() {
    let mut app = app();
    app.settings();
    assert!(app.status_item);
    app.rt
        .call(
            "settings.set",
            json!({"key": "ui.status_item", "value": false}),
        )
        .unwrap();
    app.settings();
    assert!(!app.status_item);
}

#[test]
fn a_power_event_from_core_sets_the_checkmark_and_other_events_do_not() {
    let mut app = app();
    app.apply_power_event(&json!({"kind": "power.keep_awake", "on": true}));
    assert_eq!(app.keep_awake, Some(true));
    app.apply_power_event(&json!({"kind": "keys.changed", "on": false}));
    assert_eq!(app.keep_awake, Some(true));
    app.apply_power_event(&json!({"kind": "power.keep_awake", "on": false}));
    assert_eq!(app.keep_awake, Some(false));
}

#[test]
fn keep_mac_awake_in_the_menu_asks_core_for_an_explicit_state_and_follows_the_answer() {
    let mut app = app();
    app.read_keep_awake();
    assert_eq!(app.keep_awake, Some(false), "off at every start");
    app.apply_menu_action(MenuAction::ToggleKeepAwake);
    assert_eq!(app.keep_awake, Some(true));
    assert_eq!(app.menu_state().keep_awake, Some(true));
    app.apply_menu_action(MenuAction::ToggleKeepAwake);
    assert_eq!(app.keep_awake, Some(false));
    // The hold really is released (the test must never leave a `caffeinate` behind).
    let status = app.rt.call("power.status", json!({})).unwrap();
    assert_eq!(status["on"], false);
}
