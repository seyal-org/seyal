use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::super::*;
use super::{HitKind, Popup, SettingsSheet, Target, model};

fn open() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    app
}

fn value(app: &App, key: &str) -> Value {
    app.call("settings.get", json!({"key": key}))["value"].clone()
}

fn sheet(app: &App) -> &SettingsSheet {
    app.settings_sheet.as_ref().expect("the sheet is open")
}

fn goto(app: &mut App, label: &str) {
    let index = sheet(app).section_index(label).expect("section");
    app.settings_activate(Target::Section(index));
}

fn texts(app: &App) -> Vec<String> {
    let mut scene = UiScene::default();
    app.draw_settings(&mut scene);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn key(app: &mut App, named: NamedKey) {
    app.settings_key(&WinitKey::Named(named), None, false);
}

#[test]
fn every_registry_setting_is_reachable_and_sections_come_from_core() {
    let app = open();
    let rows = app.call("settings.list", json!({}));
    let rows = rows.as_array().unwrap();
    let sheet = sheet(&app);
    assert_eq!(sheet.model.settings.len(), rows.len());
    let sections = sheet.model.sections();
    let labels: Vec<&str> = sections.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Appearance",
            "Terminal",
            "Workspaces & tabs",
            "Agents & attention",
            "Notifications",
            "Privacy & recording",
            "Keyboard",
            "Advanced"
        ]
    );
    let mut shown = 0;
    for (id, _) in &sections {
        for item in sheet.model.section_items(id) {
            if let model::Item::Row(row) = item {
                shown += row.members.len();
            }
        }
    }
    assert_eq!(shown, rows.len(), "every setting is in exactly one row");
    let advanced = sheet.model.section_items("advanced");
    assert!(
        advanced
            .iter()
            .any(|i| matches!(i, model::Item::Heading(h) if h == "browser"))
    );
}

#[test]
fn a_toggle_applies_immediately_shows_changed_and_resets_with_a_typed_action() {
    let mut app = open();
    goto(&mut app, "Terminal");
    assert_eq!(value(&app, "term.cursor_blink"), true);
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    assert_eq!(value(&app, "term.cursor_blink"), false);
    assert!(sheet(&app).model.get("term.cursor_blink").unwrap().changed);
    assert!(texts(&app).iter().any(|t| t == "Changed"));
    app.settings_activate(Target::Reset("term.cursor_blink".into()));
    assert_eq!(value(&app, "term.cursor_blink"), true);
    assert!(!sheet(&app).model.get("term.cursor_blink").unwrap().changed);
}

#[test]
fn segmented_stepper_and_select_controls_write_valid_values() {
    let mut app = open();
    goto(&mut app, "Agents & attention");
    app.settings_activate(Target::Option("ui.pane_signals".into(), 2));
    assert_eq!(value(&app, "ui.pane_signals"), "full");
    app.settings_activate(Target::Step("agents.auto_tab_cap".into(), 1));
    assert_eq!(value(&app, "agents.auto_tab_cap"), 5);
    // The range ends are respected: no step leaves 0..=64.
    for _ in 0..80 {
        app.settings_activate(Target::Step("agents.auto_tab_cap".into(), 1));
    }
    assert_eq!(value(&app, "agents.auto_tab_cap"), 64);
    goto(&mut app, "Privacy & recording");
    app.settings_activate(Target::Select("timeline.max_age_mins".into()));
    assert!(matches!(sheet(&app).popup, Some(Popup::Select { .. })));
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::Enter);
    assert!(sheet(&app).popup.is_none());
    assert_eq!(value(&app, "timeline.max_age_mins"), 360);
}

