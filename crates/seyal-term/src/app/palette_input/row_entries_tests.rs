//! P20: one table that opens every entry of every row menu from a fresh window (no palette was
//! ever opened, no list ever read) and sends it, up to Core's answer. An entry that opens a form
//! is filled in with the first choice of each list and submitted; a question is accepted. The
//! window must never make Core refuse the call for a missing or wrong value: no `invalid_params`,
//! no `unknown_method`. What only a real connection or the system clipboard could answer is
//! listed, with why, and not sent.
use super::*;
use crate::app::panel_ctl::row_menu;
use crate::app::panels::SidebarMenuAction;
use crate::app::ui_tests::app_with_real_tabs;
use winit::keyboard::{Key, NamedKey};

/// What is not sent here, and why.
const NOT_SENT: &[(&str, &str)] = &[
    ("Copy Workspace ID", "writes the system clipboard"),
    ("Export Run", "writes the system clipboard"),
    ("New Tab", "opens an ssh connection (host menu)"),
    ("Split Right", "opens an ssh connection"),
    ("Test Connection", "opens an ssh connection"),
    ("Upload File\u{2026}", "needs a connection"),
    ("Download File\u{2026}", "needs a connection"),
    ("Install Key\u{2026}", "needs a connection"),
    ("Disconnect Host", "needs a connection"),
];

fn fresh() -> (App, String, String, String, String) {
    let (mut app, tabs) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    for name in ["bot", "other"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.refresh_layout();
    let tab = tabs[0].clone();
    app.call(
        "layout.template.save",
        json!({"name": "review", "tab": tab}),
    );
    let host = app.call(
        "host.add",
        json!({"label":"orders-db","host":"orders.example","managed_control":false}),
    )["host_id"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let pane = app.focused.clone();
    let workspace = app.workspace.clone();
    (app, tab, pane, workspace, host)
}

fn menu_of(app: &mut App, kind: &str, id: &str) -> row_actions::Menu {
    let mut context = app.palette_scope();
    if kind == "host" {
        context["host_id"] = json!(id);
    }
    let reply = app.call(
        "actions.search",
        json!({"row": kind, "context": context, "limit": 40}),
    );
    let mut menu = row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: kind.into(),
            id: id.into(),
            label: id.into(),
        },
        &reply,
    );
    app.add_window_items(&mut menu);
    row_menu::add_layout_items(&mut menu);
    menu
}

/// Fills in what a form asks with the first choice of each list and plain text, and sends it;
/// accepts a question; chooses the first row of a list. Repeats until nothing is left open.
fn send(app: &mut App) {
    for _ in 0..8 {
        if let Some(card) = app.confirm.take() {
            app.set_overlay(Overlay::None);
            app.launch_action(card.action.clone(), card.accepted_params());
            continue;
        }
        if let Some(mut form) = app.form.take() {
            // What is asked is filled in; when everything is optional (a recovery choice), the
            // first one only, as a person chooses one thing.
            let all_optional = form.fields.iter().all(|f| f.optional);
            let mut first = true;
            for field in &mut form.fields {
                if field.optional
                    && !(all_optional && first && !matches!(field.control, form::Control::Toggle))
                {
                    continue;
                }
                first = false;
                match &field.control {
                    form::Control::Pick(o) | form::Control::Choice(o) => {
                        if let Some(at) = o.iter().position(|c| !c.disabled) {
                            field.index = at;
                            field.unset = false;
                        }
                    }
                    form::Control::Number { .. } => field.text = "5".into(),
                    form::Control::Toggle | form::Control::Value => {}
                    form::Control::Folder => field.text = "/tmp".into(),
                    _ if field.hint.as_deref() == Some("[") => field.text = r#"["/bin/sh"]"#.into(),
                    _ if field.text.trim().is_empty() => field.text = "x".into(),
                    _ => {}
                }
            }
            if form.confirm {
                app.run_form(form.clone());
            } else if form.validate() {
                app.run_form(form);
            }
            continue;
        }
        if app.pick.is_some() && !app.filtered.is_empty() {
            let at = app
                .filtered
                .iter()
                .position(|r| r["available"] != false && r["pick"].is_u64())
                .unwrap_or(0);
            app.selected = at;
            app.pick_key(&Key::Named(NamedKey::Enter), false);
            continue;
        }
        break;
    }
}

