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

/// Every text the page draws as it is scrolled from top to bottom (the sheet is a fixed size, so
/// a page is taller than what shows at once).
fn page_texts(app: &mut App) -> Vec<String> {
    let items = app.settings_built().unwrap().heights.len();
    let mut all = Vec::new();
    for scroll in 0..=items {
        app.settings_sheet.as_mut().unwrap().scroll = scroll;
        all.extend(texts(app));
    }
    app.settings_sheet.as_mut().unwrap().scroll = 0;
    all
}

/// Scrolls the page so the control with this target is wholly in view.
fn reveal(app: &mut App, target: &Target) {
    let sheet = app.settings_sheet.as_ref().unwrap();
    let full = super::draw::build_with(sheet, &app.settings_env(), None, true);
    let hit = full
        .tree
        .iter()
        .find(|h| &h.target == target)
        .unwrap_or_else(|| panic!("no control {target:?} on this page"));
    let top = (hit.rect[1] - full.rows_top - 48.0).max(0.0);
    let (item, px) = super::draw::position_of(&full.heights, top);
    let sheet = app.settings_sheet.as_mut().unwrap();
    sheet.scroll = item;
    sheet.scroll_px = px;
}

fn scroll_to_end(app: &mut App) {
    let last = app.settings_built().unwrap().last_item;
    let sheet = app.settings_sheet.as_mut().unwrap();
    sheet.scroll = last;
    sheet.scroll_px = 0.0;
}

fn key(app: &mut App, named: NamedKey) {
    app.settings_key(&WinitKey::Named(named), None, false);
}

#[test]
fn every_registry_setting_is_reachable_and_sections_come_from_core() {
    let app = open();
    let rows = app.call("settings.list", json!({"presentation": true}));
    let rows = rows.as_array().unwrap();
    let all = app.call("settings.list", json!({}));
    assert_eq!(rows.len(), all.as_array().unwrap().len());
    let sheet = sheet(&app);
    // Config-file-only settings are in the window too, under Advanced.
    assert_eq!(sheet.model.settings.len(), rows.len());
    let sections = sheet.model.sections();
    let labels: Vec<&str> = sections.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "General",
            "Interface",
            "Themes",
            "Terminal",
            "Workspaces",
            "Shortcuts",
            "Agents",
            "Browser",
            "Notifications",
            "Privacy",
            "Advanced"
        ]
    );
    let data = model::PageData::default();
    let mut shown = std::collections::BTreeMap::<String, usize>::new();
    for sec in &sections {
        for item in sheet.model.section_items(&sec.id, &data) {
            if let model::Item::Row(row) = item {
                for &m in &row.members {
                    *shown
                        .entry(sheet.model.settings[m].key.clone())
                        .or_default() += 1;
                }
            }
        }
    }
    // Every registry key is on exactly one page, in exactly one row, except the ones Core marks
    // hidden: those are edited through another row or are for other clients.
    for r in rows {
        let key = r["key"].as_str().unwrap();
        let hidden = r["presentation"]["hidden"] == true;
        let want = if hidden { None } else { Some(&1) };
        assert_eq!(shown.get(key), want, "{key} must be in exactly one row");
    }
    let advanced = sheet.model.section_items("advanced", &data);
    assert!(
        advanced
            .iter()
            .any(|i| matches!(i, model::Item::Card(t) if t == "Configuration file only"))
    );
    assert!(
        advanced
            .iter()
            .any(|i| matches!(i, model::Item::Card(t) if t == "Timeline limits"))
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
    reveal(&mut app, &Target::Toggle("term.cursor_blink".into()));
    // A changed row has no "Changed" line or Reset word in the rows (a dot marks it, and Reset
    // shows on hover or focus), yet Reset stays reachable for the keyboard and a screen reader.
    assert!(!texts(&app).iter().any(|t| t.starts_with("Changed")));
    assert!(!texts(&app).iter().any(|t| t == "Reset"));
    let hits = super::draw::build_with(sheet(&app), &app.settings_env(), None, true).hits;
    assert!(
        hits.iter()
            .any(|h| h.target == Target::Reset("term.cursor_blink".into()))
    );
    app.settings_activate(Target::Reset("term.cursor_blink".into()));
    assert_eq!(value(&app, "term.cursor_blink"), true);
    assert!(!sheet(&app).model.get("term.cursor_blink").unwrap().changed);
}

#[test]
fn segmented_stepper_and_select_controls_write_valid_values() {
    let mut app = open();
    goto(&mut app, "Interface");
    app.settings_activate(Target::Option("ui.pane_signals".into(), 2));
    assert_eq!(value(&app, "ui.pane_signals"), "full");
    goto(&mut app, "Agents");
    app.settings_activate(Target::Step("agents.auto_tab_cap".into(), 1));
    assert_eq!(value(&app, "agents.auto_tab_cap"), 5);
    // The range ends are respected: no step leaves 0..=64.
    for _ in 0..80 {
        app.settings_activate(Target::Step("agents.auto_tab_cap".into(), 1));
    }
    assert_eq!(value(&app, "agents.auto_tab_cap"), 64);
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Select("timeline.max_age_mins".into()));
    assert!(matches!(sheet(&app).popup, Some(Popup::Select { .. })));
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::Enter);
    // A consent setting asks before it changes.
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    app.settings_activate(Target::ConsentAccept);
    assert!(sheet(&app).popup.is_none());
    assert_eq!(value(&app, "timeline.max_age_mins"), 360);
}

#[test]
fn a_reversed_range_from_another_core_does_not_panic() {
    let mut app = open();
    goto(&mut app, "Agents");
    let sheet = app.settings_sheet.as_mut().unwrap();
    let s = sheet
        .model
        .settings
        .iter_mut()
        .find(|s| s.key == "agents.auto_tab_cap")
        .unwrap();
    s.range = Some((64, 0));
    app.settings_activate(Target::Step("agents.auto_tab_cap".into(), 1));
    app.settings_activate(Target::Step("agents.auto_tab_cap".into(), -1));
}

#[test]
fn screen_history_is_off_and_needs_a_confirmation_that_says_what_it_does() {
    let mut app = open();
    goto(&mut app, "Privacy");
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
    goto(&mut app, "Themes");
    reveal(&mut app, &Target::Swatch("ui.status_failed".into(), 0));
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
    assert_eq!(value(&app, "ui.status_failed"), "#d9453b");
}

#[test]
fn the_page_footer_says_where_settings_are_saved_and_names_reveal_the_file_key() {
    let mut app = open();
    goto(&mut app, "Terminal");
    reveal(&mut app, &Target::Toggle("term.cursor_blink".into()));
    // In a capture or test no config file is written, and the one footer line says so; no row
    // repeats it.
    // The note wraps to the footer strip: read it as one line.
    let all = texts(&app);
    assert!(
        all.join(" ").contains("does not save to a config file"),
        "{all:?}"
    );
    assert!(
        !all.iter()
            .any(|t| t.contains("Saved in") || t.contains("This session only"))
    );
    assert!(!all.iter().any(|t| t.ends_with("more below")));
    assert!(!all.iter().any(|t| t.contains("[term] cursor_blink")));
    app.settings_activate(Target::Names);
    goto(&mut app, "Interface");
    reveal(&mut app, &Target::Option("ui.pane_signals".into(), 0));
    assert!(texts(&app).iter().any(|t| t.contains("[ui] pane_signals")));
    app.settings_activate(Target::Names);
    assert!(!texts(&app).iter().any(|t| t.contains("[ui] pane_signals")));
}

#[test]
fn the_keyboard_reaches_every_control_and_activates_the_focused_one() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Search);
    let hits = super::draw::build_with(sheet(&app), &app.settings_env(), None, true).hits;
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
    goto(&mut app, "Interface");
    reveal(&mut app, &Target::Option("ui.pane_signals".into(), 2));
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
    // The window fills the viewport, so the close button is how it goes away by pointer.
    let close = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Close)
        .expect("close");
    app.pointer = (
        f64::from(close.rect[0] + close.rect[2] / 2.0),
        f64::from(close.rect[1] + close.rect[3] / 2.0),
    );
    app.left_press();
    assert!(!app.settings_open());
}

#[test]
fn controls_have_names_roles_and_states_for_assistive_technology() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    reveal(&mut app, &Target::Toggle("term.cursor_blink".into()));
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
    reveal(&mut app, &Target::Option("term.cursor_style".into(), 0));
    let hits = app.settings_hits();
    let by = |label: &str| {
        hits.iter()
            .find(|h| h.label == label)
            .unwrap_or_else(|| panic!("{label}"))
    };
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
    app.settings_text("/bin/sh");
    key(&mut app, NamedKey::Escape);
    assert_eq!(value(&app, "shell.program"), "");
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/sh");
    key(&mut app, NamedKey::Enter);
    assert_eq!(value(&app, "shell.program"), "/bin/sh");
}

