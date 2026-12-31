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
        let width = (layout.list[2] - 16.0).max(0.0);
        let context_top =
            layout.list[1] - context_height(state.run_evidence.as_ref().unwrap(), width);
        assert!(layout.title[1] + layout.title[3] <= context_top + 0.01);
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
        for expected in ["Timeline", "worker · be636bb347b6"] {
            assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
        }
        for expected in ["Earlier events omitted", "Metadata only", "New activity"] {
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
        "Tasks",
        "lead · run-01234567",
        "Showing 1 of 42 task receipts",
        "t9 · running · delivered · reply unavailable",
    ] {
        assert!(text.contains(&expected), "missing {expected:?}: {text:?}");
    }
    for expected in ["3 older unresolved hidden", "Approvals unavailable"] {
        assert!(
            text.iter().any(|line| line.contains(expected)),
            "missing {expected:?}: {text:?}"
        );
    }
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
    let run = state.run_evidence.as_ref().unwrap();
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    assert_eq!(context_height(run, layout.list[2] - 16.0), 34.0);
    let context_height = context_height(run, layout.list[2] - 16.0);
    assert_eq!(context_height, 34.0);
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [0.0, 0.0, 320.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(),
    );
    let text = texts(&scene);
    assert_eq!(
        text.iter().filter(|line| line.contains("K tasks")).count(),
        1
    );
    assert!(
        text.iter()
            .any(|line| line.contains("T timeline · C changes · V reply"))
    );
    assert!(text.iter().any(|line| line.contains("No Git snapshot")));
    assert!(
        text.iter()
            .any(|line| line.contains("1 repo location recorded"))
    );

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
    let height = context_height(run, layout.list[2] - 16.0);
    assert!(height > 34.0);
    assert_eq!(
        right_hit(
            &layout,
            [layout.list[0] + 12.0, layout.list[1] - height + 4.0],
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
        assert!(layout.back[1] + layout.back[3] <= layout.title[1] + 0.01);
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
