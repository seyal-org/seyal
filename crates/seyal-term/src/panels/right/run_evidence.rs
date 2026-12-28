//! Run-specific views inside the existing Changes surface.

use super::*;

pub(super) fn draw(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    let title = match run.view {
        RunView::Now => "Run now",
        RunView::Timeline => "Run timeline",
        RunView::Changes => "Run changes",
        RunView::Tasks => "Run tasks and approvals",
    };
    let id = run.run_id.chars().take(12).collect::<String>();
    let hint = match run.view {
        RunView::Now => format!("Run {id} · T timeline · C changes · K tasks"),
        RunView::Timeline => format!(
            "Run {id} · T changes{}{}{}",
            if run.timeline_more {
                " · PageDown older"
            } else {
                ""
            },
            if run.timeline_gap {
                " · earlier events omitted"
            } else {
                ""
            },
            if run.timeline_text_available {
                " · retained excerpts"
            } else {
                " · metadata only; no conversation text retained"
            },
        ),
        RunView::Changes => format!("Run {id} · R refresh Git evidence"),
        RunView::Tasks => format!("Run {id} · Enter opens the exact task or pending approval"),
    };
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0,
            layout.title[3],
        ],
        title,
        Some(match run.view {
            RunView::Timeline => run.timeline.len(),
            RunView::Tasks => run.tasks.len() + run.approvals.len(),
            _ => 0,
        }),
        Some(&hint),
        kit::HeaderStyle::Group,
        colors,
    );
    match run.view {
        RunView::Now => draw_now(scene, layout, state, run, colors),
        RunView::Timeline => draw_timeline(scene, layout, state, run, pointer, colors),
        RunView::Tasks => draw_tasks(scene, layout, state, run, colors),
        RunView::Changes => draw_unloaded_changes(scene, layout, run, colors),
    }
}

fn draw_now(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let mut rows = vec![format!(
        "{} · {} · {} · {}",
        plain(&run.run_state, 24),
        plain(&run.disposition, 24),
        plain(&run.source, 24),
        if run.pinned { "pinned" } else { "not pinned" }
    )];
    rows.push(format!(
        "Driver {} · {} turns · {} tools",
        plain(&run.link_kind, 32),
        run.turns,
        run.tools
    ));
    rows.push(if let Some(parent) = &run.parent_run_id {
        format!(
            "Parent {} · root {}",
            parent.chars().take(12).collect::<String>(),
            run.root_run_id.chars().take(12).collect::<String>()
        )
    } else {
        format!(
            "Root {}",
            run.root_run_id.chars().take(12).collect::<String>()
        )
    });
    rows.push(if run.worktrees == 0 {
        "No linked Git worktree".into()
    } else {
        format!(
            "{} linked worktree{} · C opens recorded changes",
            run.worktrees,
            if run.worktrees == 1 { "" } else { "s" }
        )
    });
    if let Some(activity) = &run.reported_activity {
        rows.push(format!("Activity · {activity}"));
    }
    if let Some(wait) = (!run.wait.is_empty()).then(|| plain(&run.wait, 64)) {
        rows.push(format!("Waiting · {wait}"));
    }
    if let Some(attention) = &run.attention {
        rows.push(format!("Needs attention · {}", plain(attention, 80)));
    }
    if let Some(health) = &run.adapter_health {
        rows.push(format!("Adapter health · {health}"));
    }
    if let Some(plan) = &run.reported_plan {
        rows.push(format!("Reported plan · {plan}"));
    }
    if let Some(usage) = &run.usage {
        rows.push(format!("Reported usage · {usage}"));
    }
    if run.subagents.is_empty() {
        rows.push("No native subagents recorded".into());
    } else {
        rows.extend(
            run.subagents
                .iter()
                .map(|agent| format!("Native subagent · {agent}")),
        );
    }
    for approval in &run.approvals {
        rows.push(format!(
            "Pending approval · {} · {} · {} · K to review",
            approval.title, approval.kind, approval.id
        ));
    }
    rows.push(
        "Conversation excerpts appear in Timeline only when retained by Core's text policy.".into(),
    );
    draw_rows(scene, layout, rows, state.first, state.selected, colors);
}

