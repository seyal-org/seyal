//! The palette end to end through the window: Core's `actions.search` in, rows and forms out.

use super::*;
use crate::app::form::Outcome;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;

fn opened() -> App {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.set_overlay(Overlay::Palette);
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    app
}

/// The rows that are not a jump to a tab, nor the rows that lead for this place (P20 I1.1).
fn actions_only(app: &App) -> Vec<Value> {
    app.filtered
        .iter()
        .filter(|row| !row["tab"].is_object())
        .filter(|row| !row["section"].as_str().unwrap_or("").starts_with("For "))
        .cloned()
        .collect()
}

fn titles(app: &App) -> Vec<String> {
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_empty_palette_offers_popular_commands_by_their_titles() {
    let app = opened();
    assert!(!app.filtered.is_empty());
    // What fits this place leads, then the open tabs, then the actions.
    let after_place = app
        .filtered
        .iter()
        .find(|row| !row["section"].as_str().unwrap_or("").starts_with("For "))
        .expect("rows after the place's");
    assert_eq!(after_place["section"], "Tabs");
    let actions = actions_only(&app);
    assert_eq!(actions[0]["section"], "Popular");
    for row in &actions {
        let title = row["title"].as_str().unwrap();
        assert!(
            !title.contains('.') && !title.is_empty(),
            "{title} reads like an id"
        );
    }
}

#[test]
fn advanced_commands_are_found_by_search_after_the_primary_ones_and_not_listed_when_browsing() {
    let mut app = opened();
    assert!(app.filtered.iter().all(|r| r["advanced"] != true));
    search_for(&mut app, "hand over");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "agent.handover")
        .expect("an advanced catalogue command is found by search");
    assert_eq!(app.filtered[at]["section"], "Advanced");
}

#[test]
fn an_action_without_a_catalogue_entry_is_never_listed() {
    let ids: Vec<String> = app_ids_without_entries();
    assert!(!ids.is_empty(), "some actions have no catalogue entry");
    let mut app = opened();
    for query in std::iter::once(String::new()).chain(ids.iter().take(8).cloned()) {
        app.query = query.clone();
        app.refilter_now();
        for row in &app.palette_raw {
            let id = row["id"].as_str().unwrap_or("");
            assert!(!ids.iter().any(|u| u == id), "{id} listed for {query:?}");
        }
        for row in &app.filtered {
            let name = row["name"].as_str().unwrap_or("");
            assert!(
                !ids.iter().any(|u| u == name),
                "{name} listed for {query:?}"
            );
        }
    }
}

/// Ids of actions Core has and the catalogue does not list: `actions.search` without
/// `catalogued` returns every action, with it only the listed ones.
fn app_ids_without_entries() -> Vec<String> {
    let (app, _) = app_with_real_tabs(1);
    let ids = |catalogued: bool| -> Vec<String> {
        let mut found = Vec::new();
        let mut offset = 0;
        loop {
            let page = app.call(
                "actions.search",
                json!({"visibility": ["primary", "advanced", "automation"],
                    "catalogued": catalogued, "limit": 100, "offset": offset, "brief": true}),
            );
            let rows = page["results"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                return found;
            }
            offset += rows.len();
            found.extend(
                rows.iter()
                    .filter_map(|r| r["id"].as_str().map(str::to_owned)),
            );
        }
    };
    let listed = ids(true);
    ids(false)
        .into_iter()
        .filter(|i| !listed.contains(i))
        .collect()
}

#[test]
fn the_whole_list_is_reachable_by_a_more_commands_row() {
    let mut app = opened();
    // A search finds the advanced commands too, more than one page of them.
    app.query = "e".into();
    app.refilter_now();
    let first = app.palette_raw.len();
    assert!(
        app.palette_matches > first,
        "more commands exist than one page"
    );
    let more = app.filtered.last().cloned().unwrap();
    assert_eq!(more["more"], true);
    assert_eq!(
        more["title"],
        format!("{} more commands", app.palette_matches - first)
    );
    let at = app.filtered.len() - 1;
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.palette_raw.len() > first, "the next page was added");
    assert!(matches!(app.overlay, Overlay::Palette) && app.form.is_none());
}

#[test]
fn an_unavailable_row_carries_core_reason_and_cannot_be_run() {
    // One tab only: Core says why "close other tabs" cannot run.
    let (mut app, _) = app_with_real_tabs(1);
    app.set_overlay(Overlay::Palette);
    app.query = "close other tabs".into();
    app.refilter_now();
    let index = app
        .filtered
        .iter()
        .position(|r| r["name"] == "tab.close_others")
        .expect("found by search");
    assert_eq!(app.filtered[index]["available"], false);
    assert!(
        app.filtered[index]["reason"]
            .as_str()
            .is_some_and(|r| !r.is_empty())
    );
    app.run_palette_entry(index);
    app.settle_palette();
    assert!(app.overlay == Overlay::Palette, "nothing ran");
    assert!(app.form.is_none());
}

#[test]
fn a_run_command_is_listed_under_recent_next_time() {
    let mut app = opened();
    app.palette_recent.clear();
    palette_rows::remember(&mut app.palette_recent, "tab.create");
    app.refilter_now();
    let actions = actions_only(&app);
    assert_eq!(actions[0]["section"], "Recent");
    assert_eq!(actions[0]["name"], "tab.create");
}

/// Typing "launch agent" finds Start Agent with the default filter, without Tab first (#145).
#[test]
fn launch_agent_finds_start_agent() {
    let mut app = opened();
    app.push_palette_query("launch agent");
    app.refilter_now();
    let actions = actions_only(&app);
    assert_eq!(
        actions.first().map(|r| r["name"].clone()),
        Some(json!("agent.start")),
        "{:?}",
        titles(&app)
    );
    assert_ne!(actions[0]["advanced"], true);
}