#[test]
fn screen_history_is_off_and_needs_a_confirmation_that_says_what_it_does() {
    let mut app = open();
    goto(&mut app, "Privacy & recording");
    assert_eq!(value(&app, "timeline.snapshots"), false);
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.starts_with("If you turn it on:"))
    );
    app.settings_activate(Target::Toggle("timeline.snapshots".into()));
    assert_eq!(
        value(&app, "timeline.snapshots"),
        false,
        "nothing changed yet"
    );
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    assert_eq!(
        sheet(&app).focus,
        Target::ConsentCancel,
        "Cancel holds the focus first"
    );
    let card = texts(&app).join(" ");
    assert!(card.contains("Turn on Screen history?") && card.contains("secret"));
    key(&mut app, NamedKey::Enter);
    assert_eq!(value(&app, "timeline.snapshots"), false, "Enter cancels");
    app.settings_activate(Target::Toggle("timeline.snapshots".into()));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, "timeline.snapshots"), true);
    // Turning it off needs no question.
    app.settings_activate(Target::Toggle("timeline.snapshots".into()));
    assert_eq!(value(&app, "timeline.snapshots"), false);
}

#[test]
fn reset_all_previews_the_diff_skips_consent_settings_and_undo_restores() {
    let mut app = open();
    app.settings_activate(Target::Option("ui.pane_signals".into(), 2));
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    app.settings_activate(Target::Toggle("timeline.states".into()));
    app.settings_activate(Target::ConsentCancel);
    app.call(
        "settings.set",
        json!({"key":"timeline.scope","value":"all"}),
    );
    app.settings_reload();
    app.settings_activate(Target::ResetAll);
    let Some(Popup::ResetPreview { changes, .. }) = sheet(&app).popup.clone() else {
        panic!("a preview opens first");
    };
    let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    assert!(keys.contains(&"ui.pane_signals") && keys.contains(&"term.cursor_blink"));
    assert!(
        !keys.iter().any(|k| k.starts_with("timeline.")),
        "consent keys stay"
    );
    assert_eq!(
        value(&app, "ui.pane_signals"),
        "full",
        "the preview changes nothing"
    );
    app.settings_activate(Target::PreviewApply);
    assert_eq!(value(&app, "ui.pane_signals"), "quiet");
    assert_eq!(value(&app, "term.cursor_blink"), true);
    assert_eq!(value(&app, "timeline.scope"), "all");
    assert!(sheet(&app).undo.is_some());
    app.settings_activate(Target::Undo);
    assert_eq!(value(&app, "ui.pane_signals"), "full");
    assert_eq!(value(&app, "term.cursor_blink"), false);
}

#[test]
fn search_uses_core_ranking_across_labels_and_help() {
    let mut app = open();
    app.settings_text("screen history");
    assert_eq!(
        sheet(&app).results.first().map(String::as_str),
        Some("timeline.snapshots")
    );
    assert!(texts(&app).iter().any(|t| t == "Search results"));
    app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    app.settings_text("zzzqqq");
    assert!(sheet(&app).results.is_empty());
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.starts_with("No settings match"))
    );
    // Escape clears the search before it closes the sheet.
    key(&mut app, NamedKey::Escape);
    assert!(app.settings_open() && sheet(&app).query.is_empty());
    key(&mut app, NamedKey::Escape);
    assert!(!app.settings_open());
    assert!(app.overlay == Overlay::None);
}

#[test]
fn colours_are_picked_from_swatches_and_a_bad_hex_changes_nothing() {
    let mut app = open();
    let before = value(&app, "ui.workspace_colors");
    app.settings_activate(Target::Swatch("ui.workspace_colors".into(), 1));
    assert!(matches!(sheet(&app).popup, Some(Popup::Color { .. })));
    for _ in 0..8 {
        app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    }
    for c in "#12".chars() {
        app.settings_text(&c.to_string());
    }
    app.settings_activate(Target::HexApply);
    assert_eq!(
        value(&app, "ui.workspace_colors"),
        before,
        "an unfinished hex is not applied"
    );
    app.settings_activate(Target::Chip(2));
    let now = value(&app, "ui.workspace_colors");
    let slots: Vec<&str> = now.as_str().unwrap().split(',').collect();
    let old: Vec<&str> = before.as_str().unwrap().split(',').collect();
    assert_eq!(slots[1], "#ca3a31");
    assert_eq!((slots[0], slots[2], slots[3]), (old[0], old[2], old[3]));
    // Reset puts the default palette back.
    app.settings_activate(Target::Reset("ui.workspace_colors".into()));
    assert_eq!(value(&app, "ui.workspace_colors"), before);
}

