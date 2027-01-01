use super::*;

#[test]
fn run_prune_uses_the_exact_preview_digest_only_after_a_second_confirmation() {
    let card = super::agent_changes::run_prune_confirmation("run-1", "sha256:preview", 2);
    assert_eq!(card.action, "run.prune");
    assert_eq!(card.params["digest"], "sha256:preview");
    assert_eq!(card.params["run_id"], "run-1");
    assert_eq!(card.label, "Prune");
    assert_eq!(card.confirm_value, None);
    assert_eq!(card.rich.as_ref().unwrap().typed, None);
}

#[test]
fn run_detail_scroll_uses_activity_geometry_and_keeps_wheel_and_end_offsets() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.mode = crate::app::panels::RightMode::Changes;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-scroll".into(),
        view: crate::app::panels::RunView::Timeline,
        timeline: (0..40).map(|seq| format!("event {seq}")).collect(),
        ..Default::default()
    });
    let rect = app.geometry().right_panel.unwrap();
    let layout = crate::app::panels::panel_layout(rect, &app.panels);
    assert!(layout.title[1] + layout.title[3] <= layout.list[1]);
    app.pointer = (
        f64::from(layout.list[0] + 8.0),
        f64::from(layout.list[1] + 8.0),
    );
    assert!(app.panel_wheel(5));
    assert!(app.panels.first > 0);
    let first_after_wheel = app.panels.first;
    assert!(app.panel_key(&WinitKey::Named(NamedKey::End)));
    assert!(app.panels.first > first_after_wheel);
    assert_eq!(app.panels.selected, 39);
}

#[test]
fn stale_run_detail_reply_cannot_replace_the_newly_selected_run() {
    let mut app = sidebar_app();
    app.panels.run_view_generation = 8;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-b".into(),
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 1,
        connection_epoch: app.rt.restarts(),
        run_id: "run-a".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 7,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{"run_id":"run-a"}}),
    });
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .map(|run| run.run_id.as_str()),
        Some("run-b")
    );
}

#[test]
fn reply_reads_finish_after_focus_moves_but_stale_detail_reads_do_not() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 6;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-focus-stable".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: false,
        reply_selected_turn: Some(3),
        reply_loading: true,
        reply_history_loading: true,
        reply_history_ticket: Some(91),
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let old_tab = app.tab.clone();
    let old_pane = app.focused.clone();
    let ticket = |id, operation| super::RunIoTicket {
        id,
        connection_epoch,
        run_id: "run-focus-stable".into(),
        checkout: String::new(),
        tab: old_tab.clone(),
        pane: old_pane.clone(),
        activity_view: true,
        view_generation: 6,
        cursor: None,
        operation,
    };
    app.tab = "new-tab".into();
    app.focused = "new-pane".into();

    app.panels.run_io_tickets.insert(90);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(90, super::RunIoOperation::Reply { turn: Some(3) }),
        result: json!({
            "run_id":"run-focus-stable","generation":3,"text":"retained reply",
            "source":"acp","untrusted":true,"availability":"complete","provenance":"retained"
        }),
    });
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_text
            .as_deref(),
        Some("retained reply")
    );

    app.panels.run_io_tickets.insert(91);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(91, super::RunIoOperation::ReplyHistory),
        result: json!({
            "run_id":"run-focus-stable","complete":true,"gap":false,"interior_gap":false,
            "items":[{"seq":1,"kind":"turn_ended","source":"reported","data":{"generation":3,"state":"idle","stop_reason":"end_turn","settled":true}}]
        }),
    });
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_history_complete
    );

    app.panels.run_view_generation = 7;
    app.panels.run_evidence.as_mut().unwrap().reply_text = None;
    app.panels.run_io_tickets.insert(92);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(92, super::RunIoOperation::Reply { turn: Some(3) }),
        result: json!({
            "run_id":"run-focus-stable","generation":3,"text":"stale reply",
            "source":"acp","untrusted":true,"availability":"complete","provenance":"retained"
        }),
    });
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_text
            .is_none()
    );
}