#[test]
fn start_agent_opens_a_form_built_from_what_core_detects() {
    let mut app = opened();
    app.open_palette_for("agent.start");
    app.settle_palette();
    let form = app.form.as_ref().expect("a form");
    assert!(matches!(form.kind, form::Kind::StartAgent { .. }));
    assert_eq!(form.title, "New Agent Task");
    let kinds: Vec<_> = form.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(kinds[..3], ["prompt", "kind", "worktree"], "{kinds:?}");
    let detected = app.call("agent.presets", json!({}));
    let all = detected.as_array().cloned().unwrap_or_default();
    let installed = all.iter().filter(|p| p["installed"] == true).count();
    let offered = form
        .fields
        .iter()
        .find(|f| f.key == "kind")
        .unwrap()
        .options()
        .len();
    let expected = if (1..=4).contains(&installed) {
        installed
    } else {
        all.len()
    };
    assert_eq!(offered, expected, "the agents Core reports, no more");
}

/// A task Core refuses comes back as it was, with the reason on the field it concerns, and is
/// not also shown as a separate notice (#548).
#[test]
fn a_task_that_fails_to_start_reopens_with_what_was_typed() {
    let mut app = opened();
    let presets = vec![
        json!({"kind": "seyal-test-no-such-agent", "installed": true,
        "permissions": [], "default_permission": null}),
    ];
    let ctx = app.form_context();
    let mut form = agent_form::start_agent(presets, &ctx, None, "rename the module");
    assert!(form.validate());
    app.set_overlay(Overlay::Palette);
    app.run_form(form);
    let back = app.form.as_ref().expect("the form is back");
    assert_eq!(back.fields[0].text, "rename the module");
    let kind = back.fields.iter().find(|f| f.key == "kind").unwrap();
    assert!(
        kind.error
            .as_deref()
            .is_some_and(|e| e.starts_with("Couldn't start: ")),
        "{:?}",
        kind.error
    );
    assert!(app.overlay == Overlay::Palette);
}

/// Two tasks started before either answers: each failure comes back on its own form.
#[test]
fn each_failed_task_reopens_its_own_form() {
    let mut app = opened();
    let ctx = app.form_context();
    let preset = || {
        vec![
            json!({"kind": "alpha", "installed": true, "permissions": [],
        "default_permission": null}),
        ]
    };
    for task in ["first task", "second task"] {
        let form = agent_form::start_agent(preset(), &ctx, None, task);
        app.agent_task_started.push_back(form);
    }
    app.set_overlay(Overlay::None);
    let failed = json!({"error": {"message": "no such agent"}});
    assert!(app.task_answered("agent.start", &failed));
    assert_eq!(app.form.as_ref().unwrap().fields[0].text, "first task");
    app.form = None;
    app.set_overlay(Overlay::None);
    assert!(app.task_answered("agent.start", &failed));
    assert_eq!(app.form.as_ref().unwrap().fields[0].text, "second task");
    assert!(
        !app.task_answered("agent.start", &failed),
        "nothing left waiting"
    );
}

#[test]
fn escape_cancels_a_form_and_closes_the_palette() {
    let mut app = opened();
    app.open_palette_for("agent.start");
    app.settle_palette();
    app.form_key(&WinitKey::Named(NamedKey::Escape));
    assert!(app.form.is_none());
    assert!(app.overlay == Overlay::None);
}

#[test]
fn tab_walks_the_form_fields_then_the_buttons_and_wraps() {
    let mut app = opened();
    app.open_palette_for("agent.start");
    app.settle_palette();
    // A folder field is two stops (its text, then Choose...).
    let form = app.form.as_ref().unwrap();
    let folders = form
        .fields
        .iter()
        .filter(|f| matches!(f.control, form::Control::Folder))
        .count();
    let stops = form.fields.len() + 2 + folders;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..stops {
        app.form_key(&WinitKey::Named(NamedKey::Tab));
        let form = app.form.as_ref().unwrap();
        seen.insert((form.focus, form.on_choose));
    }
    assert_eq!(seen.len(), stops, "every stop is visited once");
    let form = app.form.as_ref().unwrap();
    assert_eq!((form.focus, form.on_choose), (0, false), "and it wraps");
}

#[test]
fn a_form_with_a_missing_required_value_stays_open_with_an_inline_error() {
    let mut app = opened();
    let mut form = form::Form::new(
        "workspace.rename",
        "Rename",
        "Rename",
        vec![form::Field::new("name", "Name", form::Control::Text)],
    );
    assert_eq!(form.key(form::FormKey::Enter), Outcome::Changed);
    assert_eq!(form.fields[0].error.as_deref(), Some("Name is required."));
    app.form = Some(form);
    app.form_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.form.is_some() && app.overlay == Overlay::Palette);
    assert!(titles(&app).len() < 1000);
}

fn press(app: &mut App, key: WinitKey, mods: ModifiersState) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn chord_mods() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn ch(c: &str) -> WinitKey {
    WinitKey::Character(c.into())
}

fn row_titled(app: &App, title: &str) -> usize {
    app.filtered
        .iter()
        .position(|r| r["title"] == title)
        .unwrap_or_else(|| panic!("no row {title}: {:?}", titles(app)))
}

fn search_for(app: &mut App, query: &str) {
    app.query = query.into();
    app.refilter_now();
}

#[test]
fn jump_lists_bounded_objective_panes_and_enters_a_unique_match() {
    let (mut app, tabs) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    let pane = super::ui_tests::pane_of_tab(&app, &tabs[0]).expect("tab pane");
    let objective = "violet projector parser migration";
    app.call(
        "pane.objective.set",
        json!({"pane":pane,"objective":objective}),
    );

    search_for(&mut app, "violet projector parser migration");
    let row = app
        .filtered
        .iter()
        .find(|row| row["kind"] == "pane" && row["pane"] == pane)
        .expect("pane objective appears with command results");
    assert_eq!(row["objective_match"], objective);
    assert_eq!(row["section"], "Panes");
    assert_eq!(app.filtered[app.selected]["pane"], pane);

    app.run_palette_entry(app.selected);
    assert_eq!(app.focused, pane);
    assert_eq!(app.overlay, Overlay::None);
}