/// Core refused a call for what the window sent (and the log is emptied).
fn refused(_app: &App) -> Option<String> {
    use crate::app::app_commands::REFUSED;
    REFUSED.with(|log| {
        let all = std::mem::take(&mut *log.borrow_mut());
        all.into_iter()
            .find(|(_, code)| code == "invalid_params" || code == "unknown_method")
            .map(|(name, code)| format!("{name}: {code}"))
    })
}

fn check(app: &mut App, what: &str) {
    send(app);
    if let Some(why) = refused(app) {
        panic!("{what}: Core refused what the window sent: {why}");
    }
}

/// The detector sees what it is for: a call Core refuses for its values.
#[test]
fn p20_the_table_notices_a_call_core_refuses_for_its_values() {
    let (mut app, ..) = fresh();
    app.launch_action("tab.rename".into(), json!({}));
    assert!(refused(&app).is_some(), "a wrong value is seen");
}

#[test]
fn p20_every_entry_of_every_row_menu_opens_and_is_sent_from_a_fresh_window() {
    let (mut probe, tab, pane, workspace, host) = fresh();
    let mut entries: Vec<(&str, String, Vec<String>)> = Vec::new();
    for (kind, id) in [
        ("tab", tab.clone()),
        ("pane", pane.clone()),
        ("workspace", workspace.clone()),
        ("agent", "bot".to_owned()),
        ("layout", "review".to_owned()),
        ("host", host.clone()),
    ] {
        let titles = menu_of(&mut probe, kind, &id)
            .items
            .into_iter()
            .map(|i| i.title)
            .collect();
        entries.push((kind, id, titles));
    }
    let mut sent = 0;
    for (kind, _, titles) in &entries {
        assert!(!titles.is_empty(), "{kind} has a menu");
        for title in titles {
            if NOT_SENT.iter().any(|(t, _)| t == title) {
                continue;
            }
            // Cmd-K's way in, from a fresh window: the menu's own item.
            let (mut app, tab, pane, workspace, host) = fresh();
            let id = match *kind {
                "tab" => tab.clone(),
                "pane" => pane.clone(),
                "workspace" => workspace.clone(),
                "agent" => "bot".to_owned(),
                "layout" => "review".to_owned(),
                _ => host.clone(),
            };
            let menu = menu_of(&mut app, kind, &id);
            let at = menu
                .items
                .iter()
                .position(|i| &i.title == title)
                .unwrap_or_else(|| panic!("{kind}: {title} is listed"));
            app.set_overlay(Overlay::Palette);
            app.run_row_item(&menu, at);
            check(&mut app, &format!("{kind} / {title} (Cmd-K)"));
            sent += 1;
            // Right-click's way in: the same entry as the sidebar menu has it.
            if let Some(target) = row_menu::target_of(kind, &id) {
                let (mut app, tab, pane, workspace, _) = fresh();
                let id = match *kind {
                    "tab" => tab,
                    "pane" => pane,
                    "workspace" => workspace,
                    _ => "bot".to_owned(),
                };
                let target = row_menu::target_of(kind, &id).unwrap_or(target);
                if let Some(action) = app
                    .row_menu_actions(&target)
                    .into_iter()
                    .find(|a: &SidebarMenuAction| a.label() == title.as_str())
                {
                    let run_id = None;
                    app.apply_sidebar_action(&action, target, run_id);
                    check(&mut app, &format!("{kind} / {title} (right-click)"));
                    sent += 1;
                }
            }
        }
    }
    assert!(sent > 40, "the table sent {sent} entries");
}

/// Runs and closed items: the entries of their menus, from a fresh window.
#[test]
fn p20_every_entry_of_the_run_and_closed_menus_is_sent_from_a_fresh_window() {
    for item in row_menu::run_menu("run-1", "a run", true).items {
        if NOT_SENT.iter().any(|(t, _)| *t == item.title) {
            continue;
        }
        let (mut app, ..) = fresh();
        let subject = row_actions::Subject {
            kind: "run".into(),
            id: "run-1".into(),
            label: "a run".into(),
        };
        app.run_named_window_item(&subject, &item);
        check(&mut app, &format!("run / {}", item.title));
    }
    // A closed item: the list, Cmd-K, the entry.
    let (mut app, ..) = fresh();
    crate::app::pick::recently_closed::scenes::apply(&mut app, &json!({"state": "ready"})).unwrap();
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["available"] == true)
        .unwrap();
    app.open_row_actions();
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.clone())
        .expect("the closed item's menu");
    assert_eq!(menu.items.len(), 1);
    app.run_row_item(&menu, 0);
    check(&mut app, "closed / Reopen");
}