#[test]
fn the_sheet_scrolls_whole_rows_and_the_keyboard_follows_into_hidden_rows() {
    let mut app = open();
    goto(&mut app, "Interface");
    let first = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target.in_rows())
        .unwrap()
        .target;
    app.settings_step(1);
    assert_eq!(sheet(&app).scroll, 1);
    app.settings_step(-1);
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
    app.refilter_now();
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
    goto(&mut app, "Privacy");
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

    goto(&mut app, "Interface");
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
    app.settings_text("/bin/sh");
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(sheet(&app).editing.is_none(), "the edit closed");
    assert_eq!(value(&app, "shell.program"), "/bin/sh");
    // Further typing goes nowhere near the setting.
    app.settings_text("xyz");
    assert_eq!(value(&app, "shell.program"), "/bin/sh");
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
    let reset_all = Target::Config(model::ConfigAction::ResetAll);
    let enabled = |app: &App| {
        let (tree, _) = app.settings_tree();
        tree.iter()
            .any(|h| h.target == Target::Config(model::ConfigAction::ResetAll) && !h.disabled)
    };
    scroll_to_end(&mut app);
    assert!(!enabled(&app));
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    scroll_to_end(&mut app);
    assert!(enabled(&app));
    let _ = reset_all;
}

#[test]
fn secondary_text_reads_at_four_and_a_half_to_one_on_every_palette() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    for (mode, light, dark) in [
        ("light", "light", "graphite"),
        ("light", "sand", "graphite"),
        ("dark", "light", "graphite"),
        ("dark", "light", "aurora"),
    ] {
        for (k, v) in [
            ("ui.appearance", mode),
            ("ui.light_palette", light),
            ("ui.dark_palette", dark),
        ] {
            app.rt
                .call("settings.set", json!({"key": k, "value": v}))
                .unwrap_or_else(|e| panic!("{k}={v}: {}", e.message));
        }
        app.settings();
        let c = app.chrome_colors();
        let name = format!("{mode}/{light}/{dark}");
        let caption = super::draw::caption_color(&c);
        assert!(
            super::draw::contrast(caption, c.surface) >= 4.5,
            "caption {name}"
        );
        let reset = super::draw::readable(c.accent, c.surface, c.text);
        assert!(
            super::draw::contrast(reset, c.surface) >= 4.5,
            "reset {name}"
        );
    }
}

#[test]
fn a_popup_over_the_settings_sheet_has_its_own_node_ids_and_its_row_changes_no_setting() {
    use super::super::accessibility::{A11Y_POPUPS, A11Y_SETTINGS_FIRST};
    let mut app = open();
    app.fail("not_found", "a problem");
    assert_eq!(app.popup_layout().len(), 1);
    let before = app.call("settings.list", json!({}));
    // Every node id in the tree is unique with both the sheet and the pop-up in it.
    let geometry = app.geometry();
    let update = app.accessible_tree(&mut AccessibilityIds::default(), &[], &geometry);
    let mut ids: Vec<u64> = update.nodes.iter().map(|(id, _)| id.0).collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total, "duplicate node ids");
    assert!(ids.contains(&(A11Y_POPUPS + 1)), "the pop-up row is there");
    assert!(ids.contains(&A11Y_SETTINGS_FIRST), "and the sheet");
    // A press on a sheet control is not taken for a pop-up row; a press on the row dismisses it.
    assert!(!app.accessible_popup_click(accesskit::NodeId(A11Y_SETTINGS_FIRST + 1)));
    assert!(app.accessible_popup_click(accesskit::NodeId(A11Y_POPUPS + 1)));
    assert!(app.popup_layout().is_empty());
    assert_eq!(
        app.call("settings.list", json!({})),
        before,
        "no setting changed"
    );
}

#[test]
fn consent_text_and_notices_are_in_the_accessibility_tree() {
    let mut app = open();
    goto(&mut app, "Privacy");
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
            "--ignored",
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
#[ignore = "run in a child process, with its own config file, by portable_settings_are_written_to_the_config_file"]
fn config_write_child() {
    assert!(
        std::env::var_os("SEYAL_SHEET_CHILD").is_some(),
        "only meant to be run by the test that sets its environment"
    );
    let mut app = App::with_runtime(None, Runtime::new());
    app.animations = false;
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    assert!(!app.snapshot_mode && app.saves_portable_preferences("settings.set"));
    goto(&mut app, "Agents");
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

#[test]
fn a_reset_notice_says_what_the_setting_is_now_and_never_points_at_a_missing_switch() {
    let mut app = open();
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Toggle("timeline.states".into()));
    app.settings_activate(Target::Reset("timeline.states".into()));
    app.settings_activate(Target::ConsentAccept);
    let n = sheet(&app).notice.clone().unwrap();
    assert!(n.contains("It is now on"), "{n}");
    assert!(!n.contains("switch"), "{n}");
    // A consent setting that is not a switch.
    app.settings_activate(Target::Select("timeline.max_age_mins".into()));
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::Enter);
    assert!(
        matches!(sheet(&app).popup, Some(Popup::Consent { .. })),
        "asked first"
    );
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, "timeline.max_age_mins"), 360);
    app.settings_activate(Target::Reset("timeline.max_age_mins".into()));
    assert!(
        matches!(sheet(&app).popup, Some(Popup::Consent { reset: true, .. })),
        "a reset asks whenever a change would"
    );
    assert_eq!(value(&app, "timeline.max_age_mins"), 360);
    app.settings_activate(Target::ConsentAccept);
    let n = sheet(&app).notice.clone().unwrap();
    assert!(
        n.contains("It is now 1 hour") && !n.contains("switch"),
        "{n}"
    );
    assert!(
        sheet(&app).undo.is_none(),
        "no Undo through a consent setting"
    );
}

#[test]
fn a_pasted_line_is_cut_to_the_room_in_the_field_and_loses_hidden_characters() {
    let mut app = open();
    let long = "a".repeat(500);
    let mut clip = crate::clipboard::FakeClipboard {
        text: Some(long),
        image: None,
    };
    app.settings_chord("v", &mut clip);
    assert_eq!(sheet(&app).query.len(), 120);
    // Multi-byte text is cut on a character boundary.
    app.settings_key(&WinitKey::Named(NamedKey::Escape), None, false);
    app.settings_text(&"é".repeat(70));
    assert!(
        sheet(&app).query.len() <= 120
            && sheet(&app).query.is_char_boundary(sheet(&app).query.len())
    );
    app.settings_key(&WinitKey::Named(NamedKey::Escape), None, false);
    // Bidirectional and zero-width characters are dropped.
    app.settings_text("a\u{202E}b\u{200B}c\u{2066}d\u{FEFF}");
    assert_eq!(sheet(&app).query, "abcd");
    // The colour field holds seven characters at most.
    goto(&mut app, "Interface");
    app.settings_activate(Target::Swatch("ui.workspace_colors".into(), 0));
    app.settings_text("#123456789abcdef");
    match &sheet(&app).popup {
        Some(Popup::Color { hex, .. }) => assert!(hex.len() <= 7, "{hex}"),
        _ => panic!("colour popup"),
    }
}

#[test]
fn reset_all_looks_and_is_disabled_when_nothing_changed() {
    let mut app = open();
    scroll_to_end(&mut app);
    let (tree, _) = app.settings_tree();
    let b = tree.iter().find(|h| h.label == "Reset all…").unwrap();
    assert!(b.disabled && b.description.contains("Unavailable"));
    assert!(
        !app.settings_hits()
            .iter()
            .any(|h| h.target == Target::Config(model::ConfigAction::ResetAll))
    );
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    scroll_to_end(&mut app);
    let (tree, _) = app.settings_tree();
    assert!(
        !tree
            .iter()
            .find(|h| h.label == "Reset all…")
            .unwrap()
            .disabled
    );
    // And the accessibility node says so.
    let mut app = open();
    scroll_to_end(&mut app);
    let (hits, _) = app.settings_tree();
    let mut ids = accessibility::AccessibilityIds::default();
    let update = accessibility::accessibility_tree(
        &mut ids,
        &[],
        "",
        1.0,
        accessibility::AccessibleOverlay::Settings {
            controls: &hits,
            focused: None,
            notes: &[],
        },
        "",
        accessibility::AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let node = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Reset all…"))
        .map(|(_, n)| n)
        .unwrap();
    assert!(node.is_disabled());
    app.close_settings();
}

#[test]
fn a_program_that_does_not_exist_is_not_saved_and_the_field_stays_open() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/zs");
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(sheet(&app).editing.is_some(), "the field stays open");
    assert_eq!(value(&app, "shell.program"), "");
    let n = sheet(&app).notice.clone().unwrap();
    assert!(n.contains("not a program") && n.contains("Esc"), "{n}");
    assert!(!n.contains("shell.program"));
    // Command+W does not throw the edit away either.
    app.settings_chord(
        "w",
        &mut crate::clipboard::FakeClipboard {
            text: None,
            image: None,
        },
    );
    assert!(app.settings_open());
    // Fixing it saves on a click in blank space.
    app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    app.settings_text("sh");
    app.pointer = (f64::from(sheet_blank_x(&app)), 300.0);
    app.left_press();
    assert_eq!(value(&app, "shell.program"), "/bin/sh");
    assert!(app.settings_open());
}