fn pane_count(app: &mut App) -> usize {
    app.refresh_layout();
    app.last_layout["model"]["panes"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn new_tab_split_pane_split_pane_down_and_close_pane_run_without_a_form() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    app.call("settings.set", json!({"key":"confirm.pane","value":false}));

    let tabs = |app: &mut App| {
        app.refresh_layout();
        active_workspace_tabs(&app.last_layout).len()
    };
    let before = tabs(&mut app);
    search_for(&mut app, "new tab");
    let at = row_titled(&app, "New Tab");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.form.is_none(), "New Tab asks nothing");
    assert_eq!(tabs(&mut app), before + 1);

    for (title, query) in [
        ("Split Pane", "split pane"),
        ("Split Pane Down", "split pane"),
    ] {
        app.set_overlay(Overlay::Palette);
        let before = pane_count(&mut app);
        search_for(&mut app, query);
        let at = row_titled(&app, title);
        app.run_palette_entry(at);
        app.settle_palette();
        assert!(app.form.is_none(), "{title} asks nothing");
        assert_eq!(pane_count(&mut app), before + 1, "{title} made a pane");
    }

    app.set_overlay(Overlay::Palette);
    let before = pane_count(&mut app);
    search_for(&mut app, "close pane");
    let at = row_titled(&app, "Close Pane");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(
        app.form.is_none(),
        "Close Pane acts on the current pane and asks nothing"
    );
    assert!(
        app.overlay == Overlay::Confirm || pane_count(&mut app) == before - 1,
        "it either confirms or closes the pane"
    );
}

#[test]
fn split_pane_down_splits_downwards() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.set_overlay(Overlay::Palette);
    search_for(&mut app, "split pane");
    let down = app.filtered[row_titled(&app, "Split Pane Down")].clone();
    assert_eq!(down["preset"]["dir"], "down");
    let right = app.filtered[row_titled(&app, "Split Pane")].clone();
    assert_eq!(right["preset"]["dir"], "right");
}

#[test]
fn stop_agent_picks_from_live_agents_and_hand_over_asks_only_what_it_needs() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    for name in ["bot", "other"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.set_overlay(Overlay::Palette);
    search_for(&mut app, "stop agent");
    let at = row_titled(&app, "Stop Agent");
    app.run_palette_entry(at);
    app.settle_palette();
    // Which agent is one choice: it is asked in place, with no form and no free-text id.
    assert!(app.form.is_none(), "no form screen for one choice");
    let names: Vec<_> = app
        .filtered
        .iter()
        .filter_map(|r| r["name"].as_str())
        .collect();
    assert!(
        names.contains(&"bot") && names.contains(&"other"),
        "{names:?}"
    );
    app.pick = None;
    app.set_overlay(Overlay::Palette);
    // The pane in focus runs "bot", so "bot" is the agent handing over.
    let focused = app.focused.clone();
    app.agent_status
        .insert(focused, ("bot".into(), "running".into(), String::new()));
    search_for(&mut app, "hand over");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "agent.handover")
        .unwrap();
    app.run_palette_entry(at);
    app.settle_palette();
    let form = app.form.as_ref().expect("a task is asked");
    let keys: Vec<_> = form.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(
        keys,
        ["to", "task"],
        "agent picker and the task, not From/New/Context"
    );
    assert!(matches!(form.fields[0].control, form::Control::Pick(_)));
    assert!(!form.fields[0].optional);
    // Nothing is pre-selected for the receiver, so Run waits until one is chosen.
    assert!(form.fields[0].picked().is_none());
    assert!(!form.can_run(), "Run is off until an agent is chosen");
    let from = form
        .preset
        .get("from")
        .and_then(Value::as_str)
        .expect("the focused agent is handing over");
    assert!(
        !form.fields[0].options().is_empty()
            && form.fields[0].options().iter().all(|c| c.value != from),
        "the agent handing over is not a target"
    );
}

#[test]
fn hand_over_cannot_go_to_the_agent_handing_over() {
    let mut form = form_build::generic(
        &json!({"name": "agent.handover", "title": "Hand Over", "args": [
            {"name": "to", "type": "string", "required": true, "kind": "agent", "choices": []},
            {"name": "task", "type": "string", "required": true, "kind": null, "choices": []}]}),
        &form_build::Context {
            agents: vec![form::Choice::new("a", "a"), form::Choice::new("b", "b")],
            agent: Some("a".into()),
            ..Default::default()
        },
    );
    form.preset.insert("from".into(), json!("a"));
    form.fields[1].text = "do it".into();
    assert!(!form.can_run());
    assert_eq!(form.key(form::FormKey::Down), Outcome::Changed);
    assert_eq!(form.fields[0].picked().unwrap().value, "a");
    assert!(!form.can_run(), "the same agent on both ends");
    assert!(!form.validate());
    form.key(form::FormKey::Down);
    assert_eq!(form.fields[0].picked().unwrap().value, "b");
    assert!(form.can_run() && form.validate());
}

#[test]
fn rename_agent_asks_for_the_agent_and_a_text_name() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.call(
        "agent.start",
        json!({"name":"bot","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
    );
    app.set_overlay(Overlay::Palette);
    search_for(&mut app, "rename agent");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "agent.rename")
        .expect("Rename Agent is listed");
    app.run_palette_entry(at);
    app.settle_palette();
    let form = app.form.as_ref().expect("the form opens");
    let by_key = |k: &str| form.fields.iter().find(|f| f.key == k).unwrap();
    assert!(matches!(by_key("agent").control, form::Control::Pick(_)));
    assert!(
        matches!(by_key("to").control, form::Control::Text),
        "the new name is text, not a second agent picker"
    );
    assert_eq!(by_key("to").label, "New name");
    assert!(!form.can_run(), "Run waits for a new name");
}

