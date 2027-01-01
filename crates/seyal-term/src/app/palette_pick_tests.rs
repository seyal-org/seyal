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
fn former_settings_command_opens_its_settings_home_without_running_it() {
    let mut app = with_layouts(&[]);
    app.query = "set dispatch policy".into();
    app.refilter_now();
    let index = app
        .filtered
        .iter()
        .position(|row| row["name"] == "dispatch.policy")
        .unwrap();
    assert_eq!(
        app.filtered[index]["description"],
        "Moved to Settings › Agents › Queued tasks."
    );
    app.run_palette_entry(index);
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
fn record_pane_favorite_has_status_in_the_empty_palette() {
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
    assert_eq!(row["description"], "Start recording this pane’s output.");
}
