//! The pane menu's Clear, Snooze and Show Status Again items (#143).

use super::*;

#[test]
fn a_pane_menu_offers_clear_only_for_an_outcome_the_pane_shows() {
    use panels::SidebarMenuAction::*;
    let (mut app, _tabs) = super::ui_tests::app_with_real_tabs(1);
    app.viewport_size = (1200, 720);
    app.animations = false;
    let shell = |code: u8| {
        format!(
            "printf '\\033]133;A\\007\\033]133;C\\007\\033]133;D;{code}\\007\\033]133;A\\007'; read -r _"
        )
    };
    let ws = app.workspace.clone();
    let tab = app.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c",shell(0)]}),
    );
    let worked = tab["pane"].as_str().unwrap().to_owned();
    app.call(
        "pane.split",
        json!({"pane":worked,"dir":"right","argv":["/bin/sh","-c",shell(2)]}),
    );
    app.action(
        "workspace.collapse",
        json!({"workspace":ws, "tab":tab["tab"], "collapsed":false}),
    );
    app.refresh_layout();
    app.refresh_panels();
    let failed = app
        .panels
        .rows
        .iter()
        .find(|r| r.tab == tab["tab"].as_str().unwrap() && r.pane != worked)
        .map(|r| r.pane.clone())
        .expect("the split pane");
    let deadline = Instant::now() + Duration::from_secs(10);
    let keyed = |app: &App, pane: &str| {
        app.panels
            .pane_metadata(pane)
            .is_some_and(|r| r.attention.key.is_some())
    };
    while !(keyed(&app, &worked) && keyed(&app, &failed)) {
        assert!(Instant::now() < deadline, "no keyed outcomes");
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_layout();
        app.refresh_panels();
    }
    let open = |app: &mut App, pane: &str| {
        app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.to_owned()));
        let actions = app.panels.workspace_menu.as_ref().unwrap().actions.clone();
        app.finish_workspace_menu(None);
        actions
    };
    // Core keys the success, but the pane shows nothing for it: nothing to clear.
    assert_eq!(
        open(&mut app, &worked),
        [RenamePane, SetObjective, ViewObjective, ClearObjective]
    );
    // "Failed (exit 2)" is in the header: it can be cleared.
    assert_eq!(
        open(&mut app, &failed),
        [
            RenamePane,
            SetObjective,
            ViewObjective,
            ClearObjective,
            ClearStatus,
            SnoozeStatus
        ]
    );
}

#[test]
fn a_pane_menu_clears_snoozes_and_restores_a_finished_status() {
    use panels::SidebarMenuAction::*;
    let (mut app, tabs) = super::ui_tests::app_with_real_tabs(1);
    app.viewport_size = (1200, 720);
    app.animations = false;
    let started = app.call(
        "agent.start",
        json!({"name":"menu-fin","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
    );
    let pane = started["pane"].as_str().unwrap().to_owned();
    app.action(
        "workspace.collapse",
        json!({"workspace":app.workspace, "tab":tabs[0], "collapsed":false}),
    );
    app.call("agent.report", json!({"agent":"menu-fin","state":"done"}));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app
        .panels
        .pane_metadata(&pane)
        .is_none_or(|r| r.attention.key.is_none())
    {
        assert!(Instant::now() < deadline, "no clearable status");
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_layout();
        app.refresh_panels();
    }
    let core = |app: &App| {
        app.call("panel.state", json!({"processes": false}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane.as_str())
            .unwrap()["attention"]["hidden"]
            .clone()
    };
    let open = |app: &mut App| {
        app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
        assert!(app.overlay == Overlay::WorkspaceMenu);
        app.panels.workspace_menu.as_ref().unwrap().actions.clone()
    };
    assert_eq!(
        open(&mut app),
        [
            RenamePane,
            SetObjective,
            ViewObjective,
            ClearObjective,
            ClearStatus,
            SnoozeStatus
        ]
    );
    app.finish_workspace_menu(Some(1));
    assert!(core(&app).is_object(), "cleared in Core");
    assert_eq!(
        open(&mut app),
        [
            RenamePane,
            SetObjective,
            ViewObjective,
            ClearObjective,
            RestoreStatus
        ]
    );
    app.finish_workspace_menu(Some(1));
    assert!(core(&app).is_null(), "shown again");
    assert_eq!(
        open(&mut app),
        [
            RenamePane,
            SetObjective,
            ViewObjective,
            ClearObjective,
            ClearStatus,
            SnoozeStatus
        ]
    );
    app.finish_workspace_menu(Some(2));
    assert!(core(&app)["until_ms"].as_u64().is_some(), "snoozed");
}

#[test]
fn pane_objective_menu_edits_reads_historical_and_clears_only_its_target() {
    let (mut app, tabs) = super::ui_tests::app_with_real_tabs(1);
    app.refresh_panels();
    app.panels.tree_depth = panels::TreeDepth::Panes;
    app.refresh_navigator();
    let pane = app
        .panels
        .rows
        .iter()
        .find(|row| row.tab == tabs[0])
        .unwrap()
        .pane
        .clone();
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    assert!(app.panels.workspace_menu.is_some());
    app.finish_workspace_menu(Some(1));
    assert_eq!(app.pending_action.as_deref(), Some("pane.objective.set"));
    assert_eq!(app.param_values.get("pane"), Some(&json!(pane)));
    app.workspace_rename_text("Review deployment notes");
    app.finish_workspace_rename(true);
    assert_eq!(
        app.call("pane.objective.get", json!({"pane":pane}))["objective"],
        "Review deployment notes"
    );
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    app.finish_workspace_menu(Some(2));
    assert!(
        app.notices
            .latest()
            .is_some_and(|notice| notice.text.contains("Objective")
                && notice.text.contains("Review deployment notes"))
    );
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    app.finish_workspace_menu(Some(3));
    assert!(app.call("pane.objective.get", json!({"pane":pane}))["objective"].is_null());
}