#[test]
fn no_palette_form_field_is_a_text_box_for_something_that_is_not_text() {
    let app = opened();
    let all = app.call("actions.list", json!({"presentation": true}));
    let ctx = form_build::Context::default();
    let mut forms = 0;
    for action in all.as_array().unwrap() {
        let shown = &action["presentation"];
        let row = json!({"name": action["name"], "args": action["args"], "form": shown["form"],
            "fields": shown["fields"], "require": shown["require"], "preset": shown["preset"]});
        let form = form_build::generic(&row, &ctx);
        forms += 1;
        for field in &form.fields {
            if field.control == form::Control::Text {
                let arg = action["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["name"] == field.key.as_str())
                    .unwrap();
                assert!(
                    (arg["type"] == "string" || field.help.is_some()) && arg["kind"].is_null(),
                    "{} / {} is a text box for a {}",
                    action["name"],
                    field.key,
                    arg["type"]
                );
            }
        }
    }
    assert!(forms > 100);
}

#[test]
fn a_chord_never_types_a_letter_into_a_form_field_and_a_and_v_work() {
    let mut app = opened();
    let mut form = form::Form::new(
        "x.y",
        "T",
        "Run",
        vec![form::Field::new("name", "Name", form::Control::Text)],
    );
    form.fields[0].optional = true;
    app.form = Some(form);
    app.fake_clipboard = Some("pasted".into());
    for c in ["v", "a", "c", "x", "z", "k"] {
        press(&mut app, ch(c), chord_mods());
    }
    // Only the paste put text there; the rest typed nothing.
    let typed = app.form.as_ref().unwrap().fields[0].text.clone();
    assert!(!typed.contains(['c', 'x', 'z', 'k']), "{typed:?}");
    press(&mut app, ch("h"), ModifiersState::empty());
    press(&mut app, ch("i"), ModifiersState::empty());
    let typed = app.form.as_ref().unwrap().fields[0].text.clone();
    assert!(typed.ends_with("hi"), "plain keys still type: {typed:?}");
    press(&mut app, ch("a"), chord_mods());
    press(&mut app, ch("k"), ModifiersState::empty());
    assert_eq!(
        app.form.as_ref().unwrap().fields[0].text,
        "k",
        "Select All then typing replaces"
    );
}

#[test]
fn cmd_v_pastes_one_clean_line_into_the_focused_field_or_nothing() {
    let mut app = opened();
    app.fake_clipboard = Some("first line\nsecond\u{202e}".into());
    app.form = Some(form::Form::new(
        "x.y",
        "T",
        "Run",
        vec![form::Field::new("name", "Name", form::Control::Text)],
    ));
    press(&mut app, ch("v"), chord_mods());
    let field = &app.form.as_ref().unwrap().fields[0];
    assert_eq!(field.text, "", "never the first of several lines");
    assert_eq!(field.error.as_deref(), Some(form::PASTE_LINE));
    app.fake_clipboard = Some("first line\u{202e}\n".into());
    press(&mut app, ch("v"), chord_mods());
    let field = &app.form.as_ref().unwrap().fields[0];
    assert_eq!(field.text, "", "never cleaned");
    assert_eq!(field.error.as_deref(), Some(form::UNSHOWN_TEXT));
    app.fake_clipboard = Some("first line\n".into());
    press(&mut app, ch("v"), chord_mods());
    assert_eq!(app.form.as_ref().unwrap().fields[0].text, "first line");
}

#[test]
fn native_text_and_cmd_v_keep_multiline_content_for_the_utf8_limit_check() {
    let mut app = opened();
    app.form = Some(form::Form::new(
        "agent.handover",
        "Hand Off",
        "Review",
        vec![form::Field::new(
            "task",
            "Brief",
            form::Control::Multiline {
                max_bytes: 10,
                rows: 3,
            },
        )],
    ));
    app.form_text("first line\n second");
    let field = &app.form.as_ref().unwrap().fields[0];
    assert_eq!(
        field.text, "",
        "oversize native text is rejected as a whole"
    );
    assert!(field.error.as_deref().unwrap().contains("10 UTF-8 bytes"));

    app.form.as_mut().unwrap().fields[0].text.clear();
    app.form.as_mut().unwrap().fields[0].error = None;
    app.fake_clipboard = Some("one\n  two".into());
    press(&mut app, ch("v"), chord_mods());
    assert_eq!(app.form.as_ref().unwrap().fields[0].text, "one\n  two");
}

#[test]
fn escape_returns_from_a_form_to_the_list_and_a_second_escape_closes() {
    let mut app = opened();
    search_for(&mut app, "start agent");
    let at = row_titled(&app, "New Agent Task\u{2026}");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.form.is_some());
    press(
        &mut app,
        WinitKey::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    assert!(app.form.is_none() && app.overlay == Overlay::Palette);
    assert_eq!(app.query, "start agent", "the search is as it was");
    press(
        &mut app,
        WinitKey::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    assert!(app.overlay == Overlay::None);
}

#[test]
fn typing_in_the_palette_never_waits_for_a_slow_service_and_the_newest_search_wins() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};
    let mut app = opened();
    let asked = Arc::new(AtomicUsize::new(0));
    let answered = Arc::new(AtomicUsize::new(0));
    // The service answers only once the test opens this gate, so how long typing takes on a
    // loaded machine cannot change the outcome. A bounded wait keeps a regression from hanging.
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (counter, done, held) = (asked.clone(), answered.clone(), gate.clone());
    app.palette_hook = Some(Arc::new(move |request: &Value| {
        counter.fetch_add(1, Ordering::SeqCst);
        let (open, signal) = &*held;
        let _ = signal
            .wait_timeout_while(open.lock().unwrap(), Duration::from_secs(20), |open| !*open)
            .unwrap();
        done.fetch_add(1, Ordering::SeqCst);
        let query = request["query"].as_str().unwrap_or("").to_owned();
        json!({"search":{"results":[{"id":"x.y","scope":"control","available":true,
            "presentation":{"title":format!("Answer to {query}"),"description":"d",
                "group":"G","visibility":"primary"}}]},"agents":[]})
    }));
    let before = titles(&app);
    for c in ["a", "b", "c"] {
        press(&mut app, ch(c), ModifiersState::empty());
    }
    // Every key was handled while the service had answered nothing: typing never waited for it.
    assert_eq!(
        answered.load(Ordering::SeqCst),
        0,
        "typing waited for the service"
    );
    assert!(app.palette_pending);
    assert_eq!(titles(&app), before, "the list stays as it was meanwhile");
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    app.settle_palette();
    let shown = titles(&app);
    assert_eq!(shown[0], "Answer to abc");
    assert!(
        shown.iter().filter(|t| t.starts_with("Answer to")).count() == 1,
        "only the newest search is shown: {shown:?}"
    );
    assert!(
        asked.load(Ordering::SeqCst) <= 2,
        "stale searches are not sent"
    );
}

