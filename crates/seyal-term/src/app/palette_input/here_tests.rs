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
        .find(|r| r["name"] == "kube.pods")
        .unwrap();
    assert_eq!(pods["preset"]["context"], "prod-eu");
    assert_eq!(pods["preset"]["namespace"], "shop");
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
fn connections_lists_its_commands_and_a_selected_host_fills_the_rest() {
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
