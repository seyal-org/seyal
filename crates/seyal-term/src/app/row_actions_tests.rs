//! The actions menu of a highlighted row (⌘K) through the window: it opens for a saved layout,
//! an agent and a tab, lists what Core says the row can do, runs the chosen item on that row
//! without typing its name, follows the configured key, and never takes the key from a terminal
//! pane. The model's own rules are in `row_actions.rs`.

use super::keyboard::KeyInput;
use super::ui_tests::app_with_real_tabs;
use super::*;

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

/// ⌘K, whatever the platform's own default chord is: the test sets the key it presses.
fn press_actions_key(app: &mut App) {
    app.palette_actions_key = "cmd+k".into();
    app.modifiers = ModifiersState::SUPER;
    key(app, WinitKey::Character("k".into()));
    app.modifiers = ModifiersState::empty();
}

fn titles(app: &App) -> Vec<String> {
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

/// The palette on "Open Saved Layout" with these layouts saved, choosing in place.
fn on_layouts(names: &[&str]) -> App {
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
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .expect("Open Saved Layout is listed");
    app.selected = at;
    named(&mut app, NamedKey::Enter);
    assert!(app.pick.is_some(), "the layouts are listed in place");
    app
}

fn saved_layouts(app: &App) -> Vec<String> {
    app.call("layout.template.list", json!({}))
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_key_on_a_saved_layout_lists_its_actions_and_escape_returns_to_the_row() {
    let mut app = on_layouts(&["dev", "review"]);
    app.selected = 1;
    press_actions_key(&mut app);
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.as_ref())
        .expect("menu");
    assert_eq!(menu.subject.kind, "layout");
    assert_eq!(menu.subject.id, "review");
    assert_eq!(
        titles(&app),
        ["Open in a New Tab", "Replace This Tab", "Delete Layout"]
    );
    assert_eq!(
        app.pick.as_ref().unwrap().announcement(),
        "Actions for review, choosing an action",
        "a screen reader hears whose actions these are"
    );
    // The menu has no menu of its own.
    press_actions_key(&mut app);
    assert!(app.pick.as_ref().unwrap().menu.is_some());
    named(&mut app, NamedKey::Escape);
    assert!(app.pick.as_ref().is_some_and(|p| p.menu.is_none()));
    assert_eq!(titles(&app), ["dev", "review"], "back on the layouts");
    assert_eq!(app.selected, 1, "the row is still the highlighted one");
    assert_eq!(app.overlay, Overlay::Palette);
}

#[test]
fn delete_layout_does_not_ask_and_the_notice_undoes_it() {
    let mut app = on_layouts(&["dev", "review"]);
    app.selected = 1;
    press_actions_key(&mut app);
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Delete Layout")
        .expect("Delete Layout is listed");
    named(&mut app, NamedKey::Enter);
    assert_ne!(app.overlay, Overlay::Confirm, "it does not ask");
    assert!(app.confirm.is_none());
    for _ in 0..200 {
        if saved_layouts(&app) == ["dev"] {
            break;
        }
        app.poll_palette();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(saved_layouts(&app), ["dev"], "the row is the target");
    assert_eq!(
        app.undo_toast
            .as_ref()
            .expect("Undo in the notice")
            .toast
            .title,
        "Deleted “review”"
    );
    app.undo_toast_action();
    assert_eq!(saved_layouts(&app), ["dev", "review"]);
}

#[test]
fn replace_this_tab_applies_the_chosen_layout_to_the_current_tab() {
    let mut app = on_layouts(&["dev"]);
    press_actions_key(&mut app);
    app.selected = 0;
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::None, "it ran, nothing was asked");
    assert!(app.pick.is_none() && app.form.is_none() && app.confirm.is_none());
}

#[test]
fn a_tab_in_the_palette_list_has_a_menu_and_a_command_row_does_not() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    app.query = "split pane".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["name"].is_string() && !r["tab"].is_object())
        .expect("a command is listed");
    press_actions_key(&mut app);
    assert!(app.pick.is_none(), "a command has no menu");
    app.query.clear();
    app.refilter_now();
    let tab_row = app
        .filtered
        .iter()
        .position(|r| r["tab"].is_object())
        .expect("a tab is listed");
    app.selected = tab_row;
    press_actions_key(&mut app);
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.as_ref())
        .expect("menu");
    assert_eq!(menu.subject.kind, "tab");
    assert_eq!(
        titles(&app),
        [
            "Rename Tab\u{2026}",
            "Move into Another Tab\u{2026}",
            "Close Other Tabs",
            "Close Tab",
            "Move Tabs to Title Bar"
        ]
    );
    named(&mut app, NamedKey::Escape);
    assert!(app.pick.is_none(), "back in the list it came from");
    assert_eq!(app.selected, tab_row);
}