#[test]
fn status_colours_show_a_word_and_a_shape_not_only_a_colour() {
    let mut app = open();
    let words = texts(&app);
    for word in ["Working", "Needs you", "Done", "Failed", "Idle"] {
        assert!(words.iter().any(|t| t == word), "{word} is labelled");
    }
    // Each status chip has its own mark: a tick, a cross and an exclamation point are glyphs.
    for mark in ["!", "✓", "×"] {
        assert!(words.iter().any(|t| t == mark), "{mark} marks a status");
    }
    // The five are one row with one Reset.
    app.settings_activate(Target::Swatch("ui.status_failed".into(), 0));
    app.settings_activate(Target::Chip(0));
    assert_eq!(value(&app, "ui.status_failed"), "#3662e3");
    app.settings_activate(Target::Reset("ui.status_working".into()));
    assert_eq!(value(&app, "ui.status_failed"), "#ca3a31");
}

#[test]
fn each_setting_says_honestly_where_it_is_saved_and_names_reveal_the_file_key() {
    let mut app = open();
    // In a capture or test no config file is written, and the window says so.
    let all = texts(&app).join("\n");
    assert!(all.contains("This session only"));
    goto(&mut app, "Agents & attention");
    assert!(
        texts(&app)
            .iter()
            .any(|t| t == "Saved in Seyal's app data, not your config file")
    );
    assert!(!texts(&app).iter().any(|t| t.contains("[ui] pane_signals")));
    app.settings_activate(Target::Names);
    assert!(texts(&app).iter().any(|t| t.contains("[ui] pane_signals")));
}

#[test]
fn the_keyboard_reaches_every_control_and_activates_the_focused_one() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Search);
    let hits = app.settings_hits();
    assert!(hits.len() > 20);
    assert_eq!(hits[0].target, Target::Search);
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(matches!(sheet(&app).focus, Target::Section(_)));
    // Shift+Tab walks back to the search field.
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, true);
    assert_eq!(sheet(&app).focus, Target::Search);
    // Tab to a toggle and press Space.
    let toggle = hits
        .iter()
        .position(|h| h.target == Target::Toggle("term.cursor_blink".into()))
        .unwrap();
    for _ in 0..toggle {
        app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    }
    assert_eq!(
        sheet(&app).focus,
        Target::Toggle("term.cursor_blink".into())
    );
    app.settings_key(&WinitKey::Named(NamedKey::Space), None, false);
    assert_eq!(value(&app, "term.cursor_blink"), false);
    // Arrow keys in the navigator switch sections.
    app.settings_activate(Target::Section(0));
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(sheet(&app).section, 1);
}

#[test]
fn a_click_on_a_control_runs_it_and_a_click_outside_closes_the_sheet() {
    let mut app = open();
    goto(&mut app, "Agents & attention");
    let hit = app
        .settings_hits()
        .into_iter()
        .find(|h| h.label == "Full")
        .expect("the Full segment");
    app.pointer = (
        f64::from(hit.rect[0] + hit.rect[2] / 2.0),
        f64::from(hit.rect[1] + hit.rect[3] / 2.0),
    );
    app.left_press();
    assert_eq!(value(&app, "ui.pane_signals"), "full");
    app.pointer = (2.0, 2.0);
    app.left_press();
    assert!(!app.settings_open());
}

