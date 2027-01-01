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
    let has = |app: &App| {
        app.displayed_bindings()
            .iter()
            .any(|x| x["chord"] == b.chord && x["context"] == b.context && x["action"] == b.action)
    };
    assert!(has(&app));
    app.settings_activate(Target::RemoveBinding(i));
    assert!(!has(&app));
    assert_eq!(app.command_chord(keys::Command::NewTab), None);
    app.settings_activate(Target::Undo);
    assert!(has(&app));
}

#[test]
fn removing_a_configured_shortcut_disables_it_until_undo() {
    let mut app = open();
    let dir = crate::test_support::unique_dir("remove-configured-key");
    let path = dir.join("config.toml");
    let chord = "ctrl+alt+y";
    std::fs::write(
        &path,
        format!("version = 1\n[keys]\nnew_tab = \"{chord}\"\n"),
    )
    .unwrap();
    app.rt.call("files.roots", json!({"set":[dir]})).unwrap();
    let reply = app.rt.call("config.reload", json!({"path":path})).unwrap();
    assert_eq!(reply["keys_applied"], true, "{reply}");
    app.close_settings();
    app.open_settings(None);
    goto(&mut app, "Shortcuts");
    let index = sheet(&app)
        .bindings
        .iter()
        .position(|binding| binding.action == "tab.create" && binding.chord == chord)
        .expect("the configured binding");
    app.settings_activate(Target::RemoveBinding(index));
    assert!(!has_chord(&app, chord));
    app.settings_activate(Target::Undo);
    assert!(app.user_bindings.iter().any(|binding| {
        binding["chord"] == chord
            && binding["action"] == "tab.create"
            && binding["source"] == "config"
    }));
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
    // Accepting returns to the same page with the result shown there.
    app.close_confirm(true);
    assert!(app.overlay == Overlay::Settings, "Settings comes back");
    let s = sheet(&app);
    assert_eq!(s.model.sections()[s.section].label, "Privacy");
    assert_eq!(s.notice.as_deref(), Some("Command history cleared."));
}

#[test]
fn a_command_that_never_starts_still_brings_settings_back() {
    let mut app = open();
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Config(model::ConfigAction::ClearHistory));
    // Accepted, but the window's action queue refuses it before it runs.
    app.settings_action_started("history.clear");
    app.launch_failed(
        "history.clear",
        "queue_full",
        "Window action queue is full".into(),
    );
    assert!(app.overlay == Overlay::Settings, "Settings comes back");
    let s = sheet(&app);
    assert_eq!(s.model.sections()[s.section].label, "Privacy");
    assert_eq!(
        s.notice.as_deref(),
        Some("Could not finish: Window action queue is full")
    );
}

#[test]
fn cancelling_the_confirmation_returns_to_the_same_page() {
    let mut app = open();
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Config(model::ConfigAction::ClearHistory));
    app.close_confirm(false);
    app.sync();
    assert!(app.overlay == Overlay::Settings);
    let s = sheet(&app);
    assert_eq!(s.model.sections()[s.section].label, "Privacy");
}

#[test]
fn discovered_lists_and_values_from_the_file_stay_pick_lists() {
    let app = open();
    let model = &sheet(&app).model;
    for key in ["browser.executable", "shell.program"] {
        let s = model.get(key).unwrap();
        assert!(s.discovered, "{key}");
        assert_eq!(
            s.ctl,
            model::Ctl::Select,
            "{key} keeps the machine's choices"
        );
    }
}

fn user_binding(app: &mut App, chord: &str) {
    app.rt
        .call(
            "keys.bind",
            json!({"chord": chord, "action": "tab.create", "replace": true}),
        )
        .unwrap();
}

