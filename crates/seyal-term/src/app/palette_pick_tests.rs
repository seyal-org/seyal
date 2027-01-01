//! Choosing in place through the window: a command that is one choice shows its choices under a
//! token, filters as you type, and runs the chosen one. The model's own rules are in `pick.rs`.

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;

fn key(app: &mut App, key: WinitKey) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.settle_palette();
}

fn named(app: &mut App, k: NamedKey) {
    key(app, WinitKey::Named(k));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let k = WinitKey::Character(c.to_string().into());
        app.handle_key(&KeyInput {
            logical: k.clone(),
            bare: k,
            text: Some(c.to_string()),
            repeat: false,
        });
    }
    app.settle_palette();
}

fn titles(app: &App) -> Vec<String> {
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

/// An app with two saved layouts and the palette showing "Open Saved Layout".
fn with_layouts(names: &[&str]) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    let tab = app.tab.clone();
    for name in names {
        app.call("layout.template.save", json!({"name": name, "tab": tab}));
    }
    app.set_overlay(Overlay::Palette);
    app.query = "open saved layout".into();
    app.refilter_now();
    app
}

fn enter_open_saved_layout(app: &mut App) {
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .expect("Open Saved Layout is listed");
    app.selected = at;
    named(app, NamedKey::Enter);
}

#[test]
fn open_saved_layout_lists_the_saved_layouts_in_place_and_enter_opens_the_chosen_one() {
    let mut app = with_layouts(&["dev", "review"]);
    enter_open_saved_layout(&mut app);
    assert!(app.form.is_none(), "no form screen");
    let chosen = app.pick.as_ref().expect("the choices are shown in place");
    assert_eq!(
        chosen.announcement(),
        "Open Saved Layout, choosing a saved layout"
    );
    assert_eq!(titles(&app), ["dev", "review"]);
    assert!(app.query.is_empty(), "the filter starts empty");
    type_text(&mut app, "rev");
    assert_eq!(titles(&app), ["review"]);
    named(&mut app, NamedKey::Enter);
    assert!(app.pick.is_none() && app.form.is_none());
    assert_eq!(
        app.overlay,
        Overlay::None,
        "the action ran and the palette closed"
    );
}

#[test]
fn arrows_move_and_enter_runs_the_highlighted_choice() {
    let mut app = with_layouts(&["a", "b", "c"]);
    enter_open_saved_layout(&mut app);
    assert_eq!(app.selected, 0);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.selected, 2, "stops at the last choice");
    named(&mut app, NamedKey::ArrowUp);
    assert_eq!(app.selected, 1);
    let option = app.filtered[app.selected]["pick"].as_u64().unwrap() as usize;
    let form = app.pick.as_ref().unwrap().choose(option).unwrap();
    assert_eq!(form.values()["name"], "b");
}

#[test]
fn escape_and_backspace_on_an_empty_filter_go_back_to_the_command_list() {
    let mut app = with_layouts(&["dev"]);
    let list = titles(&app);
    enter_open_saved_layout(&mut app);
    type_text(&mut app, "d");
    named(&mut app, NamedKey::Backspace);
    assert!(app.pick.is_some(), "Backspace first erases the filter");
    named(&mut app, NamedKey::Backspace);
    assert!(app.pick.is_none(), "and on an empty filter goes back");
    assert_eq!(app.overlay, Overlay::Palette);
    assert_eq!(app.query, "open saved layout", "the list is as it was");
    assert_eq!(titles(&app), list);
    enter_open_saved_layout(&mut app);
    named(&mut app, NamedKey::Escape);
    assert!(app.pick.is_none() && app.overlay == Overlay::Palette);
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.overlay, Overlay::None, "a second Escape closes");
}

