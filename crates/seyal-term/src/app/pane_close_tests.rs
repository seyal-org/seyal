//! The window's side of closing a pane: idle closes at once with a toast, a running program asks
//! in one strip that swallows keys, Keep leaves the pane, Close closes it and Undo brings it back.

use super::keyboard::KeyInput;
use super::*;

/// A workspace with a tab running `sleep` (a program), a tab with an idle shell, and a split
/// idle shell beside the program, so closing never empties the tab or the workspace.
fn app_with_panes() -> (App, String, String) {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    let busy = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"busy","argv":["/bin/sh","-c","sleep 30"]}),
    );
    let busy_tab = busy["tab"].as_str().expect("tab").to_owned();
    let busy_pane = busy["pane"].as_str().expect("pane").to_owned();
    let idle_tab = app.call(
        "tab.create",
        json!({"workspace":ws,"name":"idle","argv":["/bin/sh","-i"]}),
    );
    let idle_pane = idle_tab["pane"].as_str().expect("pane").to_owned();
    app.call(
        "pane.split",
        json!({"pane":idle_pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.call(
        "pane.split",
        json!({"pane":busy_pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.activate_tab(&busy_tab);
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(|items| !items.iter().any(|i| i["pane"] == busy_pane))
    {
        assert!(Instant::now() < end, "sleep never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        app.views.iter().any(|v| v.pane == busy_pane),
        "the running pane is on screen"
    );
    (app, busy_pane, idle_pane)
}

fn named(app: &mut App, key: NamedKey) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

fn pane_count(app: &mut App) -> usize {
    app.refresh_layout();
    app.call("layout.get", json!({}))["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn an_idle_pane_closes_at_once_and_offers_undo_which_brings_it_back() {
    let (mut app, _busy, idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&idle);
    assert!(app.strip.is_none(), "an idle pane never asks");
    assert_eq!(pane_count(&mut app), before - 1);
    let toast = app.undo_toast.as_ref().expect("an undo toast");
    assert!(toast.toast.can_undo);
    app.action("pane.reopen", json!({}));
    assert_eq!(pane_count(&mut app), before);
}

#[test]
fn a_running_program_asks_once_and_keep_leaves_the_pane_alone() {
    let (mut app, busy, _idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&busy);
    let strip = app.strip.as_ref().expect("a running pane asks");
    assert_eq!(strip.focus, pane_close::Focus::Keep);
    assert_eq!(pane_count(&mut app), before, "nothing closed yet");
    assert!(
        app.overlay == Overlay::None,
        "the strip is not a centred dialog"
    );
    named(&mut app, NamedKey::Escape);
    assert!(app.strip.is_none());
    assert_eq!(pane_count(&mut app), before);
    assert!(app.undo_toast.is_none());
}

#[test]
fn keys_are_swallowed_while_the_strip_is_open_and_close_closes_with_a_toast() {
    let (mut app, busy, _idle) = app_with_panes();
    let before = pane_count(&mut app);
    app.request_pane_close(&busy);
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("x".into()),
        bare: WinitKey::Character("x".into()),
        text: Some("x".into()),
        repeat: false,
    });
    assert!(
        app.strip.is_some(),
        "a letter neither answers nor reaches the shell"
    );
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Enter);
    assert!(app.strip.is_none());
    assert_eq!(pane_count(&mut app), before - 1);
    assert!(app.undo_toast.is_some());
}

#[test]
fn a_second_close_replaces_the_open_strip_and_an_idle_one_just_closes() {
    let (mut app, busy, idle) = app_with_panes();
    app.request_pane_close(&busy);
    let before = pane_count(&mut app);
    app.request_pane_close(&idle);
    assert_eq!(pane_count(&mut app), before - 1, "the idle pane closed");
    assert!(
        app.strip.as_ref().is_some_and(|s| s.pane == busy),
        "the strip of the running pane stays"
    );
}

#[test]
fn toasts_off_means_no_undo_toast() {
    let (mut app, _busy, idle) = app_with_panes();
    app.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    );
    app.request_pane_close(&idle);
    assert!(app.undo_toast.is_none());
}