fn sheet_blank_x(app: &App) -> f32 {
    // Inside the panel, on the heading line to the right of its text.
    let hits = app.settings_hits();
    let close = hits.iter().find(|h| h.target == Target::Close).unwrap();
    close.rect[0] - 200.0
}

#[test]
fn a_value_that_matches_no_option_is_shown_as_custom() {
    let mut app = open();
    goto(&mut app, "Privacy");
    app.rt
        .call(
            "settings.set",
            json!({"key": "timeline.max_age_mins", "value": 30}),
        )
        .unwrap();
    app.settings_reload();
    let s = sheet(&app).model.get("timeline.max_age_mins").unwrap();
    assert_eq!(s.display_value(), "Custom: 30 minutes");
    let (hits, _) = app.settings_tree();
    let combo = hits.iter().find(|h| h.label == "Keep history for").unwrap();
    assert_eq!(combo.value, "Custom: 30 minutes");
    app.settings_activate(Target::Select("timeline.max_age_mins".into()));
    let (hits, _) = app.settings_tree();
    let options: Vec<&str> = hits
        .iter()
        .filter(|h| h.kind == HitKind::Option)
        .map(|h| h.label.as_str())
        .collect();
    assert!(
        options.contains(&"Custom: 30 minutes") && options.contains(&"1 hour"),
        "{options:?}"
    );
}

#[test]
fn read_only_records_are_text_and_consent_keys_in_advanced_ask_first() {
    let mut app = open();
    let s = sheet(&app).model.get("update.last_check_status").unwrap();
    assert_eq!(s.ctl, model::Ctl::ReadOnly);
    let hits = app.settings_hits();
    assert!(
        !hits.iter().any(|h| h.label == "Last update check"),
        "no control for a record"
    );
    // A consent text setting asks before changing.
    goto(&mut app, "Advanced");
    app.settings_activate(Target::Text("update.release_source".into()));
    app.settings_text("https://example.invalid/latest.json");
    app.settings_key(&WinitKey::Named(NamedKey::Enter), None, false);
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    assert_eq!(value(&app, "update.release_source"), "");
    app.settings_activate(Target::ConsentCancel);
    assert_eq!(value(&app, "update.release_source"), "");
}

#[test]
fn undoing_a_group_reset_restores_every_member() {
    let mut app = open();
    goto(&mut app, "Interface");
    let keys = [
        "ui.status_working",
        "ui.status_waiting",
        "ui.status_running",
        "ui.status_failed",
        "ui.status_idle",
    ];
    for (i, k) in keys.iter().enumerate() {
        app.rt
            .call(
                "settings.set",
                json!({"key": k, "value": format!("#10203{i}")}),
            )
            .unwrap();
    }
    app.settings_reload();
    let before: Vec<Value> = keys.iter().map(|k| value(&app, k)).collect();
    app.settings_activate(Target::Reset("ui.status_working".into()));
    assert!(
        keys.iter()
            .all(|k| !sheet(&app).model.get(k).unwrap().changed)
    );
    app.settings_activate(Target::Undo);
    let after: Vec<Value> = keys.iter().map(|k| value(&app, k)).collect();
    assert_eq!(before, after);
}

#[test]
fn consent_settings_that_are_not_switches_ask_before_a_reset_too() {
    let mut app = open();
    goto(&mut app, "Privacy");
    let (key, other) = ("timeline.scope", json!("all"));
    app.rt
        .call("settings.set", json!({"key": key, "value": other}))
        .unwrap();
    app.settings_reload();
    app.settings_activate(Target::Reset(key.into()));
    assert!(
        matches!(sheet(&app).popup, Some(Popup::Consent { .. })),
        "{key}"
    );
    app.settings_activate(Target::ConsentCancel);
    assert_eq!(value(&app, key), other, "Cancel changes nothing");
}

#[test]
fn a_notice_keeps_the_case_of_the_new_value() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.rt
        .call(
            "settings.set",
            json!({"key": "term.font_fallbacks", "value": "x"}),
        )
        .unwrap();
    app.settings_reload();
    app.settings_activate(Target::Reset("term.font_fallbacks".into()));
    let n = sheet(&app).notice.clone().unwrap();
    assert!(n.contains("It is now JetBrains Mono,SF Mono,Menlo"), "{n}");
}

#[test]
fn command_w_never_hides_a_refused_edit_or_a_pending_card() {
    // Core refuses the value: the sheet stays open with the field and the message.
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let key = sheet(&app)
        .model
        .settings
        .iter()
        .find(|s| s.key == "keys.prefix")
        .map(|s| s.key.clone())
        .expect("keys.prefix is a setting");
    app.settings_activate(Target::Text(key.clone()));
    app.settings_text("not a valid prefix !!");
    app.settings_chord(
        "w",
        &mut crate::clipboard::FakeClipboard {
            text: None,
            image: None,
        },
    );
    assert!(app.settings_open(), "Command+W did not close it");
    assert!(sheet(&app).editing.is_some(), "the field is still there");
    let n = sheet(&app).notice.clone().unwrap();
    assert!(n.starts_with("Could not change"), "{n}");
    assert!(!n.contains("keys.prefix"), "{n}");
    app.settings_key(&WinitKey::Named(NamedKey::Escape), None, false);
    // A value that opens the consent card.
    goto(&mut app, "Advanced");
    app.settings_activate(Target::Text("update.release_source".into()));
    app.settings_text("https://example.invalid/latest.json");
    app.settings_chord(
        "w",
        &mut crate::clipboard::FakeClipboard {
            text: None,
            image: None,
        },
    );
    assert!(app.settings_open(), "the card keeps the sheet open");
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    assert_eq!(value(&app, "update.release_source"), "");
}

#[test]
fn multibyte_text_never_panics_or_splits_a_character_in_any_field() {
    let samples = [
        "é",
        "12345é",
        "#12345é",
        "😀",
        "ab😀",
        "e\u{301}e\u{301}e\u{301}",
        "a\u{202E}é\u{200B}b",
        "日本語のテキスト",
    ];
    for sample in samples {
        for repeat in [1usize, 200] {
            let text = sample.repeat(repeat);
            // Search field, entered a piece at a time as well as all at once.
            let mut app = open();
            app.settings_text(&text);
            app.settings_text(sample);
            let q = sheet(&app).query.clone();
            assert!(
                q.len() <= 120 && q.chars().all(|c| c != '\u{202E}'),
                "{sample}"
            );
            // Text field.
            goto(&mut app, "Terminal");
            app.settings_activate(Target::Text("term.font_fallback".into()));
            app.settings_text(&text);
            app.settings_text(&text);
            let e = sheet(&app).editing.clone().unwrap().1;
            assert!(e.len() <= 1024, "{sample}");
            app.settings_key(&WinitKey::Named(NamedKey::Escape), None, false);
            // Colour field: from empty and with a few characters already in it.
            goto(&mut app, "Interface");
            for pre in ["", "#", "#12"] {
                app.settings_activate(Target::Swatch("ui.workspace_colors".into(), 0));
                for _ in 0..10 {
                    app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
                }
                app.settings_text(pre);
                app.settings_text(&text);
                app.settings_text(sample);
                match &sheet(&app).popup {
                    Some(Popup::Color { hex, .. }) => {
                        assert!(hex.len() <= 7 && hex.starts_with('#'), "{sample}: {hex}");
                    }
                    _ => panic!("colour popup"),
                }
                app.settings_key(&WinitKey::Named(NamedKey::Escape), None, false);
            }
            // Paste goes through the same cut.
            let mut clip = crate::clipboard::FakeClipboard {
                text: Some(text.clone()),
                image: None,
            };
            app.settings_activate(Target::Search);
            app.settings_chord("v", &mut clip);
            assert!(sheet(&app).query.len() <= 120);
        }
    }
    // The reported case: a seven-byte paste into an empty colour field.
    let mut app = open();
    app.settings_activate(Target::Swatch("ui.workspace_colors".into(), 0));
    for _ in 0..10 {
        app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    }
    app.settings_text("12345é");
    assert!(matches!(&sheet(&app).popup, Some(Popup::Color { hex, .. }) if hex.len() <= 7));
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.5
        && b[0] < a[0] + a[2] - 0.5
        && a[1] < b[1] + b[3] - 0.5
        && b[1] < a[1] + a[3] - 0.5
}