#[test]
fn a_pick_opened_by_name_closes_on_escape() {
    let mut app = with_layouts(&["dev"]);
    app.open_palette_for("layout.template.load");
    app.settle_palette();
    assert!(app.pick.is_some());
    named(&mut app, NamedKey::Escape);
    assert!(app.pick.is_none());
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn with_no_saved_layouts_the_list_says_so_and_nothing_runs() {
    let mut app = with_layouts(&[]);
    enter_open_saved_layout(&mut app);
    assert!(app.pick.is_some() && app.filtered.is_empty());
    assert_eq!(app.pick_empty().unwrap().0, "No saved layouts yet");
    named(&mut app, NamedKey::Enter);
    assert!(
        app.pick.is_some() && app.overlay == Overlay::Palette,
        "nothing ran"
    );
}

#[test]
fn tab_on_a_command_that_is_one_choice_opens_its_choices_and_on_any_other_does_nothing() {
    let mut app = with_layouts(&["dev"]);
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .unwrap();
    app.selected = at;
    named(&mut app, NamedKey::Tab);
    assert!(app.pick.is_some(), "Tab does what Enter does");
    named(&mut app, NamedKey::Escape);
    // A command that is not one choice: Tab changes nothing.
    app.query = "split pane".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["name"] == "pane.split")
        .unwrap();
    let (rows, selected, query) = (app.filtered.clone(), app.selected, app.query.clone());
    named(&mut app, NamedKey::Tab);
    app.settle_palette();
    assert!(app.pick.is_none() && app.form.is_none());
    assert_eq!(
        (app.filtered.clone(), app.selected, app.query.clone()),
        (rows, selected, query),
        "the list is as it was"
    );
    assert_eq!(app.overlay, Overlay::Palette, "the command did not run");
}

#[test]
fn stop_agent_chooses_among_live_agents_with_the_focused_one_highlighted() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    for name in ["bot", "other"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    let focused = app.focused.clone();
    app.agent_status
        .insert(focused, ("other".into(), "running".into(), String::new()));
    app.set_overlay(Overlay::Palette);
    app.query = "stop agent".into();
    app.refilter_now();
    let at = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Stop Agent")
        .expect("Stop Agent is listed");
    app.selected = at;
    named(&mut app, NamedKey::Enter);
    assert!(app.form.is_none() && app.pick.is_some());
    let row = &app.filtered[app.selected];
    assert_eq!(
        row["title"], "other",
        "the agent in this pane starts highlighted"
    );
}

#[test]
fn the_hover_and_click_of_a_row_use_the_choices_too() {
    let mut app = with_layouts(&["dev", "review"]);
    enter_open_saved_layout(&mut app);
    app.run_palette_entry(1);
    assert!(app.pick.is_none(), "a click on a choice runs it");
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn editing_without_changing_the_query_keeps_the_chosen_row() {
    let mut app = with_layouts(&["dev", "review"]);
    let before = app.palette_seq;
    named(&mut app, NamedKey::ArrowLeft);
    assert_eq!(app.palette_seq, before);
    enter_open_saved_layout(&mut app);
    named(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.selected, 1);
    named(&mut app, NamedKey::ArrowLeft);
    assert_eq!(app.selected, 1);
    app.pick_text("");
    assert_eq!(app.selected, 1);
}

#[test]
fn save_layout_names_collisions_in_the_palette_and_can_save_a_copy() {
    let mut app = with_layouts(&["review", "review 2"]);
    app.query = "save layout".into();
    app.refilter_now();
    let index = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.save")
        .unwrap();
    app.selected = index;
    named(&mut app, NamedKey::Enter);
    assert!(app.form.is_none());
    assert!(!app.query.trim().is_empty(), "suggest a name using the tab");
    app.query = "review".into();
    app.show_pick_rows();
    assert_eq!(app.filtered[0]["title"], "Save as “review 3”");
    assert!(
        app.filtered[0]["description"]
            .as_str()
            .unwrap()
            .contains("already exists")
    );
    named(&mut app, NamedKey::Enter);
    let saved = app.call("layout.template.list", json!({}));
    assert_eq!(saved, json!(["review", "review 2", "review 3"]));
}

#[test]
fn workspace_colour_shows_named_swatches_and_runs_the_typed_action() {
    let mut app = with_layouts(&[]);
    app.query = "workspace colour".into();
    app.refilter_now();
    let index = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Workspace Colour…")
        .unwrap();
    app.selected = index;
    named(&mut app, NamedKey::Enter);
    assert!(app.form.is_none());
    assert_eq!(app.filtered[0]["title"], "Blue");
    assert!(app.filtered[0]["swatch"].is_array());
    let color = app.filtered[0]["name"].clone();
    named(&mut app, NamedKey::Enter);
    app.refresh_layout();
    let workspace = app.last_layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ws| ws["id"] == app.workspace)
        .unwrap();
    assert_eq!(workspace["color"], color);
}

