use super::*;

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
        crate::app::panels::accessible_panels(&app.panels, true, &mut app.accessibility_ids);
    assert!(
        spoken
            .iter()
            .flat_map(|node| node.rows.iter())
            .any(|(_, text, _)| text == &label),
        "{:?}",
        spoken.iter().map(|node| &node.label).collect::<Vec<_>>()
    );
}