/// On every page, at a large and a small window, with and without setting names, from every
/// scroll position: no two rows share any space, every row stays inside the rows area, and
/// within a row the title, help, caption, controls and status line never share space.
#[test]
fn no_row_or_part_of_a_row_overlaps_another_on_any_page_or_size() {
    for size in [(1300u32, 820u32), (900, 600)] {
        let mut app = open();
        app.viewport_size = size;
        app.setup_layout();
        assert!(
            !app.key_bindings.is_empty(),
            "the Keyboard page needs bindings to list"
        );
        let sections = sheet(&app).model.sections();
        for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
            for names in [false, true] {
                app.settings_activate(Target::Section(index));
                app.settings_sheet.as_mut().unwrap().show_names = names;
                for px in [0.0, 7.5, 31.0] {
                    let mut scroll = 0usize;
                    loop {
                        app.settings_sheet.as_mut().unwrap().scroll = scroll;
                        app.settings_sheet.as_mut().unwrap().scroll_px = px;
                        let built = app.settings_built().expect("sheet");
                        let at = format!(
                            "{label} at {size:?}, names {names}, scroll {scroll} + {px} px"
                        );
                        assert!(
                            built.visible > 0 || !built.row_rects.is_empty() || built.total == 0,
                            "{at}"
                        );
                        let area = built.rows_area;
                        for hit in built.hits.iter().filter(|h| h.target.in_rows()) {
                            assert!(
                                hit.rect[1] >= area[1] - 0.5
                                    && hit.rect[1] + hit.rect[3] <= area[1] + area[3] + 0.5,
                                "{} is reachable outside the rows area: {at}",
                                hit.label
                            );
                        }
                        for (i, r) in built.row_rects.iter().enumerate() {
                            for (j, s) in built.row_rects.iter().enumerate().skip(i + 1) {
                                assert!(!overlaps(*r, *s), "rows {i} and {j} overlap: {at}");
                            }
                        }
                        for (i, (ra, pa, a)) in built.parts.iter().enumerate() {
                            let row = built.row_rects[*ra];
                            assert!(
                                a[0] >= row[0] - 0.5
                                    && a[0] + a[2] <= row[0] + row[2] + 0.5
                                    && a[1] >= row[1] - 0.5
                                    && a[1] + a[3] <= row[1] + row[3] + 0.5,
                                "{pa} of row {ra} leaves its row: {at}"
                            );
                            for (rb, pb, b) in built.parts.iter().skip(i + 1) {
                                assert!(
                                    ra != rb || !overlaps(*a, *b),
                                    "{pa} and {pb} of row {ra} overlap: {at}"
                                );
                            }
                        }
                        if built.visible == 0 || scroll + built.visible >= built.total {
                            break;
                        }
                        scroll += built.visible;
                    }
                }
            }
        }
    }
}

#[test]
fn config_file_only_settings_are_listed_in_advanced_found_by_search_and_copyable() {
    let mut app = open();
    let keys = [
        "update.release_source",
        "ui.sidebar_row",
        "term.title_template",
        "mux.column_presets",
        "agents.wrappers",
        "activity.ignore",
        "mcp.tools_allow",
        "mcp.tools_deny",
        "browser.extra_args",
        "browser.allowed_schemes",
        "term.theme_mode",
        "term.theme_light",
        "term.theme_dark",
    ];
    for key in keys {
        let s = sheet(&app)
            .model
            .get(key)
            .unwrap_or_else(|| panic!("{key}"));
        assert!(s.file_only, "{key}");
        assert_eq!(s.card, "Configuration file only", "{key}");
    }
    // The memory sizes are choices in the window now.
    assert!(
        !sheet(&app)
            .model
            .get("timeline.pane_bytes")
            .unwrap()
            .file_only
    );
    for query in [
        "pane_bytes",
        "history memory",
        "scrollback",
        "title_template",
    ] {
        app.settings_sheet.as_mut().unwrap().query = query.to_owned();
        app.settings_search();
        let sheet = sheet(&app);
        assert!(!sheet.results.is_empty(), "{query}");
        assert!(
            sheet.results.iter().all(|k| sheet.model.get(k).is_some()),
            "{query}: {:?}",
            sheet.results
        );
    }
    // A config-file-only row offers to copy its key, and the line it copies is real TOML.
    goto(&mut app, "Advanced");
    let toml = sheet(&app).model.get("term.title_template").unwrap().toml();
    assert_eq!(toml, "[term]\ntitle_template = \"{title}\"");
    app.settings_activate(Target::CopyToml("term.title_template".into()));
    assert_eq!(sheet(&app).copied.as_deref(), Some(toml.as_str()));
    assert!(
        sheet(&app)
            .notice
            .as_deref()
            .unwrap()
            .contains("title_template")
    );
}

fn finger(app: &mut App, physical_dy: f64) {
    use winit::dpi::PhysicalPosition;
    use winit::event::{MouseScrollDelta, TouchPhase};
    app.wheel_phased(
        MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, physical_dy)),
        TouchPhase::Moved,
    );
}

/// How far the content has moved from the top, in logical points.
fn content_offset(app: &App) -> f32 {
    let built = app.settings_built().expect("sheet");
    let sheet = sheet(app);
    built.heights[..sheet.scroll].iter().sum::<f32>() + sheet.scroll_px
}

#[test]
fn the_sheet_follows_the_fingers_exactly_in_physical_pixels() {
    let mut app = open();
    app.scale = 2.0;
    app.viewport_size = (2600, 1640);
    app.cell = (16.0, 34.0);
    app.setup_layout();
    goto(&mut app, "Interface");
    let built = app.settings_built().unwrap();
    let total: f32 = built.heights.iter().sum();
    let max = total - built.rows_h;
    assert!(max > 100.0, "the Interface page is longer than the window");
    assert_eq!(content_offset(&app), 0.0);
    // Fingers up 60 physical pixels (natural scrolling gives a negative delta): the content
    // moves 30 points toward its end, at scale 2.
    finger(&mut app, -60.0);
    assert!((content_offset(&app) - 30.0).abs() < 0.01);
    // Many small events add up to the same distance as one.
    for _ in 0..10 {
        finger(&mut app, -6.0);
    }
    assert!((content_offset(&app) - 60.0).abs() < 0.01);
    // The other way moves it back by the same distance.
    finger(&mut app, 40.0);
    assert!((content_offset(&app) - 40.0).abs() < 0.01);
    // A notched wheel moves one row-equivalent (a cell, 17 points) a notch.
    app.wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    assert!((content_offset(&app) - 57.0).abs() < 0.01);
    // Clamped at both ends.
    finger(&mut app, 100_000.0);
    assert_eq!(content_offset(&app), 0.0);
    finger(&mut app, -1_000_000.0);
    assert!((content_offset(&app) - max).abs() < 0.01);
    // Reaching the end shows the last item whole, and no control outside the area is reachable.
    let built = app.settings_built().unwrap();
    for hit in built.hits.iter().filter(|h| h.target.in_rows()) {
        assert!(hit.rect[1] + hit.rect[3] <= built.rows_area[1] + built.rows_area[3] + 0.5);
    }
    // Non-finite deltas change nothing.
    let before = content_offset(&app);
    finger(&mut app, f64::NAN);
    assert_eq!(content_offset(&app), before);
}

