use super::*;

fn summary_app(run: crate::app::panels::RunEvidence) -> App {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.run_evidence = Some(run);
    app.panels.focus = Some(PanelFocus::Right);
    app
}

fn click_summary(app: &mut App, at: impl Fn(&crate::app::panels::RightLayout) -> [f32; 2]) {
    let rect = app.geometry().right_panel.unwrap();
    let layout = crate::app::panels::panel_layout(rect, &app.panels);
    let point = at(&layout);
    app.pointer = (f64::from(point[0]), f64::from(point[1]));
    assert!(app.panel_click_at_pointer());
}

fn segment_center(layout: &crate::app::panels::RightLayout, index: usize) -> [f32; 2] {
    [
        layout.segments[0] + layout.segments[2] * (index as f32 + 0.5) / 5.0,
        layout.segments[1] + layout.segments[3] * 0.5,
    ]
}

#[test]
fn summary_segments_switch_views_by_click_and_skip_disabled_ones() {
    use crate::app::panels::RunView;
    let run = crate::app::panels::RunEvidence {
        run_id: "run-seg".into(),
        worktrees_known: true,
        worktrees: 0,
        timeline: vec!["#1 \u{b7} state".into()],
        task_count: Some(2),
        tasks: vec![crate::app::panels::RunTask {
            id: "t1".into(),
            status: "running".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut app = summary_app(run);
    // Changes (index 2) has no Git evidence: the click is ignored.
    click_summary(&mut app, |layout| segment_center(layout, 2));
    assert_eq!(app.panels.run_evidence.as_ref().unwrap().view, RunView::Now);
    click_summary(&mut app, |layout| segment_center(layout, 1));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Timeline
    );
    // Right steps past the disabled Changes and Reply segments to Tasks.
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Tasks
    );
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowLeft)));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Timeline
    );
    // The letter keys keep working, including onto a disabled segment.
    assert!(app.panel_key(&WinitKey::Character("c".into())));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Changes
    );
    assert!(app.panel_key(&WinitKey::Character("n".into())));
    assert_eq!(app.panels.run_evidence.as_ref().unwrap().view, RunView::Now);
}

#[test]
fn summary_linked_rows_and_details_open_on_enter_and_click() {
    use crate::app::panels::RunView;
    let run = crate::app::panels::RunEvidence {
        run_id: "run-rows".into(),
        task_count: Some(3),
        tasks: vec![crate::app::panels::RunTask {
            id: "t1".into(),
            status: "running".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut app = summary_app(run);
    // Rows: Tasks, Details.
    assert_eq!(app.panels.changes_rows(), 2);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowDown)));
    assert_eq!(app.panels.selected, 1);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.details_open, "Enter on Details opens it");
    assert_eq!(run.view, RunView::Now);
    assert!(app.panels.changes_rows() > 2);
    // A click on the same row closes it again; selection stays valid.
    click_summary(&mut app, |layout| {
        [
            layout.list[0] + 20.0,
            layout.list[1] + 1.5 * crate::app::panels::LIST_ROW,
        ]
    });
    assert!(!app.panels.run_evidence.as_ref().unwrap().details_open);
    assert_eq!(app.panels.changes_rows(), 2);
    // Enter on the linked Tasks row opens the Tasks view.
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowUp)));
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Tasks
    );
}

#[test]
fn needs_you_card_click_opens_tasks_and_reply_keys_keep_their_meaning() {
    use crate::app::panels::RunView;
    let mut run = crate::app::panels::RunEvidence {
        run_id: "run-card".into(),
        run_state: "blocked".into(),
        disposition: "live".into(),
        approvals: vec![crate::app::panels::RunApproval {
            id: "a1".into(),
            title: "Allow it?".into(),
            kind: "approval".into(),
        }],
        ..Default::default()
    };
    run.view = RunView::Now;
    let mut app = summary_app(run);
    click_summary(&mut app, |layout| {
        [layout.card[0] + 20.0, layout.card[1] + 10.0]
    });
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Tasks
    );
    // In Reply, Left and Right still step turns and never leave the view.
    app.panels.run_evidence.as_mut().unwrap().view = RunView::Reply;
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Reply
    );
}

#[test]
fn needs_you_card_does_nothing_without_a_review_hint() {
    use crate::app::panels::RunView;
    // Blocked, but nothing in the run lists what to review.
    let run = crate::app::panels::RunEvidence {
        run_id: "run-nohint".into(),
        run_state: "blocked".into(),
        disposition: "live".into(),
        view: RunView::Now,
        ..Default::default()
    };
    let mut app = summary_app(run);
    click_summary(&mut app, |layout| {
        [layout.card[0] + 20.0, layout.card[1] + 10.0]
    });
    assert_eq!(app.panels.run_evidence.as_ref().unwrap().view, RunView::Now);
}

#[test]
fn summary_accessibility_label_carries_the_run_id_once() {
    let run = crate::app::panels::RunEvidence {
        run_id: "run-0123456789abcdef".into(),
        agent: "deploy".into(),
        run_state: "working".into(),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Now,
        ..Default::default()
    };
    let app = summary_app(run);
    let panels = crate::app::panels::accessible_panels(&app.panels, true, &mut Default::default());
    let label = panels
        .iter()
        .flat_map(|panel| panel.rows.iter().map(|row| row.1.clone()))
        .find(|text| text.contains("State:"))
        .expect("summary row");
    assert!(label.contains("run-01234567"), "{label}");
    assert!(!label.contains("run run-"), "{label}");
}
