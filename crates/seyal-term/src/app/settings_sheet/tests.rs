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
fn an_ellipsized_font_choice_has_its_full_accessible_value() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let suffix = " \u{202e}Distinct Ending";
    let mut prefix = "Long Font Family ".repeat(64);
    prefix.truncate(seyal_protocol::limits::SETTING_TEXT_BYTES - suffix.len());
    let family = prefix + suffix;
    app.rt
        .call(
            "settings.set",
            json!({"key": "term.font_family", "value": family}),
        )
        .unwrap();
    app.settings_reload();
    let label = sheet(&app)
        .model
        .get("term.font_family")
        .unwrap()
        .label
        .clone();
    reveal(&mut app, &Target::Select("term.font_family".into()));
    assert!(texts(&app).iter().any(|t| {
        t.strip_suffix('…')
            .is_some_and(|prefix| !prefix.is_empty() && family.starts_with(prefix))
    }));
    let hits = app.settings_hits();
    let update = accessibility::accessibility_tree(
        &mut accessibility::AccessibilityIds::default(),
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
    let (_, node) = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::ComboBox && n.label() == Some(label.as_str()))
        .expect("font choice in the accessibility tree");
    let spoken = family.replace('\u{202e}', "<U+202E>");
    assert_eq!(node.value(), Some(spoken.as_str()));
}

#[test]
fn font_picker_options_keep_distinct_sanitized_names() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let suffixes = [" \u{202e}Alpha", " \u{202e}Bravo"];
    let prefix = "F".repeat(seyal_protocol::limits::SETTING_TEXT_BYTES - suffixes[0].len());
    let families = suffixes.map(|suffix| format!("{prefix}{suffix}"));
    let settings = app.settings_sheet.as_mut().unwrap();
    *settings.fonts.lock().unwrap() = Some(families.to_vec());
    settings.fonts_started = true;

    let target = Target::Select("term.font_family".into());
    reveal(&mut app, &target);
    app.settings_activate(target);
    let update = app.accessible_tree(&mut AccessibilityIds::default(), &[], &app.geometry());
    let names: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == accesskit::Role::ListBoxOption)
        .filter_map(|(_, n)| n.label())
        .filter(|name| name.starts_with('F'))
        .collect();
    let expected = families.map(|family| family.replace('\u{202e}', "<U+202E>"));
    assert_eq!(names, expected.each_ref().map(String::as_str));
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

#[path = "tests/layout_tests.rs"]
mod layout_tests;

/// A shortcut a file asked for and did not get is said on the Shortcuts page, above the list
/// (#145); with none, the page has no such line.
#[test]
fn the_shortcuts_page_says_which_shortcuts_from_files_were_not_applied() {
    let app = open();
    let sheet = sheet(&app);
    let notes = |problems: &[String]| -> Vec<String> {
        let data = model::PageData {
            key_problems: problems,
            ..model::PageData::default()
        };
        sheet
            .model
            .section_items("shortcuts", &data)
            .into_iter()
            .filter_map(|i| match i {
                model::Item::Note(t) => Some(t),
                _ => None,
            })
            .collect()
    };
    assert!(notes(&[]).iter().all(|t| !t.contains("not applied")));
    let one = vec!["config.toml line 4, keys.bogus: no such command".to_owned()];
    assert!(
        notes(&one).contains(
            &"A shortcut from your files was not applied. config.toml line 4, keys.bogus: no such command"
                .to_owned()
        ),
        "{:?}",
        notes(&one)
    );
    let two = vec![one[0].clone(), "Saved shortcut ctrl+alt+j: gone".to_owned()];
    assert!(notes(&two).iter().any(|t| {
        t.starts_with("2 shortcuts from your files were not applied.") && t.ends_with("(+1 more)")
    }));
}