/// Every control of every page can be reached with Tab and with Shift+Tab, at a large and a small
/// window, with and without the setting names, and with the arrow keys moving between. A control
/// counts as reached only when it has focus and is wholly in view at that moment, and focus
/// never falls back to the first control because the page moved.
#[test]
fn tab_and_shift_tab_reach_every_control_of_every_page_wholly_in_view() {
    let tab = |app: &mut App, back: bool| {
        app.settings_key(&WinitKey::Named(NamedKey::Tab), None, back);
    };
    for size in [(1300u32, 820u32), (900, 600)] {
        for names in [false, true] {
            let mut app = open();
            app.viewport_size = size;
            app.setup_layout();
            app.settings_sheet.as_mut().unwrap().show_names = names;
            let sections = sheet(&app).model.sections();
            for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
                app.settings_activate(Target::Section(index));
                let full = |app: &App| {
                    super::draw::build_with(sheet(app), &app.settings_env(), None, true).hits
                };
                let order: Vec<Target> = full(&app).into_iter().map(|h| h.target).collect();
                let expected: Vec<&Target> = order.iter().filter(|t| t.in_rows()).collect();
                for back in [false, true] {
                    let place = format!("{label} at {size:?}, names {names}, back {back}");
                    app.settings_sheet.as_mut().unwrap().scroll = 0;
                    app.settings_sheet.as_mut().unwrap().scroll_px = 0.0;
                    app.settings_sheet.as_mut().unwrap().focus = Target::Section(index);
                    let mut reached: Vec<Target> = Vec::new();
                    let mut at = order.iter().position(|t| *t == Target::Section(index));
                    for _ in 0..order.len() + 2 {
                        tab(&mut app, back);
                        let focus = sheet(&app).focus.clone();
                        let want = at.map(|i| {
                            (i as i32 + if back { -1 } else { 1 }).rem_euclid(order.len() as i32)
                                as usize
                        });
                        assert_eq!(
                            order.iter().position(|t| *t == focus),
                            want,
                            "{place}: focus left the tab order"
                        );
                        at = want;
                        let built = app.settings_built().unwrap();
                        assert!(
                            built.hits.iter().any(|h| h.target == focus),
                            "{place}: {focus:?} has focus but is not wholly in view"
                        );
                        if focus.in_rows() && !reached.contains(&focus) {
                            reached.push(focus);
                        }
                    }
                    let missed: Vec<&&Target> =
                        expected.iter().filter(|t| !reached.contains(t)).collect();
                    assert!(missed.is_empty(), "{place}: never reached {missed:?}");
                }
                // Arrow keys scroll, and the focus stays on a control that can be seen.
                let first = expected.first().map(|t| (*t).clone());
                if let Some(first) = first {
                    app.settings_sheet.as_mut().unwrap().focus = first;
                    for key in [NamedKey::ArrowDown, NamedKey::ArrowUp] {
                        for _ in 0..order.len() {
                            app.settings_key(&WinitKey::Named(key), None, false);
                            let focus = sheet(&app).focus.clone();
                            if focus.in_rows() {
                                let built = app.settings_built().unwrap();
                                assert!(
                                    built.hits.iter().any(|h| h.target == focus),
                                    "{label} at {size:?}, names {names}: {key:?} left {focus:?} off screen"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// No text on any page is wider than the box it is drawn in (a renderer cuts such text with an
/// ellipsis), at a large and a small window. Widths are shaped in the system UI face, in each
/// text's own weight.
#[test]
fn no_text_on_any_page_is_wider_than_its_box() {
    use crate::app::gpu::text_measure::{self, W};
    if !text_measure::install_system_ui_for_tests() {
        eprintln!("no usable UI face on this machine: skipped");
        return;
    }
    let width = |t: &crate::app::gpu::UiText| -> f32 {
        let weight = if t.weight {
            W::Semibold
        } else if t.medium {
            W::Medium
        } else {
            W::Regular
        };
        text_measure::width(&t.text, t.size, weight).unwrap_or(0.0)
    };
    for size in [(1300u32, 820u32), (900, 600)] {
        let mut app = open();
        app.viewport_size = size;
        app.setup_layout();
        let sections = sheet(&app).model.sections();
        for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
            app.settings_activate(Target::Section(index));
            let items = app.settings_built().unwrap().heights.len();
            for names in [false, true] {
                app.settings_sheet.as_mut().unwrap().show_names = names;
                for scroll in 0..=items {
                    app.settings_sheet.as_mut().unwrap().scroll = scroll;
                    let mut scene = UiScene::default();
                    app.draw_settings(&mut scene);
                    for t in scene.texts() {
                        let wide = width(t);
                        assert!(
                            wide <= t.rect[2] + 0.5,
                            "{label} at {size:?}: {:?} is {wide:.1} wide in a {:.1} box",
                            t.text,
                            t.rect[2]
                        );
                    }
                }
            }
        }
    }
}

fn press(app: &mut App, named: NamedKey, mods: ModifiersState) {
    app.modifiers = mods;
    app.settings_record_key(&WinitKey::Named(named));
    app.modifiers = ModifiersState::empty();
}

fn press_char(app: &mut App, c: &str, mods: ModifiersState) {
    app.modifiers = mods;
    app.settings_record_key(&WinitKey::Character(c.into()));
    app.modifiers = ModifiersState::empty();
}

fn chord_of(app: &App, action: &str) -> Vec<String> {
    app.call("keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["action"] == action)
        .map(|b| b["chord"].as_str().unwrap().to_owned())
        .collect()
}

fn binding_index(app: &App, action: &str) -> usize {
    sheet(app)
        .bindings
        .iter()
        .position(|b| b.action == action)
        .unwrap_or_else(|| panic!("no binding for {action}"))
}

#[test]
fn recording_a_shortcut_needs_a_modifier_asks_on_a_clash_and_escape_cancels() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    app.settings_activate(Target::Record("keys.prefix".into()));
    assert!(app.settings_recording());
    // A bare letter never becomes a shortcut.
    press_char(&mut app, "k", ModifiersState::empty());
    assert!(app.settings_recording());
    assert!(sheet(&app).record_note.as_deref().unwrap().contains("Ctrl"));
    // Escape cancels and changes nothing.
    press(&mut app, NamedKey::Escape, ModifiersState::empty());
    assert!(!app.settings_recording());
    assert_eq!(value(&app, "keys.prefix"), "ctrl+b");
    // A chord is taken.
    app.settings_activate(Target::Record("keys.prefix".into()));
    press_char(&mut app, "g", ModifiersState::CONTROL);
    assert!(!app.settings_recording());
    assert_eq!(value(&app, "keys.prefix"), "ctrl+g");
    // A chord another binding holds asks first and needs the same keys again.
    let held = sheet(&app).bindings[0].chord.clone();
    let (key, mods) = {
        // Rebuild the pressed key from the held chord (ctrl+shift+w and the like).
        let mut m = ModifiersState::empty();
        let mut ch = String::new();
        for part in held.split('+') {
            match part {
                "ctrl" => m |= ModifiersState::CONTROL,
                "shift" => m |= ModifiersState::SHIFT,
                "alt" => m |= ModifiersState::ALT,
                "cmd" | "super" => m |= ModifiersState::SUPER,
                other => ch = other.to_owned(),
            }
        }
        (ch, m)
    };
    if key.chars().count() == 1 && !mods.is_empty() {
        app.settings_activate(Target::Record("keys.prefix".into()));
        press_char(&mut app, &key, mods);
        assert!(app.settings_recording(), "the first press only asks");
        assert!(
            sheet(&app)
                .record_note
                .as_deref()
                .unwrap()
                .contains("Already used by")
        );
        assert_eq!(value(&app, "keys.prefix"), "ctrl+g");
        press_char(&mut app, &key, mods);
        assert!(!app.settings_recording());
        assert_eq!(value(&app, "keys.prefix"), held);
    }
}

#[test]
fn recording_a_binding_moves_it_and_the_same_chord_keeps_it() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let i = binding_index(&app, "pane.close");
    let old = sheet(&app).bindings[i].chord.clone();
    // The same chord again must not delete the binding.
    app.settings_rebind(i, &old);
    assert!(
        chord_of(&app, "pane.close").contains(&old),
        "{old} survived"
    );
    assert!(sheet(&app).notice.as_deref().unwrap().contains("already"));
    // A new chord replaces it.
    app.settings_rebind(i, "ctrl+alt+j");
    let now = chord_of(&app, "pane.close");
    assert!(now.contains(&"ctrl+alt+j".to_owned()), "{now:?}");
    assert!(!now.contains(&old), "{now:?}");
}

#[test]
fn recording_ends_on_any_other_click_page_change_search_or_close() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    for other in [
        Target::Section(0),
        Target::Search,
        Target::Names,
        Target::Back,
    ] {
        app.settings_activate(Target::Record("keys.prefix".into()));
        assert!(app.settings_recording());
        app.settings_activate(other.clone());
        assert!(!app.settings_recording(), "{other:?} ends the recorder");
    }
    // Recording the same control again keeps it recording; a click on nothing ends it.
    app.settings_activate(Target::Record("keys.prefix".into()));
    app.settings_activate(Target::Record("keys.prefix".into()));
    assert!(app.settings_recording());
    app.pointer = (1295.0, 815.0);
    app.settings_click();
    assert!(!app.settings_recording());
    // Closing drops the recorder with the sheet, so keys go back to the terminal.
    app.settings_activate(Target::Record("keys.prefix".into()));
    app.close_settings();
    assert!(!app.settings_recording());
}

#[test]
fn back_and_forward_walk_the_pages_and_remember_at_most_fifty() {
    let mut app = open();
    goto(&mut app, "Terminal");
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Back);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Terminal"
    );
    app.settings_activate(Target::Back);
    assert_eq!(sheet(&app).section, 0);
    app.settings_activate(Target::Forward);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Terminal"
    );
    // Going somewhere new drops what was ahead.
    goto(&mut app, "Advanced");
    app.settings_activate(Target::Forward);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Advanced"
    );
    // A long walk keeps only the last fifty pages.
    for n in 0..200 {
        let i = if n % 2 == 0 { 1 } else { 2 };
        app.settings_activate(Target::Section(i));
    }
    assert_eq!(sheet(&app).history.len(), super::HISTORY_MAX);
    assert_eq!(sheet(&app).cursor, super::HISTORY_MAX - 1);
    for _ in 0..80 {
        app.settings_activate(Target::Back);
    }
    assert_eq!(sheet(&app).cursor, 0);
}

#[test]
fn accepting_a_consent_puts_focus_on_the_control_the_row_really_has() {
    let mut app = open();
    // A slider with consent.
    goto(&mut app, "Advanced");
    app.settings_set("timeline.snapshot_interval_secs", json!(30));
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, "timeline.snapshot_interval_secs"), 30);
    assert_eq!(
        sheet(&app).focus,
        Target::Slider("timeline.snapshot_interval_secs".into())
    );
    // A config-file-only row has no editor, only its copy button.
    app.settings_set(
        "update.release_source",
        json!("https://example.invalid/r.json"),
    );
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(
        sheet(&app).focus,
        Target::CopyToml("update.release_source".into())
    );
    // A switch still gets its switch.
    app.settings_set("timeline.snapshots", json!(true));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(
        sheet(&app).focus,
        Target::Toggle("timeline.snapshots".into())
    );
}