#[test]
fn controls_have_names_roles_and_states_for_assistive_technology() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    let hits = app.settings_hits();
    let by = |label: &str| {
        hits.iter()
            .find(|h| h.label == label)
            .unwrap_or_else(|| panic!("{label}"))
    };
    assert_eq!(by("Blinking cursor").kind, HitKind::Switch);
    assert_eq!(by("Blinking cursor").checked, Some(false));
    assert_eq!(by("Terminal").kind, HitKind::Tab);
    assert_eq!(by("Terminal").checked, Some(true));
    assert_eq!(by("Search settings").kind, HitKind::TextInput);
    assert_eq!(by("Block").kind, HitKind::Radio);
    assert_eq!(by("Block").checked, Some(true));
    assert!(
        hits.iter().all(|h| !h.label.is_empty()),
        "every control has a name"
    );
    let mut ids = accessibility::AccessibilityIds::default();
    let update = accessibility::accessibility_tree(
        &mut ids,
        &[],
        "",
        1.0,
        accessibility::AccessibleOverlay::Settings {
            controls: &hits,
            focused: Some(0),
            notes: &[],
        },
        "",
        accessibility::AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let node = |label: &str| {
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .map(|(_, n)| n)
            .unwrap_or_else(|| panic!("{label}"))
    };
    assert_eq!(node("Settings").role(), accesskit::Role::Dialog);
    assert_eq!(node("Blinking cursor").role(), accesskit::Role::Switch);
    assert_eq!(
        node("Blinking cursor").toggled(),
        Some(accesskit::Toggled::False)
    );
    assert_eq!(node("Terminal").role(), accesskit::Role::Tab);
    assert_eq!(node("Terminal").is_selected(), Some(true));
    assert_eq!(node("Search settings").role(), accesskit::Role::TextInput);
}

#[test]
fn a_text_setting_commits_on_enter_and_cancels_on_escape() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/zsh");
    key(&mut app, NamedKey::Escape);
    assert_eq!(value(&app, "shell.program"), "");
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/zsh");
    key(&mut app, NamedKey::Enter);
    assert_eq!(value(&app, "shell.program"), "/bin/zsh");
}

#[test]
fn the_sheet_scrolls_whole_rows_and_the_keyboard_follows_into_hidden_rows() {
    let mut app = open();
    goto(&mut app, "Workspaces & tabs");
    let first = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target.in_rows())
        .unwrap()
        .target;
    app.settings_wheel(-1.0);
    assert_eq!(sheet(&app).scroll, 1);
    app.settings_wheel(1.0);
    assert_eq!(sheet(&app).scroll, 0);
    // Tabbing past the last drawn row control brings the next rows into view.
    app.settings_activate(first);
    for _ in 0..200 {
        app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
        if sheet(&app).scroll > 0 {
            break;
        }
    }
    assert!(
        sheet(&app).scroll > 0,
        "focus moved into rows that were off screen"
    );
}

#[test]
fn the_palette_entry_and_the_toolbar_icon_open_the_sheet() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.reset_palette_items();
    app.query = "settings".into();
    let query = app.query.to_lowercase();
    app.filtered = app
        .actions
        .iter()
        .filter(|a| super::super::palette::action_matches(a, &query))
        .cloned()
        .collect();
    let index = app
        .filtered
        .iter()
        .position(|a| a["name"] == "Settings…")
        .expect("the palette lists Settings…");
    app.set_overlay(Overlay::Palette);
    app.run_palette_entry(index);
    assert!(app.settings_open());
    assert!(app.overlay == Overlay::Settings);
}

fn press_with(app: &mut App, mods: ModifiersState, letter: &str) {
    app.modifiers = mods;
    let key = WinitKey::Character(letter.into());
    app.handle_key(&super::super::keyboard::KeyInput {
        logical: key.clone(),
        bare: key,
        text: Some(letter.to_owned()),
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

#[test]
fn resetting_a_consent_setting_whose_default_is_on_asks_first() {
    let mut app = open();
    goto(&mut app, "Privacy & recording");
    assert_eq!(value(&app, "timeline.states"), true, "on by default");
    app.settings_activate(Target::Toggle("timeline.states".into()));
    assert_eq!(
        value(&app, "timeline.states"),
        false,
        "turning off asks nothing"
    );
    app.settings_activate(Target::Reset("timeline.states".into()));
    assert!(matches!(
        sheet(&app).popup,
        Some(Popup::Consent { reset: true, .. })
    ));
    assert_eq!(value(&app, "timeline.states"), false, "nothing yet");
    app.settings_activate(Target::ConsentCancel);
    assert_eq!(value(&app, "timeline.states"), false);
    app.settings_activate(Target::Reset("timeline.states".into()));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, "timeline.states"), true);
}

#[test]
fn every_reset_can_be_undone_and_a_group_says_how_many_it_changed() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    app.settings_activate(Target::Reset("term.cursor_blink".into()));
    assert_eq!(value(&app, "term.cursor_blink"), true);
    assert!(sheet(&app).undo.is_some(), "a single reset has Undo");
    app.settings_activate(Target::Undo);
    assert_eq!(value(&app, "term.cursor_blink"), false);
    assert_eq!(
        sheet(&app).notice.as_deref(),
        Some("Restored the settings you reset.")
    );

    goto(&mut app, "Appearance");
    app.settings_activate(Target::Swatch("ui.status_failed".into(), 0));
    app.settings_activate(Target::Chip(0));
    let changed = value(&app, "ui.status_failed");
    app.settings_activate(Target::Reset("ui.status_working".into()));
    let notice = sheet(&app).notice.clone().unwrap();
    assert!(notice.contains("Status colours (5 settings)"), "{notice}");
    assert_ne!(value(&app, "ui.status_failed"), changed);
    app.settings_activate(Target::Undo);
    assert_eq!(value(&app, "ui.status_failed"), changed);
}