#[test]
fn a_default_key_the_person_rebound_is_not_shown_for_the_old_chord() {
    let mut app = opened();
    app.user_bindings = vec![
        json!({"chord": "cmd+t", "action": "pane.zoom", "default": false}),
        json!({"chord": "ctrl+shift+t", "action": "pane.zoom", "default": false}),
    ];
    // Core's live table agrees: the Core binding of ctrl+shift+t moves to Zoom Pane.
    let bound = app.call(
        "keys.bind",
        json!({"chord": "ctrl+shift+t", "action": "pane.zoom", "replace": true}),
    );
    assert!(bound.get("error").is_none(), "{bound}");
    search_for(&mut app, "new tab");
    let at = row_titled(&app, "New Tab");
    let chips = app.filtered[at]["chips"].as_array().unwrap().clone();
    assert!(
        !chips.iter().any(|c| c == "T"),
        "the default key is taken by another binding, so no T key cap: {chips:?}"
    );
}

#[test]
fn choosing_a_command_never_waits_on_the_ui_thread_and_shows_loading() {
    let mut app = opened();
    app.query = "stop agent".into();
    app.refilter_now();
    let at = row_titled(&app, "Stop Agent");
    app.run_palette_entry(at);
    // The fetch is on the worker: nothing is built yet, the list gives way to Loading.
    assert!(app.form_prep.is_some());
    assert!(app.form.is_none());
    assert!(app.filtered.is_empty());
    app.settle_palette();
    assert!(app.form_prep.is_none());
    // One choice is asked in place; more than one value is a form.
    assert!(app.pick.is_some() || app.form.is_some() || app.overlay == Overlay::None);
}

#[test]
fn closing_while_a_form_loads_drops_it() {
    let mut app = opened();
    app.query = "stop agent".into();
    app.refilter_now();
    let at = row_titled(&app, "Stop Agent");
    app.run_palette_entry(at);
    app.set_overlay(Overlay::None);
    app.settle_palette();
    assert!(
        app.form.is_none(),
        "a form that finishes after Esc must not appear"
    );
}

#[test]
fn a_huge_paste_into_the_search_is_cut_and_cleaned() {
    let mut app = opened();
    app.push_palette_query(&format!("a\u{202e}b\u{7}{}", "x".repeat(5000)));
    assert!(app.query.chars().count() <= 200);
    assert!(!app.query.contains('\u{202e}') && !app.query.contains('\u{7}'));
    app.push_palette_query("more");
    assert!(app.query.chars().count() <= 200);
}

#[test]
fn the_key_after_the_leader_is_not_typed_into_the_search() {
    let mut app = opened();
    app.palette_list_key(&ch("x"), true);
    assert!(app.query.is_empty());
    app.palette_list_key(&ch("x"), false);
    assert_eq!(app.query, "x");
}

#[test]
fn typing_while_a_form_loads_edits_nothing() {
    let mut app = opened();
    app.query = "stop agent".into();
    app.refilter_now();
    let at = row_titled(&app, "Stop Agent");
    app.run_palette_entry(at);
    assert!(app.form_prep.is_some());
    let seq = app.palette_seq;
    app.palette_list_key(&ch("z"), false);
    assert_eq!(app.query, "stop agent");
    assert_eq!(app.palette_seq, seq, "no new search was started");
    app.settle_palette();
}