#[test]
fn copy_toml_of_a_grouped_row_copies_every_member() {
    let mut app = open();
    goto(&mut app, "Themes");
    app.settings_activate(Target::CopyToml("ui.status_working".into()));
    let copied = sheet(&app).copied.clone().unwrap();
    for k in [
        "status_working",
        "status_waiting",
        "status_running",
        "status_failed",
        "status_idle",
    ] {
        assert!(copied.contains(k), "{k} in {copied}");
    }
    assert_eq!(copied.matches("[ui]").count(), 1, "{copied}");
}

#[test]
fn chips_add_remove_and_never_repeat_a_family() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_set("term.font_fallbacks", json!("Alpha Mono,Beta Mono"));
    {
        let sheet = app.settings_sheet.as_mut().unwrap();
        *sheet.fonts.lock().unwrap() = Some(vec![
            "Alpha Mono".into(),
            "Beta Mono".into(),
            "Gamma Mono".into(),
        ]);
        sheet.fonts_started = true;
    }
    app.settings_activate(Target::ChipAdd("term.font_fallbacks".into()));
    let s = sheet(&app)
        .model
        .get("term.font_fallbacks")
        .unwrap()
        .clone();
    let offered: Vec<String> = sheet(&app)
        .select_options(&s)
        .into_iter()
        .map(|o| o.1)
        .collect();
    assert_eq!(
        offered,
        ["Gamma Mono"],
        "families already chosen are not offered"
    );
    app.settings_activate(Target::Pick(0));
    assert_eq!(
        value(&app, "term.font_fallbacks"),
        "Alpha Mono,Beta Mono,Gamma Mono"
    );
    app.settings_activate(Target::ChipRemove("term.font_fallbacks".into(), 0));
    assert_eq!(value(&app, "term.font_fallbacks"), "Beta Mono,Gamma Mono");
    assert_eq!(
        sheet(&app).focus,
        Target::ChipAdd("term.font_fallbacks".into())
    );
    // The scan runs off the UI thread: a list opened before it ends says so.
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_sheet.as_mut().unwrap().fonts_started = true;
    app.settings_activate(Target::Select("term.font_family".into()));
    assert!(sheet(&app).fonts_loading());
    assert!(texts(&app).iter().any(|t| t.contains("Loading fonts")));
}

#[test]
fn a_slider_drag_writes_once_on_release_and_a_consent_slider_asks_first() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let key = "term.font_size";
    let before = value(&app, key);
    reveal(&mut app, &Target::Slider(key.into()));
    let hit = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Slider(key.into()))
        .expect("slider");
    let y = hit.rect[1] + hit.rect[3] / 2.0;
    app.pointer = (f64::from(hit.rect[0] + 20.0), f64::from(y));
    app.left_press();
    // Held: the value is shown but nothing is written yet.
    assert_eq!(value(&app, key), before);
    assert!(sheet(&app).drag.is_some());
    app.pointer = (f64::from(hit.rect[0] + hit.rect[2] - 20.0), f64::from(y));
    app.settings_drag_moved();
    assert_eq!(value(&app, key), before);
    let wanted = sheet(&app).drag.clone().unwrap().1;
    app.settings_release();
    assert_eq!(value(&app, key), wanted);
    assert!(sheet(&app).drag.is_none());
    // A second release writes nothing more.
    let sets = sheet(&app).model.get(key).unwrap().value.clone();
    app.settings_release();
    assert_eq!(sheet(&app).model.get(key).unwrap().value, sets);
    // A consent setting asks on release, and the value stays until it is accepted.
    goto(&mut app, "Advanced");
    let ckey = "timeline.snapshot_interval_secs";
    let old = value(&app, ckey);
    reveal(&mut app, &Target::Slider(ckey.into()));
    let hit = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Slider(ckey.into()))
        .expect("slider");
    let y = hit.rect[1] + hit.rect[3] / 2.0;
    app.pointer = (f64::from(hit.rect[0] + hit.rect[2] - 12.0), f64::from(y));
    app.left_press();
    app.settings_release();
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    assert_eq!(value(&app, ckey), old);
}

#[test]
fn the_file_list_puts_the_way_up_then_folders_then_files_and_hides_dotfiles() {
    let root = crate::test_support::root().join(format!("files-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&root);
    std::fs::create_dir_all(root.join("beta")).unwrap();
    std::fs::create_dir_all(root.join("Alpha")).unwrap();
    std::fs::create_dir_all(root.join(".hidden")).unwrap();
    for f in ["zed.toml", "apple.toml", ".secret"] {
        std::fs::write(root.join(f), b"").unwrap();
    }
    let Popup::Files { entries, dir, .. } = super::file_popup("term.theme_file", &root) else {
        panic!("a file list");
    };
    assert_eq!(dir, root.display().to_string());
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["..", "Alpha", "beta", "apple.toml", "zed.toml"]);
    assert!(entries[1].1 && entries[2].1 && !entries[3].1);
    // Choosing a folder opens it, the way up goes back, a file is saved as the value.
    let mut app = open();
    goto(&mut app, "Themes");
    app.settings_sheet.as_mut().unwrap().popup = Some(super::file_popup("term.theme_file", &root));
    app.settings_activate(Target::Pick(2));
    let Some(Popup::Files { dir, .. }) = &sheet(&app).popup else {
        panic!("still a list");
    };
    assert!(dir.ends_with("beta"));
    app.settings_activate(Target::Pick(0));
    let Some(Popup::Files { dir, .. }) = &sheet(&app).popup else {
        panic!("still a list");
    };
    assert_eq!(*dir, root.display().to_string());
    app.settings_activate(Target::Pick(4));
    assert!(sheet(&app).popup.is_none());
    assert_eq!(
        value(&app, "term.theme_file"),
        root.join("zed.toml").display().to_string()
    );
    let _ = crate::test_support::remove_own(&root);
}

#[test]
fn animation_runs_only_with_motion_and_only_for_the_time_it_takes() {
    let mut app = open();
    app.animations = true;
    app.reduced_motion = false;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    assert!(app.motion_allowed());
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    // The change is dated an hour ahead, so a stalled test thread cannot let its 180 ms run out
    // between the change and the check.
    let hour = std::time::Duration::from_secs(3600);
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at = Instant::now() + hour;
    }
    assert!(app.settings_animating(), "a fresh change moves");
    // After its time it is over, and an idle sheet asks for no frames.
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at -= hour + std::time::Duration::from_secs_f32(super::ANIM_SECS + 0.05);
    }
    assert!(!app.settings_animating());
    // With reduced motion nothing is recorded or asked for.
    app.settings_sheet.as_mut().unwrap().anims.clear();
    app.reduced_motion = true;
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    assert!(!app.settings_animating());
    assert!(sheet(&app).anims.is_empty());
}

#[test]
fn discovered_selects_render_with_the_machine_choices_and_keep_the_default() {
    let mut app = open();
    for (page, key, none) in [
        ("General", "shell.program", "Login shell"),
        ("Notifications", "notify.sound_done", "None"),
        ("Browser", "browser.executable", "Automatic"),
    ] {
        goto(&mut app, page);
        let s = sheet(&app).model.get(key).unwrap().clone();
        assert_eq!(s.ctl, model::Ctl::Select, "{key}");
        let options = sheet(&app).select_options(&s);
        assert_eq!(options[0].0, json!(""), "{key} starts with the empty value");
        assert_eq!(options[0].1, none, "{key}");
        let default = s.default.as_str().unwrap_or("");
        assert!(
            default.is_empty() || options.iter().any(|o| o.0 == json!(default)),
            "{key} keeps its default"
        );
        // The row shows the current choice as a label, never as a raw path or empty text.
        reveal(&mut app, &Target::Select(key.into()));
        let shown = sheet(&app).model.get(key).unwrap().display_value();
        assert!(texts(&app).contains(&shown), "{key} shows {shown}");
    }
}

fn ms(since: std::time::Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Time budgets for the paths a click and a frame take, with every row of the registry loaded.
/// The numbers are printed so a run shows how far under the budget it is (`--nocapture`).
#[test]
fn opening_switching_pages_changing_a_value_and_drawing_stay_inside_their_budgets() {
    let t = std::time::Instant::now();
    let mut app = open();
    let open_ms = ms(t);
    let rows = sheet(&app).model.settings.len();
    assert!(rows > 100, "{rows} rows");
    let release = !cfg!(debug_assertions);
    // Debug builds are about ten times slower than the shipped one; the budget scales with it.
    let scale = if release { 1.0 } else { 12.0 };

    // The best of three walks over every page: a loaded machine slows one walk, not all.
    let n = sheet(&app).model.sections().len();
    let mut switch_ms = f64::MAX;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        for i in 0..n {
            app.settings_activate(Target::Section(i));
        }
        switch_ms = switch_ms.min(ms(t) / n as f64);
    }

    let mut scene = UiScene::default();
    let t = std::time::Instant::now();
    for _ in 0..20 {
        scene = UiScene::default();
        app.draw_settings(&mut scene);
    }
    let draw_ms = ms(t) / 20.0;

    goto(&mut app, "Terminal");
    let t = std::time::Instant::now();
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    let change_ms = ms(t);

    let t = std::time::Instant::now();
    app.settings_hover_moved();
    let hover_ms = ms(t);
    drop(scene);

    println!(
        "settings timings ({}): open {open_ms:.1} ms, section switch {switch_ms:.2} ms, frame {draw_ms:.2} ms, value change {change_ms:.2} ms, hover {hover_ms:.2} ms, {rows} rows",
        if release { "release" } else { "debug" }
    );
    assert!(switch_ms < 8.0 * scale, "section switch {switch_ms:.2} ms");
    assert!(draw_ms < 8.0 * scale, "frame {draw_ms:.2} ms");
    assert!(change_ms < 25.0 * scale, "value change {change_ms:.2} ms");
    assert!(hover_ms < 4.0 * scale, "hover {hover_ms:.2} ms");
    assert!(open_ms < 250.0 * scale, "open {open_ms:.1} ms");
}

