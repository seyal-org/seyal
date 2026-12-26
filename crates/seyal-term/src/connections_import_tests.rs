use super::*;
use serde_json::json;

/// A synthetic dry-run answer with one alias in each status Core reports.
fn dry_run() -> Value {
    json!({
        "path": "/home/me/.ssh/config", "dry_run": true,
        "skipped": [{"pattern": "*", "file": "/home/me/.ssh/config", "reason": "wildcard pattern"}],
        "candidates": [
            {"alias": "build", "status": "new",
             "effective": {"hostname": "build.example", "user": "ci", "port": 2222, "proxy_jump": null}},
            {"alias": "nas", "status": "new",
             "effective": {"hostname": "nas.example", "user": "admin", "port": 22, "proxy_jump": "jump"}},
            {"alias": "pi", "status": "conflict", "host_id": "h1",
             "reason": "the name pi is used by a saved host for other.example",
             "effective": {"hostname": "pi.example", "user": "me", "port": 22}},
            {"alias": "web", "status": "already_saved", "host_id": "h2",
             "effective": {"hostname": "web.example", "user": "me", "port": 22}},
            {"alias": "odd", "status": "skipped", "reason": "ssh -G failed: bad"}
        ]
    })
}

fn view() -> ImportView {
    let mut v = ImportView::default();
    v.read_candidates(&dry_run());
    v
}

#[test]
fn only_new_aliases_can_be_ticked_and_they_start_ticked() {
    let v = view();
    assert_eq!(v.phase, Phase::Choose);
    assert_eq!(v.patterns, 1);
    let can: Vec<_> = v
        .rows
        .iter()
        .map(|r| (r.alias.as_str(), r.can, r.picked))
        .collect();
    assert_eq!(
        can,
        [
            ("build", true, true),
            ("nas", true, true),
            ("pi", false, false),
            ("web", false, false),
            ("odd", false, false)
        ]
    );
    assert_eq!(
        page_row(&v.rows[0]),
        ("ci@build.example:2222".to_owned(), None)
    );
    assert_eq!(v.rows[1].place, "admin@nas.example \u{b7} through jump");
    assert_eq!(page_row(&v.rows[2]).1, Some("Name in use"));
    assert_eq!(page_row(&v.rows[3]).1, Some("Saved"));
    assert_eq!(page_row(&v.rows[4]).1, Some("Skipped"));
    assert_eq!(v.picked(), ["build", "nas"]);
    assert_eq!(save_label(2), "Save 2 Hosts");
    assert_eq!(save_label(1), "Save 1 Host");
}

fn app_with(view: ImportView) -> App {
    let mut app = App::with_runtime(None, super::super::super::Runtime::new());
    app.viewport_size = (1180, 740);
    app.reduced_motion = true;
    app.conn.import = Some(view);
    app
}

#[test]
fn an_answer_for_a_closed_view_is_dropped_and_errors_are_shown() {
    let mut app = app_with(ImportView::default());
    app.ssh_import_answered(
        &json!({"error": {"code": "not_found", "message": "/x: No such file"}}),
    );
    assert_eq!(
        app.conn.import.as_ref().unwrap().phase,
        Phase::Failed("/x: No such file".into())
    );
    app.conn.import = None;
    app.ssh_import_answered(&dry_run());
    assert!(app.conn.import.is_none());
    // A late answer to an earlier import does not turn a fresh reading into a summary.
    app.conn.import = Some(ImportView::default());
    app.ssh_import_answered(&json!({"dry_run": false, "imported": [{"alias": "x"}]}));
    assert_eq!(app.conn.import.as_ref().unwrap().phase, Phase::Reading);
    app.ssh_import_answered(&dry_run());
    assert_eq!(app.conn.import.as_ref().unwrap().phase, Phase::Choose);
}

#[test]
fn core_answers_the_dry_run_of_a_missing_file_and_the_page_says_so() {
    // A real runtime: the dry run of a missing file fails in Core.
    let mut app = app_with(ImportView::default());
    app.ssh_import_page_begin();
    let reply = app
        .rt
        .call(
            "host.import_ssh_config",
            json!({"path": "/nonexistent/seyal-test/ssh_config"}),
        )
        .unwrap_or_else(|e| json!({"error": {"code": e.code, "message": e.message}}));
    app.ssh_import_answered(&reply);
    match &app.conn.import.as_ref().unwrap().phase {
        Phase::Failed(m) => assert!(m.contains("nonexistent"), "{m}"),
        other => panic!("{other:?}"),
    }
}