#[test]
fn a_failed_undo_says_so_and_never_claims_success() {
    let mut app = open();
    app.settings_sheet.as_mut().unwrap().undo = Some(super::Undo {
        restore: vec![("no.such.setting".into(), json!(1))],
    });
    app.settings_activate(Target::Undo);
    let notice = sheet(&app).notice.clone().expect("a notice");
    assert!(notice.starts_with("Could not put back"), "{notice}");
    assert!(!notice.contains("Restored"));
}

#[test]
fn an_open_text_field_is_saved_when_focus_leaves_it() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/zsh");
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(sheet(&app).editing.is_none(), "the edit closed");
    assert_eq!(value(&app, "shell.program"), "/bin/zsh");
    // Further typing goes nowhere near the setting.
    app.settings_text("xyz");
    assert_eq!(value(&app, "shell.program"), "/bin/zsh");
}

#[test]
fn command_chords_never_type_and_keep_their_meaning() {
    let mut app = open();
    app.settings_text("abc");
    press_with(&mut app, ModifiersState::SUPER, "x");
    press_with(&mut app, ModifiersState::SUPER, "q");
    press_with(&mut app, ModifiersState::CONTROL, "a");
    assert_eq!(sheet(&app).query, "abc", "no chord inserted a letter");
    // Command+V pastes the first line of the clipboard into the field.
    let mut clip = crate::clipboard::FakeClipboard {
        text: Some("def\nignored".into()),
        image: None,
    };
    app.settings_chord("v", &mut clip);
    assert_eq!(sheet(&app).query, "abcdef");
    // Command+W closes the sheet, not a pane.
    let panes = app.call("layout.get", json!({}));
    press_with(&mut app, ModifiersState::SUPER, "w");
    assert!(!app.settings_open());
    assert_eq!(app.call("layout.get", json!({})), panes);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn reset_all_is_unavailable_when_nothing_changed() {
    let mut app = open();
    assert!(
        !app.settings_hits()
            .iter()
            .any(|h| h.target == Target::ResetAll)
    );
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    assert!(
        app.settings_hits()
            .iter()
            .any(|h| h.target == Target::ResetAll)
    );
}

#[test]
fn the_gear_icon_opens_the_sheet() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    let width = app.geometry().viewport[2];
    let toolbar = Toolbar::new(&app, width);
    let mut at = None;
    'find: for y in (2..34).step_by(2) {
        for x in (0..width as i32).step_by(2) {
            if matches!(toolbar.hit([x as f32, y as f32]), Some(Tool::Settings)) {
                at = Some((x, y));
                break 'find;
            }
        }
    }
    let (x, y) = at.expect("the toolbar has a Settings control");
    app.pointer = (f64::from(x), f64::from(y));
    app.left_press();
    assert!(app.settings_open());
}