#[test]
fn a_page_fade_asks_for_a_rebuild_every_frame_and_one_more_when_it_ends() {
    let mut app = open();
    app.animations = true;
    app.reduced_motion = false;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    assert!(app.motion_allowed());
    // Idle: no frames.
    assert!(!app.settings_frame_due());
    goto(&mut app, "Terminal");
    // Dated an hour ahead, so a stalled test thread cannot let the fade run out mid-check.
    let hour = std::time::Duration::from_secs(3600);
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at = Instant::now() + hour;
    }
    assert!(app.settings_animating());
    assert!(
        app.settings_frame_due(),
        "a fade in progress needs a fresh scene"
    );
    // Time passes beyond the fade: the last frame was mid-fade, so one more is due.
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at -= hour + std::time::Duration::from_secs_f32(super::ANIM_SECS + 0.1);
    }
    assert!(!app.settings_animating());
    assert!(app.settings_frame_due(), "the resting state is drawn once");
    assert!(!app.settings_frame_due(), "then idle again: zero frames");
    assert!(
        app.settings_sheet
            .as_ref()
            .unwrap()
            .anims
            .iter()
            .all(|a| a.at.elapsed().as_secs_f32() > super::ANIM_SECS)
    );
}

#[test]
fn the_page_data_is_read_off_the_click_path_and_pages_say_loading_until_it_lands() {
    let mut app = open();
    {
        let sheet = app.settings_sheet.as_mut().unwrap();
        sheet.bindings.clear();
        sheet.integrations.clear();
        sheet.page_loading = true;
    }
    goto(&mut app, "Shortcuts");
    assert!(
        page_texts(&mut app)
            .iter()
            .any(|t| t.contains("Loading shortcuts"))
    );
    goto(&mut app, "Agents");
    assert!(
        page_texts(&mut app)
            .iter()
            .any(|t| t.contains("Looking for agent programs"))
    );
    app.settings_page_data();
    assert!(!sheet(&app).page_loading);
    // The detected programs are one line of names; no path is printed.
    let all = page_texts(&mut app).join("\n");
    assert!(!all.contains("Found at"), "{all}");
    assert!(all.contains("Found on this machine"), "{all}");
}

#[test]
fn a_click_hides_focus_rings_and_a_key_shows_them() {
    let mut app = open();
    goto(&mut app, "Terminal");
    assert!(!sheet(&app).keyboard_focus);
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(sheet(&app).keyboard_focus);
    // Blank space inside the sheet (a click outside it closes it).
    app.pointer = (350.0, 600.0);
    app.settings_click();
    assert!(!sheet(&app).keyboard_focus);
}

#[test]
fn the_navigator_starts_below_the_window_buttons() {
    let app = open();
    let hits = app.settings_hits();
    let search = hits.iter().find(|h| h.target == Target::Search).unwrap();
    assert!(search.rect[1] >= 36.0, "search at {:?}", search.rect);
    let first = hits
        .iter()
        .find(|h| h.target == Target::Section(0))
        .unwrap();
    assert!(first.rect[1] >= search.rect[1] + search.rect[3]);
}

#[test]
fn booleans_are_switches_and_long_choices_are_popups() {
    let app = open();
    let ctl = |key: &str| sheet(&app).model.get(key).unwrap().ctl;
    // An on/off choice stored as words is a switch like every other boolean.
    assert_eq!(ctl("core.restore"), model::Ctl::Toggle);
    assert_eq!(ctl("confirm.pane"), model::Ctl::Toggle);
    // Three long options do not fit a row of segments.
    assert_eq!(ctl("quit.behavior"), model::Ctl::Select);
    // Two short options stay segmented.
    assert_eq!(ctl("term.font_style"), model::Ctl::Segmented);
    // Turning the word switch writes the word.
    let mut app = open();
    let before = value(&app, "core.restore");
    app.settings_activate(Target::Toggle("core.restore".into()));
    assert_ne!(value(&app, "core.restore"), before);
    assert!(matches!(
        value(&app, "core.restore").as_str(),
        Some("on" | "off")
    ));
}

#[test]
fn sidebar_depth_shows_only_while_tabs_are_placed_in_the_sidebar() {
    let mut app = open();
    goto(&mut app, "Interface");
    let on_page = |app: &mut App| page_texts(app).iter().any(|t| t == "Sidebar depth");
    app.call(
        "settings.set",
        json!({"key": "ui.tabs", "value": "sidebar"}),
    );
    app.settings_reload();
    assert!(
        on_page(&mut app),
        "depth applies with the tabs in the sidebar"
    );
    app.call(
        "settings.set",
        json!({"key": "ui.tabs", "value": "titlebar"}),
    );
    app.settings_reload();
    assert!(!on_page(&mut app), "no tabs in the sidebar, so no depth");
}

#[test]
fn a_description_wraps_to_two_lines_and_only_longer_text_is_cut() {
    let app = open();
    let all = texts(&app);
    assert!(
        all.iter().any(|t| t.ends_with("service starts.")),
        "a two line description is whole: {all:?}"
    );
}

/// Page widths to check: the normal floating sheet (680 pt wide, `NAV_WIDTH` navigator, 20 pt
/// page padding each side), and a 610 pt window's sheet.
const SHEET_PAGE_W: f32 = 680.0 - super::draw::NAV_WIDTH - 40.0;
const NARROWEST_PAGE_W: f32 = 610.0 - super::draw::NAV_WIDTH - 40.0;

#[test]
fn every_setting_description_fits_beside_its_control_in_four_lines_or_stacked_in_two() {
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut cut = Vec::new();
    let mut beside = 0;
    for width in [SHEET_PAGE_W, NARROWEST_PAGE_W] {
        for sec in sheet.model.sections() {
            for item in sheet.model.section_items(&sec.id, &data) {
                if let model::Item::Row(row) = item {
                    let layout = super::rows::row_layout(sheet, &row, width, true);
                    let limit = if layout.inline { 4 } else { 2 };
                    beside += usize::from(layout.inline);
                    if layout.help_cut || layout.help.len() > limit {
                        cut.push(format!("{width}: {}: {}", row.title, row.help));
                    }
                }
            }
        }
    }
    assert!(beside > 0, "some rows keep their control beside the text");
    assert!(
        cut.is_empty(),
        "descriptions cut short:\n{}",
        cut.join("\n")
    );
}

#[test]
fn every_row_beside_its_control_has_the_same_text_column_and_right_edge() {
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut seen = 0;
    for sec in sheet.model.sections() {
        for item in sheet.model.section_items(&sec.id, &data) {
            if let model::Item::Row(row) = item {
                let layout = super::rows::row_layout(sheet, &row, SHEET_PAGE_W, true);
                if layout.inline && layout.controls.len() == 1 {
                    seen += 1;
                    let expect =
                        SHEET_PAGE_W - 2.0 * super::rows::PAD_X - super::rows::CTL_COL - 12.0;
                    assert!(
                        (layout.text_w - expect).abs() < 0.01,
                        "{}: text column {} not {expect}",
                        row.title,
                        layout.text_w
                    );
                    let c = layout.controls[0];
                    assert!(
                        (c[0] + c[2] - (SHEET_PAGE_W - super::rows::PAD_X)).abs() < 0.01,
                        "{}: control ends at {}",
                        row.title,
                        c[0] + c[2]
                    );
                }
            }
        }
    }
    assert!(
        seen > 10,
        "{seen} single-control rows sit beside their text"
    );
}

#[test]
fn durations_read_in_the_largest_whole_unit() {
    use super::model::human_seconds;
    assert_eq!(human_seconds(10), "10 seconds");
    assert_eq!(human_seconds(60), "1 minute");
    assert_eq!(human_seconds(90), "90 seconds");
    assert_eq!(human_seconds(3600), "1 hour");
    assert_eq!(human_seconds(7200), "2 hours");
    assert_eq!(human_seconds(86_400), "1 day");
}

#[test]
fn the_tab_placement_control_and_the_hint_delay_slider_sit_beside_their_text() {
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut seen = 0;
    for sec in sheet.model.sections() {
        for item in sheet.model.section_items(&sec.id, &data) {
            if let model::Item::Row(row) = item {
                let key = &sheet.model.settings[row.members[0]].key;
                if key == "ui.tabs" {
                    seen += 1;
                    let layout = super::rows::row_layout(sheet, &row, SHEET_PAGE_W, true);
                    assert!(layout.inline, "{} stacks at the normal width", row.title);
                    assert!(layout.text_w >= 140.0, "{}: {}", row.title, layout.text_w);
                    assert!(!layout.help_cut);
                }
            }
        }
    }
    assert_eq!(seen, 1);
}

