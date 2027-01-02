//! The pane menu's Clear, Snooze and Show Status Again items (#143).

use super::*;

fn choose_sidebar_action(app: &mut App, action: panels::SidebarMenuAction) {
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    let choice = menu
        .actions
        .iter()
        .position(|item| *item == action)
        .unwrap();
    app.finish_workspace_menu(Some(choice));
}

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
        [
            RenamePane,
            MovePaneToTab,
            SetObjective,
            ViewObjective,
            ClearObjective,
            GiveToAgent,
            ConfigureRecovery,
            ClosePane,
        ]
    );
    // "Failed (exit 2)" is in the header: it can be cleared.
    assert_eq!(
        open(&mut app, &failed),
        [
            RenamePane,
            MovePaneToTab,
            SetObjective,
            ViewObjective,
            ClearObjective,
            GiveToAgent,
            ClearStatus,
            SnoozeStatus,
            ConfigureRecovery,
            ClosePane,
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
            MovePaneToTab,
            SetObjective,
            ViewObjective,
            ClearObjective,
            HandoffAgent,
            ClearStatus,
            SnoozeStatus,
            ConfigureRecovery,
            ClosePane,
        ]
    );
    choose_sidebar_action(&mut app, ClearStatus);
    assert!(core(&app).is_object(), "cleared in Core");
    assert_eq!(
        open(&mut app),
        [
            RenamePane,
            MovePaneToTab,
            SetObjective,
            ViewObjective,
            ClearObjective,
            HandoffAgent,
            RestoreStatus,
            ConfigureRecovery,
            ClosePane,
        ]
    );
    choose_sidebar_action(&mut app, RestoreStatus);
    assert!(core(&app).is_null(), "shown again");
    assert_eq!(
        open(&mut app),
        [
            RenamePane,
            MovePaneToTab,
            SetObjective,
            ViewObjective,
            ClearObjective,
            HandoffAgent,
            ClearStatus,
            SnoozeStatus,
            ConfigureRecovery,
            ClosePane,
        ]
    );
    choose_sidebar_action(&mut app, SnoozeStatus);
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
    choose_sidebar_action(&mut app, panels::SidebarMenuAction::SetObjective);
    assert_eq!(app.pending_action.as_deref(), Some("pane.objective.set"));
    assert_eq!(app.param_values.get("pane"), Some(&json!(pane)));
    app.workspace_rename_text("Review deployment notes");
    app.finish_workspace_rename(true);
    assert_eq!(
        app.call("pane.objective.get", json!({"pane":pane}))["objective"],
        "Review deployment notes"
    );
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    choose_sidebar_action(&mut app, panels::SidebarMenuAction::SetObjective);
    assert_eq!(
        app.query, "Review deployment notes",
        "editing a manual objective is prefilled"
    );
    app.workspace_rename_text("Review deployment notes and owner");
    app.finish_workspace_rename(true);
    assert_eq!(
        app.call("pane.objective.get", json!({"pane":pane}))["objective"],
        "Review deployment notes and owner"
    );
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    choose_sidebar_action(&mut app, panels::SidebarMenuAction::ViewObjective);
    assert!(
        app.notices
            .latest()
            .is_some_and(|notice| notice.text.contains("What it is for")
                && notice.text.contains("Review deployment notes"))
    );
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
    choose_sidebar_action(&mut app, panels::SidebarMenuAction::ClearObjective);
    assert!(app.call("pane.objective.get", json!({"pane":pane}))["objective"].is_null());
}