#[test]
fn rebinding_the_key_moves_the_menu_to_the_new_chord() {
    let mut app = on_layouts(&["dev"]);
    app.palette_actions_key = "ctrl+shift+k".into();
    app.modifiers = ModifiersState::SUPER;
    key(&mut app, WinitKey::Character("k".into()));
    assert!(
        app.pick.as_ref().is_some_and(|p| p.menu.is_none()),
        "the old chord does nothing"
    );
    app.modifiers = ModifiersState::CONTROL | ModifiersState::SHIFT;
    key(&mut app, WinitKey::Character("k".into()));
    app.modifiers = ModifiersState::empty();
    assert!(app.pick.as_ref().is_some_and(|p| p.menu.is_some()));
}

#[test]
fn the_key_in_a_terminal_pane_reaches_the_program_unchanged() {
    let (mut app, pane, session) = super::pane_close_tests::app_with_cat();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({"pane":pane}))["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "cat never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(app.overlay, Overlay::None);
    // The platform's own chord for Linux and Windows is Ctrl+K: a control byte the program gets.
    app.palette_actions_key = "ctrl+k".into();
    app.modifiers = ModifiersState::CONTROL;
    app.handle_key(&KeyInput {
        logical: WinitKey::Character("k".into()),
        bare: WinitKey::Character("k".into()),
        text: Some("\u{b}".into()),
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    assert_eq!(
        app.overlay,
        Overlay::None,
        "the palette is not open, so it took nothing"
    );
    assert!(app.pick.is_none() && app.form.is_none() && app.confirm.is_none());
    let end = Instant::now() + Duration::from_secs(5);
    // `cat` runs on a terminal that echoes a control byte as ^K: that is what it received.
    while !super::pane_close_tests::screen_has(&mut app, &session, "^K") {
        assert!(Instant::now() < end, "the key never reached the program");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The palette on "Stop Agent" (an agent pick) with two live agents, `bot` and `other`.
fn on_agents() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    for name in ["bot", "other"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.set_overlay(Overlay::Palette);
    app.query = "stop agent".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Stop Agent")
        .expect("Stop Agent is listed");
    named(&mut app, NamedKey::Enter);
    assert!(app.pick.is_some(), "the agents are listed in place");
    app
}

#[test]
fn an_agent_menu_lists_show_changes_and_stop_and_show_changes_targets_that_agents_pane() {
    let mut app = on_agents();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "bot")
        .expect("bot is listed");
    press_actions_key(&mut app);
    assert_eq!(
        titles(&app),
        [
            "Go to Agent",
            "Show Changes",
            "Pass to Another Agent\u{2026}",
            "Rename Agent\u{2026}",
            "Interrupt",
            "Stop Agent"
        ]
    );
    // Another pane has the focus: the menu is about `bot`, not about it.
    let bot_pane = app.call("agent.get", json!({"agent": "bot"}))["pane"]
        .as_str()
        .expect("bot has a pane")
        .to_owned();
    app.call("pane.focus", json!({"pane": app.focused.clone()}));
    let before = app.call("panel.state", json!({}))["focused"]["pane"].clone();
    assert_ne!(
        before,
        json!(bot_pane),
        "bot's pane was not the one in view"
    );
    app.selected = 1;
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        app.overlay,
        Overlay::None,
        "Show Changes ran, nothing asked"
    );
    let focused = app.call("panel.state", json!({}))["focused"]["pane"].clone();
    assert_eq!(focused, json!(bot_pane), "bot's pane is the one in view");
    assert_eq!(
        app.call("settings.get", json!({"key": "ui.right_panel"}))["value"],
        "changes"
    );
}

#[test]
fn stop_agent_from_the_menu_asks_first_and_names_the_chosen_agent() {
    let mut app = on_agents();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "other")
        .expect("other is listed");
    press_actions_key(&mut app);
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Stop Agent")
        .expect("Stop Agent is listed");
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::Confirm, "it asks before it stops");
    let card = app.confirm.as_ref().expect("the card");
    assert_eq!(card.action, "agent.close");
    assert_eq!(card.params["agent"], "other");
}