#[test]
fn secondary_text_reads_at_four_and_a_half_to_one_on_every_palette() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    for (mode, light, dark) in [
        ("light", "default", "graphite"),
        ("light", "sand", "graphite"),
        ("dark", "default", "graphite"),
        ("dark", "default", "aurora"),
    ] {
        for (k, v) in [
            ("ui.appearance", mode),
            ("ui.light_palette", light),
            ("ui.dark_palette", dark),
        ] {
            app.call("settings.set", json!({"key": k, "value": v}));
        }
        app.settings();
        let c = app.chrome_colors();
        let name = format!("{mode}/{light}/{dark}");
        let caption = super::draw::caption_color(&c);
        assert!(
            super::draw::contrast(caption, c.surface) >= 4.5,
            "caption {name}"
        );
        let (fill, ink) = super::draw::badge_colors(&c);
        assert!(super::draw::contrast(ink, fill) >= 4.5, "badge {name}");
        let reset = super::draw::readable(c.accent, c.surface, c.text);
        assert!(
            super::draw::contrast(reset, c.surface) >= 4.5,
            "reset {name}"
        );
    }
}

#[test]
fn consent_text_and_notices_are_in_the_accessibility_tree() {
    let mut app = open();
    goto(&mut app, "Privacy & recording");
    // The warning is the description of its switch.
    let (hits, _) = app.settings_tree();
    let switch = hits
        .iter()
        .find(|h| h.label == "Screen history")
        .expect("switch");
    assert!(switch.description.contains("If you turn it on"));
    // With the card open the warning is spoken with Turn on, and the covered control stays.
    app.settings_activate(Target::Toggle("timeline.snapshots".into()));
    let (hits, notes) = app.settings_tree();
    let accept = hits.iter().find(|h| h.label == "Turn on").unwrap();
    assert!(accept.description.contains("secret"));
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("Turn on Screen history?"))
    );
    app.settings_activate(Target::ConsentCancel);
    // A dropdown keeps its control in the tree and lists its options as options.
    app.settings_activate(Target::Select("timeline.max_age_mins".into()));
    let (hits, _) = app.settings_tree();
    assert!(hits.iter().any(|h| h.kind == HitKind::Combo));
    assert!(hits.iter().filter(|h| h.kind == HitKind::Option).count() >= 3);
    // An error notice is exposed as text.
    app.settings_sheet.as_mut().unwrap().popup = None;
    app.settings_sheet.as_mut().unwrap().notice = Some("Could not change X: nope".into());
    assert!(app.settings_tree().1.iter().any(|n| n.contains("nope")));
}

#[test]
fn portable_settings_are_written_to_the_config_file() {
    let dir = crate::test_support::root().join(format!("sheet-cfg-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.toml");
    // The config path is process-wide, so the real check runs in a child test process.
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "app::settings_sheet::tests::config_write_child",
            "--nocapture",
        ])
        .env("SEYAL_CONFIG", &file)
        .env("SEYAL_SHEET_CHILD", "1")
        .status()
        .unwrap();
    assert!(status.success(), "the child run passed");
    let text = std::fs::read_to_string(&file).expect("the config file was written");
    assert!(
        text.contains("pane_signals") && text.contains("full"),
        "{text}"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn config_write_child() {
    if std::env::var_os("SEYAL_SHEET_CHILD").is_none() {
        return;
    }
    let mut app = App::with_runtime(None, Runtime::new());
    app.animations = false;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    assert!(!app.snapshot_mode && app.saves_portable_preferences("settings.set"));
    goto(&mut app, "Agents & attention");
    app.settings_activate(Target::Option("ui.pane_signals".into(), 2));
    assert_eq!(value(&app, "ui.pane_signals"), "full");
}

#[test]
fn moving_the_pointer_asks_for_a_frame_only_when_the_hovered_control_changes() {
    let mut app = open();
    let hits = app.settings_hits();
    let a = hits
        .iter()
        .find(|h| matches!(h.target, Target::Section(1)))
        .unwrap();
    let at = |app: &mut App, x: f32, y: f32| {
        app.force_dirty = false;
        app.cursor_moved(winit::dpi::PhysicalPosition::new(
            f64::from(x),
            f64::from(y),
        ));
        app.force_dirty
    };
    let (x, y) = (a.rect[0] + 5.0, a.rect[1] + 5.0);
    assert!(at(&mut app, x, y), "entering a control redraws");
    assert!(!at(&mut app, x + 3.0, y + 2.0), "moving inside it does not");
    assert!(at(&mut app, 2.0, 2.0), "leaving it does");
}
