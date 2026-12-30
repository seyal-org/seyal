//! Existing panes keep the theme in force when a call fails, and get it back when one missed it
//! (#667).
use super::ui_tests::{render_until, serve_for_window_tests, window_on};
use super::*;
use seyal_protocol::screen::Rgb;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const LIGHT: Rgb = Rgb(0xfa, 0xfb, 0xfc);

/// A window with one pane in a light theme file.
fn light_window() -> (App, Arc<Runtime>, String, PathBuf) {
    let rt = Runtime::new();
    static WINDOWS: AtomicUsize = AtomicUsize::new(0);
    let dir = crate::test_support::root().join(format!(
        "theme-sync-{}",
        WINDOWS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("light.conf");
    std::fs::write(&file, "background = #fafbfc\nforeground = #101112\n").unwrap();
    rt.call(
        "settings.set",
        json!({"key": "term.theme_file", "value": file.to_str().unwrap()}),
    )
    .unwrap();
    let mut app = window_on(&serve_for_window_tests(rt.clone()));
    app.settings();
    render_until(&mut app, "");
    let session = app.views[0].session.clone();
    drawn(&mut app, &rt, &session, LIGHT);
    (app, rt, session, file)
}

/// Waits until the terminal itself has this background; frames are drawn meanwhile.
fn drawn(app: &mut App, rt: &Arc<Runtime>, session: &str, want: Rgb) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        app.sync();
        let have = rt.session(session).unwrap().snapshot().screen.background;
        if have == want {
            return;
        }
        assert!(Instant::now() < end, "background {have:?}, not {want:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_busy_connection_keeps_the_settings_and_colours_and_reads_them_again() {
    let (mut app, rt, session, _file) = light_window();
    let appearance = app.appearance;
    rt.call(
        "settings.set",
        json!({"key": "term.line_height", "value": 150}),
    )
    .unwrap();
    let line_height = app.line_height;
    let backend = app.rt.clone();
    let held = backend.hold_connection();
    app.settings();
    assert_eq!(app.current_theme.background, LIGHT);
    assert_eq!(app.appearance, appearance);
    assert_eq!(app.line_height, line_height, "nothing falls to a default");
    // The answer can also stop coming after the first read.
    app.resolve_terminal_theme(false);
    assert_eq!(app.current_theme.background, LIGHT);
    drop(held);
    let due = app.theme_sync.due().expect("a retry is planned");
    assert!(due <= Instant::now() + Duration::from_secs(1));
    app.theme_sync_tick(due);
    assert_eq!(app.line_height, 1.5, "the retry read the new settings");
    assert_eq!(app.theme_sync.due(), None);
    drawn(&mut app, &rt, &session, LIGHT);
}

#[test]
fn a_theme_that_cannot_be_read_keeps_the_last_one_until_it_can() {
    let (mut app, rt, session, file) = light_window();
    std::fs::remove_file(&file).unwrap();
    app.settings();
    assert_eq!(app.current_theme.background, LIGHT);
    assert!(app.theme_notice.is_some(), "the problem is still said");
    let report = app.theme_report();
    assert_eq!(report["unresolved"], true);
    assert_eq!(report["background"], "#fafbfc");
    drawn(&mut app, &rt, &session, LIGHT);

    std::fs::write(&file, "background = #223344\nforeground = #ffffff\n").unwrap();
    let due = app.theme_sync.due().expect("a retry is planned");
    app.theme_sync_tick(due);
    assert_eq!(app.theme_notice, None);
    drawn(&mut app, &rt, &session, Rgb(0x22, 0x33, 0x44));
    assert_eq!(app.theme_sync.due(), None);
}

#[test]
fn an_idle_pane_that_missed_its_theme_is_given_it_again() {
    let (mut app, rt, session, _file) = light_window();
    // The terminal lost its colours and the window's call for them failed.
    rt.session(&session).unwrap().set_theme(None);
    drawn(&mut app, &rt, &session, Rgb(0, 0, 0));
    app.session_theme_failed(&session);
    app.force_dirty = false;
    let due = app.theme_sync.due().expect("a retry is planned");
    app.theme_sync_tick(due - Duration::from_millis(1));
    assert!(!app.force_dirty, "not before its time");
    app.theme_sync_tick(due);
    drawn(&mut app, &rt, &session, LIGHT);
    // Failures one after another wait longer each time, up to a limit.
    let mut last = Duration::ZERO;
    for _ in 0..12 {
        app.session_theme_failed(&session);
        let due = app.theme_sync.due().unwrap();
        let wait = due.saturating_duration_since(Instant::now());
        assert!(wait + Duration::from_millis(500) >= last);
        assert!(wait <= Duration::from_secs(32));
        last = wait;
        app.theme_sync_tick(due);
    }
    assert!(last > Duration::from_secs(20));
    // A pane that is not shown costs no retries.
    app.session_theme_failed("gone");
    assert_eq!(app.theme_sync.due(), None);
}
