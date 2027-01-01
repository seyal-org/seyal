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

#[test]
fn accessible_run_controls_activate_and_reject_disabled_and_stale_targets() {
    use crate::app::accessibility::{A11Y_RUN_BACK, AccessiblePane};
    use crate::app::panels::{RunApproval, RunEvidence, RunView};
    use accesskit::{Action, Role};

    let mut app = summary_app(RunEvidence {
        run_id: "accessible-run".into(),
        disposition: "live".into(),
        worktrees_known: true,
        turns: Some(1),
        tools: Some(1),
        timeline: vec!["Retained activity".into()],
        approvals: vec![RunApproval {
            id: "approval-1".into(),
            title: "Review request".into(),
            kind: "approval".into(),
        }],
        ..Default::default()
    });
    let screen = std::sync::Arc::new(crate::app::Screen::default());
    let panes = ["first", "second"].map(|id| AccessiblePane {
        id: id.into(),
        screen: screen.clone(),
        header: [0.0, 0.0, 120.0, 28.0],
        pop_out: Some(false),
        zoomed: false,
        title: "Shell".into(),
        tab: "Terminal".into(),
        process_description: None,
        pager: None,
        place_menu: false,
    });
    let tree = |app: &mut App| {
        let mut ids = std::mem::take(&mut app.accessibility_ids);
        let tree = app.accessible_tree(&mut ids, &panes, &app.geometry());
        app.accessibility_ids = ids;
        tree
    };
    let find = |tree: &accesskit::TreeUpdate, name: &str| {
        tree.nodes
            .iter()
            .find(|(_, node)| node.label().is_some_and(|label| label.starts_with(name)))
            .map(|(id, node)| {
                (
                    *id,
                    node.role(),
                    node.supports_action(Action::Click),
                    node.is_disabled(),
                )
            })
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let assert_unique = |tree: &accesskit::TreeUpdate| {
        let ids = tree
            .nodes
            .iter()
            .map(|(id, _)| id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), tree.nodes.len());
    };
    let summary = tree(&mut app);
    assert_eq!(
        summary
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Pane)
            .count(),
        2
    );
    assert_unique(&summary);
    assert_eq!(find(&summary, "Summary, current view").1, Role::Tab);
    assert!(!find(&summary, "Summary, current view").2);
    let disabled = find(&summary, "Changes, nothing recorded");
    assert_eq!(
        (disabled.1, disabled.2, disabled.3),
        (Role::Tab, false, true)
    );
    assert!(!app.activate_accessible_activity(disabled.0));
    assert!(!find(&summary, "Activity:").2);
    let details = find(&summary, "Details, collapsed");
    assert_eq!((details.1, details.2), (Role::Button, true));
    assert!(app.activate_accessible_activity(details.0));
    assert!(app.panels.run_evidence.as_ref().unwrap().details_open);

    let needs = find(&summary, "Needs you:");
    assert!(needs.2 && app.activate_accessible_activity(needs.0));
    assert_eq!(
        app.panels.run_evidence.as_ref().unwrap().view,
        RunView::Tasks
    );
    assert!(!app.activate_accessible_activity(details.0));

    let run = app.panels.run_evidence.as_mut().unwrap();
    run.view = RunView::Changes;
    run.git_loaded = true;
    let changes = tree(&mut app);
    assert_eq!(find(&changes, "Back to Activity").0, A11Y_RUN_BACK);
    let link = find(&changes, "Summary");
    assert_eq!((link.1, link.2), (Role::Tab, true));
    assert!(app.activate_accessible_activity(link.0));
    assert_eq!(app.panels.run_evidence.as_ref().unwrap().view, RunView::Now);
    assert!(!app.activate_accessible_activity(link.0));

    let run = app.panels.run_evidence.as_mut().unwrap();
    run.view = RunView::Reply;
    run.reply_text = Some("recorded line\n".repeat(4500));
    let reply = tree(&mut app);
    assert!(reply.nodes.len() > 4096);
    assert_unique(&reply);
}