#[test]
fn settings_dispatch_policy_control_opens_its_choices() {
    let mut app = with_layouts(&[]);
    let at = search_for(&mut app, "set dispatch policy", "dispatch.policy");
    assert!(app.filtered[at]["palette_destination"].is_null());
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_none() && app.form.is_none());
    app.open_settings(Some("Set Dispatch Policy"));
    let found = app
        .settings_sheet
        .as_ref()
        .unwrap()
        .found
        .iter()
        .position(|row| row.title == "Set Dispatch Policy")
        .unwrap();
    app.settings_activate(settings_sheet::Target::Found(found));
    let (controls, _) = app.settings_tree();
    let control = controls
        .into_iter()
        .find(|hit| hit.label == "Choose Policy…")
        .unwrap();
    app.settings_activate(control.target);
    app.settle_palette();
    assert!(
        app.filtered
            .iter()
            .any(|row| row["title"] == "Start tasks myself")
    );
}

#[test]
fn change_setting_can_choose_cursor_shape_without_leaving_the_palette() {
    let mut app = with_layouts(&[]);
    app.query = "change setting".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["name"] == "settings.set")
        .unwrap();
    named(&mut app, NamedKey::Enter);
    assert!(app.form.is_none());
    assert_eq!(app.overlay, Overlay::Palette);
    type_text(&mut app, "cursor shape");
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Cursor shape")
        .unwrap();
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::Palette);
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Bar")
        .unwrap();
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        app.call("settings.get", json!({"key":"term.cursor_style"}))["value"],
        "bar"
    );
}

#[test]
fn saving_from_a_stale_list_does_not_replace_another_writers_layout() {
    let mut app = with_layouts(&[]);
    app.query = "save layout".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.save")
        .unwrap();
    named(&mut app, NamedKey::Enter);
    app.query = "new name".into();
    app.show_pick_rows();

    let before = app.call("layout.get", json!({}))["revision"]
        .as_u64()
        .unwrap();
    let tab = app.tab.clone();
    app.call(
        "layout.template.save",
        json!({"name": "new name", "tab": tab}),
    );
    let changed = app.call("layout.get", json!({}))["revision"]
        .as_u64()
        .unwrap();
    assert!(changed > before);
    named(&mut app, NamedKey::Enter);
    assert!(app.notices.recent().any(|notice| {
        notice
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("conflict"))
    }));
    assert_eq!(app.call("layout.get", json!({}))["revision"], changed);
}

#[test]
fn start_recording_favorite_keeps_its_action_in_the_empty_palette() {
    let mut app = with_layouts(&[]);
    app.call(
        "settings.set",
        json!({"key":"palette.favorites","value":"capture.start"}),
    );
    app.query.clear();
    app.refilter_now();
    let row = app
        .filtered
        .iter()
        .find(|row| row["name"] == "capture.start")
        .unwrap();
    assert_eq!(row["section"], "Favorites");
    assert_eq!(row["available"], true);
    assert_eq!(row["title"], "Start Recording Pane");
    assert_eq!(row["description"], "Record this pane's output.");
    assert!(row["recording_session"].is_null());
}