fn has_chord(app: &App, chord: &str) -> bool {
    app.call("keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["chord"] == chord)
}

#[test]
fn p08c_reset_keeps_shortcuts_if_the_before_read_fails() {
    let mut app = open();
    user_binding(&mut app, "ctrl+alt+9");
    goto(&mut app, "Shortcuts");
    app.read_fault = Some(("keys.list", "busy"));
    app.settings_activate(Target::Config(model::ConfigAction::ResetShortcuts));
    assert!(has_chord(&app, "ctrl+alt+9"));
    assert!(sheet(&app).undo.is_none());
}

#[test]
fn undo_of_a_reset_puts_back_the_persons_own_binding() {
    let mut app = open();
    user_binding(&mut app, "ctrl+alt+9");
    goto(&mut app, "Shortcuts");
    assert!(has_chord(&app, "ctrl+alt+9"));
    app.settings_activate(Target::Config(model::ConfigAction::ResetShortcuts));
    assert!(!has_chord(&app, "ctrl+alt+9"), "reset removed it");
    app.settings_activate(Target::Undo);
    assert!(has_chord(&app, "ctrl+alt+9"), "Undo bound it again");
}

#[test]
fn undo_of_a_reset_removes_a_default_the_person_had_removed() {
    let mut app = open();
    let default = app.call("keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["default"] == true && b["action"] == "tab.create")
        .cloned()
        .expect("a default");
    let chord = default["chord"].as_str().unwrap().to_owned();
    app.rt
        .call(
            "keys.unbind",
            json!({"chord": chord, "context": default["context"]}),
        )
        .unwrap();
    goto(&mut app, "Shortcuts");
    assert!(!has_chord(&app, &chord));
    app.settings_activate(Target::Config(model::ConfigAction::ResetShortcuts));
    assert!(has_chord(&app, &chord), "reset brought the default back");
    app.settings_activate(Target::Undo);
    assert!(!has_chord(&app, &chord), "Undo removed it again");
}

#[test]
fn keys_between_lists_what_a_reset_changed() {
    let row = |chord: &str, source: &str| json!({"chord": chord, "context": "global", "source": source, "action": "a"});
    let before = [row("a", "user"), row("b", "preset:modal")];
    let after = [row("c", "default")];
    let undo = super::super::homes::KeysUndo::between(&before, &after);
    assert_eq!(undo.preset.as_deref(), Some("modal"));
    assert_eq!(undo.bind.len(), 1, "the person's own binding");
    assert_eq!(undo.bind[0]["chord"], "a");
    assert_eq!(
        undo.unbind,
        [("c".to_owned(), "global".to_owned())],
        "a default the reset brought back is removed again"
    );
    assert!(!undo.is_empty());
}

#[test]
fn undo_does_not_overwrite_a_newer_key_change() {
    let mut app = open();
    user_binding(&mut app, "ctrl+alt+8");
    goto(&mut app, "Shortcuts");
    app.settings_activate(Target::Config(model::ConfigAction::ResetShortcuts));
    // Something else (a config reload, a script) binds a key after the reset.
    user_binding(&mut app, "ctrl+alt+7");
    app.settings_activate(Target::Undo);
    assert!(!has_chord(&app, "ctrl+alt+8"), "nothing was replayed");
    assert!(has_chord(&app, "ctrl+alt+7"), "the newer change stays");
    assert!(
        sheet(&app)
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("changed since"))
    );
}

#[test]
fn agent_status_lists_each_failure_and_changes_nothing_it_could_not() {
    let mut app = open();
    goto(&mut app, "Agents");
    app.settings_sheet.as_mut().unwrap().homes.hooks = vec![
        model::HookState {
            kind: "no-such-agent-a".into(),
            connected: false,
        },
        model::HookState {
            kind: "no-such-agent-b".into(),
            connected: false,
        },
    ];
    app.settings_activate(Target::AgentStatus);
    let notice = sheet(&app).notice.clone().unwrap();
    assert!(notice.contains("Could not change"), "{notice}");
    assert!(
        notice.contains("No-such-agent-a") || notice.contains("no-such-agent-a"),
        "{notice}"
    );
    assert!(notice.contains("-b"), "{notice}");
    assert!(sheet(&app).homes.hooks.iter().all(|h| !h.connected));
    // A chip for one agent acts on that agent alone.
    app.settings_activate(Target::AgentChip(1));
    let notice = sheet(&app).notice.clone().unwrap();
    assert!(
        notice.to_lowercase().contains("agent-b") && !notice.to_lowercase().contains("agent-a"),
        "{notice}"
    );
}

#[test]
fn hook_status_is_read_once_when_the_agents_page_is_first_shown() {
    let mut app = open();
    assert!(!sheet(&app).hooks_asked, "not read for other pages");
    goto(&mut app, "Privacy");
    assert!(!sheet(&app).hooks_asked);
    goto(&mut app, "Agents");
    assert!(sheet(&app).hooks_asked);
}

#[test]
fn a_chip_row_chooses_its_value_with_the_keys() {
    let mut app = open();
    goto(&mut app, "Interface");
    let key = "ui.pane_header";
    let s = sheet(&app).model.get(key).cloned().expect("the setting");
    assert_eq!(s.ctl, model::Ctl::Segmented);
    let other = usize::from(s.value != s.options[1].0);
    app.settings_activate(Target::Option(key.into(), other));
    assert_eq!(
        sheet(&app).model.get(key).unwrap().value,
        s.options[other].0
    );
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
    // Passing over a chip that writes a whole set of keys only moves focus.
    assert_eq!(sheet(&app).homes.preset, "standard");
    key(&mut app, NamedKey::Enter);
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
                s.options.len() > 5
                    || s.discovered
                    || !s.options.iter().any(|(v, _)| *v == s.value),
                "{}",
                s.key
            );
        }
    }
}