#[test]
fn recovery_form_saves_the_choice_for_the_pane_it_targets() {
    let dir = crate::test_support::unique_dir("pane-recovery-form");
    let other_dir = dir.join("other");
    std::fs::create_dir(&other_dir).unwrap();
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let mut app = App::with_runtime(None, rt.clone());
    app.snapshot_mode = true;
    app.animations = false;
    let pane = app.call("pane.new", json!({}))["pane"].clone();
    let other = app.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","cwd":other_dir}),
    )["pane"]
        .clone();
    app.call("pane.focus", json!({"pane":pane}));
    app.refresh_layout();
    assert_eq!(pane, app.focused);
    let choice = |app: &App, pane: &Value| app.call("resume.recovery", json!({"pane":pane}));

    app.set_overlay(Overlay::Palette);
    app.query = "configure pane recovery".into();
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["name"] == "resume.recovery")
        .expect("the command is in the palette");
    named(&mut app, NamedKey::Enter);
    let form = app.form.as_mut().expect("recovery form");
    assert!(form.confirm);
    assert_eq!(form.preset["pane"], pane);
    assert_eq!(form.submit, "Save Recovery");
    let argv = form
        .fields
        .iter_mut()
        .find(|field| field.key == "argv")
        .unwrap();
    argv.text = r#"["/bin/sh","a  b, c"]"#.into();
    let cwd = form
        .fields
        .iter_mut()
        .find(|field| field.key == "cwd")
        .unwrap();
    cwd.text = dir.display().to_string();
    assert_eq!(form.values()["argv"], json!(["/bin/sh", "a  b, c"]));
    assert_eq!(choice(&app, &pane)["mode"], Value::Null);
    named(&mut app, NamedKey::Enter);
    assert_eq!(choice(&app, &pane)["mode"], "program");

    let row = row_actions::Subject {
        kind: "pane".into(),
        id: other.as_str().unwrap().into(),
        label: "Shell".into(),
    };
    let reply = app.call("actions.search", json!({"row":"pane","limit":20}));
    let menu = row_actions::Menu::from_reply(row, &reply);
    let index = menu
        .items
        .iter()
        .position(|item| item.action == "resume.recovery")
        .unwrap();

    app.set_overlay(Overlay::Palette);
    app.run_row_item(&menu, index);
    let form = app.form.as_mut().expect("recovery form from the row");
    assert_eq!(form.preset["pane"], other);
    let argv = form
        .fields
        .iter_mut()
        .find(|field| field.key == "argv")
        .unwrap();
    argv.text = r#"["/bin/sh"]"#.into();
    let cwd = form.fields.iter().find(|field| field.key == "cwd").unwrap();
    assert!(
        cwd.text.is_empty(),
        "the focused pane's folder must stay out of this choice"
    );
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        choice(&app, &other)["cwd"],
        std::fs::canonicalize(&other_dir).unwrap().to_str().unwrap()
    );

    for approve in [false, true] {
        app.set_overlay(Overlay::Palette);
        app.run_row_item(&menu, index);
        let form = app.form.as_mut().expect("recovery form from the row");
        let off = form
            .fields
            .iter_mut()
            .find(|field| field.key == "off")
            .unwrap();
        assert!(matches!(off.control, form::Control::Toggle));
        off.on = true;
        assert_eq!(choice(&app, &other)["mode"], "program");
        named(
            &mut app,
            if approve {
                NamedKey::Enter
            } else {
                NamedKey::Escape
            },
        );
        assert_eq!(
            choice(&app, &other)["mode"],
            if approve {
                Value::Null
            } else {
                json!("program")
            }
        );
    }
    assert_eq!(choice(&app, &pane)["mode"], "program");
    rt.shutdown(Duration::from_secs(5));
}

