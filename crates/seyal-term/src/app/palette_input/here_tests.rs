//! P20 I1.1 (review round 3): what fits this place is found by id whatever its visibility, takes
//! the host or context from the focused pane or the Connections selection, and the row that
//! Return reaches first is one that opens something, never one that runs at once.
use super::*;
use crate::app::ui_tests::app_with_real_tabs;

fn opened_in(change: impl FnOnce(&mut crate::app::panels::PaneRow)) -> App {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.call(
        "settings.set",
        json!({"key": "packs.remote", "value": "on"}),
    );
    app.set_overlay(Overlay::Palette);
    app.refresh_panels();
    let focused = app.focused.clone();
    let row = app
        .panels
        .rows
        .iter_mut()
        .find(|r| r.pane == focused)
        .expect("the focused pane has a row");
    change(row);
    let rows = app.panels.rows.clone();
    app.panels.replace_pane_rows(rows);
    app.refilter_now();
    app.settle_palette();
    app
}

fn keys(app: &App, heading: &str) -> Vec<String> {
    app.filtered
        .iter()
        .filter(|r| r["section"] == heading)
        .map(|r| palette_rows::key_of(r).to_owned())
        .collect()
}

fn selected(app: &App) -> String {
    palette_rows::key_of(&app.filtered[app.selected]).to_owned()
}

fn host_id_of(app: &App, key: &str) -> Value {
    let row = app.filtered.iter().find(|r| palette_rows::key_of(r) == key);
    row.map_or(Value::Null, |r| r["preset"]["host_id"].clone())
}

#[test]
fn a_plain_shell_selects_a_row_that_opens_a_form() {
    let app = opened_in(|_| {});
    let here = keys(&app, "For this shell");
    assert_eq!(here[0], "agent.start", "{here:?}");
    assert!(here.contains(&"pane.split".to_owned()), "{here:?}");
    assert_eq!(selected(&app), "agent.start");
}

#[test]
fn taken_rows_are_not_repeated_and_the_selection_skips_what_runs_at_once() {
    let mut app = opened_in(|_| {});
    app.call(
        "settings.set",
        json!({"key": "palette.favorites", "value": "agent.start"}),
    );
    app.palette_recent = vec!["session.find".into()];
    app.refilter_now();
    app.settle_palette();
    let here = keys(&app, "For this shell");
    assert!(!here.contains(&"agent.start".to_owned()), "{here:?}");
    assert!(!here.contains(&"session.find".to_owned()), "{here:?}");
    assert_eq!(here[0], "pane.split", "{here:?}");
    assert_eq!(selected(&app), "worktree.create", "pane.split runs at once");
}

#[test]
fn a_cluster_pane_lists_its_own_commands_with_the_context_filled() {
    let app = opened_in(|row| {
        row.kube = Some(Some(crate::app::connections_kube::Place {
            context: "prod-eu".into(),
            namespace: Some("shop".into()),
        }));
    });
    let here = keys(&app, "For prod-eu");
    assert_eq!(
        here,
        [
            "kube.pods",
            "kube.logs_pane",
            "kube.exec_pane",
            "kube.port_forward",
            "pane.split"
        ],
        "{here:?}"
    );
    let pods = app
        .filtered
        .iter()
        .find(|r| palette_rows::key_of(r) == "kube.pods")
        .unwrap();
    assert_eq!(
        pods["name"], "connections.show",
        "it opens the Kubernetes page"
    );
    assert_eq!(pods["preset"]["page"], "kubernetes");
    assert_eq!(pods["preset"]["text"], "prod-eu");
    let logs = app
        .filtered
        .iter()
        .find(|r| r["name"] == "kube.logs_pane")
        .unwrap();
    assert_eq!(logs["preset"]["context"], "prod-eu");
    assert_eq!(logs["preset"]["namespace"], "shop");
    assert_eq!(logs["opens"], true, "it still asks for the pod");
    assert_eq!(selected(&app), "kube.pods");
}

#[test]
fn a_cluster_pane_whose_context_is_unknown_leaves_out_what_needs_it() {
    let app = opened_in(|row| row.kube = Some(None));
    assert_eq!(keys(&app, "For this cluster"), ["pane.split"]);
    assert!(
        app.filtered[app.selected]["section"] != "For this cluster",
        "pane.split runs at once and is not selected"
    );
}

/// A saved host in a throwaway state, and a window whose focused pane runs on it.
fn on_saved_host() -> (App, String) {
    let app = opened_in(|_| {});
    let saved = app.call(
        "host.add",
        json!({"host": "prod.example", "label": "Prod", "user": "deploy"}),
    );
    let id = saved["host_id"].as_str().unwrap_or("").to_owned();
    assert!(!id.is_empty(), "{saved}");
    (app, id)
}

