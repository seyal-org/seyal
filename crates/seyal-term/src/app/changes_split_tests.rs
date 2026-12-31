//! The list and one file, through the window's keys and presses.

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::panels::{ChangedFile, Changes, PanelFocus, panel_layout, parse_changes};
use crate::app::ui_tests::app_with_real_tabs;
use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

fn app_with(paths: &[&str]) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: "/nonexistent/split".into(),
        files: paths
            .iter()
            .map(|p| ChangedFile {
                path: (*p).into(),
                status: 'M',
            })
            .collect(),
        ..Changes::default()
    };
    app.panels.focus = Some(PanelFocus::Right);
    app.panels.keyboard_focus = true;
    app
}

fn key(app: &mut App, logical: WinitKey) {
    app.handle_key(&KeyInput {
        logical: logical.clone(),
        bare: logical,
        text: None,
        repeat: false,
    });
}

fn named(app: &mut App, k: NamedKey) {
    key(app, WinitKey::Named(k));
}

#[test]
fn keys_open_step_and_return_to_the_same_row() {
    let paths: Vec<String> = (0..40).map(|i| format!("f{i:02}")).collect();
    let mut app = app_with(&paths.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(app.panels.shown_file(), None, "two or more: the list");
    for _ in 0..30 {
        named(&mut app, NamedKey::ArrowDown);
    }
    let (row, scroll) = (app.panels.selected, app.panels.first);
    assert_eq!(row, 30);
    assert!(scroll > 0);
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.panels.shown_file(), Some(30));
    key(&mut app, WinitKey::Character("]".into()));
    assert_eq!(app.panels.shown_file(), Some(31));
    key(&mut app, WinitKey::Character("[".into()));
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.panels.shown_file(), None);
    assert_eq!((app.panels.selected, app.panels.first), (row, scroll));
    assert_eq!(
        app.panels.focus,
        Some(PanelFocus::Right),
        "Esc went back only"
    );
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.panels.focus, None);
}

#[test]
fn the_only_file_opens_and_a_refresh_keeps_the_open_one_by_path() {
    let app = app_with(&["only"]);
    assert_eq!(app.panels.shown_file(), Some(0));
    let mut app = app_with(&["a", "b"]);
    let repo = app.panels.changes.repo.clone();
    app.open_changed_file(1);
    let reading = |paths: &[&str]| {
        let files: Vec<Value> = paths
            .iter()
            .map(|p| json!({"path":p,"status":"M"}))
            .collect();
        parse_changes(&repo, &json!({"files":files,"diff":""}))
    };
    app.take_changes(reading(&["0", "a", "b"]));
    assert_eq!(app.panels.shown_file(), Some(2));
    app.take_changes(reading(&["0", "a"]));
    assert_eq!(app.panels.shown_file(), None, "it went away: the list");
}

#[test]
fn a_press_on_a_row_opens_it_and_on_back_returns() {
    let mut app = app_with(&["a", "b", "c"]);
    let rect = app.geometry().right_panel.expect("panel");
    let press = |app: &mut App, p: [f32; 2]| {
        app.pointer = (f64::from(p[0] * app.scale), f64::from(p[1] * app.scale));
        app.left_press();
        app.left_release();
    };
    let list = panel_layout(rect, &app.panels).list;
    press(&mut app, [list[0] + 40.0, list[1] + 30.0 * 1.5]);
    assert_eq!(app.panels.shown_file(), Some(1));
    let body = panel_layout(rect, &app.panels).body;
    press(&mut app, [body[0] + 14.0, body[1] + 14.0]);
    assert_eq!(app.panels.shown_file(), None);
}

#[test]
fn resting_on_a_cut_off_name_shows_its_whole_path() {
    let long = format!("deep/{}.rs", "a-very-long-file-name".repeat(4));
    let mut app = app_with(&[&long, "short.rs"]);
    let rect = app.geometry().right_panel.expect("panel");
    let list = panel_layout(rect, &app.panels).list;
    let cut = |app: &App, y: f32| {
        let layout = panel_layout(rect, &app.panels);
        crate::app::panels::changes_cut_name(&layout, &app.panels, [list[0] + 40.0, y])
            .map(|(path, _)| path)
    };
    // The file in no folder leads, then the folder and its long name.
    assert_eq!(cut(&app, list[1] + 15.0), None);
    assert_eq!(cut(&app, list[1] + 30.0 + 24.0 + 15.0), Some(long.clone()));
    app.open_changed_file(0);
    let body = panel_layout(rect, &app.panels).body;
    let layout = panel_layout(rect, &app.panels);
    let shown = crate::app::panels::changes_cut_name(
        &layout,
        &app.panels,
        [body[0] + 20.0, body[1] + 38.0],
    );
    assert_eq!(shown.map(|s| s.0), Some(long));
}