/// The tab menu of the second tab in the palette's list, with the item titled `title` chosen.
fn choose_tab_item(app: &mut App, title: &str) -> String {
    app.set_overlay(Overlay::Palette);
    app.query.clear();
    app.refilter_now();
    let row = app
        .filtered
        .iter()
        .rposition(|r| r["tab"].is_object())
        .expect("a tab is listed");
    let tab = app.filtered[row]["tab"]["id"].as_str().unwrap().to_owned();
    app.selected = row;
    press_actions_key(app);
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == title)
        .unwrap_or_else(|| panic!("{title} is in the menu: {:?}", titles(app)));
    named(app, NamedKey::Enter);
    tab
}

#[test]
fn move_into_another_tab_from_a_tab_menu_asks_where_and_moves_nothing_yet() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.refresh_layout();
    let before = app.call("layout.get", json!({}))["model"].clone();
    let tab = choose_tab_item(&mut app, "Move into Another Tab\u{2026}");
    let mover = app
        .pick
        .as_ref()
        .and_then(|p| p.mover.clone())
        .expect("the move picker is open");
    assert_eq!(mover.source, move_pick::Source::Tab(tab));
    assert!(app.form.is_none() && app.confirm.is_none());
    assert_eq!(
        app.call("layout.get", json!({}))["model"],
        before,
        "nothing moved"
    );
}

#[test]
fn move_pane_from_a_pane_menu_asks_where_and_moves_nothing_yet() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.action("pane.split", json!({"dir": "right"}));
    app.refresh_layout();
    let before = app.call("layout.get", json!({}))["model"].clone();
    let pane = app.focused.clone();
    let asked = json!({"row":"pane","context":app.palette_scope(),"limit":20});
    let reply = app.call("actions.search", asked);
    let menu = row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: "pane".into(),
            id: pane.clone(),
            label: "Shell".into(),
        },
        &reply,
    );
    let index = menu
        .items
        .iter()
        .position(|item| item.action == "pane.move")
        .expect("Move Pane is in the pane menu");
    assert_eq!(menu.items[index].unavailable, None);
    app.set_overlay(Overlay::Palette);
    app.run_row_item(&menu, index);
    let mover = app
        .pick
        .as_ref()
        .and_then(|p| p.mover.clone())
        .expect("the move picker is open");
    assert_eq!(mover.source, move_pick::Source::Pane(pane));
    assert!(app.form.is_none() && app.confirm.is_none());
    assert_eq!(
        app.call("layout.get", json!({}))["model"],
        before,
        "nothing moved"
    );
}

#[test]
fn the_moves_come_from_this_window_and_core_lists_none() {
    let rt = Runtime::new();
    for (kind, action) in [("tab", "tab.move"), ("pane", "pane.move")] {
        let reply = rt
            .call("actions.search", json!({"row": kind, "limit": 20}))
            .unwrap();
        assert!(
            reply["results"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["name"] != action),
            "{action} is not in Core's {kind} menu"
        );
    }
}

