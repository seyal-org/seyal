//! The window's side of a restart (#147): a restored pane carries a strip with words, and the
//! first thing typed into it ends the strip. Facts come through the versioned client
//! (`session.list`), never from Core internals.

use super::*;

/// A window over a runtime that cold-restored one saved pane, plus that pane's session.
fn restored_window() -> (App, String) {
    let seed = Runtime::new();
    let workspace = seed.call("workspace.create", json!({"name":"W"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    seed.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    let model = seed.call("layout.get", json!({})).unwrap()["model"].clone();
    let path = crate::test_support::root().join(format!(
        "seyal-term-restore-notice-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, serde_json::to_vec(&model).unwrap()).unwrap();
    drop(seed);
    let rt = Runtime::with_state(Some(path.clone()));
    rt.cold_restore();
    let _ = std::fs::remove_file(path);
    let session = rt.call("session.list", json!({})).unwrap()[0]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    (App::with_runtime(None, rt), session)
}

#[test]
fn a_restored_pane_says_so_until_the_first_input() {
    let (mut app, session) = restored_window();
    let sessions = app.call("session.list", json!({}));
    assert!(app.restore_notices.update(&sessions));
    assert_eq!(
        app.restore_notices.kind(&session),
        Some(restore_notice::Kind::RestoredLayout)
    );
    let words = restore_notice::Kind::RestoredLayout.text();
    assert!(words.contains("original program ended") && words.contains("fresh shell"));

    app.terminal_input(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    );
    assert_eq!(app.restore_notices.kind(&session), None);
    // The next poll does not bring it back.
    let sessions = app.call("session.list", json!({}));
    app.restore_notices.update(&sessions);
    assert_eq!(app.restore_notices.kind(&session), None);
}

#[test]
fn a_pane_started_in_this_window_has_no_restored_strip() {
    let app = App::with_runtime(None, Runtime::new());
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call("tab.create", json!({"workspace":ws}));
    let mut app = app;
    let sessions = app.call("session.list", json!({}));
    assert!(!sessions.as_array().unwrap().is_empty());
    app.restore_notices.update(&sessions);
    for s in sessions.as_array().unwrap() {
        assert_eq!(s["continuity"], "live");
        assert_eq!(
            app.restore_notices.kind(s["session"].as_str().unwrap()),
            None
        );
    }
}