#[test]
fn a_server_pane_lists_its_own_commands_with_the_host_filled() {
    let (mut app, id) = on_saved_host();
    app.refresh_panels();
    let focused = app.focused.clone();
    let row = app
        .panels
        .rows
        .iter_mut()
        .find(|r| r.pane == focused)
        .unwrap();
    row.host = Some("deploy@prod.example".into());
    row.saved_host = Some(crate::app::connections::SavedLocation {
        id: id.clone(),
        label: "Prod".into(),
    });
    let rows = app.panels.rows.clone();
    app.panels.replace_pane_rows(rows);
    app.refresh_hosts();
    app.refilter_now();
    app.settle_palette();
    let here = keys(&app, "For Prod");
    assert_eq!(
        here,
        [
            "host.copy_to",
            "host.copy_from",
            "forward.open",
            "pane.split",
            "host.disconnect"
        ],
        "{here:?}"
    );
    assert_eq!(host_id_of(&app, "host.copy_to"), id.as_str());
    assert_eq!(selected(&app), "host.copy_to");
}

#[test]
fn a_server_pane_that_is_not_a_saved_host_keeps_only_what_needs_no_host() {
    let app = opened_in(|row| row.host = Some("prod.example".into()));
    assert_eq!(keys(&app, "For this server"), ["pane.split"]);
}

#[test]
fn the_connections_page_has_its_commands_and_a_selected_host_fills_the_rest() {
    let mut app = opened_in(|_| {});
    app.set_overlay(Overlay::ConnectionsView);
    app.cx_keep_under();
    app.set_overlay(Overlay::Palette);
    app.refilter_now();
    app.settle_palette();
    let here = keys(&app, "For Connections");
    assert_eq!(here, ["host.add", "host.import_ssh_config"], "{here:?}");
    assert_eq!(selected(&app), "host.add");
}

#[test]
fn an_agent_pane_selects_a_row_that_opens_something() {
    let app = opened_in(|row| {
        row.agent = Some(crate::app::panels::AgentChip {
            has_projection: false,
            projection: None,
            name: "lead".into(),
            kind: None,
            state: "working".into(),
            source: "claimed".into(),
            message: None,
            run_id: None,
            parent_run_id: None,
            root_run_id: None,
            driver: None,
            task_id: None,
            task_status: None,
            task_parent: None,
            task_thread: None,
        });
    });
    let here = keys(&app, "For this agent");
    assert_eq!(
        here.last().map(String::as_str),
        Some("agent.interrupt"),
        "{here:?}"
    );
    assert_ne!(selected(&app), "agent.interrupt");
    assert_eq!(app.filtered[app.selected]["section"], "For this agent");
}

#[test]
fn connections_with_a_selected_host_names_it_and_fills_its_commands() {
    let (mut app, id) = on_saved_host();
    app.refresh_hosts();
    app.cx_show(crate::app::cx::Show {
        view: crate::app::cx::View::Manage,
        host_id: Some(id.clone()),
        page: None,
        tab: None,
        group: None,
        new_host: false,
        text: None,
        refused: None,
    });
    app.cx_keep_under();
    app.set_overlay(Overlay::Palette);
    assert_eq!(app.cx_selected_host().as_deref(), Some(id.as_str()));
    app.refilter_now();
    app.settle_palette();
    let here = keys(&app, "For Connections: Prod");
    assert_eq!(
        here,
        [
            "host.add",
            "host.check",
            "host.connect",
            "forward.open",
            "host.import_ssh_config"
        ],
        "{here:?}"
    );
    assert_eq!(host_id_of(&app, "host.check"), id.as_str());
    assert_eq!(selected(&app), "host.add");
}

/// What Return may ask Core on its way to opening something: reads that fill a form, a list or
/// a page, and the move to a tab. Anything else (kubectl, ssh, a split, input) fails the test.
const READS_RETURN_MAY_MAKE: &[&str] = &[
    "actions.search",
    "actions.list",
    "actions.describe",
    "settings.get",
    "settings.list",
    "layout.get",
    "layout.template.list",
    "agent.list",
    "session.list",
    "host.list",
    "host.typed_list",
    "panel.state",
    "repo.list",
    "worktree.repositories",
    "tab.focus",
    "tab.activate",
    "activity.seen",
    "tab.select",
    "workspace.focus",
    "pane.focus",
    "edit.history",
    "keys.conflicts",
    "token.list",
    "forward.list",
    "connections.show",
    "kube.contexts",
];

