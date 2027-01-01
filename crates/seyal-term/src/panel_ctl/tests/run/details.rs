use super::*;

#[test]
fn run_export_reports_core_error_before_missing_run_identity() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-export-error".into(),
        view: crate::app::panels::RunView::Now,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 30,
        connection_epoch: app.rt.restarts(),
        run_id: "run-export-error".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: None,
        operation: super::RunIoOperation::Export,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"error":{"code":"not_found","message":"Core no longer retains this run"}}),
    });
    let notice = app.notices.recent().next().expect("Core error notice");
    assert!(notice.text.contains("Core no longer retains this run"));
}

#[test]
fn run_approval_opens_only_the_matching_pending_pane_request() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 13;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-approval".into(),
        session: "session-approval".into(),
        agent: "worker".into(),
        disposition: "live".into(),
        pane: Some("pane-1".into()),
        view: crate::app::panels::RunView::Tasks,
        approvals: vec![crate::app::panels::RunApproval {
            id: "request-1".into(),
            title: "Allow file write".into(),
            kind: "permission".into(),
        }],
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 6,
        connection_epoch: app.rt.restarts(),
        run_id: "run-approval".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 13,
        cursor: None,
        operation: super::RunIoOperation::Approval {
            request_id: "request-1".into(),
        },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[
            {"id":"request-elsewhere","status":"pending","agent":"worker","session":"old-session","return_pane":"pane-1"},
            {"id":"request-1","status":"pending","agent":"worker","session":"session-approval","return_pane":"pane-1","title":"Allow file write"}
        ]}),
    });
    assert_eq!(app.pending_requests[0]["id"], "request-1");
    assert_eq!(app.pending_requests[0]["return_pane"], "pane-1");

    app.pending_requests.clear();
    app.pending_total = 0;
    app.panels.run_evidence.as_mut().unwrap().disposition = "closed".into();
    let stale_ticket = super::RunIoTicket {
        id: 8,
        connection_epoch: app.rt.restarts(),
        run_id: "run-approval".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 13,
        cursor: None,
        operation: super::RunIoOperation::Approval {
            request_id: "request-1".into(),
        },
    };
    app.panels.run_io_tickets.insert(stale_ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket: stale_ticket.clone(),
        result: json!({"items":[
            {"id":"request-1","status":"pending","return_pane":"pane-1"}
        ]}),
    });
    assert!(
        app.pending_requests.is_empty(),
        "closed-run pane reuse is inert"
    );
}

#[test]
fn run_tasks_show_newest_numeric_ids_and_metadata() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 14;
    app.panels.selected = 1;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-task-order".into(),
        view: crate::app::panels::RunView::Tasks,
        tasks: vec![crate::app::panels::RunTask {
            id: "t7".into(),
            status: "running".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let tasks = (1..=12)
        .map(|number| {
            (
                format!("t{number}"),
                json!({"status":if number == 8 || number == 2 { "running" } else { "done" },"delivery":"sent","source":"hook"}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let ticket = super::RunIoTicket {
        id: 7,
        connection_epoch: app.rt.restarts(),
        run_id: "run-task-order".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 14,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "run":{"run_id":"run-task-order","agent":"worker","pane":"old-pane","driver":"fixture-driver","state":"idle","state_since_ms":123,"stalled":true,"disposition":"closed","source":"observed","tasks":tasks,"worktrees":[{"path":"/fixture/worktree","link_kind":"managed","files":[{"path":"src/ledger.rs"}]}],"repos":["/fixture/repo"],"home":{"path":"/fixture/home"}},
            "timeline":{"items":[],"next":0,"more":false},
            "requests":{"items":[{"id":"stale-request","status":"pending","return_pane":"old-pane"}]}
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(
        run.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["t12", "t11", "t10", "t9", "t8", "t7", "t6", "t5", "t2"]
    );
    assert!(run.tasks_truncated);
    assert_eq!(run.unresolved_tasks_included, 1);
    assert_eq!(run.unresolved_tasks_omitted, 0);
    assert_eq!(run.task_count, Some(12));
    assert_eq!(run.driver.as_deref(), Some("fixture-driver"));
    assert_eq!(run.state_since_ms, Some(123));
    assert_eq!(run.stalled, Some(true));
    assert_eq!(run.known_files, ["src/ledger.rs"]);
    assert_eq!(run.repo_count, Some(1));
    assert_eq!(run.home_path.as_deref(), Some("/fixture/home"));
    assert!(
        run.approvals.is_empty(),
        "a reused pane cannot attach a closed-run request"
    );
    assert_eq!(
        run.tasks
            .iter()
            .find(|task| task.id == "t8")
            .unwrap()
            .status,
        "running"
    );
}

#[test]
fn escape_and_the_back_row_return_from_run_detail_to_the_activity_list() {
    use crate::app::accessibility::A11Y_RUN_BACK;
    use crate::app::panels::{RightMode, RunEvidence, RunView};

    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    for (view, git_loaded) in [
        (RunView::Now, false),
        (RunView::Tasks, false),
        (RunView::Timeline, false),
        (RunView::Reply, false),
        (RunView::Changes, false),
        (RunView::Changes, true),
    ] {
        for action in ["key", "pointer", "accessibility"] {
            app.panels.run_evidence = Some(RunEvidence {
                run_id: "run-back".into(),
                view,
                git_loaded,
                ..Default::default()
            });
            app.panels.focus = Some(PanelFocus::Right);
            let generation = app.panels.run_view_generation;
            let geometry = app.geometry();
            let tree = app.accessible_tree(&mut Default::default(), &[], &geometry);
            let (_, back) = tree
                .nodes
                .iter()
                .find(|(id, _)| *id == A11Y_RUN_BACK)
                .expect("each run view exposes its Back button");
            assert_eq!(back.role(), accesskit::Role::Button);
            assert_eq!(back.label(), Some("Back to Activity"));
            assert!(back.supports_action(accesskit::Action::Click));
            match action {
                "key" => assert!(app.panel_key(&WinitKey::Named(NamedKey::Escape))),
                "pointer" => {
                    let rect = geometry.right_panel.unwrap();
                    let layout = crate::app::panels::panel_layout(rect, &app.panels);
                    app.pointer = (
                        f64::from(layout.back[0] + 6.0),
                        f64::from(layout.back[1] + 6.0),
                    );
                    assert!(app.panel_click_at_pointer());
                }
                _ => assert!(app.activate_accessible_activity(A11Y_RUN_BACK)),
            }
            assert!(app.panels.run_evidence.is_none(), "{view:?} via {action}");
            assert_eq!(app.panels.run_view_generation, generation.wrapping_add(1));
            assert_eq!(app.panels.mode, RightMode::Activity);
            assert_eq!(app.panels.focus, Some(PanelFocus::Right));
            assert!(!app.activate_accessible_activity(A11Y_RUN_BACK));
            let list = app.accessible_tree(&mut Default::default(), &[], &app.geometry());
            assert!(!list.nodes.iter().any(|(id, _)| *id == A11Y_RUN_BACK));
        }
    }
    // A second Esc, now on the list, hands the keyboard back.
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Escape)));
    assert_eq!(app.panels.focus, None);
}