fn search_for(app: &mut App, query: &str, action: &str) -> usize {
    app.set_overlay(Overlay::Palette);
    app.query = query.into();
    app.refilter_now();
    app.filtered
        .iter()
        .position(|row| row["name"] == action)
        .unwrap()
}

#[test]
fn p20_keeps_each_command_that_needs_its_original_controls() {
    let mut app = with_layouts(&[]);
    for (query, action) in [
        ("split pane automatically", "pane.split_auto"),
        ("swap panes", "pane.swap"),
        ("send text to all panes", "pane.broadcast_text"),
        ("change pane icon", "pane.icon"),
        ("keep panes balanced", "tab.autobalance"),
        ("set pane spacing", "tab.set_gap"),
        ("assign workspace number", "workspace.slot"),
        ("create diagnostics report", "diagnostics.bundle"),
        ("clear pane history", "pane.timeline_clear"),
        ("rename session", "session.rename"),
        ("create configuration file", "config.init"),
        ("save checkpoint of files", "checkpoint.create"),
        ("new worktree", "worktree.create"),
        ("open agent browser", "browser.open"),
        ("install bridge", "bridge.install"),
        ("preview terminal theme", "theme.preview"),
        ("undo theme preview", "theme.revert"),
        ("remove keyboard shortcut", "keys.unbind"),
    ] {
        let at = search_for(&mut app, query, action);
        assert!(
            app.filtered[at]["palette_destination"].is_null(),
            "{action}"
        );
    }
    let at = search_for(&mut app, "remove keyboard shortcut", "keys.unbind");
    app.run_palette_entry(at);
    app.settle_palette();
    let mut form = app.form.take().expect("shortcut removal form");
    let chord = form
        .fields
        .iter_mut()
        .find(|field| field.key == "chord")
        .unwrap();
    chord.text = "ctrl+b d".into();
    assert!(form.validate());
    assert_eq!(form.values()["chord"], "ctrl+b d");
}

#[test]
fn p20_keeps_recording_commands_in_favorites_and_recents() {
    let mut app = with_layouts(&[]);
    app.call(
        "settings.set",
        json!({"key":"palette.favorites","value":"capture.start,capture.stop"}),
    );
    app.query.clear();
    app.refilter_now();
    for (action, title) in [
        ("capture.start", "Start Recording Pane"),
        ("capture.stop", "Stop Recording Pane"),
    ] {
        let row = app
            .filtered
            .iter()
            .find(|row| row["name"] == action)
            .unwrap();
        assert_eq!(row["section"], "Favorites", "{row}");
        assert_eq!(row["title"], title, "{row}");
        assert!(row["recording_session"].is_null(), "{row}");
    }
    let index = app
        .filtered
        .iter()
        .position(|row| row["name"] == "capture.stop")
        .unwrap();
    app.selected = index;
    app.toggle_palette_favorite();
    app.settle_palette();
    assert_eq!(
        app.call("settings.get", json!({"key":"palette.favorites"}))["value"],
        "capture.start"
    );

    app.palette_recent = vec!["capture.stop".into()];
    app.refilter_now();
    assert!(
        app.filtered
            .iter()
            .any(|row| row["name"] == "capture.stop" && row["section"] == "Recent")
    );
}