fn draw_timeline(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    pointer: Point,
    colors: ChromeColors,
) {
    if run.timeline.is_empty() {
        empty(
            scene,
            layout,
            if run.timeline_error.is_some() {
                "Timeline unavailable"
            } else {
                "No timeline events"
            },
            run.timeline_error
                .as_deref()
                .unwrap_or("Core retained no events for this run."),
            colors,
        );
        return;
    }
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let shown = run
        .timeline
        .len()
        .saturating_sub(state.first)
        .min(layout.list_rows());
    let mut ring = None;
    for (index, event) in run
        .timeline
        .iter()
        .enumerate()
        .skip(state.first)
        .take(layout.list_rows())
    {
        let rect = [
            layout.list[0],
            layout.list[1] + (index - state.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let selected = keyed && index == state.selected;
        if selected || contains(rect, pointer) {
            row_wash(scene, rect, colors);
        }
        text(
            scene,
            [rect[0] + 8.0, rect[1], rect[2] - 16.0, rect[3]],
            event,
            11.5,
            colors.text,
            TextStyle {
                medium: selected,
                middle: true,
                ..TextStyle::default()
            },
        );
        if selected {
            ring = Some(rect);
        }
    }
    if let Some(rect) = ring {
        kit::row_focus_ring(scene, rect, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        state.first,
        shown,
        run.timeline.len(),
        colors.surface,
        colors,
    );
}

fn draw_tasks(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let mut rows = run
        .tasks
        .iter()
        .map(|task| {
            let mut row = format!(
                "{} · {} · {} · {}",
                task.id, task.status, task.delivery, task.source
            );
            if let Some(child) = &task.child_run_id {
                row.push_str(&format!(
                    " · child run {}",
                    child.chars().take(12).collect::<String>()
                ));
            }
            if let Some(detail) = &task.detail {
                row.push_str(&format!(" · {detail}"));
            }
            row
        })
        .collect::<Vec<_>>();
    rows.extend(run.approvals.iter().map(|approval| {
        format!(
            "Pending approval · {} · {} · {} · Enter reviews",
            approval.title, approval.kind, approval.id
        )
    }));
    if rows.is_empty() {
        let message = run
            .approvals_error
            .as_deref()
            .unwrap_or("Core recorded no task receipts or pending approvals for this run.");
        empty(scene, layout, "No tasks or approvals", message, colors);
    } else {
        draw_rows(scene, layout, rows, state.first, state.selected, colors);
    }
}

fn draw_unloaded_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    empty(
        scene,
        layout,
        if run.details_loading {
            "Loading run details"
        } else if run.worktrees == 0 {
            "No Git evidence"
        } else {
            "Changes not loaded"
        },
        if run.details_loading {
            "Run history and timeline are loading."
        } else if let Some(error) = &run.git_error {
            error
        } else if run.worktrees == 0 {
            "This run has no linked Git worktree. Its history and tasks remain available."
        } else {
            "Press R to refresh this run's recorded Git evidence."
        },
        colors,
    );
}

fn draw_rows(
    scene: &mut UiScene,
    layout: &RightLayout,
    rows: Vec<String>,
    first: usize,
    selected: usize,
    colors: ChromeColors,
) {
    if rows.is_empty() {
        empty(
            scene,
            layout,
            "No run details",
            "Core retained no additional details.",
            colors,
        );
        return;
    }
    let shown = rows.len().saturating_sub(first).min(layout.list_rows());
    for (index, row) in rows.iter().enumerate().skip(first).take(layout.list_rows()) {
        let rect = [
            layout.list[0],
            layout.list[1] + (index - first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let is_selected = index == selected;
        if is_selected {
            row_wash(scene, rect, colors);
        }
        text(
            scene,
            [rect[0] + 8.0, rect[1], rect[2] - 16.0, rect[3]],
            row,
            11.5,
            colors.text,
            TextStyle {
                medium: is_selected,
                middle: true,
                ..TextStyle::default()
            },
        );
        if is_selected {
            kit::row_focus_ring(scene, rect, colors);
        }
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        first,
        shown,
        rows.len(),
        colors.surface,
        colors,
    );
}