#[test]
fn run_update_refreshes_now_and_tasks_without_changing_view() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 4;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-live".into(),
        session: "session-a".into(),
        agent: "worker".into(),
        pane: Some("p-run".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Tasks,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 8,
        connection_epoch: app.rt.restarts(),
        run_id: "run-live".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 4,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.panels.run_update_inflight = true;
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{
            "run_id":"run-live","session":"session-a","agent":"worker","disposition":"live",
            "pane":"p-run",
            "state":"working","source":"observed","turns":1,"tools":2,
            "task_count":1,"tasks":{"t9":{"status":"running","delivery":"pending","source":"hook"}}
        },"agent":null,"requests":{"items":[
            {"id":"req-for-run","status":"pending","agent":"worker","session":"session-a","return_pane":"p-run","title":"Approve write","kind":"permission"},
            {"id":"req-other","status":"pending","agent":"worker","session":"old-session","return_pane":"p-run","title":"Other","kind":"permission"}
        ]}}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.view, crate::app::panels::RunView::Tasks);
    assert_eq!(run.run_state, "working");
    assert_eq!(run.turns, Some(1));
    assert_eq!(run.tasks.len(), 1);
    assert_eq!(run.tasks[0].id, "t9");
    assert_eq!(run.tasks[0].status, "running");
    assert_eq!(run.approvals.len(), 1);
    assert_eq!(run.approvals[0].id, "req-for-run");
}