#[test]
fn a_dispatcher_waits_for_the_job_it_is_running_when_it_is_dropped() {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = done.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let queue = dispatch::Dispatch::start(backend::Backend::Local(Runtime::new()), "test-stop")
        .expect("a worker");
    assert!(queue.submit(move |_| {
        let _ = started_tx.send(());
        std::thread::sleep(Duration::from_millis(150));
        flag.store(true, std::sync::atomic::Ordering::Release);
    }));
    // The job is certainly running before the drop: the drop must not return before it ends.
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the job started");
    drop(queue);
    assert!(done.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn stopping_several_workers_costs_one_wait_not_one_each() {
    let mut workers: Vec<Option<dispatch::Dispatch>> = (0..5)
        .map(|_| dispatch::Dispatch::start(backend::Backend::Local(Runtime::new()), "test-stuck"))
        .collect();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    for worker in workers.iter().flatten() {
        let started = started_tx.clone();
        // A job that outlasts the wait, as a stuck service would.
        assert!(worker.submit(move |_| {
            let _ = started.send(());
            std::thread::sleep(Duration::from_secs(4));
        }));
    }
    for _ in 0..5 {
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    let began = Instant::now();
    let [a, b, c, d, e] = &mut workers[..] else {
        unreachable!()
    };
    dispatch::stop_all([a, b, c, d, e]);
    assert!(
        began.elapsed() < Duration::from_millis(3000),
        "five stuck workers took {:?}",
        began.elapsed()
    );
}

#[test]
fn what_an_action_accepts_is_asked_once_and_a_failed_ask_is_not_remembered() {
    let mut app = opened();
    assert!(app.action_accepts_param("settings.set", "config"));
    assert!(!app.action_accepts_param("settings.set", "nonsense"));
    let rows = app.call("settings.list", json!({}));
    let portable = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["portable"] == true)
        .expect("a portable setting exists")["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let plain = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["portable"] != true)
        .expect("a non-portable setting exists")["key"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(app.is_portable_setting(&portable));
    assert!(!app.is_portable_setting(&plain));
    // The ask failed at start: nothing was stored, so nothing says "no".
    app.param_cache.lock().unwrap().clear();
    *app.portable_keys.lock().unwrap() = None;
    assert_eq!(app.unknown_param_methods().len(), 4);
    assert!(app.portable_unknown());
    // The palette's worker asks again, off the UI thread, and the answers come back.
    app.refilter_now();
    assert!(app.unknown_param_methods().is_empty());
    assert!(app.action_accepts_param("settings.set", "config"));
    assert!(app.is_portable_setting(&portable));
}

#[test]
fn a_rename_to_the_name_the_agent_already_has_cannot_run() {
    let mut form = form_build::generic(
        &json!({"name": "agent.rename", "title": "Rename Agent", "args": [
            {"name": "agent", "type": "string", "required": true, "kind": "agent", "choices": []},
            {"name": "to", "type": "string", "required": true, "kind": null, "choices": []}]}),
        &form_build::Context {
            agents: vec![form::Choice::new("bot", "bot")],
            agent: Some("bot".into()),
            ..Default::default()
        },
    );
    assert!(!form.can_run(), "no new name yet");
    form.fields[1].text = "bot".into();
    assert!(!form.can_run(), "the same name");
    form.fields[1].text = "robot".into();
    assert!(form.can_run());
}

#[test]
fn every_action_offered_in_the_ui_has_a_form_that_can_be_completed() {
    let app = opened();
    let all = app.call("actions.list", json!({"presentation": true}));
    let ctx = form_build::Context::default();
    let mut dead_ends = Vec::new();
    for action in all.as_array().unwrap() {
        let shown = &action["presentation"];
        if shown["visibility"] == "automation" {
            continue;
        }
        let row = json!({"name": action["name"], "args": action["args"], "form": shown["form"],
            "fields": shown["fields"], "require": shown["require"], "preset": shown["preset"]});
        let form = form_build::generic(&row, &ctx);
        if let Some(why) = &form.blocked {
            dead_ends.push(format!("{}: {why}", action["name"]));
        }
    }
    assert!(
        dead_ends.is_empty(),
        "forms nobody can complete: {dead_ends:#?}"
    );
}

#[test]
fn a_confirmation_in_the_ui_says_what_will_happen() {
    let mut app = opened();
    let all = app.call("actions.list", json!({"presentation": true}));
    let mut vague = Vec::new();
    for action in all.as_array().unwrap() {
        if action["presentation"]["visibility"] == "automation" {
            continue;
        }
        let name = action["name"].as_str().unwrap();
        if !action["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "confirm")
        {
            continue;
        }
        // These have cards of their own.
        if matches!(
            name,
            "pane.terminate" | "pane.close_others" | "tab.close" | "tab.close_others"
        ) {
            continue;
        }
        let entry = app.action_entry(name);
        let card = confirm_generic::generic(name, &json!({}), entry.as_ref());
        let lead = card
            .rich
            .as_ref()
            .map(|r| r.lead.clone())
            .unwrap_or_default();
        if lead.contains("asks for confirmation before it runs") {
            vague.push(name.to_owned());
        }
    }
    assert!(
        vague.is_empty(),
        "confirmations that say nothing: {vague:?}"
    );
}

#[test]
fn reset_settings_confirmation_states_the_consequence() {
    let mut app = opened();
    let entry = app.action_entry("settings.reset");
    let card = confirm_generic::generic("settings.reset", &json!({"all": true}), entry.as_ref());
    let lead = card.rich.unwrap().lead;
    assert!(
        lead.contains("defaults") && lead.contains("config file"),
        "{lead}"
    );
}

#[test]
fn keyboard_shortcuts_is_a_help_entry_found_by_plain_words_that_opens_the_shortcuts_page() {
    let mut app = opened();
    for query in ["shortcuts", "hotkeys", "keybindings"] {
        app.query = query.into();
        app.refilter_now();
        assert!(
            titles(&app).iter().any(|t| t == "Keyboard Shortcuts…"),
            "{query:?} should find it: {:?}",
            titles(&app)
        );
    }
    let at = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Keyboard Shortcuts…")
        .unwrap();
    app.run_palette_entry(at);
    assert!(app.overlay == Overlay::Settings, "Settings opens");
    let sheet = app.settings_sheet.as_ref().expect("the sheet");
    assert_eq!(sheet.page_id().as_deref(), Some("shortcuts"));
}

#[test]
fn a_row_says_so_when_its_shortcut_does_something_else_in_another_context() {
    let mut app = opened();
    let bindings = app.call("keys.list", json!({}));
    let chord = bindings["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["action"] == "pane.close" && b["context"] == "global")
        .and_then(|b| b["chord"].as_str().map(str::to_owned))
        .expect("pane.close has a global chord");
    app.call(
        "keys.bind",
        json!({"chord": chord, "context": "focus", "action": "pane.zoom_toggle"}),
    );
    app.query = "close pane".into();
    app.refilter_now();
    let row = app
        .filtered
        .iter()
        .find(|r| r["name"] == "pane.close")
        .expect("listed");
    let note = row["conflict"].as_str().expect("a conflict note");
    assert!(note.contains("focus"), "{note}");
    let other = app.filtered.iter().find(|r| r["name"] == "pane.reopen");
    assert!(other.is_none_or(|r| r["conflict"].is_null()));
}

/// Median and worst of the sorted samples, in milliseconds.
fn spread(mut ms: Vec<f64>) -> (f64, f64) {
    ms.sort_by(f64::total_cmp);
    (ms[ms.len() / 2], ms[ms.len() - 1])
}

/// Palette latency at scale (#145). Prints the figures (`--nocapture`); the budgets are loose
/// multiples of the reference run, so a loaded host passes and an order-of-magnitude regression
/// fails. Figures and hardware are recorded in `docs/perf-core.md`.
#[test]
#[ignore = "reference-machine timing budget; run alone via scripts/test.sh fast or full"]
fn the_palette_stays_responsive_with_many_panes_and_many_rows() {
    // 40 panes: the jump list holds every tab, and each typed letter asks Core again.
    let (mut app, _) = app_with_real_tabs(40);
    app.snapshot_mode = true;
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    let mut keystroke = Vec::new();
    for query in ["", "s", "sp", "spl", "split", "t3", "rename tab", "ssh"] {
        for _ in 0..5 {
            app.query = query.into();
            let start = Instant::now();
            app.refilter_now();
            keystroke.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let (p50, worst) = spread(keystroke);
    eprintln!("palette 40 tabs: keystroke to rows p50 {p50:.2} ms, worst {worst:.2} ms");
    assert!(
        worst < 500.0,
        "40-tab palette worst {worst:.1} ms (budget 500)"
    );

    // 1 000 and 10 000 rows: ranking and arranging what Core returned.
    for n in [1_000usize, 10_000] {
        let rows: Vec<Value> = (0..n)
            .map(|i| {
                json!({"name": format!("plug.action_{i}"), "title": format!("Plugin Action {i}"),
                    "description": format!("Does thing {i} for you."),
                    "group": format!("Group {}", i % 12), "advanced": i % 3 == 0,
                    "available": true, "chips": []})
            })
            .collect();
        let mut samples = Vec::new();
        for _ in 0..5 {
            let mut work = rows.clone();
            let start = Instant::now();
            work.sort_by_key(|row| crate::app::palette::title_rank(row, "action 9"));
            let (arranged, _) = palette_rows::arrange(work, "action 9", &[], &[], true);
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(arranged.len(), n);
        }
        let (p50, worst) = spread(samples);
        eprintln!("palette {n} rows: rank + arrange p50 {p50:.2} ms, worst {worst:.2} ms");
        assert!(
            worst < if n > 1_000 { 500.0 } else { 100.0 },
            "{n} rows worst {worst:.1} ms (budget 100 at 1k, 500 at 10k)"
        );
    }
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let key = WinitKey::Character(c.to_string().into());
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: Some(c.to_string()),
            repeat: false,
        });
    }
    app.settle_palette();
}

fn named(app: &mut App, key: NamedKey) {
    press(app, WinitKey::Named(key), ModifiersState::empty());
    app.settle_palette();
}

/// The palette and a decision card, driven with the keyboard only (#145): type, move, run,
/// Escape at each level, and the window you came from is the one you return to. Decision
/// surfaces in the window: this card (Cancel is the default; Tab then Enter accepts), the pane
/// strip (same keys), the form (Escape steps back), and a typed word only for deleting stored
/// data or removing a checkout with uncommitted changes, never for an ordinary yes or no.
#[test]
fn the_palette_and_a_decision_card_work_by_keyboard_alone_and_escape_returns() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.call("settings.set", json!({"key":"confirm.tab","value":true}));
    let before = app.focused.clone();
    let tab_count = |app: &mut App| {
        app.refresh_layout();
        active_workspace_tabs(&app.last_layout).len()
    };
    let start = tab_count(&mut app);

    // Escape on an empty palette closes it and nothing changed.
    app.set_overlay(Overlay::Palette);
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
    assert_eq!(app.focused, before, "the pane you came from keeps focus");

    // Typing narrows the list, the arrows move, Enter runs the selected command: "Close Tab".
    app.set_overlay(Overlay::Palette);
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    type_text(&mut app, "close tab");
    assert!(!app.filtered.is_empty());
    assert_eq!(app.query, "close tab");
    let at = row_titled(&app, "Close Tab");
    app.selected = at;
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowUp);
    assert_eq!(app.selected, at, "arrows move and come back");
    named(&mut app, NamedKey::Enter);
    assert!(
        app.overlay == Overlay::Confirm,
        "closing a tab with a program running asks first"
    );
    {
        // Enter on the default button cancels: nothing is closed.
        named(&mut app, NamedKey::Enter);
        assert!(app.overlay == Overlay::None);
        assert_eq!(tab_count(&mut app), start, "Enter on Cancel closed nothing");
        assert_eq!(app.focused, before, "focus is back where it was");

        // Escape cancels the same way.
        app.set_overlay(Overlay::Palette);
        app.query.clear();
        app.reset_palette_items();
        app.settle_palette();
        type_text(&mut app, "close tab");
        let at = row_titled(&app, "Close Tab");
        app.selected = at;
        named(&mut app, NamedKey::Enter);
        assert!(app.overlay == Overlay::Confirm);
        named(&mut app, NamedKey::Escape);
        assert!(app.overlay == Overlay::None);
        assert_eq!(tab_count(&mut app), start);

        // Tab moves to the action and Enter accepts.
        app.set_overlay(Overlay::Palette);
        app.query.clear();
        app.reset_palette_items();
        app.settle_palette();
        type_text(&mut app, "close tab");
        let at = row_titled(&app, "Close Tab");
        app.selected = at;
        named(&mut app, NamedKey::Enter);
        assert!(app.overlay == Overlay::Confirm);
        named(&mut app, NamedKey::Tab);
        named(&mut app, NamedKey::Enter);
        assert!(app.overlay == Overlay::None);
        assert_eq!(tab_count(&mut app), start - 1, "Tab then Enter accepted");
    }
}

/// The favorite key (#145) adds the selected row to `palette.favorites`, which Core keeps: the
/// next opening lists it first under Favorites, with the selection left on the row, and the same
/// key takes it out again.
#[test]
fn the_favorite_key_keeps_a_command_under_favorites_next_time() {
    let mut app = opened();
    search_for(&mut app, "new tab");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "tab.create")
        .expect("New Tab is listed");
    app.selected = at;
    press(&mut app, ch("d"), ModifiersState::CONTROL);
    app.settle_palette();
    assert_eq!(app.query, "new tab", "the chord is not typed");
    assert_eq!(app.filtered[app.selected]["name"], "tab.create");
    let stored = app.call("settings.get", json!({"key": "palette.favorites"}));
    assert_eq!(stored["value"], "tab.create");
    // Close and open again with nothing typed.
    app.set_overlay(Overlay::None);
    app.palette_favorites.clear();
    app.set_overlay(Overlay::Palette);
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    let actions = actions_only(&app);
    assert_eq!(actions[0]["section"], "Favorites");
    assert_eq!(actions[0]["name"], "tab.create");
    assert_eq!(
        actions.iter().filter(|r| r["name"] == "tab.create").count(),
        1,
        "listed once"
    );
    // The same key takes it out.
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["section"] == "Favorites")
        .unwrap();
    press(&mut app, ch("d"), ModifiersState::CONTROL);
    app.settle_palette();
    let stored = app.call("settings.get", json!({"key": "palette.favorites"}));
    assert_eq!(stored["value"], "");
    assert!(app.filtered.iter().all(|r| r["section"] != "Favorites"));
}

/// An advanced command can be a favorite: it is listed under Favorites with the default filter,
/// though the rest of the advanced list is only found by searching.
#[test]
fn an_advanced_favorite_is_listed_when_browsing() {
    let mut app = opened();
    app.call(
        "settings.set",
        json!({"key": "palette.favorites", "value": "agent.handover,no.such_action"}),
    );
    app.reset_palette_items();
    app.settle_palette();
    let actions = actions_only(&app);
    assert_eq!(actions[0]["section"], "Favorites");
    assert_eq!(actions[0]["name"], "agent.handover");
    assert_eq!(
        actions
            .iter()
            .filter(|r| r["section"] == "Favorites")
            .count(),
        1,
        "an id that no longer exists is skipped"
    );
    assert!(
        actions[1..].iter().all(|r| r["advanced"] != true),
        "no other advanced row"
    );
    app.call(
        "settings.set",
        json!({"key": "palette.favorites", "value": ""}),
    );
}

/// A row only this window runs (a tab jump) cannot be a favorite: the key says so and nothing is
/// stored.
#[test]
fn a_tab_row_is_not_made_a_favorite() {
    let mut app = opened();
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["section"] == "Tabs")
        .expect("a tab row");
    press(&mut app, ch("d"), ModifiersState::CONTROL);
    let stored = app.call("settings.get", json!({"key": "palette.favorites"}));
    assert_eq!(stored["value"], "");
    assert!(
        app.result
            .as_ref()
            .is_some_and(|(m, _)| m.contains("Only a command"))
    );
}

