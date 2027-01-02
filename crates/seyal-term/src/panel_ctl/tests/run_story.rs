//! A run's story from the window: the buttons under the Summary, the keys that reach every view
//! without a letter, and the run actions under Details.
use super::*;
use crate::app::panels::{RunEvidence, RunView, panel_layout};
use winit::keyboard::ModifiersState;

fn story_app(run: RunEvidence) -> App {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_evidence = Some(run);
    app.panels.focus = Some(PanelFocus::Right);
    app.panels.keyboard_focus = true;
    app
}

fn live_run() -> RunEvidence {
    RunEvidence {
        run_id: "run-story".into(),
        agent: "api".into(),
        disposition: "live".into(),
        worktrees_known: true,
        worktrees: 1,
        files_touched: Some(2),
        turns: Some(1),
        timeline: vec!["Started".into()],
        task_count: Some(1),
        tasks: vec![crate::app::panels::RunTask {
            id: "t1".into(),
            status: "running".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn click_button(app: &mut App, index: usize) {
    let rect = app.geometry().right_panel.unwrap();
    let layout = panel_layout(rect, &app.panels);
    let summary =
        crate::app::panels::run_now::now_summary(app.panels.run_evidence.as_ref().unwrap(), 0);
    let at = crate::app::panels::button_rects(layout.footer, &summary.buttons)[index];
    app.pointer = (
        f64::from(at[0] + at[2] * 0.5),
        f64::from(at[1] + at[3] * 0.5),
    );
    assert!(app.panel_click_at_pointer());
}

fn view(app: &App) -> RunView {
    app.panels.run_evidence.as_ref().unwrap().view
}

#[test]
fn ask_for_a_change_asks_the_same_agent_through_agent_prompt() {
    let mut app = story_app(live_run());
    app.panels
        .activity
        .agents
        .push(agent_of("api", "run-story"));
    click_button(&mut app, 1);
    assert_eq!(app.pending_action.as_deref(), Some("agent.prompt"));
    assert_eq!(app.param_values.get("agent"), Some(&json!("api")));
}

#[test]
fn ask_for_a_change_says_why_not_once_the_run_has_finished() {
    let mut app = story_app(RunEvidence {
        disposition: "closed".into(),
        ..live_run()
    });
    click_button(&mut app, 1);
    assert_eq!(
        app.pending_action, None,
        "nothing is sent to a finished run"
    );
    assert_eq!(view(&app), RunView::Now);
}

#[test]
fn review_opens_the_runs_changes_by_click_and_by_the_keyboard() {
    let mut app = story_app(live_run());
    click_button(&mut app, 0);
    assert_eq!(view(&app), RunView::Changes);

    let mut app = story_app(live_run());
    // Rows: Changed, Tasks, Activity, Details; then the two buttons.
    let rows =
        crate::app::panels::run_now::now_summary(app.panels.run_evidence.as_ref().unwrap(), 0)
            .rows
            .len();
    for _ in 0..rows {
        assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowDown)));
    }
    assert_eq!(
        app.panels.selected, rows,
        "the first button is reached by Down"
    );
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    assert_eq!(view(&app), RunView::Changes);
}

#[test]
fn a_run_reaches_every_view_with_the_arrow_keys_alone() {
    let mut app = story_app(live_run());
    let mut seen = vec![view(&app)];
    // Summary, Timeline and Tasks take Left and Right; Changes and Reply keep those keys for
    // their own lists, so Alt with them steps the views.
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
    seen.push(view(&app));
    app.modifiers = ModifiersState::ALT;
    for _ in 0..3 {
        assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
        seen.push(view(&app));
    }
    assert_eq!(
        seen,
        [
            RunView::Now,
            RunView::Timeline,
            RunView::Changes,
            RunView::Reply,
            RunView::Tasks
        ]
    );
    for expected in [
        RunView::Reply,
        RunView::Changes,
        RunView::Timeline,
        RunView::Now,
    ] {
        assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowLeft)));
        assert_eq!(view(&app), expected);
    }
    // Escape goes back to the Activity list.
    app.modifiers = ModifiersState::empty();
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Escape)));
    assert!(app.panels.run_evidence.is_none());
}

#[test]
fn the_single_letters_of_release_1_0_0_still_work() {
    let mut app = story_app(live_run());
    for (key, expected) in [
        ("t", RunView::Timeline),
        ("k", RunView::Tasks),
        ("c", RunView::Changes),
        ("v", RunView::Reply),
        ("n", RunView::Now),
    ] {
        assert!(app.panel_key(&WinitKey::Character(key.into())));
        assert_eq!(view(&app), expected, "{key}");
    }
}