fn agent_chip() -> crate::app::panels::AgentChip {
    crate::app::panels::AgentChip {
        has_projection: false,
        projection: None,
        name: "lead".into(),
        kind: None,
        state: "working".into(),
        source: "claimed".into(),
        message: None,
        run_id: None,
        parent_run_id: None,
        root_run_id: None,
        driver: None,
        task_id: None,
        task_status: None,
        task_parent: None,
        task_thread: None,
    }
}

/// A window whose focused pane runs on a saved host of a throwaway profile.
fn server_app() -> App {
    let (mut app, id) = on_saved_host();
    app.refresh_panels();
    let focused = app.focused.clone();
    let row = app
        .panels
        .rows
        .iter_mut()
        .find(|r| r.pane == focused)
        .unwrap();
    row.host = Some("deploy@prod.example".into());
    row.saved_host = Some(crate::app::connections::SavedLocation {
        id,
        label: "Prod".into(),
    });
    let rows = app.panels.rows.clone();
    app.panels.replace_pane_rows(rows);
    app.refresh_hosts();
    app
}

/// The Connections page over the palette, with a saved host selected or none saved at all.
fn connections_app(with_host: bool) -> App {
    let (mut app, id) = if with_host {
        on_saved_host()
    } else {
        (opened_in(|_| {}), String::new())
    };
    app.refresh_hosts();
    app.cx_show(crate::app::cx::Show {
        view: crate::app::cx::View::Manage,
        host_id: with_host.then_some(id),
        page: None,
        tab: None,
        group: None,
        new_host: false,
        text: None,
        refused: None,
    });
    app.cx_keep_under();
    app.set_overlay(Overlay::Palette);
    app
}

/// Every place, with nothing taken and with each row of the place taken in turn: Return on the
/// row that starts selected calls Core for nothing but the reads of `READS_RETURN_MAY_MAKE` (a form, a
/// list, a page or a tab opens), and splits, types and connects nothing.
#[test]
fn return_on_the_first_selection_never_acts_by_itself_in_any_place() {
    use crate::app::backend::CALLED;
    type Make = Box<dyn Fn() -> App>;
    let places: Vec<(&str, Make)> = vec![
        ("none", Box::new(|| opened_in(|_| {}))),
        (
            "agent",
            Box::new(|| opened_in(|row| row.agent = Some(agent_chip()))),
        ),
        (
            "cluster",
            Box::new(|| {
                opened_in(|row| {
                    row.kube = Some(Some(crate::app::connections_kube::Place {
                        context: "prod-eu".into(),
                        namespace: None,
                    }))
                })
            }),
        ),
        (
            "unknown cluster",
            Box::new(|| opened_in(|row| row.kube = Some(None))),
        ),
        ("server", Box::new(server_app)),
        (
            "connections with a host",
            Box::new(|| connections_app(true)),
        ),
        ("connections with none", Box::new(|| connections_app(false))),
    ];
    for (name, make) in places {
        let mut taken: Vec<String> = Vec::new();
        for round in 0..6 {
            let mut app = make();
            app.call(
                "settings.set",
                json!({"key": "palette.favorites", "value": taken.join(",")}),
            );
            app.refilter_now();
            app.settle_palette();
            let here: Vec<String> = app
                .filtered
                .iter()
                .filter(|r| r["section"].as_str().is_some_and(|s| s.starts_with("For ")))
                .map(|r| palette_rows::key_of(r).to_owned())
                .collect();
            let panes = app.call("layout.get", json!({}))["model"]["panes"].clone();
            let chosen = app
                .filtered
                .get(app.selected)
                .map(palette_rows::key_of)
                .map(str::to_owned);
            CALLED.with(|log| log.borrow_mut().clear());
            if app.selected < app.filtered.len() {
                app.run_palette_entry(app.selected);
                app.settle_palette();
            }
            let called = CALLED.with(|log| log.borrow().clone());
            let bad: Vec<&String> = called
                .iter()
                .filter(|method| !READS_RETURN_MAY_MAKE.contains(&method.as_str()))
                .collect();
            assert!(
                bad.is_empty(),
                "{name} round {round}: Return on {chosen:?} called {bad:?} (all: {called:?})"
            );
            assert_eq!(
                app.call("layout.get", json!({}))["model"]["panes"],
                panes,
                "{name}: nothing split"
            );
            let Some(next) = here.into_iter().find(|key| !taken.contains(key)) else {
                break;
            };
            taken.push(next);
        }
    }
}