/// The row for `name` in the palette, after searching for `query`.
fn row_of(app: &mut App, query: &str, name: &str) -> (usize, Value) {
    app.query = query.into();
    app.refilter_now();
    app.settle_palette();
    app.filtered
        .iter()
        .enumerate()
        .find(|(_, r)| r["name"] == name)
        .map(|(i, r)| (i, r.clone()))
        .unwrap_or_else(|| panic!("{name} is listed for {query:?}: {:?}", titles(app)))
}

#[test]
fn an_action_of_a_pack_that_is_off_is_listed_unavailable_with_cores_reason_and_does_not_run() {
    let mut app = opened();
    // On: the row is available and Enter starts it (its form opens).
    let (at, row) = row_of(&mut app, "rename", "host.rename_group");
    assert_eq!(row["available"], true);
    let before = app.prep_seq;
    app.run_palette_entry(at);
    assert!(
        app.prep_seq != before || app.form.is_some() || app.overlay != Overlay::Palette,
        "Enter on an available row starts it"
    );

    // Off, in a window of its own (the form above would still be open).
    let mut app = opened();
    app.call(
        "settings.set",
        json!({"key": "packs.remote", "value": "off"}),
    );
    let (at, row) = row_of(&mut app, "rename", "host.rename_group");
    assert_eq!(row["available"], false, "listed, not hidden");
    assert_eq!(row["code"], "pack_off", "Core's code");
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.contains("Remote") && reason.contains("off"),
        "{reason}"
    );
    // It is drawn as unavailable, with the reason as its words.
    let mut scene = UiScene::default();
    draw_overlay(&app, &mut scene, 1180.0, 740.0);
    let shown: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(
        shown
            .iter()
            .any(|t| t.starts_with("Unavailable: the Remote pack is off")),
        "{shown:?}"
    );
    // The selection skips it and Enter on it runs nothing.
    assert!(!matches!(app.filtered.get(app.selected), Some(r) if r["name"] == "host.rename_group"));
    let before = app.prep_seq;
    app.run_palette_entry(at);
    assert_eq!(app.prep_seq, before, "an unavailable row does not start");
    assert!(app.form.is_none(), "and opens no form");
    assert_eq!(app.overlay, Overlay::Palette, "and nothing closed");
}

#[test]
fn a_refused_call_from_a_shortcut_or_menu_shows_words_not_the_machine_detail() {
    let mut app = opened();
    app.call(
        "settings.set",
        json!({"key": "packs.remote", "value": "off"}),
    );
    app.action("host.list", json!({}));
    let latest = app
        .notices
        .latest()
        .map(|n| n.text.clone())
        .expect("a notice was raised");
    assert!(latest.contains("Remote pack is off"), "{latest}");
    assert!(
        !latest.contains("pack_off") && !latest.contains('{'),
        "{latest}"
    );
}
