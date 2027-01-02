use super::*;

fn colors() -> ChromeColors {
    crate::app::appearance::Appearance::default().colors(true, false)
}

fn texts(scene: &UiScene) -> Vec<&str> {
    scene
        .texts()
        .iter()
        .map(|text| text.text.as_str())
        .collect()
}

#[test]
fn timeline_context_and_critical_notes_have_reserved_nonselectable_geometry() {
    for rect in [
        [0.0, 0.0, 320.0, 560.0],
        [0.0, 0.0, 240.0, 480.0],
        [0.0, 0.0, 640.0, 1120.0],
    ] {
        let mut state = PanelsState::new();
        state.run_evidence = Some(RunEvidence {
            view: RunView::Timeline,
            run_id: "be636bb347b6e0123456".into(),
            agent: "worker".into(),
            timeline: vec!["#17 · state · observed".into()],
            timeline_gap: true,
            timeline_text_available: false,
            timeline_new_activity: true,
            ..Default::default()
        });
        let layout = panel_layout(rect, &state);
        let context_top = layout.context[1];
        assert!(layout.context[3] > 0.0);
        assert!(layout.title[1] + layout.title[3] <= context_top + 0.01);
        assert!(layout.context[1] + layout.context[3] <= layout.list[1] + 0.01);
        assert_eq!(
            right_hit(&layout, [layout.list[0] + 4.0, context_top + 4.0], true),
            None,
            "context notes must not become fake selectable rows"
        );
        assert_eq!(
            right_hit(&layout, [layout.list[0] + 4.0, layout.list[1] + 4.0], true),
            Some(RightHit::Row(0))
        );
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors());
        let text = texts(&scene);
        for expected in ["Timeline", "worker"] {
            assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
        }
        assert!(
            !text.iter().any(|line| line.contains("be636bb347b6")),
            "ids stay under Details: {text:?}"
        );
        for expected in ["Earlier events omitted", "New activity"] {
            assert!(
                text.iter().any(|line| line.contains(expected)),
                "missing {expected:?}: {text:?}"
            );
        }
        assert!(!text.contains(&"PgDn more"));
    }
}

#[test]
fn task_view_keeps_omission_and_approval_failures_visible_beside_rows() {
    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        view: RunView::Tasks,
        run_id: "run-0123456789abcdef".into(),
        agent: "lead".into(),
        tasks: vec![RunTask {
            id: "t9".into(),
            status: "running".into(),
            delivery: "delivered".into(),
            source: "unavailable".into(),
            ..Default::default()
        }],
        task_count: Some(42),
        tasks_truncated: true,
        unresolved_tasks_omitted: 3,
        approvals_error: Some("unavailable".into()),
        ..Default::default()
    });
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    let text = texts(&scene);
    for expected in [
        "Tasks 4",
        "42 tasks \u{b7} 4 open",
        "Showing 1 of 42 task receipts",
        "Task, running, delivered, its reply is not available",
    ] {
        assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
    }
    for expected in ["3 older unresolved hidden", "Approvals unavailable"] {
        assert!(
            text.iter().any(|line| line.contains(expected)),
            "missing {expected:?}: {text:?}"
        );
    }
    assert!(
        !text
            .iter()
            .any(|line| line.contains("run-01234567") || line.starts_with("t9")),
        "ids and receipt words stay out of the list: {text:?}"
    );
}

#[test]
fn short_context_only_reserves_lines_it_draws_and_shortens_no_git_copy() {
    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        view: RunView::Now,
        run_id: "run-0123456789abcdef".into(),
        agent: "lead".into(),
        worktrees_known: true,
        repo_count: Some(1),
        ..Default::default()
    });
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    assert!(
        layout.context[3] > 0.0,
        "the plain sentence reserves its lines"
    );
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    let text = texts(&scene);
    for expected in [
        "Summary",
        "Timeline",
        "Changes",
        "Reply",
        "Tasks",
        "Details",
        "Ids and times for a bug report",
    ] {
        assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
    }
    assert!(
        !text.iter().any(|line| line.contains("T timeline")),
        "the grey key hint is replaced by the segment row: {text:?}"
    );
    assert!(
        !text.iter().any(|line| line.contains("E export")),
        "the key list leaves the first view; the keys still work: {text:?}"
    );
    // Low-level lines live behind Details.
    assert!(text.join(" ").contains("nothing more to show"));
    assert!(!text.iter().any(|line| line.contains("No Git snapshot")));
    assert!(!text.iter().any(|line| line.contains("repo location")));

    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        view: RunView::Changes,
        worktrees_known: true,
        ..Default::default()
    });
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    let text = texts(&scene);
    assert!(
        text.iter()
            .any(|line| { line.contains("History remains.") }),
        "{text:?}"
    );
}

#[test]
fn expanded_receipt_uses_shared_nonselectable_context_geometry() {
    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        view: RunView::Tasks,
        run_id: "run-parent".into(),
        expanded_task_id: Some("t5".into()),
        tasks: vec![RunTask {
            id: "t5".into(),
            kind: "delegate".into(),
            status: "done".into(),
            state_id: "done".into(),
            state_word: "Done".into(),
            delivery: "delivered".into(),
            source: "result".into(),
            verified: Some(false),
            inferred_source: Some("screen".into()),
            submission_generation: Some(3),
            thread: Some("thread-5".into()),
            run_id: Some("run-child".into()),
        }],
        ..Default::default()
    });
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    let run = state.run_evidence.as_ref().unwrap();
    let _ = run;
    assert!(layout.context[3] > 34.0);
    assert_eq!(
        right_hit(
            &layout,
            [layout.list[0] + 12.0, layout.context[1] + 4.0],
            true
        ),
        None
    );
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    let text = texts(&scene);
    let joined = text.join(" ");
    for expected in [
        "verified false",
        "inferred source screen",
        "submission generation 3",
        "thread-5",
        "worker run run-child",
    ] {
        assert!(joined.contains(expected), "missing {expected}: {text:?}");
    }
}

