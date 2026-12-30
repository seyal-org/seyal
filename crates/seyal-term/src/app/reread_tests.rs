//! What the window keeps when a read does not answer, and how it catches up without the person
//! doing anything.

use super::*;
use std::time::{Duration, Instant};

fn fresh() -> App {
    App::with_runtime(None, Runtime::new())
}

fn add_host(app: &mut App, label: &str) -> String {
    app.call(
        "host.add",
        json!({"label":label,"host":format!("{label}.example"),"user":"me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Past any retry delay.
fn later() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[test]
fn settings_are_applied_whole_or_not_at_all() {
    let mut app = fresh();
    app.settings();
    for (key, value) in [
        ("term.line_height", json!(150)),
        ("ui.tabs", json!("titlebar")),
    ] {
        app.call("settings.set", json!({"key":key,"value":value}));
    }
    app.settings();
    assert!((app.line_height - 1.5).abs() < 1e-3);
    app.call(
        "settings.set",
        json!({"key":"term.line_height","value":120}),
    );
    app.call(
        "settings.set",
        json!({"key":"term.animations","value":false}),
    );
    // One read late in the set does not answer: nothing changes, not even what was read.
    app.read_fault = Some(("term.line_height", "busy"));
    app.settings();
    assert!((app.line_height - 1.5).abs() < 1e-3, "{}", app.line_height);
    assert!(
        app.animations,
        "an earlier answer is not applied on its own"
    );
    // Once it answers, the window catches up by itself.
    app.read_fault = None;
    app.reread_tick(later());
    assert!((app.line_height - 1.2).abs() < 1e-3, "{}", app.line_height);
    assert!(!app.animations);
}

#[test]
fn a_key_an_older_service_does_not_have_does_not_hold_back_the_others() {
    let mut app = fresh();
    app.call(
        "settings.set",
        json!({"key":"term.animations","value":false}),
    );
    app.read_fault = Some(("term.line_height", "not_found"));
    app.settings();
    assert!(!app.animations);
    assert!((app.line_height - 1.0).abs() < 1e-3);
    assert_eq!(app.reread_tick(later()), None, "nothing to ask again");
}

#[test]
fn an_unanswered_panel_setting_leaves_the_panels_as_they_are() {
    let mut app = fresh();
    app.call("settings.set", json!({"key":"ui.tabs","value":"titlebar"}));
    app.read_panel_settings();
    assert!(app.panels.tabs_titlebar);
    app.read_fault = Some(("ui.tabs", "busy"));
    app.read_panel_settings();
    assert!(app.panels.tabs_titlebar);
}

#[test]
fn a_host_list_that_did_not_answer_is_read_again_by_itself() {
    let mut app = fresh();
    add_host(&mut app, "lab");
    app.read_fault = Some(("host.list", "busy"));
    app.refresh_hosts();
    assert!(app.conn.hosts.is_empty());
    let due = app.reread_tick(Instant::now());
    assert!(
        due.is_some_and(|at| at > Instant::now()),
        "a later wake, not a busy loop"
    );
    app.read_fault = None;
    assert_eq!(
        app.reread_tick(later()),
        None,
        "and no wake once it is read"
    );
    assert_eq!(app.conn.hosts.len(), 1);
}

#[test]
fn a_config_notice_stays_while_the_config_cannot_be_read() {
    let mut app = fresh();
    app.config_notice = Some("Config issue, line 3: x: bad".into());
    app.read_fault = Some(("config.issues", "busy"));
    app.config_note();
    assert!(app.config_notice.is_some());
    app.read_fault = None;
    app.reread_tick(later());
    assert_eq!(app.config_notice, None);
}

#[test]
fn an_unanswered_handover_list_keeps_the_previous_handover_and_retries() {
    let mut app = fresh();
    let known = json!([{"task":"known"}]);
    app.apply_agents(known.clone(), json!([]));
    app.read_fault = Some(("agent.handovers", "busy"));
    app.refresh_agent_status();
    assert_eq!(app.handovers, known);
    app.read_fault = None;
    assert_eq!(app.reread_tick(later()), None);
    assert_eq!(app.handovers, json!([]));
}

#[test]
fn a_change_of_desktop_appearance_is_not_lost_to_a_read_that_did_not_answer() {
    let mut app = fresh();
    app.settings();
    let before = app.current_theme.clone();
    let dark = !app.os_dark;
    app.read_fault = Some(("term.line_height", "busy"));
    app.apply_os_appearance(Some(dark));
    assert!(app.current_theme == before);
    app.read_fault = None;
    app.reread_tick(later());
    let mut fresh_window = fresh();
    fresh_window.os_dark = dark;
    fresh_window.settings();
    assert!(app.current_theme == fresh_window.current_theme);
    assert!(app.current_theme != before, "the two appearances differ");
}