#[test]
fn handing_over_uses_the_agent_of_the_pane_the_palette_was_opened_for() {
    let mut app = opened_in(|row| row.agent = Some(agent_chip()));
    let handover = app
        .filtered
        .iter()
        .find(|r| palette_rows::key_of(r) == "agent.handover" && r["section"] == "For this agent")
        .cloned()
        .expect("Hand Over is listed for the agent");
    assert_eq!(handover["preset"]["from"], "lead");
    // Focus moves to another pane while the palette is open.
    let other = app
        .panels
        .rows
        .iter()
        .map(|r| r.pane.clone())
        .find(|pane| *pane != app.focused)
        .expect("a second pane");
    app.focused = other;
    app.start_palette_action("agent.handover".into(), &handover, true);
    app.settle_palette();
    let form = app.form.as_ref().expect("the hand-over form opens");
    assert_eq!(
        form.preset.get("from").and_then(Value::as_str),
        Some("lead")
    );
}

#[test]
fn a_favorite_of_this_place_is_filled_in_like_its_row_under_the_heading() {
    let mut app = opened_in(|row| {
        row.kube = Some(Some(crate::app::connections_kube::Place {
            context: "prod-eu".into(),
            namespace: Some("shop".into()),
        }));
    });
    app.call(
        "settings.set",
        json!({"key": "palette.favorites", "value": "kube.logs_pane"}),
    );
    app.refilter_now();
    app.settle_palette();
    let favorite = app
        .filtered
        .iter()
        .find(|r| r["section"] == "Favorites" && palette_rows::key_of(r) == "kube.logs_pane")
        .expect("the favorite is listed");
    assert_eq!(favorite["preset"]["context"], "prod-eu");
    assert_eq!(favorite["preset"]["namespace"], "shop");
}

#[test]
fn rows_act_on_the_pane_the_palette_was_opened_for_and_refuse_when_it_is_gone() {
    use crate::app::app_commands::LAUNCHED;
    let mut app = opened_in(|_| {});
    let focused = app.focused.clone();
    let split = app
        .filtered
        .iter()
        .find(|r| palette_rows::key_of(r) == "pane.split" && r["section"] == "For this shell")
        .cloned()
        .expect("Split Pane is listed for the shell");
    assert_eq!(split["bound_pane"], focused.as_str());
    assert_eq!(split["preset"]["pane"], focused.as_str());
    let mut gone = split.clone();
    gone["bound_pane"] = json!("p-gone");
    LAUNCHED.with(|log| log.borrow_mut().clear());
    app.start_palette_action("pane.split".into(), &gone, true);
    app.settle_palette();
    assert!(LAUNCHED.with(|log| log.borrow().is_empty()), "nothing ran");
    assert_eq!(
        app.notices.latest().map(|n| n.text.clone()).as_deref(),
        Some("That pane is no longer open.")
    );
}

fn open_form_of(app: &mut App, key: &str) {
    let row = app
        .filtered
        .iter()
        .find(|r| {
            palette_rows::key_of(r) == key
                && r["section"].as_str().is_some_and(|s| s.starts_with("For "))
        })
        .cloned()
        .unwrap_or_else(|| panic!("{key} is listed for the place"));
    app.start_palette_action(key.into(), &row, true);
    app.settle_palette();
    assert!(app.form.is_some(), "{key} opens a form");
}

fn type_into(app: &mut App, key: &str, text: &str) {
    let form = app.form.as_mut().unwrap();
    form.fields
        .iter_mut()
        .find(|f| f.key == key)
        .unwrap_or_else(|| panic!("field {key}"))
        .text = text.into();
}

fn error_of(app: &App, key: &str) -> Option<String> {
    app.form
        .as_ref()
        .unwrap()
        .fields
        .iter()
        .find(|f| f.key == key)
        .and_then(|f| f.error.clone())
}

#[test]
fn pod_logs_take_a_pod_or_a_selector_and_refuse_neither_or_both_in_words() {
    let mut app = opened_in(|row| {
        row.kube = Some(Some(crate::app::connections_kube::Place {
            context: "prod-eu".into(),
            namespace: None,
        }));
    });
    open_form_of(&mut app, "kube.logs_pane");
    assert!(!app.form.as_mut().unwrap().validate(), "neither");
    assert_eq!(
        error_of(&app, "pod").as_deref(),
        Some("Give a pod or a label selector.")
    );
    type_into(&mut app, "selector", "app=api");
    assert!(
        app.form.as_mut().unwrap().validate(),
        "a selector with an empty pod"
    );
    type_into(&mut app, "pod", "api-0");
    assert!(!app.form.as_mut().unwrap().validate(), "both");
    assert_eq!(
        error_of(&app, "pod").as_deref(),
        Some("Give a pod or a label selector, not both.")
    );
    type_into(&mut app, "selector", "");
    assert!(app.form.as_mut().unwrap().validate(), "a pod alone");
    // A saved use that already decided the selector runs without asking for a pod.
    let mut form = app.form.take().unwrap();
    form.preset.insert("selector".into(), json!("app=api"));
    for field in &mut form.fields {
        field.text.clear();
    }
    assert!(
        form.validate(),
        "{:?}",
        form.fields.iter().map(|f| &f.error).collect::<Vec<_>>()
    );
}