/// Pods: each entry runs on the pod it names.
#[test]
fn p20_every_entry_of_the_pod_menu_is_sent() {
    for (title, launched) in [
        ("Open Shell", "kube.exec_pane"),
        ("Show Logs", "kube.logs_pane"),
    ] {
        let mut app = crate::app::cx::kube_page::tests::for_tests::pods_app();
        let menu = row_menu::pod_menu("cache-0", 1);
        let at = menu.items.iter().position(|i| i.title == title).unwrap();
        app.run_row_item(&menu, at);
        let launched_names = crate::app::cx::kube_page::tests::for_tests::launched_names(&app);
        assert_eq!(
            launched_names.last().map(String::as_str),
            Some(launched),
            "{title}"
        );
    }
    let mut app = crate::app::cx::kube_page::tests::for_tests::pods_app();
    let menu = row_menu::pod_menu("cache-0", 1);
    let at = menu
        .items
        .iter()
        .position(|i| i.title.starts_with("Forward"))
        .unwrap();
    app.run_row_item(&menu, at);
    assert!(
        app.form.is_some(),
        "Forward Port opens its form with the pod set"
    );
}

/// Quiet Alerts from the agent menu is the palette's own list of durations with the agent set:
/// every choice of it, from a fresh window and from the open palette, up to what Core receives.
#[test]
fn p20_every_quiet_alerts_choice_reaches_core_from_both_ways_in() {
    fn snoozed(app: &App) -> bool {
        app.call("agent.inbox", json!({}))["groups"]["snoozed"]
            .as_array()
            .is_some_and(|all| all.iter().any(|a| a["agent"] == "bot"))
    }
    let choices = [
        "15 minutes",
        "1 hour",
        "Custom duration\u{2026}",
        "Resume alerts now",
    ];
    for palette_open in [false, true] {
        for choice in choices {
            let (mut app, ..) = fresh();
            if palette_open {
                app.set_overlay(Overlay::Palette);
                let menu = menu_of(&mut app, "agent", "bot");
                let at = menu
                    .items
                    .iter()
                    .position(|i| i.title == "Quiet Alerts\u{2026}")
                    .unwrap();
                app.run_row_item(&menu, at);
            } else {
                app.run_core_row_item("agent", "bot", "agent.snooze");
            }
            let at = app
                .filtered
                .iter()
                .position(|r| r["title"] == choice)
                .unwrap_or_else(|| panic!("{choice} is offered: {:?}", app.filtered));
            app.selected = at;
            app.pick_key(&Key::Named(NamedKey::Enter), false);
            if choice.starts_with("Custom") {
                let mut form = app.form.take().expect("the custom duration form");
                let keys: Vec<&str> = form.fields.iter().map(|f| f.key.as_str()).collect();
                assert_eq!(keys, ["quiet_duration", "quiet_unit"]);
                form.fields[0].text = "2".into();
                form.fields[1].index = 0;
                form.fields[1].unset = false;
                assert!(form.validate());
                app.run_form(form);
            }
            if let Some(why) = refused(&app) {
                panic!("{choice} (palette open: {palette_open}): {why}");
            }
            assert_eq!(
                snoozed(&app),
                choice != "Resume alerts now",
                "{choice} (palette open: {palette_open})"
            );
        }
    }
}

/// Pass to Another Agent offers the other agents, from a window whose palette was never opened.
#[test]
fn p20_pass_to_another_agent_lists_the_agents_from_a_fresh_window() {
    let (mut app, ..) = fresh();
    assert!(app.palette_agents.is_empty(), "nothing was read yet");
    app.run_core_row_item("agent", "bot", "agent.handover");
    let form = app.form.as_ref().expect("the hand-over form");
    let to = form
        .fields
        .iter()
        .find(|f| f.key == "to")
        .expect("a recipient field");
    assert!(
        to.options().iter().any(|c| c.value == "other"),
        "the other agent is offered: {:?}",
        to.options()
    );
}
