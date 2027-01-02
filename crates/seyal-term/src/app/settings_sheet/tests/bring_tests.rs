//! "Bring your keys": what the screen shows, what it changes, and how it is driven by pointer,
//! keyboard and screen reader (I10.1 to I10.9).

use super::*;
use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::super::{Popup, Target, model};
use crate::app::{App, Overlay, UiScene};

const FILE: &str = "set -g prefix C-a\nbind c new-window\nbind % split-window -h\nbind -n M-Left select-pane -L\nbind -n C-c copy-mode\nbind r run-shell 'date'\nrun-shell ~/.tmux/plugins/tpm/tpm\n";

fn open() -> App {
    let mut app = App::with_runtime(None, seyal_core::runtime::Runtime::new());
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    app
}

fn file(name: &str, text: &str) -> String {
    let dir = crate::test_support::root().join(format!("bring-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tmux.conf");
    std::fs::write(&path, text).unwrap();
    path.display().to_string()
}

fn bring(app: &App) -> &Bring {
    match app.settings_sheet.as_ref().and_then(|s| s.popup.as_ref()) {
        Some(Popup::Bring(b)) => b,
        other => panic!("the screen is not open: {other:?}"),
    }
}

fn open_with(text: &str, name: &str) -> (App, String) {
    let mut app = open();
    let path = file(name, text);
    app.bring_open();
    app.bring_read(&path, false);
    (app, path)
}

fn key(app: &mut App, named: NamedKey) {
    app.settings_key(&WinitKey::Named(named), None, false);
}

fn bound(app: &App, chord: &str) -> bool {
    app.call("keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["chord"] == chord)
}

fn hit(app: &App, label: &str) -> Target {
    let (tree, _) = app.settings_tree();
    tree.iter()
        .find(|h| h.label == label)
        .unwrap_or_else(|| {
            panic!(
                "no control {label}: {:?}",
                tree.iter().map(|h| &h.label).collect::<Vec<_>>()
            )
        })
        .target
        .clone()
}

#[test]
fn opening_reads_nothing_and_the_plan_shows_each_key_before_anything_changes() {
    let mut app = open();
    app.bring_open();
    assert!(matches!(bring(&app).phase, Phase::Choose));
    assert!(
        bring(&app).plan.is_null(),
        "nothing is read before a file is chosen"
    );
    let path = file("plan", FILE);
    app.bring_read(&path, false);
    let b = bring(&app);
    assert_eq!(b.counts(), (5, 2, 2, 1));
    assert_eq!(b.to_use(), 2);
    let rows = b.rows();
    assert_eq!(rows[0].caps.len(), 2);
    assert_eq!(rows[0].caps[1], "c");
    assert_eq!(rows[0].does, "New Tab");
    assert!(
        rows.iter()
            .any(|r| r.status == RowStatus::InUse && r.why == "Moves one word")
    );
    assert!(
        rows.iter()
            .any(|r| r.status == RowStatus::Left && r.why.contains("does not run"))
    );
    assert!(!bound(&app, "ctrl+a c"), "a plan changes nothing");
    assert!(summary(bring(&app)).starts_with("Found 5 keys in "));
}

#[test]
fn use_writes_the_plan_and_an_in_use_key_only_when_taken_and_undo_brings_it_back() {
    let (mut app, _) = open_with(FILE, "apply");
    app.settings_activate(Target::Bring(BringTarget::Apply));
    assert!(matches!(bring(&app).phase, Phase::Done));
    assert!(bound(&app, "ctrl+a c") && bound(&app, "ctrl+a %"));
    assert!(
        !bound(&app, "alt+left") && !bound(&app, "ctrl+c"),
        "in use, not taken"
    );
    app.settings_activate(Target::Bring(BringTarget::Undo));
    assert!(!bound(&app, "ctrl+a c"));
    assert!(bring(&app).undone);
    // Taking the one in use, by its own control.
    let (mut app, _) = open_with(FILE, "take");
    let take = hit(&app, "Take it: ⌥←");
    app.settings_activate(take);
    assert_eq!(bring(&app).to_use(), 3);
    app.settings_activate(Target::Bring(BringTarget::Apply));
    assert!(bound(&app, "alt+left") && !bound(&app, "ctrl+c"));
}

#[test]
fn a_file_or_keys_changed_meanwhile_gives_the_new_plan_not_an_error() {
    let (mut app, path) = open_with(FILE, "changed");
    std::fs::write(&path, format!("{FILE}bind z resize-pane -Z\n")).unwrap();
    app.settings_activate(Target::Bring(BringTarget::Apply));
    let b = bring(&app);
    assert!(matches!(b.phase, Phase::Plan), "still asking");
    assert!(b.note.as_deref().is_some_and(|n| n.contains("new plan")));
    assert_eq!(b.counts().1, 3);
    assert!(!bound(&app, "ctrl+a z"), "nothing changed yet");
    app.settings_activate(Target::Bring(BringTarget::Apply));
    assert!(bound(&app, "ctrl+a z"));
}

#[test]
fn an_empty_and_a_broken_file_say_so_in_plain_words() {
    let (app, _) = open_with("", "empty");
    assert!(summary(bring(&app)).contains("is empty, so there is nothing to bring"));
    assert_eq!(bring(&app).to_use(), 0);
    let (app, _) = open_with("bind c 'new-window\n", "broken");
    assert!(summary(bring(&app)).starts_with("No keys were found in"));
    assert!(bring(&app).rows()[0].why.contains("quote is not closed"));
    let mut app = open();
    app.bring_open();
    app.bring_read("/no/such/file", false);
    assert!(
        bring(&app)
            .note
            .as_deref()
            .is_some_and(|n| n.starts_with("Could not read"))
    );
}

#[test]
fn the_keyboard_alone_drives_it_and_escape_leaves() {
    let (mut app, _) = open_with(FILE, "keys");
    // Tab reaches the controls; Enter on Use applies exactly what was shown.
    for _ in 0..30 {
        if sheet_focus(&app) == Target::Bring(BringTarget::Apply) {
            break;
        }
        key(&mut app, NamedKey::Tab);
    }
    assert_eq!(sheet_focus(&app), Target::Bring(BringTarget::Apply));
    key(&mut app, NamedKey::Enter);
    assert!(matches!(bring(&app).phase, Phase::Done));
    assert!(bound(&app, "ctrl+a c"));
    key(&mut app, NamedKey::Escape);
    assert!(app.settings_sheet.as_ref().unwrap().popup.is_none());
}

fn sheet_focus(app: &App) -> Target {
    app.settings_sheet.as_ref().unwrap().focus.clone()
}

#[test]
fn the_list_scrolls_by_arrow_keys_and_the_wheel() {
    let many: String = (0..60)
        .map(|i| format!("bind {} new-window\n", char::from(b'a' + (i % 26) as u8)))
        .collect();
    let (mut app, _) = open_with(&many, "many");
    assert_eq!(bring(&app).first, 0);
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(bring(&app).first, 1);
    key(&mut app, NamedKey::PageDown);
    assert_eq!(bring(&app).first, 6);
    app.settings_wheel(60.0);
    assert_eq!(bring(&app).first, 8);
    key(&mut app, NamedKey::ArrowUp);
    assert_eq!(bring(&app).first, 7);
}

#[test]
fn a_screen_reader_gets_the_title_the_sentence_every_row_and_named_controls() {
    let (app, _) = open_with(FILE, "reader");
    let (tree, notes) = app.settings_tree();
    assert!(notes.iter().any(|n| n == "Bring your keys"));
    assert!(notes.iter().any(|n| n.starts_with("Found 5 keys in")));
    assert!(
        notes
            .iter()
            .any(|n| n.contains("In Seyal: New Tab") && n.ends_with("Works"))
    );
    assert!(
        notes
            .iter()
            .any(|n| n.contains("In use. Moves one word. Not taken"))
    );
    assert!(
        notes
            .iter()
            .any(|n| n.contains("Left out. Seyal does not run it"))
    );
    for label in [
        "Choose Another File…",
        "Change…",
        "In panes on a server, send the prefix to the server",
        "Cancel",
        "Use 2 Keys",
    ] {
        assert!(tree.iter().any(|h| h.label == label), "{label}");
    }
    assert!(
        tree.iter()
            .any(|h| h.label.starts_with("Take it:") && h.checked == Some(false))
    );
}

#[test]
fn the_prefix_can_be_changed_and_the_server_switch_is_sent_with_the_plan() {
    let (mut app, _) = open_with(FILE, "prefix");
    app.settings_activate(Target::Bring(BringTarget::Prefix));
    assert!(bring(&app).recording);
    app.modifiers = ModifiersState::CONTROL;
    app.settings_key(&WinitKey::Character("x".into()), Some("x"), false);
    app.modifiers = ModifiersState::empty();
    assert_eq!(bring(&app).prefix.as_deref(), Some("ctrl+x"));
    app.settings_activate(Target::Bring(BringTarget::Server));
    app.settings_activate(Target::Bring(BringTarget::Apply));
    assert!(bound(&app, "ctrl+x c"));
    assert_eq!(
        app.call("settings.get", json!({"key": "keys.prefix_on_server"}))["value"],
        true
    );
    // A plain key is refused as a prefix.
    let (mut app, _) = open_with(FILE, "prefix2");
    app.settings_activate(Target::Bring(BringTarget::Prefix));
    app.settings_key(&WinitKey::Character("q".into()), Some("q"), false);
    assert!(bring(&app).prefix.is_none() && bring(&app).recording);
}

#[test]
fn the_home_in_shortcuts_opens_it_and_a_search_for_it_finds_it() {
    let mut app = open();
    let index = app
        .settings_sheet
        .as_ref()
        .unwrap()
        .section_index("Shortcuts")
        .unwrap();
    app.settings_activate(Target::Section(index));
    app.settings_activate(Target::Config(model::ConfigAction::BringKeys));
    assert!(matches!(bring(&app).phase, Phase::Choose));
    assert!(bring(&app).plan.is_null());
}

#[test]
fn text_at_20_points_still_draws_every_part_of_the_screen() {
    let (mut app, _) = open_with(FILE, "big");
    app.call("settings.set", json!({"key": "ui.text_size", "value": 20}));
    app.viewport_size = (760, 520);
    app.setup_layout();
    let mut scene = UiScene::default();
    app.draw_settings(&mut scene);
    let all: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    for want in ["Bring your keys", "Prefix key", "Use 2 Keys", "Cancel"] {
        assert!(all.iter().any(|t| t == want), "{want}: {all:?}");
    }
    // Every control is inside the window.
    for h in app.settings_hits() {
        assert!(
            h.rect[0] >= 0.0
                && h.rect[1] >= 0.0
                && h.rect[0] + h.rect[2] <= 761.0
                && h.rect[1] + h.rect[3] <= 521.0,
            "{h:?}"
        );
    }
}

#[test]
fn closing_the_window_from_a_binding_asks_first_when_it_runs_its_own_runtime() {
    let (mut app, _) = crate::app::ui_tests::app_with_real_tabs(1);
    assert!(!app.rt.is_remote());
    app.run_user_binding("window.close", &Value::Null);
    assert!(
        !app.close_window,
        "a window that hosts its shells asks before it closes"
    );
    assert!(app.quit.is_some() || app.overlay == Overlay::Quit);
}