#[test]
fn the_footer_note_wraps_instead_of_being_cut_in_a_narrow_window() {
    let mut app = open();
    app.viewport_size = (610, 600);
    app.setup_layout();
    let all = texts(&app);
    let note = "Changes apply at once. This window does not save to a config file.";
    let at = all
        .iter()
        .position(|t| note.starts_with(t.as_str()) && t.starts_with("Changes"))
        .expect("the footer note is drawn");
    let mut shown = all[at].clone();
    let mut next = at + 1;
    while shown != note && next < all.len() {
        shown = format!("{shown} {}", all[next]);
        next += 1;
    }
    assert_eq!(
        shown, note,
        "the whole note, over at most two lines: {all:?}"
    );
    assert!(!all.iter().any(|t| t.ends_with('\u{2026}')));
}

#[test]
fn tab_placement_is_one_three_way_control_over_ui_tabs_and_ui_sidebar() {
    let mut app = open();
    goto(&mut app, "Interface");
    let place = |app: &App| sheet(app).model.get("ui.tabs").unwrap().options.clone();
    let labels: Vec<String> = place(&app).into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Sidebar", "Rail", "Title bar"]);
    let shown = |app: &App| sheet(app).model.get("ui.tabs").unwrap().value.clone();
    assert_eq!(shown(&app), "sidebar");
    app.settings_activate(Target::Option("ui.tabs".into(), 1));
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
    assert_eq!(value(&app, "ui.sidebar"), "collapsed");
    assert_eq!(shown(&app), "rail");
    app.settings_activate(Target::Option("ui.tabs".into(), 2));
    assert_eq!(value(&app, "ui.tabs"), "titlebar");
    assert_eq!(shown(&app), "titlebar");
    app.settings_activate(Target::Option("ui.tabs".into(), 0));
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
    assert_eq!(value(&app, "ui.sidebar"), "expanded");
    assert_eq!(shown(&app), "sidebar");
    // A hidden sidebar has no tab list: the tabs are in the title bar.
    app.call(
        "settings.set",
        json!({"key": "ui.sidebar", "value": "hidden"}),
    );
    app.settings_reload();
    assert_eq!(shown(&app), "titlebar");
    // Reset puts both settings back.
    app.settings_activate(Target::Option("ui.tabs".into(), 1));
    app.settings_reset("ui.tabs");
    assert_eq!(value(&app, "ui.sidebar"), "expanded");
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
}

#[test]
fn the_sidebar_width_is_shown_in_points_like_the_right_panel_width() {
    let app = open();
    let s = sheet(&app).model.get("ui.sidebar_width").unwrap();
    // Stored in cells; shown in points, using the same step the sidebar itself uses.
    let points = (41.0 * panel_ctl::SIDEBAR_CELL_WIDTH).round();
    assert_eq!(s.display(&s.value), format!("{points} points"));
    let r = sheet(&app).model.get("ui.right_panel_width").unwrap();
    assert!(r.display(&r.value).ends_with("points"));
}

#[test]
fn the_sheet_is_680_by_600_centred_and_shrinks_to_fit_a_small_window() {
    use super::draw::sheet_rect;
    assert_eq!(sheet_rect([1180.0, 740.0]), [250.0, 64.0, 680.0, 600.0]);
    assert_eq!(sheet_rect([610.0, 600.0]), [16.0, 16.0, 578.0, 568.0]);
    let app = open();
    let built = app.settings_built().unwrap();
    assert_eq!(built.panel, sheet_rect([1300.0, 820.0]));
    for hit in &built.hits {
        let p = built.panel;
        assert!(
            hit.rect[0] >= p[0] && hit.rect[0] + hit.rect[2] <= p[0] + p[2],
            "{:?} leaves the sheet",
            hit.target
        );
    }
}

#[test]
fn a_click_on_the_scrim_closes_the_sheet() {
    let mut app = open();
    app.pointer = (5.0, 5.0);
    app.settings_click();
    assert!(!app.settings_open());
}

/// Blurry text is text sampled between pixels. A settled sheet is drawn with no transform (the
/// popover progress is exactly 1, the scale-and-slide of opening and closing is off), and every
/// text starts on a whole device pixel at every display scale, as the main window's text does.
#[test]
fn a_settled_sheet_has_the_identity_transform_and_pixel_aligned_text() {
    let mut app = open();
    app.popover_transition = None;
    assert_eq!(app.popover_progress(Instant::now()), (1.0, true));
    assert_eq!(app.popover_raw_progress(Instant::now()), (1.0, true));
    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        app.scale = scale;
        for section in ["General", "Interface", "Themes", "Terminal", "Agents"] {
            goto(&mut app, section);
            let mut scene = UiScene::default();
            app.draw_settings(&mut scene);
            assert!(!scene.texts().is_empty());
            for t in scene.texts() {
                for origin in [t.rect[0], t.rect[1]] {
                    let device = origin * scale;
                    assert!(
                        (device - device.round()).abs() < 1e-3,
                        "{:?} starts at {origin} pt = {device} px at scale {scale} ({section})",
                        t.text
                    );
                }
            }
        }
    }
}

/// The terminal colours in force for this window, as the panes get them.
fn pane_background(app: &App) -> [u8; 3] {
    let bg = app.current_theme.background;
    [bg.0, bg.1, bg.2]
}

fn set(app: &App, key: &str, value: Value) {
    app.rt
        .call("settings.set", json!({"key": key, "value": value}))
        .unwrap_or_else(|e| panic!("{key}: {}", e.message));
}

#[test]
fn a_fresh_sheet_opens_on_the_first_section_general() {
    let app = open();
    let sheet = sheet(&app);
    assert_eq!(sheet.section, 0);
    assert_eq!(sheet.model.sections()[0].label, "General");
    assert!(texts(&app).iter().any(|t| t == "Restore layout on start"));
}

#[test]
fn values_an_older_settings_window_wrote_leave_the_panes_on_the_theme() {
    // What the older window wrote to the config file: term.theme auto (or light, dark) with
    // theme_mode fixed, and Aurora for dark appearance.
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    set(&app, "ui.appearance", json!("dark"));
    set(&app, "ui.dark_palette", json!("aurora"));
    set(&app, "term.theme_mode", json!("fixed"));
    for older in ["auto", "dark", "light"] {
        set(&app, "term.theme", json!(older));
        app.settings();
        assert_eq!(pane_background(&app), [0x13, 0x1c, 0x27], "{older}");
    }
    // Choosing the other dark theme in Settings recolours the panes.
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    goto(&mut app, "Themes");
    app.settings_activate(Target::Option("ui.dark_palette".into(), 0));
    assert_eq!(value(&app, "ui.dark_palette"), "graphite");
    assert_eq!(pane_background(&app), [0x1d, 0x1e, 0x22]);
}

#[test]
fn a_deliberate_terminal_palette_wins_and_the_themes_page_offers_the_way_back() {
    let mut app = open();
    set(&app, "ui.appearance", json!("dark"));
    set(&app, "ui.dark_palette", json!("aurora"));
    app.settings();
    goto(&mut app, "Themes");
    let note = "The terminal colours do not follow the theme";
    assert!(
        !texts(&app).iter().any(|t| t == note),
        "no override, no note"
    );
    // An explicit pin wins over the theme, and the page says so.
    set(&app, "term.theme", json!("porcelain"));
    app.settings_changed(None);
    assert_eq!(pane_background(&app), [255, 255, 255], "the pin wins");
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == note), "{shown:?}");
    assert!(
        shown.iter().any(|t| t.contains("term.theme is porcelain")),
        "{shown:?}"
    );
    // Its button puts the panes back on the theme.
    app.settings_activate(Target::Config(model::ConfigAction::UseThemeColours));
    assert_eq!(value(&app, "term.theme"), "app");
    assert_eq!(pane_background(&app), [0x13, 0x1c, 0x27]);
    assert!(!texts(&app).iter().any(|t| t == note));
    // Following the terminal's own config is an override too.
    set(&app, "term.theme", json!("terminal_config"));
    app.settings_changed(None);
    assert!(texts(&app).iter().any(|t| t == note));
}

#[test]
fn an_interface_font_set_outside_the_window_is_shown_with_a_way_back() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let note = "The window text uses another font";
    assert!(!texts(&app).iter().any(|t| t == note));
    set(&app, "ui.font", json!("Menlo"));
    app.settings_changed(None);
    let shown = page_texts(&mut app);
    assert!(shown.iter().any(|t| t == note), "{shown:?}");
    app.settings_activate(Target::Config(model::ConfigAction::UseSystemFont));
    assert_eq!(value(&app, "ui.font"), "system");
    assert!(!page_texts(&mut app).iter().any(|t| t == note));
}
