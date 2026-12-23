use super::*;
use crate::app::Overlay;
use crate::app::connections::Target;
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
    assert_eq!(v.rows[0].detail, "New \u{b7} ci@build.example:2222");
    assert_eq!(
        v.rows[1].detail,
        "New \u{b7} admin@nas.example \u{b7} via jump host"
    );
    assert!(v.rows[2].detail.starts_with("Not imported: the name pi"));
    assert!(v.rows[3].detail.starts_with("Already saved"));
    assert_eq!(v.rows[4].detail, "Skipped: ssh -G failed: bad");
    assert_eq!(v.picked(), ["build", "nas"]);
    assert_eq!(Button::Import.title(2), "Import 2 Hosts");
    assert_eq!(Button::Import.title(1), "Import 1 Host");
}

fn app_with(view: ImportView) -> App {
    let mut app = App::with_runtime(None, super::super::super::Runtime::new());
    app.viewport_size = (1180, 740);
    app.reduced_motion = true;
    app.toggle_connections();
    app.conn.import = Some(view);
    app
}

#[test]
fn keys_tick_rows_and_escape_returns_to_the_host_list() {
    use winit::keyboard::{Key, NamedKey};
    let mut app = app_with(view());
    // Space on a new row unticks it; on a conflict it does nothing.
    app.connections_key(&Key::Named(NamedKey::Space), None);
    assert!(!app.conn.import.as_ref().unwrap().rows[0].picked);
    for _ in 0..2 {
        app.connections_key(&Key::Named(NamedKey::ArrowDown), None);
    }
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    let v = app.conn.import.as_ref().unwrap();
    assert!(!v.rows[2].picked && v.rows[1].picked);
    assert_eq!(v.selected, 2);
    // Down past the rows reaches Import, then Back.
    for _ in 0..10 {
        app.connections_key(&Key::Named(NamedKey::ArrowDown), None);
    }
    assert_eq!(
        app.conn.import.as_ref().unwrap().selected,
        6,
        "Back is last"
    );
    app.connections_key(&Key::Named(NamedKey::Escape), None);
    assert!(app.conn.import.is_none());
    assert_eq!(
        app.overlay,
        Overlay::Connections,
        "Escape goes back, not away"
    );
}

#[test]
fn the_sheet_hits_rows_and_buttons_inside_the_window() {
    let app = app_with(view());
    let v = app.conn.import.clone().unwrap();
    let sheet = Sheet::new(&app, &v, 1180.0, 740.0);
    assert_eq!(sheet.rows.len(), 5);
    assert_eq!(sheet.buttons.len(), 2);
    let [x, y, w, h] = sheet.panel;
    assert!(x >= 8.0 && y >= 0.0 && x + w <= 1180.0 && y + h <= 740.0);
    let centre = |r: UiRect| [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    assert_eq!(sheet.hit(centre(sheet.rows[3].1)), Some(Hit::Row(3)));
    assert_eq!(
        sheet.hit(centre(sheet.buttons[0].1)),
        Some(Hit::Button(Button::Import))
    );
    // A short window scrolls the list instead of growing past it.
    let small = Sheet::new(&app, &v, 1180.0, 300.0);
    assert!(small.rows.len() < 5 && small.capacity >= 1);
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
fn the_import_row_opens_the_view_and_core_answers_it() {
    // A real runtime: the dry run of a missing file fails in Core and the view says so.
    let mut app = App::with_runtime(None, super::super::super::Runtime::new());
    app.viewport_size = (1180, 740);
    app.toggle_connections();
    let rows = app.connection_row_count();
    // The Import row is followed by the SSH Keys row.
    app.selected = rows - 2;
    assert_eq!(
        app.selected_connection_target(),
        Some(Target::ImportSshConfig)
    );
    app.start_ssh_import(Some("/nonexistent/seyal-test/ssh_config".into()));
    match &app.conn.import.as_ref().unwrap().phase {
        Phase::Failed(m) => assert!(m.contains("nonexistent"), "{m}"),
        other => panic!("{other:?}"),
    }
    let a11y = app.accessible_connections();
    assert_eq!(a11y.label, "Import from SSH Config");
    assert_eq!(a11y.rows.len(), 1, "only Back while it failed");
}