#[test]
fn p20_preserves_repository_fields_and_whole_repository_diff() {
    let mut app = with_layouts(&[]);
    let at = search_for(&mut app, "restore checkpoint", "checkpoint.restore");
    app.run_palette_entry(at);
    app.settle_palette();
    let form = app.form.as_ref().expect("restore form");
    assert!(form.blocked.is_none());
    assert!(form.fields.iter().any(|field| field.key == "path"));
    assert!(form.fields.iter().any(|field| field.key == "id"));

    let at = search_for(&mut app, "open diff", "diff.view");
    app.run_palette_entry(at);
    app.settle_palette();
    let form = app.form.as_mut().expect("diff form");
    assert!(form.blocked.is_none());
    let folder = form
        .fields
        .iter_mut()
        .find(|field| field.key == "path")
        .unwrap();
    folder.text = "/another/repository".into();
    let file = form
        .fields
        .iter()
        .find(|field| field.key == "file")
        .unwrap();
    assert!(file.optional);
    assert_eq!(file.placeholder.as_deref(), Some("All changes"));
    assert!(form.validate());
    assert_eq!(form.values()["path"], "/another/repository");
    assert!(!form.values().contains_key("file"));
}

#[test]
fn p20_explicit_action_parameters_take_precedence() {
    let mut app = with_layouts(&[]);
    let tab = app.tab.clone();
    for row in [
        json!({"name":"layout.template.save","title":"Save Layout…","form":"ask"}),
        json!({"name":"workspace.defaults","key":"workspace.defaults#Workspace Colour…",
            "title":"Workspace Colour…","preset":{"color":"#112233","cwd":"/tmp"},"fields":["cwd","color","env"]}),
        json!({"name":"settings.set","title":"Change Setting…",
            "preset":{"key":"term.cursor_style","value":"underline","config":false}}),
    ] {
        let name = row["name"].as_str().unwrap();
        app.set_overlay(Overlay::Palette);
        app.start_palette_action(name.into(), &row, true);
        app.settle_palette();
        match name {
            "layout.template.save" => {
                let form = app.form.as_ref().expect("explicit ask opens the form");
                assert!(form.blocked.is_none());
                let field = form.fields.iter().find(|field| field.key == "tab").unwrap();
                assert_eq!(field.picked().unwrap().value, tab);
            }
            "workspace.defaults" => {
                let mut form = app
                    .form
                    .take()
                    .expect("explicit workspace fields open the form");
                assert_eq!(form.preset["cwd"], "/tmp");
                assert_eq!(form.preset["color"], "#112233");
                assert!(form.fields.iter().any(|field| field.key == "env"));
                assert!(form.validate());
                app.snapshot_mode = false;
                assert!(app.saves_portable_preferences("workspace.defaults"));
                app.run_form(form);
                let layout = app.call("layout.get", json!({}));
                let workspace = layout["model"]["workspaces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|workspace| workspace["id"] == app.workspace)
                    .unwrap();
                assert_eq!(workspace["color"], "#112233");
                assert_eq!(workspace["cwd"], "/tmp");
                app.snapshot_mode = true;
            }
            _ => {
                assert!(
                    app.pick.is_none(),
                    "the preset does not open the settings picker"
                );
                assert_eq!(app.overlay, Overlay::Confirm);
                named(&mut app, NamedKey::Tab);
                named(&mut app, NamedKey::Enter);
                assert_eq!(
                    app.call("settings.get", json!({"key":"term.cursor_style"}))["value"],
                    "underline"
                );
            }
        }
    }
}

#[test]
fn p20_unknown_settings_can_open_the_original_form() {
    let mut app = with_layouts(&[]);
    let at = search_for(&mut app, "change setting", "settings.set");
    app.run_palette_entry(at);
    app.settle_palette();
    type_text(&mut app, "term.title_template");
    let at = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Enter Setting and Value…")
        .unwrap();
    app.pick_choose(at);
    let form = app.form.as_ref().expect("the original setting form");
    assert!(
        form.fields
            .iter()
            .any(|field| field.key == "key" && field.text == "term.title_template")
    );
    assert!(form.fields.iter().any(|field| field.key == "value"));
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.query, "term.title_template");
    assert!(app.pick.is_some());
}