#[test]
fn run_task_identity_survives_reordering_and_disarms_when_replaced_by_approval() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 22;
    app.panels.selected = 1;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-identity".into(),
        session: "session-identity".into(),
        agent: "worker".into(),
        pane: Some("pane-identity".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Tasks,
        tasks: vec![
            crate::app::panels::RunTask {
                id: "t10".into(),
                ..Default::default()
            },
            crate::app::panels::RunTask {
                id: "t9".into(),
                ..Default::default()
            },
        ],
        selected_target: Some(crate::app::panels::RunTargetKey::Task("t9".into())),
        expanded_task_id: Some("t9".into()),
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let tab = app.tab.clone();
    let pane = app.focused.clone();
    let ticket = |id| super::RunIoTicket {
        id,
        connection_epoch,
        run_id: "run-identity".into(),
        checkout: String::new(),
        tab: tab.clone(),
        pane: pane.clone(),
        activity_view: false,
        view_generation: 22,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(1);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(1),
        result: json!({
            "run":{"run_id":"run-identity","session":"session-identity","agent":"worker","pane":"pane-identity","disposition":"live","state":"working",
                "tasks":{"t9":{"kind":"delegate","status":"running"},"t10":{"kind":"delegate","status":"done"},"t11":{"kind":"delegate","status":"running"}}},
            "requests":{"items":[]}
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(
        run.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["t11", "t10", "t9"]
    );
    assert_eq!(app.panels.selected, 2);
    assert_eq!(
        run.selected_target,
        Some(crate::app::panels::RunTargetKey::Task("t9".into()))
    );
    assert_eq!(run.expanded_task_id.as_deref(), Some("t9"));

    app.panels.run_io_tickets.insert(2);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(2),
        result: json!({
            "run":{"run_id":"run-identity","session":"session-identity","agent":"worker","pane":"pane-identity","disposition":"live","state":"working","tasks":{}},
            "requests":{"items":[{"id":"approval-new","status":"pending","agent":"worker","session":"session-identity","return_pane":"pane-identity"}]}
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.selection_disarmed);
    assert_eq!(run.selected_target, None);
    assert_eq!(run.expanded_task_id, None);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    assert!(app.panels.run_evidence.as_ref().unwrap().selection_disarmed);
    assert!(app.panels.run_io_tickets.is_empty());
    app.remember_selected_run_target();
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().selected_target,
        Some(crate::app::panels::RunTargetKey::Approval(
            "approval-new".into()
        ))
    );
}

#[test]
fn replacement_with_the_same_agent_name_cannot_supply_run_task_or_approval() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 9;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-original".into(),
        session: "session-original".into(),
        agent: "worker".into(),
        pane: Some("pane-reused".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Tasks,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 19,
        connection_epoch: app.rt.restarts(),
        run_id: "run-original".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 9,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "run":{"run_id":"run-original","session":"session-original","agent":"worker","pane":"pane-reused","disposition":"live","state":"working","tasks":{}},
            "agent":{"agent":"worker","run_id":"run-replacement","session":"session-replacement","current_task":{"id":"t-replacement","status":"running"}},
            "requests":{"items":[{"id":"replacement-approval","status":"pending","agent":"worker","session":"session-replacement","return_pane":"pane-reused","title":"Replacement approval"}]}
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(
        run.tasks.is_empty(),
        "replacement task is not attributed to the old run"
    );
    assert!(
        run.approvals.is_empty(),
        "same-name replacement approval is not attributed through a reused pane"
    );
}

#[test]
fn run_updated_events_share_the_snapshot_and_live_apply_path_and_retry_at_ticket_cap() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-live".into(),
        disposition: "live".into(),
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);

    // Snapshot captures use the same apply_events path as the live window. A full ticket
    // queue records one follow-up instead of dropping the opaque invalidation.
    app.apply_events(json!([{
        "seq": 1,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));
    app.apply_events(json!([{
        "seq": 2,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));

    // A missed event batch invalidates the currently visible live detail as well.
    app.panels.run_update_pending = None;
    app.apply_events(json!([{"kind":"events.gap"}]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));

    app.panels.run_update_pending = None;
    app.set_panel("activity", true, true);
    app.apply_events(json!([{
        "seq": 3,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));

    app.panels.run_update_pending = None;
    app.set_panel("activity", false, true);
    app.apply_events(json!([{
        "seq": 4,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert!(
        app.panels.run_update_pending.is_none(),
        "a hidden detail does not refresh"
    );

    app.set_panel("activity", true, true);
    app.apply_events(json!([{
        "seq": 5,
        "kind": "run.updated",
        "data": {"run_id":"another-run"}
    }]));
    assert!(
        app.panels.run_update_pending.is_none(),
        "another run cannot refresh this detail"
    );
}

#[test]
fn run_updated_does_not_invalidate_an_exact_selected_reply() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 17;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-exact-reply".into(),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: false,
        reply_selected_turn: Some(4),
        reply_loading: true,
        reply_error: None,
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.run_updated_event("run-exact-reply");
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(app.panels.run_view_generation, 17);
    assert_eq!(run.reply_selected_turn, Some(4));
    assert!(run.reply_loading);
    assert!(run.reply_error.is_none());
}

#[test]
fn following_reply_refresh_only_tracks_turn_or_state_changes() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 11;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-follow-updates".into(),
        session: "session-a".into(),
        agent: "worker".into(),
        pane: Some("pane-a".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: true,
        run_state: "working".into(),
        turns: Some(3),
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let tab = app.tab.clone();
    let pane = app.focused.clone();
    let ticket = |id| super::RunIoTicket {
        id,
        connection_epoch,
        run_id: "run-follow-updates".into(),
        checkout: String::new(),
        tab: tab.clone(),
        pane: pane.clone(),
        activity_view: false,
        view_generation: 11,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(81);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(81),
        result: json!({"run":{
            "run_id":"run-follow-updates","session":"session-a","agent":"worker",
            "disposition":"live","pane":"pane-a","state":"working","turns":3,
            "tools":5,"tasks":{"t12":{"status":"done","delivery":"delivered","source":"result"}}
        },"requests":{"items":[]}}),
    });
    assert_eq!(app.panels.run_view_generation, 11);
    assert_eq!(app.panels.run_io_next_ticket, 0);

    app.panels.run_io_tickets.insert(82);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(82),
        result: json!({"run":{
            "run_id":"run-follow-updates","session":"session-a","agent":"worker",
            "disposition":"live","pane":"pane-a","state":"working","turns":4,
            "tools":5,"tasks":{"t12":{"status":"done","delivery":"delivered","source":"result"}}
        },"requests":{"items":[]}}),
    });
    assert_eq!(app.panels.run_view_generation, 12);
    assert_eq!(app.panels.run_io_next_ticket, 2);
}

#[test]
fn historical_reply_coalesces_turn_history_updates_without_losing_selection() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 21;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-historical-refresh".into(),
        session: "session-h".into(),
        agent: "worker".into(),
        pane: Some("pane-h".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: false,
        reply_selected_turn: Some(1),
        reply_text: Some("turn one reply".into()),
        reply_generation: Some(1),
        reply_history_complete: true,
        reply_history_loading: true,
        turns: Some(2),
        run_state: "idle".into(),
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let tab = app.tab.clone();
    let pane = app.focused.clone();
    for (id, turns) in (30..38).zip(3..11) {
        let ticket = super::RunIoTicket {
            id,
            connection_epoch,
            run_id: "run-historical-refresh".into(),
            checkout: String::new(),
            tab: tab.clone(),
            pane: pane.clone(),
            activity_view: true,
            view_generation: 21,
            cursor: None,
            operation: super::RunIoOperation::Update,
        };
        app.panels.run_io_tickets.insert(id);
        app.panels.run_update_inflight = true;
        app.run_io_finished(super::RunIoReply {
            ticket,
            result: json!({"run":{
                "run_id":"run-historical-refresh","session":"session-h","agent":"worker",
                "disposition":"live","pane":"pane-h","state":"idle","turns":turns,
                "tools":0,"tasks":{}
            },"requests":{"items":[]}}),
        });
        let run = app.panels.run_evidence.as_ref().unwrap();
        assert!(run.reply_history_refresh_pending);
        assert_eq!(run.reply_selected_turn, Some(1));
        assert_eq!(run.reply_text.as_deref(), Some("turn one reply"));
        assert_eq!(app.panels.run_view_generation, 21);
    }

    app.panels
        .run_evidence
        .as_mut()
        .unwrap()
        .reply_history_loading = false;
    app.start_pending_run_reply_history_refresh();
    assert_eq!(app.panels.run_io_next_ticket, 1);
    assert!(
        !app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_history_refresh_pending
    );
    let items = (1..=10)
        .map(|generation| json!({
            "seq":generation,
            "kind":"turn_ended",
            "source":"reported",
            "data":{"generation":generation,"state":"idle","stop_reason":"end_turn","settled":true}
        }))
        .collect::<Vec<_>>();
    app.panels
        .run_evidence
        .as_mut()
        .unwrap()
        .reply_history_ticket = Some(1);
    app.apply_run_reply_history(
        1,
        "run-historical-refresh",
        json!({"run_id":"run-historical-refresh","complete":true,"gap":false,"interior_gap":false,"items":items}),
    );
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_text
            .as_deref(),
        Some("turn one reply")
    );
    app.select_run_reply_turn(1);
    app.select_run_reply_turn(1);
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_selected_turn,
        Some(3)
    );
}

#[test]
fn following_reply_refresh_coalesces_while_io_is_full_then_retries() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-follow-latest".into(),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: true,
        reply_loading: false,
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.refresh_following_run_reply("run-follow-latest", "");
    assert!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_refresh_pending
    );
    assert_eq!(app.panels.run_view_generation, 0);

    app.panels.run_io_tickets.clear();
    app.start_pending_run_reply_refresh();
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(!run.reply_refresh_pending);
    assert_eq!(app.panels.run_io_next_ticket, 2);
}

#[test]
fn run_updates_refresh_an_open_activity_detail_and_respect_visibility_and_run_identity() {
    let mut app = sidebar_app();
    app.panels.activity.runs.push(crate::app::panels::RunItem {
        run_id: "run-opened".into(),
        started_ms: 1,
        agent: "worker".into(),
        state: crate::app::panels::RunState::Running,
        disposition: "live".into(),
        source: "reported".into(),
        activity: "working".into(),
        pinned: false,
        needs_attention: false,
        root_run_id: Some("run-opened".into()),
        parent_run_id: None,
        depth: 0,
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.open_run_changes("run-opened");
    assert_eq!(
        app.panels.content_mode(),
        crate::app::panels::RightMode::Activity
    );
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .map(|run| run.run_id.as_str()),
        Some("run-opened")
    );
    app.apply_events(json!([{
        "seq": 1,
        "kind": "run.updated",
        "data": {"run_id":"run-opened"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-opened"));

    app.panels.run_update_pending = None;
    app.panels.run_evidence.as_mut().unwrap().disposition = "closed".into();
    app.apply_events(json!([{
        "seq": 2,
        "kind": "run.updated",
        "data": {"run_id":"run-opened"}
    }]));
    assert!(
        app.panels.run_update_pending.is_none(),
        "closed detail does not refresh"
    );

    app.panels.run_evidence.as_mut().unwrap().disposition = "live".into();
    app.set_panel("activity", false, true);
    app.apply_events(json!([{
        "seq": 3,
        "kind": "run.updated",
        "data": {"run_id":"run-opened"}
    }]));
    assert!(
        app.panels.run_update_pending.is_none(),
        "hidden detail does not refresh"
    );
}

#[test]
fn opening_a_live_activity_run_receives_its_run_updated_refresh() {
    let mut app = sidebar_app();
    app.panels.activity.runs.push(crate::app::panels::RunItem {
        run_id: "run-open-flow".into(),
        started_ms: 1,
        agent: "worker".into(),
        state: crate::app::panels::RunState::Running,
        disposition: "live".into(),
        source: "reported".into(),
        activity: "working".into(),
        pinned: false,
        needs_attention: false,
        root_run_id: Some("run-open-flow".into()),
        parent_run_id: None,
        depth: 0,
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.open_run_changes("run-open-flow");
    assert_eq!(
        app.panels.content_mode(),
        crate::app::panels::RightMode::Activity
    );
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().disposition,
        "live"
    );
    app.apply_events(json!([{
        "seq": 1,
        "kind": "run.updated",
        "data": {"run_id":"run-open-flow"}
    }]));
    assert_eq!(
        app.panels.run_update_pending.as_deref(),
        Some("run-open-flow")
    );
}

#[test]
fn stale_update_requeues_once_for_the_same_visible_live_run() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 8;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-stale-update".into(),
        disposition: "live".into(),
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4, 5]);
    app.panels.run_update_inflight = true;
    app.run_io_finished(super::RunIoReply {
        ticket: super::RunIoTicket {
            id: 5,
            connection_epoch: app.rt.restarts(),
            run_id: "run-stale-update".into(),
            checkout: String::new(),
            tab: app.tab.clone(),
            pane: app.focused.clone(),
            activity_view: true,
            view_generation: 7,
            cursor: None,
            operation: super::RunIoOperation::Update,
        },
        result: json!({"run":{"run_id":"run-stale-update"}}),
    });
    assert_eq!(
        app.panels.run_update_pending.as_deref(),
        Some("run-stale-update")
    );
    assert!(!app.panels.run_update_inflight);
}

#[test]
fn run_reply_view_keeps_only_exact_run_untrusted_reply_and_matching_prompt_generation() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-reply".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        reply_turns: vec![crate::app::panels::ReplyTurn {
            generation: 9,
            state: Some("idle".into()),
            stop_reason: Some("end_turn".into()),
            settled: Some(true),
        }],
        reply_selected_turn: Some(9),
        reply_history_ticket: Some(1),
        prompt_excerpts: vec![(8, "previous prompt".into()), (9, "matching prompt".into())],
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 41,
        connection_epoch: app.rt.restarts(),
        run_id: "run-reply".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: None,
        operation: super::RunIoOperation::Reply { turn: Some(9) },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "run_id":"run-reply", "generation":9, "text":"A safe reply\nsecond line",
            "source":"protocol", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_generation, Some(9));
    assert_eq!(run.reply_availability, "complete");
    assert_eq!(run.reply_text.as_deref(), Some("A safe reply\nsecond line"));
    assert_eq!(run.reply_source.as_deref(), Some("protocol"));

    let bad_ticket = super::RunIoTicket {
        id: 42,
        connection_epoch: app.rt.restarts(),
        run_id: "run-reply".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: None,
        operation: super::RunIoOperation::Reply { turn: Some(9) },
    };
    app.panels.run_io_tickets.insert(bad_ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket: bad_ticket,
        result: json!({
            "run_id":"other-run", "generation":9, "text":"wrong run",
            "source":"protocol", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.reply_text.is_none());
    assert_eq!(
        run.reply_error.as_deref(),
        Some("Core returned an unbound reply")
    );
}

#[test]
fn reply_history_binds_text_and_prompt_to_exact_selected_turn() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-history".into(),
        session: "session-history".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        reply_turns: vec![
            crate::app::panels::ReplyTurn {
                generation: 7,
                state: Some("idle".into()),
                stop_reason: Some("end_turn".into()),
                settled: Some(true),
            },
            crate::app::panels::ReplyTurn {
                generation: 9,
                state: Some("idle".into()),
                stop_reason: Some("end_turn".into()),
                settled: Some(true),
            },
        ],
        reply_selected_turn: Some(7),
        prompt_excerpts: vec![(7, "older prompt".into()), (9, "latest prompt".into())],
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let tab = app.tab.clone();
    let pane = app.focused.clone();
    let ticket = move |id, turn| super::RunIoTicket {
        id,
        connection_epoch,
        run_id: "run-history".into(),
        checkout: String::new(),
        tab: tab.clone(),
        pane: pane.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: Some(turn),
        operation: super::RunIoOperation::Reply { turn: Some(turn) },
    };
    app.panels.run_io_tickets.insert(70);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(70, 7),
        result: json!({
            "run_id":"run-history", "generation":7, "text":"older reply",
            "source":"acp", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_generation, Some(7));
    assert_eq!(run.reply_text.as_deref(), Some("older reply"));

    app.panels.run_io_tickets.insert(71);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(71, 9),
        result: json!({
            "run_id":"run-history", "generation":9, "text":"late newest reply",
            "source":"acp", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_selected_turn, Some(7));
    assert_eq!(run.reply_text.as_deref(), Some("older reply"));
}

#[test]
fn reply_history_moves_by_adjacent_generation_after_all_pages_load() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    let turns = (1..=65)
        .map(|generation| crate::app::panels::ReplyTurn {
            generation,
            state: Some("idle".into()),
            stop_reason: Some("end_turn".into()),
            settled: Some(true),
        })
        .collect();
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-history-many".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        reply_turns: turns,
        reply_selected_turn: Some(65),
        reply_history_complete: true,
        reply_follow_latest: true,
        reply_text: Some("latest reply".into()),
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.select_run_reply_turn(-1);
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_selected_turn, Some(64));
    assert!(!run.reply_follow_latest);
    assert!(
        run.reply_text.is_none(),
        "old reply text is cleared before loading"
    );

    let mut incomplete = sidebar_app();
    incomplete.set_panel("activity", true, true);
    incomplete.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        view: crate::app::panels::RunView::Reply,
        reply_turns: vec![
            crate::app::panels::ReplyTurn {
                generation: 7,
                ..Default::default()
            },
            crate::app::panels::ReplyTurn {
                generation: 9,
                ..Default::default()
            },
        ],
        reply_selected_turn: Some(9),
        reply_history_complete: false,
        ..Default::default()
    });
    incomplete.select_run_reply_turn(-1);
    assert_eq!(
        incomplete
            .panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_selected_turn,
        Some(9),
        "incomplete history never skips an unknown adjacent turn"
    );
}

#[test]
fn reply_history_allows_adjacent_turns_after_only_leading_retention_truncation() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-leading-history".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: true,
        reply_selected_turn: Some(9),
        reply_history_ticket: Some(1),
        ..Default::default()
    });
    app.apply_run_reply_history(
        1,
        "run-leading-history",
        json!({
            "run_id":"run-leading-history",
            "complete":true,
            "gap":true,
            "interior_gap":false,
            "items":[
                {"seq":9,"kind":"turn_ended","source":"reported","data":{"generation":8,"state":"idle","stop_reason":"end_turn","settled":true}},
                {"seq":10,"kind":"turn_ended","source":"reported","data":{"generation":9,"state":"idle","stop_reason":"end_turn","settled":true}}
            ]
        }),
    );
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.reply_history_gap);
    assert!(run.reply_history_complete);
    app.select_run_reply_turn(-1);
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_selected_turn,
        Some(8)
    );
}

