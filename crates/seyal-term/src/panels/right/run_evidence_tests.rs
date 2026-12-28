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
        let context_top = layout.list[1] - context_height(state.run_evidence.as_ref().unwrap());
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
    assert_eq!(context_height(run), 30.0);
    let layout = panel_layout([0.0, 0.0, 320.0, 560.0], &state);
    let context_top = layout.list[1] - context_height(run);
    assert_eq!(layout.list[1] - context_top, 30.0);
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
