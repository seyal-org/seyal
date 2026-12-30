use super::*;

#[test]
fn historical_reply_refreshes_when_the_submission_settles_without_a_turn_count_change() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 31;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-settlement-refresh".into(),
        session: "session-s".into(),
        agent: "worker".into(),
        pane: Some("pane-s".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Reply,
        reply_follow_latest: false,
        reply_selected_turn: Some(1),
        reply_turns: vec![
            crate::app::panels::ReplyTurn {
                generation: 1,
                ..Default::default()
            },
            crate::app::panels::ReplyTurn {
                generation: 2,
                ..Default::default()
            },
        ],
        reply_history_loading: true,
        reply_history_complete: true,
        turns: Some(2),
        submission_generation: Some(3),
        submission_settled: Some(false),
        turn_started_ms: Some(100),
        run_state: "working".into(),
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 41,
        connection_epoch: app.rt.restarts(),
        run_id: "run-settlement-refresh".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: true,
        view_generation: 31,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.panels.run_update_inflight = true;
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{
            "run_id":"run-settlement-refresh","session":"session-s","agent":"worker",
            "disposition":"live","pane":"pane-s","state":"idle","turns":2,
            "submission_generation":3,"submission_settled":true,"turn_started_ms":null,
            "tools":2,"tasks":{}
        },"requests":{"items":[]}}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.reply_history_refresh_pending, "{run:?}");
    assert_eq!(run.reply_selected_turn, Some(1));
}

#[test]
fn selecting_a_reply_turn_does_not_stale_the_inflight_history_ticket() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 51;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-history-selection".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        reply_turns: vec![
            crate::app::panels::ReplyTurn {
                generation: 1,
                ..Default::default()
            },
            crate::app::panels::ReplyTurn {
                generation: 2,
                ..Default::default()
            },
        ],
        reply_selected_turn: Some(1),
        reply_history_loading: true,
        reply_history_ticket: Some(61),
        reply_history_complete: true,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 61,
        connection_epoch: app.rt.restarts(),
        run_id: "run-history-selection".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: true,
        view_generation: 51,
        cursor: None,
        operation: super::RunIoOperation::ReplyHistory,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.select_run_reply_turn(1);
    assert_eq!(app.panels.run_view_generation, 52);
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .unwrap()
            .reply_selected_turn,
        Some(2)
    );
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run_id":"run-history-selection","complete":true,
        "gap":false,"interior_gap":false,"items":[
                {"seq":1,"kind":"turn_ended","source":"reported","data":{"generation":1,"state":"idle","stop_reason":"end_turn","settled":true}},
                {"seq":2,"kind":"turn_ended","source":"reported","data":{"generation":2,"state":"idle","stop_reason":"end_turn","settled":true}}
        ]}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_selected_turn, Some(2));
    assert!(run.reply_history_complete);
    assert!(!run.reply_history_loading);
}

#[test]
fn reopened_reply_history_rejects_completion_from_its_previous_ticket() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_view_generation = 70;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-history-ticket-owner".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        reply_history_loading: true,
        reply_history_ticket: Some(71),
        ..Default::default()
    });
    let connection_epoch = app.rt.restarts();
    let tab = app.tab.clone();
    let pane = app.focused.clone();
    let ticket = |id| super::RunIoTicket {
        id,
        connection_epoch,
        run_id: "run-history-ticket-owner".into(),
        checkout: String::new(),
        tab: tab.clone(),
        pane: pane.clone(),
        activity_view: true,
        view_generation: 70,
        cursor: None,
        operation: super::RunIoOperation::ReplyHistory,
    };
    let history = json!({"run_id":"run-history-ticket-owner","complete":true,
    "gap":false,"interior_gap":false,"items":[
        {"seq":1,"kind":"turn_ended","source":"reported","data":{"generation":1,"state":"idle","stop_reason":"end_turn","settled":true}}
    ]});
    app.panels.run_io_tickets.extend([71, 72]);
    // Reply A was left, and reopening Reply started B with a new owner ticket.
    app.panels
        .run_evidence
        .as_mut()
        .unwrap()
        .reply_history_ticket = Some(72);
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(71),
        result: history.clone(),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_history_ticket, Some(72));
    assert!(run.reply_history_loading);
    assert!(!run.reply_history_complete);

    app.run_io_finished(super::RunIoReply {
        ticket: ticket(72),
        result: history.clone(),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_history_ticket, None);
    assert!(!run.reply_history_loading);
    assert!(run.reply_history_complete);

    // A late failure cannot overwrite B's completed history or loading state.
    app.run_io_finished(super::RunIoReply {
        ticket: ticket(71),
        result: json!({"error":"late failure"}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.reply_history_complete);
    assert!(!run.reply_history_loading);
}