#[test]
fn export_pin_and_prune_are_rows_under_details_and_their_keys_still_act() {
    let mut app = story_app(live_run());
    let summary = |app: &App| {
        crate::app::panels::run_now::now_summary(app.panels.run_evidence.as_ref().unwrap(), 0)
    };
    assert!(
        !summary(&app)
            .rows
            .iter()
            .any(|row| matches!(row.kind, crate::app::panels::run_now::NowRowKind::Action(_))),
        "closed Details offer no actions"
    );
    app.panels.run_evidence.as_mut().unwrap().details_open = true;
    let summary = summary(&app);
    let export = summary
        .rows
        .iter()
        .position(|row| row.label == "Export")
        .expect("Export is a row under Details");
    app.panels.selected = export;
    // Enter starts the same export the E key does: the run is busy afterwards, or it answers.
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    assert!(app.panel_key(&WinitKey::Character("e".into())));
}

#[test]
fn a_screen_reader_presses_the_buttons_and_the_run_actions() {
    use accesskit::NodeId;
    let mut app = story_app(live_run());
    app.panels
        .activity
        .agents
        .push(agent_of("api", "run-story"));
    app.panels.run_evidence.as_mut().unwrap().details_open = true;
    let press = |app: &mut App, label: &str| {
        let panels =
            crate::app::panels::accessible_panels(&app.panels, true, &mut app.accessibility_ids);
        let id = panels
            .iter()
            .flat_map(|panel| panel.rows.iter())
            .find(|row| row.1.starts_with(label))
            .unwrap_or_else(|| panic!("no row {label}"))
            .0;
        app.activate_accessible_activity(NodeId::from(id))
    };
    assert!(press(&mut app, "Ask for a Change"));
    assert_eq!(app.pending_action.as_deref(), Some("agent.prompt"));
    assert!(
        press(&mut app, "Export:"),
        "a run action under Details is a real action"
    );
    assert!(press(&mut app, "Review 2 Files"));
    assert_eq!(view(&app), RunView::Changes);
}

fn agent_of(name: &str, run_id: &str) -> crate::app::panels::AgentNode {
    crate::app::panels::AgentNode {
        session: None,
        run_id: Some(run_id.into()),
        owned_tasks: None,
        name: name.into(),
        title: name.into(),
        named: true,
        kind: None,
        depth: 0,
        state_secs: None,
        state_since_ms: None,
        message: None,
        dot: crate::app::agent_ui::Dot::Working,
        has_projection: false,
        projection: None,
        parent: None,
        place: None,
        subagents: vec![],
        unseen: false,
        home: None,
        home_repo: None,
        home_branch: None,
        current_dir: None,
        repos: vec![],
        exited: false,
    }
}