#[test]
fn live_timeline_refresh_follows_only_the_live_edge_and_marks_older_views() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-timeline".into(),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Timeline,
        timeline: vec!["#1 · task · hook".into()],
        timeline_next: 1,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 50,
        connection_epoch: app.rt.restarts(),
        run_id: "run-timeline".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: Some(1),
        operation: super::RunIoOperation::Timeline { after: 1 },
    };
    app.panels.run_evidence.as_mut().unwrap().timeline_inflight = Some(1);
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[{"seq":2,"kind":"task","source":"hook","data":{"status":"done"}}],"next":2,"more":false}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.timeline.len(), 2);
    assert_eq!(run.timeline_next, 2);
    assert_eq!(run.timeline_inflight, None);
    assert!(!run.timeline_new_activity);

    app.panels.first = 0;
    app.panels.selected = 0;
    let run = app.panels.run_evidence.as_mut().unwrap();
    run.timeline_more = true;
    run.timeline_new_activity = true;
    run.timeline_inflight = Some(2);
    let ticket = super::RunIoTicket {
        id: 51,
        connection_epoch: app.rt.restarts(),
        run_id: "run-timeline".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: Some(2),
        operation: super::RunIoOperation::Timeline { after: 2 },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[{"seq":3,"kind":"task","source":"hook","data":{"status":"running"}}],"next":3,"more":true}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(app.panels.first, 0);
    assert_eq!(app.panels.selected, 0);
    assert!(run.timeline_new_activity);
}