#[test]
fn run_detail_views_have_a_clickable_back_row_above_the_title() {
    for (view, git_loaded) in [
        (RunView::Now, false),
        (RunView::Tasks, false),
        (RunView::Timeline, false),
        (RunView::Reply, false),
        (RunView::Changes, false),
        (RunView::Changes, true),
    ] {
        let mut state = PanelsState::new();
        state.run_evidence = Some(RunEvidence {
            view,
            git_loaded,
            run_id: "run-back".into(),
            agent: "worker".into(),
            ..Default::default()
        });
        let rect = [0.0, 0.0, 320.0, 560.0];
        if git_loaded {
            state.changes.files.push(ChangedFile {
                path: "src/lib.rs".into(),
                status: 'M',
            });
        }
        let layout = panel_layout(rect, &state);
        if git_loaded {
            assert_eq!(layout.mode, RightMode::Changes);
            assert!(layout.list[3] > 0.0 && layout.body[3] > 0.0);
            assert!(layout.list[1] + layout.list[3] <= layout.body[1]);
            assert!(layout.body[1] + layout.body[3] <= layout.list_bottom + 0.01);
        }
        assert!(layout.back[3] > 0.0, "{view:?}: back row has height");
        assert!(layout.back[1] + layout.back[3] <= layout.segments[1] + 0.01);
        assert!(layout.segments[1] + layout.segments[3] <= layout.title[1] + 0.01);
        assert!(layout.title[1] + layout.title[3] <= layout.list[1] + 0.01);
        assert_eq!(
            right_hit(&layout, [layout.back[0] + 4.0, layout.back[1] + 4.0], true),
            Some(RightHit::Back)
        );
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors());
        assert!(
            texts(&scene).contains(&"\u{2039} Back to Activity"),
            "{view:?}: {:?}",
            texts(&scene)
        );
    }
    // The plain Activity list has no back row.
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    assert_eq!(layout.back[3], 0.0);
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    assert!(!texts(&scene).iter().any(|t| t.contains("Back to Activity")));
}

#[test]
fn every_run_view_shows_the_segment_row_with_the_current_view_hit_testable() {
    let order = [
        RunView::Now,
        RunView::Timeline,
        RunView::Changes,
        RunView::Reply,
        RunView::Tasks,
    ];
    for view in order {
        let mut state = PanelsState::new();
        state.run_evidence = Some(RunEvidence {
            view,
            git_loaded: view == RunView::Changes,
            worktrees_known: true,
            worktrees: 1,
            run_id: "run-seg".into(),
            ..Default::default()
        });
        let rect = [0.0, 0.0, 320.0, 560.0];
        let layout = panel_layout(rect, &state);
        assert!(layout.segments[3] > 0.0, "{view:?}");
        for (index, expected) in order.iter().enumerate() {
            let point = [
                layout.segments[0] + layout.segments[2] * (index as f32 + 0.5) / 5.0,
                layout.segments[1] + layout.segments[3] * 0.5,
            ];
            assert_eq!(
                right_hit(&layout, point, true),
                Some(RightHit::RunSegment(index)),
                "{view:?} segment {expected:?}"
            );
        }
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors());
        let text = texts(&scene);
        for label in ["Summary", "Timeline", "Changes", "Reply", "Tasks"] {
            assert!(text.contains(&label), "{view:?}: {label} in {text:?}");
        }
    }
}

#[test]
fn needs_you_card_is_clickable_and_sits_above_the_rows() {
    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        run_id: "run-card".into(),
        agent: "deploy".into(),
        run_state: "blocked".into(),
        disposition: "live".into(),
        approvals: vec![RunApproval {
            id: "a1".into(),
            title: "Allow deploy to eu-west-2?".into(),
            kind: "approval".into(),
        }],
        ..Default::default()
    });
    let rect = [0.0, 0.0, 320.0, 560.0];
    let layout = panel_layout(rect, &state);
    assert!(layout.card[3] > 0.0);
    assert!(layout.card[1] + layout.card[3] <= layout.list[1]);
    assert_eq!(
        right_hit(
            &layout,
            [layout.card[0] + 20.0, layout.card[1] + 10.0],
            true
        ),
        Some(RightHit::NeedsCard)
    );
    let mut scene = UiScene::default();
    draw_right(&mut scene, rect, &state, [0.0, 0.0], colors());
    let text = texts(&scene);
    for expected in [
        "deploy",
        "Needs you",
        "Needs you",
        "Press K to review",
        "Allow deploy to eu-west-2?",
        "Tasks 1",
    ] {
        assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
    }
    // No card without something pending.
    let mut calm = PanelsState::new();
    calm.run_evidence = Some(RunEvidence {
        run_id: "run-calm".into(),
        ..Default::default()
    });
    assert_eq!(panel_layout(rect, &calm).card[3], 0.0);
}

#[test]
fn summary_rows_keep_the_uniform_row_geometry_for_hit_testing() {
    let mut state = PanelsState::new();
    state.run_evidence = Some(RunEvidence {
        run_id: "run-rows".into(),
        task_count: Some(2),
        details_open: true,
        ..Default::default()
    });
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    for row in 0..3 {
        assert_eq!(
            right_hit(
                &layout,
                [
                    layout.list[0] + 6.0,
                    layout.list[1] + row as f32 * LIST_ROW + 3.0
                ],
                true
            ),
            Some(RightHit::Row(row))
        );
    }
    let rows = state.changes_rows();
    assert!(rows > 3, "Details open lists the low-level lines: {rows}");
}
