//! The homes in Settings of the commands that left the palette, and the search that finds them.

use super::*;

fn type_query(app: &mut App, q: &str) {
    app.settings_activate(Target::Search);
    for ch in q.chars() {
        app.settings_text(&ch.to_string());
    }
}

fn shown_rows(app: &App) -> usize {
    let s = sheet(app);
    s.model.result_rows(&s.results).len() + s.found.len()
}

#[test]
fn old_palette_names_find_their_new_home_with_the_section_path() {
    for (query, title, path) in [
        (
            "clear command history",
            "Clear Command History",
            "Privacy \u{203a} Your data",
        ),
        ("export", "Export My Data", "Privacy \u{203a} Your data"),
        (
            "keyboard shortcut style",
            "Keyboard Shortcut Style",
            "Shortcuts \u{203a} Shortcut style",
        ),
    ] {
        let mut app = open();
        type_query(&mut app, query);
        let found = &sheet(&app).found;
        let hit = found
            .iter()
            .find(|f| f.title == title)
            .unwrap_or_else(|| panic!("{query}: {found:?}"));
        assert!(hit.help.starts_with(path), "{}", hit.help);
        // The row is in the accessibility tree with its path as the description.
        let (tree, _) = app.settings_tree();
        assert!(
            tree.iter()
                .any(|h| h.label == title && h.description.starts_with(path)),
            "{query}"
        );
    }
}

#[test]
fn agent_status_search_leads_with_the_switch_and_the_count_matches_the_rows() {
    let mut app = open();
    type_query(&mut app, "agent status");
    let s = sheet(&app);
    assert_eq!(s.found.len(), 1, "connect and disconnect are one switch");
    assert_eq!(s.found[0].target, Target::AgentStatus);
    // The count in the header is the rows the page shows.
    let count = shown_rows(&app);
    let all = texts(&app);
    assert!(
        all.iter()
            .any(|t| t.starts_with(&format!("{count} result"))),
        "{all:?}"
    );
    let built = app.settings_built().unwrap();
    assert_eq!(built.heights.len(), count + 1, "one heading and the rows");
}

#[test]
fn a_moved_command_opens_its_page_with_its_control_selected() {
    let mut app = open();
    type_query(&mut app, "clear command history");
    let i = sheet(&app)
        .found
        .iter()
        .position(|f| f.target == Target::Config(model::ConfigAction::ClearHistory))
        .unwrap();
    app.settings_activate(Target::Found(i));
    let s = sheet(&app);
    assert!(s.query.is_empty());
    assert_eq!(s.model.sections()[s.section].label, "Privacy");
    assert_eq!(s.focus, Target::Config(model::ConfigAction::ClearHistory));
}

#[test]
fn shortcut_style_chips_call_keys_preset_and_reset_offers_undo() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let presets = sheet(&app).homes.presets.clone();
    assert_eq!(presets, ["standard", "prefix", "modal"]);
    let at = presets.iter().position(|p| p == "modal").unwrap();
    app.settings_activate(Target::Chosen(model::Pick::ShortcutStyle, at));
    let listed = app.call("keys.list", json!({}));
    assert!(
        listed["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["source"] == "preset:modal")
    );
    assert_eq!(sheet(&app).homes.preset, "modal");
    app.settings_activate(Target::Config(model::ConfigAction::ResetShortcuts));
    let listed = app.call("keys.list", json!({}));
    assert!(
        listed["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["source"] != "preset:modal")
    );
    assert!(sheet(&app).undo.is_some(), "reset offers Undo");
    app.settings_activate(Target::Undo);
    let listed = app.call("keys.list", json!({}));
    assert!(
        listed["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["source"] == "preset:modal"),
        "Undo puts the preset back"
    );
}

#[test]
fn removing_a_binding_calls_keys_unbind_and_undo_restores_it() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let i = sheet(&app)
        .bindings
        .iter()
        .position(|b| b.action == "tab.create")
        .expect("a default binding");
    let b = sheet(&app).bindings[i].clone();
    app.settings_activate(Target::RemoveBinding(i));
    let has = |app: &App| {
        app.call("keys.list", json!({}))["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["chord"] == b.chord.as_str() && x["context"] == b.context.as_str())
    };
    assert!(!has(&app));
    app.settings_activate(Target::Undo);
    assert!(has(&app));
}

#[test]
fn split_style_chip_sets_the_open_tabs_scheme() {
    let mut app = open();
    goto(&mut app, "Workspaces");
    let schemes = sheet(&app).homes.schemes.clone();
    assert!(schemes.contains(&"spiral".to_owned()), "{schemes:?}");
    let at = schemes.iter().position(|s| s == "spiral").unwrap();
    app.settings_activate(Target::Chosen(model::Pick::SplitStyle, at));
    app.refresh_layout();
    assert_eq!(
        super::super::homes::current_scheme(&app.last_layout, &app.tab).as_deref(),
        Some("spiral")
    );
    assert_eq!(sheet(&app).homes.scheme.as_deref(), Some("spiral"));
}

#[test]
fn export_writes_a_private_file_and_never_overwrites() {
    let mut app = open();
    let dir = crate::test_support::root().join(format!("export-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    app.settings_export_to(&dir);
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let text = std::fs::read_to_string(files[0].path()).unwrap();
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["schema"], 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            files[0].metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(
        sheet(&app)
            .notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Exported to"))
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn clear_history_asks_through_the_shared_confirmation_card() {
    let mut app = open();
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Config(model::ConfigAction::ClearHistory));
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.as_ref().expect("a card");
    assert_eq!(card.action, "history.clear");
    assert_eq!(card.params["all"], true);
}

#[test]
fn up_and_down_move_between_rows_and_left_right_choose_chips() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    app.settings_activate(Target::Chosen(model::Pick::ShortcutStyle, 0));
    key(&mut app, NamedKey::ArrowRight);
    assert_eq!(
        sheet(&app).focus,
        Target::Chosen(model::Pick::ShortcutStyle, 1)
    );
    assert_eq!(sheet(&app).homes.preset, "prefix");
    key(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        sheet(&app).focus,
        Target::Config(model::ConfigAction::ResetShortcuts)
    );
    key(&mut app, NamedKey::ArrowUp);
    assert!(matches!(
        sheet(&app).focus,
        Target::Chosen(model::Pick::ShortcutStyle, _)
    ));
}

#[test]
fn two_to_five_choices_are_chips_and_more_are_a_pick_list() {
    let app = open();
    for s in &app.settings_sheet.as_ref().unwrap().model.settings {
        if s.ctl == model::Ctl::Segmented {
            assert!((2..=5).contains(&s.options.len()), "{}", s.key);
        }
        if s.ctl == model::Ctl::Select && s.options.len() > 1 {
            // A pick list is for more than five choices, or a value set in the file.
            assert!(
                s.options.len() > 5 || !s.options.iter().any(|(v, _)| *v == s.value),
                "{}",
                s.key
            );
        }
    }
}