#[test]
fn focusing_an_agent_keeps_the_physical_ticket_until_the_worker_finishes() {
    let mut app = sidebar_app();
    app.panels.run_view_generation = 9;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-a".into(),
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 4,
        connection_epoch: app.rt.restarts(),
        run_id: "run-a".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 9,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.after_action("agent.focus", &json!({"focused":true}));
    assert!(app.panels.run_evidence.is_none());
    assert!(app.panels.run_io_tickets.contains(&ticket.id));
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{"run_id":"run-a"}}),
    });
    assert!(app.panels.run_io_tickets.is_empty());
    assert!(app.panels.run_evidence.is_none());
}

#[test]
fn activity_run_pages_keep_selection_and_resolve_lineage_across_pages() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.activity.runs = (0..20)
        .map(|index| crate::app::panels::RunItem {
            run_id: format!("run-{index:02}"),
            started_ms: 100 - index as u64,
            agent: "worker".into(),
            state: crate::app::panels::RunState::Running,
            disposition: "live".into(),
            source: "observed".into(),
            activity: String::new(),
            pinned: false,
            needs_attention: false,
            root_run_id: Some("run-root".into()),
            parent_run_id: if index == 0 {
                Some("run-not-loaded".into())
            } else {
                None
            },
            depth: 0,
        })
        .collect();
    let cursor = json!({"started_ms":1,"run_id":"run-19"});
    let as_of = json!({"started_ms":100,"run_id":"run-19"});
    app.panels.activity.runs_cursor = Some(cursor.clone());
    app.panels.activity.runs_as_of = Some(as_of.clone());
    app.panels.activity.runs_more = true;
    app.panels.activity_runs_ticket = 7;
    app.panels.act_sel = 19;
    let reply = super::ActivityRunsReply {
        ticket: 7,
        connection_epoch: app.rt.restarts(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        cursor: Some(cursor),
        as_of: Some(as_of.clone()),
        result: json!({
            "items":(20..25).map(|index| json!({
                "run_id":format!("run-{index:02}"),"agent":"worker","state":"running",
                "disposition":"live","source":"observed","root_run_id":"run-root",
                "parent_run_id":"run-19"
            })).collect::<Vec<_>>(),
            "cursor":null,"as_of":as_of,"more":false
        }),
    };
    let mut stale = reply.clone();
    stale.connection_epoch = stale.connection_epoch.wrapping_add(1);
    app.activity_runs_finished(stale);
    assert_eq!(
        app.panels.activity.runs.len(),
        20,
        "late page from an old connection is dropped"
    );
    app.activity_runs_finished(reply);
    assert_eq!(app.panels.activity.runs.len(), 25);
    let parent = app
        .panels
        .activity
        .runs
        .iter()
        .position(|run| run.run_id == "run-19")
        .unwrap();
    let child = app
        .panels
        .activity
        .runs
        .iter()
        .position(|run| run.run_id == "run-20")
        .unwrap();
    assert!(parent < child, "known parent precedes its later-page child");
    assert_eq!(app.panels.activity.runs[child].depth, 1);
    assert_eq!(
        app.panels
            .activity
            .runs
            .iter()
            .find(|run| run.run_id == "run-00")
            .unwrap()
            .depth,
        0,
        "missing parent stays explicit and unindented"
    );
    assert_eq!(
        app.panels.act_rows()[app.panels.act_sel].run_id.as_deref(),
        Some("run-19")
    );
    assert!(!app.panels.activity.runs_more);
}