fn notice_text(app: &App) -> String {
    app.notices
        .latest()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

#[test]
fn p17_ask_for_a_change_reaches_the_agent_only_while_this_run_is_its_own() {
    use crate::app::panels::run_now::NowButtonKind;
    // Press: the agent of that name works on another run now.
    let mut app = story_app(live_run());
    app.panels
        .activity
        .agents
        .push(agent_of("api", "run-later"));
    app.press_run_button(NowButtonKind::Ask);
    assert_eq!(app.pending_action, None, "refused, no text field opened");
    assert!(
        notice_text(&app).contains("another run"),
        "{}",
        notice_text(&app)
    );
    // Submit: the run changed between the press and the text being sent.
    let mut app = story_app(live_run());
    app.panels
        .activity
        .agents
        .push(agent_of("api", "run-story"));
    app.press_run_button(NowButtonKind::Ask);
    assert_eq!(app.pending_action.as_deref(), Some("agent.prompt"));
    app.panels.activity.agents[0].run_id = Some("run-later".into());
    app.query = "please add a test".into();
    app.accept_param_field();
    assert_eq!(app.pending_action, None);
    assert!(
        notice_text(&app).contains("another run"),
        "the request was refused: {}",
        notice_text(&app)
    );
}

#[test]
fn p17_a_live_run_keeps_its_title_and_failed_task_through_refresh_and_close() {
    let mut app = story_app(RunEvidence {
        session: "s1".into(),
        ..live_run()
    });
    let refresh = |app: &mut App, row: serde_json::Value| {
        app.refresh_live_run_finished(json!({"run": row, "agent": null, "requests": null}));
        crate::app::panels::run_now::now_summary(app.panels.run_evidence.as_ref().unwrap(), 0)
    };
    let row = |state: &str, disposition: &str, failed: bool| {
        json!({"run_id":"run-story","session":"s1","agent":"api","state":state,
            "disposition":disposition,"task_given":true,"task_failed":failed,"title":"Add refunds"})
    };
    let open = refresh(&mut app, row("working", "live", false));
    assert_eq!(open.pill.words, "Working");
    assert_eq!(open.name, "Add refunds", "the title reaches the open run");
    let failed = refresh(&mut app, row("done", "live", true));
    assert_eq!(
        failed.pill.words, "Failed",
        "live and done, but a task failed"
    );
    let closed = refresh(&mut app, row("done", "closed", true));
    assert_eq!(closed.pill.words, "Failed");
    assert!(app.panels.run_evidence.as_ref().unwrap().task_given);
}

#[test]
fn a_closed_open_run_is_read_again_and_a_pruned_one_leaves_no_word_on_screen() {
    let mut app = story_app(RunEvidence {
        disposition: "closed".into(),
        title: Some("Secret refund plan".into()),
        ..live_run()
    });
    app.panels.activity.runs = vec![crate::app::panels::RunItem {
        run_id: "run-story".into(),
        ..Default::default()
    }];
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.run_updated_event("run-story");
    assert_eq!(
        app.panels.run_update_pending.as_deref(),
        Some("run-story"),
        "a closed run is asked about again"
    );
    app.refresh_live_run_finished(json!({"run":{"error":"not_found","message":"no run"}}));
    assert!(
        app.panels.run_evidence.is_none(),
        "title and replies are dropped"
    );
    assert!(app.panels.activity.runs.is_empty(), "the list row is gone");
}

#[test]
fn a_task_failing_after_its_run_closed_reaches_the_open_header() {
    let mut app = story_app(RunEvidence {
        disposition: "closed".into(),
        session: "s1".into(),
        ..live_run()
    });
    app.refresh_live_run_finished(
        json!({"run":{"run_id":"run-story","session":"s1","agent":"api",
        "state":"done","disposition":"closed","task_given":true,"task_failed":true},
        "agent":null,"requests":null}),
    );
    let summary =
        crate::app::panels::run_now::now_summary(app.panels.run_evidence.as_ref().unwrap(), 0);
    assert_eq!(summary.pill.words, "Failed");
}

#[test]
fn a_finished_run_updated_while_its_detail_is_hidden_is_not_shown_again_from_memory() {
    let mut app = story_app(RunEvidence {
        disposition: "closed".into(),
        title: Some("Secret refund plan".into()),
        ..live_run()
    });
    app.set_panel("activity", false, true);
    app.run_updated_event("run-story");
    assert!(app.panels.run_evidence.is_none());
}

#[test]
fn a_live_run_that_changed_while_hidden_is_read_anew_and_shows_no_old_words() {
    let mut app = story_app(RunEvidence {
        title: Some("Secret refund plan".into()),
        ..live_run()
    });
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().disposition,
        "live"
    );
    app.set_panel("activity", false, true);
    app.run_updated_event("run-story");
    assert!(app.panels.run_evidence.is_none(), "its words are dropped");
    // Erased meanwhile or not: what the panel shows next is read anew.
    app.set_panel("activity", true, true);
    if let Some(run) = app.panels.run_evidence.as_ref() {
        assert_eq!(run.run_id, "run-story");
        assert!(run.title.is_none() && run.details_loading);
    }
    assert!(app.panels.run_reopen.is_none());
}

#[test]
fn a_gap_in_events_reads_an_open_finished_run_again() {
    let mut app = story_app(RunEvidence {
        disposition: "closed".into(),
        ..live_run()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);
    app.apply_events(json!([{"seq": 1, "kind": crate::app::backend::GAP_KIND, "data": {}}]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-story"));
}

#[test]
fn show_changes_for_an_agent_after_a_hidden_run_changed_shows_that_agent_not_the_run() {
    let mut app = story_app(RunEvidence {
        title: Some("Secret refund plan".into()),
        ..live_run()
    });
    app.set_panel("activity", false, true);
    app.run_updated_event("run-story");
    assert!(app.panels.run_evidence.is_none());
    assert_eq!(app.panels.run_reopen.as_deref(), Some("run-story"));
    app.panels
        .activity
        .agents
        .push(agent_of("other", "run-other"));
    app.open_agent_changes("agent:other");
    assert!(app.panels.run_evidence.is_none(), "the old run stays away");
    assert!(app.panels.run_reopen.is_none());
    assert!(matches!(app.panels.mode, RightMode::Changes));
}

#[test]
fn a_focus_or_tab_change_drops_the_run_to_reopen_even_with_no_run_open() {
    let mut app = story_app(live_run());
    app.set_panel("activity", false, true);
    app.run_updated_event("run-story");
    assert_eq!(app.panels.run_reopen.as_deref(), Some("run-story"));
    // Focus moved; the layout update calls this whether or not a run is open.
    app.clear_run_detail_for_context_change();
    assert!(app.panels.run_reopen.is_none());
    app.set_panel("activity", true, true);
    assert!(
        app.panels.run_evidence.is_none(),
        "nothing of the run returns"
    );
}

#[test]
fn leaving_the_run_view_or_opening_another_run_forgets_the_run_to_reopen() {
    let mut app = story_app(live_run());
    app.set_panel("activity", false, true);
    app.run_updated_event("run-story");
    app.close_agent_changes();
    assert!(app.panels.run_reopen.is_none());
    app.panels.run_reopen = Some("run-story".into());
    app.open_run_changes("run-elsewhere");
    assert!(app.panels.run_reopen.is_none());
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .map(|run| run.run_id.as_str()),
        Some("run-elsewhere")
    );
}