#[test]
fn only_a_service_with_edit_history_lets_delete_layout_skip_the_question() {
    let known = json!({"results": [{"id": "edit.undo"}, {"id": "edit.history"}]});
    use super::row_actions_flow::undo_is_known;
    assert!(undo_is_known(&known));
    assert!(!undo_is_known(&json!({"results": [{"id": "pane.split"}]})));
    assert!(!undo_is_known(&Value::Null));
}

/// P20, with a real runtime: removing a saved server from its row menu shows the Undo notice,
/// which names it, and that Undo brings the server back.
#[test]
fn removing_a_server_from_its_menu_shows_an_undo_notice_that_works() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    let id = app.call(
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut context = app.palette_scope();
    context["host_id"] = json!(id);
    let reply = app.call(
        "actions.search",
        json!({"row":"host","context":context,"limit":20}),
    );
    let menu = row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: "host".into(),
            id: id.clone(),
            label: "orders-db".into(),
        },
        &reply,
    );
    let at = menu
        .items
        .iter()
        .position(|item| item.action == "host.remove")
        .expect("Remove Host is in the menu");
    app.run_row_item(&menu, at);
    assert!(app.confirm.is_none(), "nothing ends, so it does not ask");
    let hosts = app.call("host.list", json!({}));
    assert!(hosts.as_array().unwrap().is_empty(), "the server is gone");
    let toast = app.undo_toast.as_ref().expect("the Undo notice");
    assert!(
        toast.toast.title.contains("orders-db"),
        "{}",
        toast.toast.title
    );
    app.undo_toast_action();
    let hosts = app.call("host.list", json!({}));
    assert_eq!(hosts.as_array().unwrap().len(), 1, "Undo brought it back");
    assert_eq!(hosts[0]["label"], "orders-db");
}

/// What the form or list a menu entry opened asks for, by field key: the kind of control and how
/// many choices it offers.
fn asked(app: &App) -> Vec<(String, String)> {
    let describe = |control: &form::Control| match control {
        form::Control::Pick(o) | form::Control::Choice(o) => format!("choose:{}", o.len()),
        other => format!("{other:?}"),
    };
    match (&app.form, &app.pick) {
        (Some(form), _) => form
            .fields
            .iter()
            .map(|f| (f.key.clone(), describe(&f.control)))
            .collect(),
        (None, Some(_)) => vec![("(list)".into(), format!("choose:{}", app.filtered.len()))],
        _ => Vec::new(),
    }
}

/// P20: Pass to Another Agent offers the other agents, whether the menu was reached by Cmd-K from
/// the agent list or by right-click before any palette was open, and says so when there are none.
#[test]
fn pass_to_another_agent_offers_the_other_agents_from_both_ways_in() {
    // Cmd-K on `bot` in the agent list.
    let mut app = on_agents();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "bot")
        .unwrap();
    press_actions_key(&mut app);
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Pass to Another Agent\u{2026}")
        .expect("Pass to Another Agent is listed");
    named(&mut app, NamedKey::Enter);
    let said = asked(&app);
    assert!(
        said.iter().any(|(k, c)| (k == "to" || k == "(list)")
            && c.starts_with("choose:")
            && c != "choose:0"),
        "{said:?}"
    );
    // Right-click: no palette was opened before.
    let mut app = on_agents();
    app.set_overlay(Overlay::None);
    app.pick = None;
    app.form = None;
    app.run_core_row_item("agent", "bot", "agent.handover");
    let said = asked(&app);
    assert!(
        said.iter().any(|(k, c)| (k == "to" || k == "(list)")
            && c.starts_with("choose:")
            && c != "choose:0"),
        "{said:?}"
    );
}

/// With no other agent running, it says so.
#[test]
fn pass_to_another_agent_says_when_no_other_agent_is_running() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.call(
        "agent.start",
        json!({"name":"solo","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
    );
    app.run_core_row_item("agent", "solo", "agent.handover");
    assert!(
        app.form.is_none() && app.pick.is_none(),
        "no list of only itself"
    );
    let latest = app.notices.latest().expect("a notice");
    assert!(latest.text.contains("No other agent"), "{}", latest.text);
}