#[test]
fn a_forward_needs_a_target_port_unless_it_is_dynamic() {
    let mut app = server_app();
    app.refilter_now();
    app.settle_palette();
    open_form_of(&mut app, "forward.open");
    type_into(&mut app, "listen_port", "1080");
    let pick = |app: &mut App, value: &str| {
        let field = app
            .form
            .as_mut()
            .unwrap()
            .fields
            .iter_mut()
            .find(|f| f.key == "direction")
            .expect("a direction field");
        let at = field
            .options()
            .iter()
            .position(|c| c.value == value)
            .expect(value);
        field.index = at;
        field.unset = false;
    };
    pick(&mut app, "local");
    assert!(!app.form.as_mut().unwrap().validate());
    assert_eq!(
        error_of(&app, "target_port").as_deref(),
        Some("Enter the target port, or choose a dynamic forward.")
    );
    type_into(&mut app, "target_port", "3000");
    assert!(app.form.as_mut().unwrap().validate());
    type_into(&mut app, "target_port", "");
    pick(&mut app, "dynamic");
    assert!(
        app.form.as_mut().unwrap().validate(),
        "dynamic has no target"
    );
}

fn quiet_labels(app: &App) -> Vec<String> {
    if app.pick.is_none() {
        return Vec::new();
    }
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn snooze_offers_named_durations_from_the_place_favorites_and_recent() {
    use crate::app::app_commands::LAUNCHED;
    for via in ["place", "favorite", "recent"] {
        let mut app = opened_in(|row| row.agent = Some(agent_chip()));
        match via {
            "favorite" => {
                app.call(
                    "settings.set",
                    json!({"key": "palette.favorites", "value": "agent.snooze"}),
                );
            }
            "recent" => app.palette_recent = vec!["agent.snooze".into()],
            _ => {}
        }
        app.refilter_now();
        app.settle_palette();
        let section = match via {
            "favorite" => "Favorites",
            "recent" => "Recent",
            _ => "For this agent",
        };
        let row = app
            .filtered
            .iter()
            .find(|r| palette_rows::key_of(r) == "agent.snooze" && r["section"] == section)
            .cloned()
            .unwrap_or_else(|| panic!("snooze under {section}"));
        assert_eq!(row["preset"]["agent"], "lead", "{via}");
        app.start_palette_action("agent.snooze".into(), &row, true);
        app.settle_palette();
        let labels = quiet_labels(&app);
        for want in [
            "15 minutes",
            "1 hour",
            "Custom duration\u{2026}",
            "Resume alerts now",
        ] {
            assert!(labels.iter().any(|l| l == want), "{via}: {labels:?}");
        }
        assert!(app.form.is_none(), "{via}: not a form of raw milliseconds");
        // A saved use that already has its duration runs as saved.
        let mut saved = row.clone();
        saved["preset"]["for_ms"] = json!(60_000);
        LAUNCHED.with(|log| log.borrow_mut().clear());
        let mut app = opened_in(|row| row.agent = Some(agent_chip()));
        app.start_palette_action("agent.snooze".into(), &saved, true);
        app.settle_palette();
        assert!(
            LAUNCHED.with(|log| log.borrow().iter().any(|a| a == "agent.snooze")),
            "{via}"
        );
    }
}

#[test]
fn a_saved_rule_is_turned_on_without_asking_for_a_direction_or_ports() {
    let mut app = server_app();
    app.refilter_now();
    app.settle_palette();
    let mut row = app
        .filtered
        .iter()
        .find(|r| {
            palette_rows::key_of(r) == "forward.open"
                && r["section"].as_str().is_some_and(|s| s.starts_with("For "))
        })
        .cloned()
        .expect("forward.open is listed");
    row["preset"]["rule_id"] = json!("r1");
    app.start_palette_action("forward.open".into(), &row, true);
    app.settle_palette();
    let asked: Vec<String> = app
        .form
        .iter()
        .flat_map(|f| f.fields.iter().map(|f| f.key.clone()))
        .collect();
    assert!(
        !asked
            .iter()
            .any(|k| matches!(k.as_str(), "direction" | "listen_port" | "target_port")),
        "{asked:?}"
    );
}