#[test]
fn p20_every_search_notice_opens_an_interactive_settings_control() {
    let mut app = with_layouts(&[]);
    let moves = app.call("actions.list", json!({"presentation": true}));
    let mut checked = Vec::new();
    for action in moves.as_array().unwrap() {
        let p = &action["presentation"];
        let Some(destination) = p["palette_destination"].as_str() else {
            continue;
        };
        let id = action["id"].as_str().unwrap();
        let title = p["title"].as_str().unwrap().trim_end_matches('…');
        let at = search_for(&mut app, title, id);
        assert_eq!(app.filtered[at]["palette_destination"], destination);
        app.run_palette_entry(at);
        assert_eq!(app.overlay, Overlay::Settings);
        let (i, target) = app
            .settings_sheet
            .as_ref()
            .unwrap()
            .found
            .iter()
            .enumerate()
            .find(|(_, row)| row.title == title)
            .map(|(i, row)| (i, row.target.clone()))
            .unwrap_or_else(|| panic!("No Settings result for {id}"));
        app.settings_activate(settings_sheet::Target::Found(i));
        let (controls, _) = app.settings_tree();
        assert!(
            controls.iter().any(|hit| hit.target == target),
            "No interactive control for {id}"
        );
        checked.push(id);
    }
    checked.sort_unstable();
    assert_eq!(
        checked,
        [
            "keys.preset",
            "keys.reset",
            "layout.scheme.set",
            "privacy.delete"
        ]
    );
}

#[test]
fn p20_moved_rows_remain_runnable_when_saved() {
    let mut app = with_layouts(&[]);
    app.call(
        "settings.set",
        json!({"key":"palette.favorites","value":"layout.scheme.set"}),
    );
    app.palette_recent = vec!["keys.preset".into()];
    app.query.clear();
    app.refilter_now();
    for (id, section) in [
        ("layout.scheme.set", "Favorites"),
        ("keys.preset", "Recent"),
    ] {
        let row = app.filtered.iter().find(|row| row["name"] == id).unwrap();
        assert_eq!(row["section"], section, "{row}");
        assert!(row["palette_destination"].is_null(), "{row}");
    }
    let at = search_for(&mut app, "choose split style", "layout.scheme.set");
    app.run_palette_entry(at);
    app.settle_palette();
    assert_eq!(app.overlay, Overlay::Palette);
    assert!(app.pick.is_some());
}

#[test]
fn p20_quiet_alerts_offer_a_different_agent_custom_minutes_and_resume() {
    let mut app = with_layouts(&[]);
    for name in ["quiet-a", "quiet-b"] {
        let started = app.call("agent.start", json!({
            "name": name, "kind": "shell", "argv": ["/bin/sh", "-c", "sleep 30"], "placement": "split"
        }));
        assert_eq!(started["agent"], name, "{started}");
    }
    app.agent_status.insert(
        app.focused.clone(),
        ("quiet-a".into(), "running".into(), String::new()),
    );
    let quiet_b = |app: &mut App| {
        let at = search_for(app, "snooze agent alerts", "agent.snooze");
        app.run_palette_entry(at);
        app.settle_palette();
        assert_eq!(app.filtered[app.selected]["title"], "quiet-a");
        let other = app
            .filtered
            .iter()
            .position(|row| row["title"] == "quiet-b")
            .unwrap();
        app.pick_choose(other);
        assert!(app.pick.as_ref().unwrap().title().contains("quiet-b"));
    };
    quiet_b(&mut app);
    let custom = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Custom duration…")
        .unwrap();
    app.pick_choose(custom);
    type_text(&mut app, "23");
    assert_eq!(app.form.as_ref().unwrap().values()["quiet_duration"], 23.0);
    named(&mut app, NamedKey::Enter);
    let inbox = app.call("agent.inbox", json!({}));
    assert!(
        inbox["groups"]["snoozed"]
            .as_array()
            .unwrap_or_else(|| panic!("{inbox}"))
            .iter()
            .any(|agent| agent["agent"] == "quiet-b"),
        "{inbox}"
    );
    quiet_b(&mut app);
    let resume = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Resume alerts now")
        .unwrap();
    app.pick_choose(resume);
    let inbox = app.call("agent.inbox", json!({}));
    assert!(
        !inbox["groups"]["snoozed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["agent"] == "quiet-b")
    );
}

#[test]
fn p20_paste_saved_text_lists_named_and_rolling_buffers() {
    let mut app = with_layouts(&[]);
    app.call("buffer.set", json!({"name":"snippet","text":"named text"}));
    app.call("buffer.set", json!({"text":"rolling text"}));
    let at = search_for(&mut app, "paste saved text", "buffer.paste");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_some());
    assert!(titles(&app).contains(&"snippet".to_owned()));
    assert!(titles(&app).contains(&"_1".to_owned()));
}