#[test]
fn run_tasks_expand_cached_receipts_without_work_board_lookup() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 12;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-task-parent".into(),
        view: crate::app::panels::RunView::Tasks,
        selected_target: Some(crate::app::panels::RunTargetKey::Task("task-42".into())),
        tasks: vec![crate::app::panels::RunTask {
            id: "task-42".into(),
            kind: "delegate".into(),
            status: "running".into(),
            state_id: "working".into(),
            state_word: "Working".into(),
            delivery: "sent".into(),
            source: "hook".into(),
            inferred_source: Some("screen".into()),
            run_id: Some("run-task-child".into()),
            verified: None,
            submission_generation: Some(7),
            thread: Some("thread-3".into()),
        }],
        ..Default::default()
    });
    app.inspect_selected_run_target();
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.expanded_task_id.as_deref(), Some("task-42"));
    let label = run.tasks[0].display_label(&run.run_id, true);
    for expected in [
        "delegate",
        "running",
        "sent",
        "hook",
        "verified unknown",
        "inferred source screen",
        "submission generation 7",
        "thread thread-3",
        "worker run run-task-child",
    ] {
        assert!(label.contains(expected), "missing {expected}: {label}");
    }
    assert!(!label.contains("prompt"));
    let spoken =
        super::super::panels::accessible_panels(&app.panels, true, &mut app.accessibility_ids);
    assert!(
        spoken
            .iter()
            .flat_map(|node| node.rows.iter())
            .any(|(_, text, _)| text == &label),
        "{:?}",
        spoken.iter().map(|node| &node.label).collect::<Vec<_>>()
    );
}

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