#[test]
fn cross_folder_handoff_ignores_unbound_status_text_and_binds_reviewed_content() {
    use std::os::unix::fs::PermissionsExt;
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    let fixture = crate::test_support::unique_dir("handoff-profile").join("fixture-agent");
    std::fs::write(&fixture, b"fixture executable").unwrap();
    std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
    let loaded = app.call(
        "agent.manifest_load",
        json!({"json":json!({"version":1,"kinds":{"fixture-handoff":{"command":[fixture]}}}).to_string()}),
    );
    assert_ne!(
        loaded["error"], true,
        "manifest fixture was not accepted: {loaded}"
    );
    let installed = app.call("agent.presets", json!({}));
    assert!(
        installed.as_array().is_some_and(|all| all
            .iter()
            .any(|p| p["kind"] == "fixture-handoff" && p["installed"] == true)),
        "fixture profile was not installed: {installed}"
    );
    let started = app.call("agent.start", json!({"name":"handoff-source","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}));
    let pane = started["pane"].as_str().unwrap();
    let agent = started["agent"].as_str().unwrap();
    app.call(
        "agent.report",
        json!({"agent":agent,"state":"done","message":"Please inspect the deployment notes."}),
    );
    app.open_cross_folder_handoff(agent, pane);
    let mut form = app.form.clone().expect("handoff form");
    assert_eq!(form.kind, form::Kind::Handover);
    let kind = form
        .fields
        .iter_mut()
        .find(|field| field.key == "kind")
        .unwrap();
    let form::Control::Pick(choices) = &kind.control else {
        panic!("the handoff kind is a picker");
    };
    kind.index = choices
        .iter()
        .position(|choice| choice.value == "fixture-handoff")
        .expect("the isolated profile appears in the picker");
    kind.unset = false;
    assert_eq!(
        form.fields
            .iter()
            .find(|field| field.key == "task")
            .unwrap()
            .text,
        "",
        "reported status is not an eligible hand-off reply"
    );
    assert!(matches!(
        form.fields
            .iter()
            .find(|field| field.key == "cwd")
            .unwrap()
            .control,
        form::Control::Folder
    ));
    let target = crate::test_support::unique_dir("handoff-destination");
    form.fields
        .iter_mut()
        .find(|field| field.key == "cwd")
        .unwrap()
        .text = target.to_string_lossy().into_owned();
    form.fields
        .iter_mut()
        .find(|field| field.key == "task")
        .unwrap()
        .text = "Please inspect the selected deployment files.".into();
    form.fields
        .iter_mut()
        .find(|field| field.key == "notes")
        .unwrap()
        .text = "Only this selected note".into();
    app.review_handover(&form);
    let card = app.confirm.as_ref().unwrap_or_else(|| {
        panic!(
            "explicit review failed: {:?}",
            app.notices.latest().map(|n| n.text.clone())
        )
    });
    assert_eq!(card.action, "agent.handover");
    assert_eq!(card.params["new"]["cwd"], target.to_string_lossy().as_ref());
    assert!(card.params["preview_id"].as_str().is_some());
    assert_eq!(card.params["context"]["notes"], "Only this selected note");
    assert!(card.params.get("reply").is_none());
    let dispatch = card.accepted_params();
    assert!(
        dispatch.get("reply").is_none(),
        "the confirmed dispatch must not add an unsupported reply selector"
    );
    assert_eq!(
        dispatch["task"],
        "Please inspect the selected deployment files."
    );
    let review = card
        .rich
        .as_ref()
        .and_then(|rich| rich.review.as_ref())
        .unwrap();
    assert_eq!(
        review
            .sections
            .iter()
            .find(|(label, _)| label == "Task brief")
            .unwrap()
            .1,
        card.params["task"].as_str().unwrap()
    );
    assert_eq!(
        review
            .sections
            .iter()
            .find(|(label, _)| label == "Selected content")
            .unwrap()
            .1,
        card.params["context"]["notes"].as_str().unwrap()
    );
    assert_eq!(card.confirm_value, None);
    crate::test_support::remove_own(target).unwrap();
    crate::test_support::remove_own(fixture.parent().unwrap()).unwrap();
}

#[test]
fn live_run_changes_scans_and_opens_the_existing_changes_surface() {
    use std::process::Command;
    let repo = crate::test_support::unique_dir("term-run-changes");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("tracked.txt"), "before\n").unwrap();
    git(&["add", "tracked.txt"]);
    git(&[
        "-c",
        "user.name=Seyal Test",
        "-c",
        "user.email=test@invalid",
        "commit",
        "-qm",
        "initial",
    ]);
    git(&["worktree", "list"]);
    std::fs::write(repo.join(".git/info/exclude"), "/worktrees/\n").unwrap();
    let work = repo.join("worktrees/one");
    let out = Command::new("git")
        .args([
            "worktree",
            "add",
            "-q",
            "-b",
            "run-ui",
            work.to_str().unwrap(),
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let work2 = repo.join("worktrees/two");
    let out = Command::new("git")
        .args([
            "worktree",
            "add",
            "-q",
            "-b",
            "run-ui-two",
            work2.to_str().unwrap(),
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let state = crate::test_support::unique_dir("term-run-evidence-state").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let mut app = App::with_runtime(None, rt);
    let workspace = app.call("workspace.create", json!({"name":"Run evidence"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.refresh_layout();
    app.call(
        "settings.set",
        json!({"key":"runs.git_evidence","value":true}),
    );
    // The launch grant must cover both checkouts before the process changes directory.
    app.call("files.roots", json!({"set":[repo]}));
    let started = app.call("agent.start", json!({"name":"run-changes-ui","kind":"generic","argv":["/bin/sh","-c","cd \"$1\" && exec sleep 30","sh",work2],"placement":"split","cwd":work}));
    assert!(started.get("error").is_none(), "{started}");
    std::thread::sleep(Duration::from_millis(100));
    app.call("agent.get", json!({"agent":"run-changes-ui"}));
    for index in 0..140 {
        let state = if index % 2 == 0 { "working" } else { "idle" };
        app.call(
            "agent.report",
            json!({"agent":"run-changes-ui","state":state}),
        );
    }
    std::fs::write(work.join("tracked.txt"), "after\n").unwrap();
    let list = app.call("run.list", json!({"limit":20}));
    let run_id = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent"] == "run-changes-ui")
        .unwrap()["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.panels.activity.runs = panels::parse_runs(&list);
    app.open_run_changes(&run_id);
    let detail = app.call("run.get", json!({"run_id":run_id}));
    if let Some(run) = app.panels.run_evidence.as_mut() {
        run.pinned = detail["pinned"] == true;
        run.pinned_known = detail.get("pinned").is_some();
    }
    assert_eq!(app.panels.mode, panels::RightMode::Activity);
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .is_some_and(|run| run.run_id == run_id
                && run.stale
                && !run.git_loaded
                && !run.timeline.is_empty()),
        "opening a run shows retained timeline without scanning Git"
    );
    assert!(app.panel_key(&WinitKey::Character("v".into())));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        panels::RunView::Reply
    );
    assert!(app.panel_key(&WinitKey::Character("t".into())));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        panels::RunView::Timeline
    );
    assert!(app.panels.run_evidence.as_ref().unwrap().timeline_more);
    // Events of one moment read once now, so it takes more pages to pass the bound.
    for _ in 0..12 {
        if !app.panels.run_evidence.as_ref().unwrap().timeline_more {
            break;
        }
        assert!(app.panel_key(&WinitKey::Named(NamedKey::PageDown)));
    }
    let timeline = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(
        timeline.timeline.len(),
        128,
        "the visible timeline stays bounded"
    );
    assert!(timeline.timeline_gap, "dropped older page is called out");
    assert!(
        !timeline.timeline[0].text.starts_with('#') && timeline.timeline[0].at_ms.is_some(),
        "timeline rows are sentences with a time, not Core sequence numbers"
    );
    assert!(
        panels::accessible_panels(&app.panels, true, &mut app.accessibility_ids,)[0]
            .label
            .contains("Run timeline")
    );
    assert!(app.panel_key(&WinitKey::Character("t".into())));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        panels::RunView::Changes
    );
    assert!(app.panel_key(&WinitKey::Character("r".into())));
    assert!(app.panels.run_evidence.as_ref().unwrap().git_loaded);
    assert!(
        app.panels
            .changes
            .files
            .iter()
            .any(|file| file.path == "tracked.txt")
    );
    let worktrees = app.panels.run_evidence.as_ref().unwrap().worktrees;
    assert!(worktrees >= 2, "run.get recorded multiple worktrees");
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
    assert_eq!(app.panels.run_evidence.as_ref().unwrap().worktree, 1);
    assert_ne!(app.panels.changes.repo, work);

    crate::clipboard::RealClipboard::reset();
    app.set_panel("activity", true, true);
    app.panels.act_sel = app
        .panels
        .act_rows()
        .iter()
        .position(|row| row.run_id.as_deref() == Some(&run_id))
        .unwrap();
    assert!(app.panel_key(&WinitKey::Character("e".into())));
    assert!(
        crate::clipboard::RealClipboard::peek()
            .as_deref()
            .is_some_and(|markdown| markdown.contains(&run_id))
    );
}

#[test]
fn no_git_run_opens_retained_run_history_without_git_evidence() {
    let cwd = crate::test_support::unique_dir("term-no-git-run");
    let state = crate::test_support::unique_dir("term-no-git-run-state").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let mut app = App::with_runtime(None, rt);
    let workspace = app.call("workspace.create", json!({"name":"No Git run"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.refresh_layout();
    let started = app.call(
        "agent.start",
        json!({
            "name":"plain-history-ui", "kind":"generic", "argv":["/bin/sh","-c","sleep 30"],
            "placement":"split", "cwd":cwd
        }),
    );
    assert!(started.get("error").is_none(), "{started}");
    let run_id = started["run_id"].as_str().unwrap();
    app.open_run_changes(run_id);
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.run_id, run_id);
    assert!(!run.git_loaded);
    assert!(!run.timeline.is_empty());
    assert!(app.panel_key(&WinitKey::Character("t".into())));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        panels::RunView::Timeline
    );
}

#[test]
fn selected_run_prune_shows_the_core_preview_and_waits_for_confirmation() {
    let state = crate::test_support::unique_dir("term-run-prune-state").join("layout.json");
    let rt = Runtime::try_with_state(Some(state)).unwrap();
    let mut app = App::with_runtime(None, rt);
    app.set_panel("activity", true, false);
    let workspace = app.call("workspace.create", json!({"name":"Run prune"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","sleep 30"]}),
    );
    let started = app.call(
        "agent.start",
        json!({"name":"prune-ui","kind":"generic","argv":["/bin/cat"],"placement":"split"}),
    );
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    app.call("agent.close", json!({"agent":"prune-ui","confirm":true}));
    let other = app.call(
        "agent.start",
        json!({"name":"prune-other","kind":"generic","argv":["/bin/cat"],"placement":"split"}),
    );
    let other_id = other["run_id"].as_str().unwrap().to_owned();
    app.call("agent.close", json!({"agent":"prune-other","confirm":true}));
    let list = app.call("run.list", json!({"limit":20}));
    app.panels.activity.runs = panels::parse_runs(&list);
    app.open_run_changes(&run_id);
    let detail = app.call("run.get", json!({"run_id":run_id}));
    let evidence = app.panels.run_evidence.as_mut().unwrap();
    evidence.pinned = detail["pinned"] == true;
    evidence.pinned_known = detail.get("pinned").is_some();
    app.panels.act_sel = app
        .panels
        .act_rows()
        .iter()
        .position(|row| row.run_id.as_deref() == Some(&other_id))
        .unwrap();
    app.toggle_selected_run_pin();
    assert_eq!(
        app.call("run.get", json!({"run_id":run_id}))["pinned"],
        true
    );
    assert!(app.panels.run_evidence.as_ref().unwrap().pinned);
    app.toggle_selected_run_pin();
    assert_eq!(
        app.call("run.get", json!({"run_id":run_id}))["pinned"],
        false
    );
    let preview = app.call("run.prune", json!({"run_id":run_id}));
    assert!(!preview["applied"].as_bool().unwrap_or(false));
    app.preview_selected_run_prune();
    let card = app.confirm.as_ref().expect("second confirmation");
    assert_eq!(card.action, "run.prune");
    assert_eq!(card.params["digest"], preview["digest"]);
    assert!(
        app.call("run.get", json!({"run_id":run_id}))
            .get("error")
            .is_none(),
        "preview must not prune"
    );
}

#[test]
fn the_sidebar_pane_menu_moves_the_clicked_pane_to_a_chosen_tab() {
    use panels::SidebarMenuAction::MovePaneToTab;
    let (mut app, tabs) = super::ui_tests::app_with_real_tabs(3);
    app.viewport_size = (1200, 720);
    app.animations = false;
    super::ui_tests::split_tabs(&mut app, &tabs);
    app.action("tab.activate", json!({"tab":tabs[0]}));
    app.action(
        "workspace.collapse",
        json!({"workspace":app.workspace,"tab":tabs[1],"collapsed":false}),
    );
    let source = super::ui_tests::pane_of_tab(&app, &tabs[1]).unwrap();
    let contains_pane = |app: &App, id: &str| {
        let tab = active_workspace_tabs(&app.last_layout)
            .iter()
            .find(|tab| tab["id"] == id)
            .unwrap();
        let mut panes = Vec::new();
        tabstrip::collect(&tab["root"], &mut panes);
        panes.contains(&source)
    };
    let open_move = |app: &mut App| {
        let left = app.geometry().left_panel.unwrap();
        let sidebar = app.panels.sidebar_view(left);
        let (row, _) = sidebar.rows.iter().find(|(_, index)| {
            matches!(&app.panels.navigator[*index], panels::NavigatorRow::Pane(p) if p.id == source)
        }).unwrap();
        app.pointer = (f64::from(row[0] + 4.0), f64::from(row[1] + 4.0));
        app.open_workspace_row_menu();
        let menu = app.panels.workspace_menu.as_ref().unwrap();
        let choice = menu
            .actions
            .iter()
            .position(|action| *action == MovePaneToTab)
            .unwrap();
        let [_, _, w, h] = app.geometry().viewport;
        let item = panels::workspace_menu_layout(menu.anchor, w, h, menu).items[choice];
        app.pointer = (f64::from(item[0] + 4.0), f64::from(item[1] + 4.0));
        app.left_press();
        app.settle_palette();
        assert!(app.pick.is_some());
    };
    let choose = |app: &mut App, tab: &str| {
        let mover = app.pick.as_ref().and_then(|p| p.mover.clone()).unwrap();
        let row = app
            .filtered
            .iter()
            .position(|row| {
                mover.entries[row["pick"].as_u64().unwrap() as usize].destination
                    == json!({"kind":"tab","tab":tab})
            })
            .unwrap();
        app.run_palette_entry(row);
        app.refresh_layout();
    };

    open_move(&mut app);
    assert_eq!(
        app.tab, tabs[0],
        "the menu leaves the window's active tab alone"
    );
    assert!(
        contains_pane(&app, &tabs[1]),
        "opening the picker does not move the pane"
    );
    let mover = app.pick.as_ref().and_then(|p| p.mover.clone()).unwrap();
    let destinations: Vec<_> = mover
        .entries
        .iter()
        .filter(|entry| entry.destination["kind"] == "tab")
        .map(|entry| entry.destination["tab"].as_str().unwrap())
        .collect();
    assert_eq!(destinations, [tabs[0].as_str(), tabs[2].as_str()]);
    app.pick_key(&WinitKey::Named(NamedKey::Escape), false);
    assert!(app.overlay == Overlay::None);
    assert!(contains_pane(&app, &tabs[1]));

    open_move(&mut app);
    app.rt
        .call("tab.close", json!({"tab":tabs[2],"confirm":true}))
        .unwrap();
    choose(&mut app, &tabs[2]);
    assert!(
        contains_pane(&app, &tabs[1]),
        "a vanished destination leaves the pane in place"
    );

    open_move(&mut app);
    choose(&mut app, &tabs[0]);
    assert!(contains_pane(&app, &tabs[0]));
    assert!(!contains_pane(&app, &tabs[1]));
}