#[test]
fn p20_recording_toggle_is_a_separate_window_row() {
    let mut app = with_layouts(&[]);
    let at = search_for(&mut app, "record pane", "capture.toggle");
    assert_eq!(app.filtered[at]["title"], "Record Pane");
    assert_eq!(app.filtered[at]["available"], true);
    app.run_palette_entry(at);
    app.settle_palette();
    assert_eq!(app.form.as_ref().unwrap().action, "capture.start");
    assert!(!app.palette_recent.iter().any(|id| id == "capture.toggle"));
}

#[test]
fn p20_configured_theme_import_keeps_its_raw_text_form() {
    let mut app = with_layouts(&[]);
    let row = json!({
        "name": "theme.import", "title": "Import Terminal Theme…",
        "key":"theme.import#Import Terminal Theme File…",
        "form": "ask", "preset": {"save": false},
    });
    app.start_palette_action("theme.import".into(), &row, true);
    app.settle_palette();
    let form = app.form.as_mut().unwrap();
    let field = form
        .fields
        .iter_mut()
        .find(|field| field.key == "text")
        .unwrap();
    assert!(matches!(field.control, form::Control::Text));
    field.text = "background #123456".into();
    assert!(form.validate());
    assert_eq!(form.values()["text"], "background #123456");
    assert_eq!(form.values()["save"], false);
}

#[test]
fn p20_file_theme_import_has_its_own_row_and_keeps_the_saved_text_form() {
    let mut app = with_layouts(&[]);
    let file = "theme.import#Import Terminal Theme File…";
    search_for(&mut app, "import terminal theme file", "theme.import");
    let at = app
        .filtered
        .iter()
        .position(|row| row["key"] == file)
        .unwrap();
    app.run_palette_entry(at);
    app.settle_palette();
    let form = app.form.as_ref().expect("local file import form");
    let text = form
        .fields
        .iter()
        .find(|field| field.key == "text")
        .unwrap();
    assert!(matches!(text.control, form::Control::Folder));
    assert!(
        form.fields
            .iter()
            .any(|field| field.key == "name" && field.optional)
    );

    for section in ["Favorites", "Recent"] {
        let favorites = if section == "Favorites" {
            "theme.import"
        } else {
            ""
        };
        app.call(
            "settings.set",
            json!({"key":"palette.favorites", "value":favorites}),
        );
        app.palette_recent = vec!["theme.import".into()];
        app.set_overlay(Overlay::None);
        app.set_overlay(Overlay::Palette);
        app.query.clear();
        app.refilter_now();
        let at = app
            .filtered
            .iter()
            .position(|row| {
                row["name"] == "theme.import" && row["key"].is_null() && row["section"] == section
            })
            .unwrap();
        app.run_palette_entry(at);
        app.settle_palette();
        let form = app.form.as_ref().expect("original theme input form");
        let text = form
            .fields
            .iter()
            .find(|field| field.key == "text")
            .unwrap();
        assert!(matches!(text.control, form::Control::Text));
        assert!(!form.values().contains_key("save"));
    }
}
