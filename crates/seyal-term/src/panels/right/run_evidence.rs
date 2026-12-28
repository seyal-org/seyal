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
        RunView::Now if !run.agent.is_empty() => format!("Now · {}", plain(&run.agent, 20)),
        RunView::Now => "Run now".into(),
        RunView::Timeline => "Run timeline".into(),
        RunView::Reply => "Run reply".into(),
        RunView::Changes => "Run changes".into(),
        RunView::Tasks => "Run tasks and approvals".into(),
    };
    let id = run.run_id.chars().take(12).collect::<String>();
    let hint = match run.view {
        RunView::Now => format!("#{id} · V reply · T timeline · K tasks"),
        RunView::Reply => format!("Run {id} · V now"),
        RunView::Timeline => format!(
            "Run {id} · T changes · V reply{}{}{}{}",
            if run.timeline_more {
                " · PageDown more"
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
            if run.timeline_new_activity {
                " · new activity"
            } else {
                ""
            },
        ),
        RunView::Changes => format!("Run {id} · R refresh · V reply"),
        RunView::Tasks => format!(
            "Run {id} · Enter opens exact task or approval · V reply{}",
            if run.tasks_truncated {
                if run.unresolved_tasks_included > 0 {
                    format!(
                        " · newest 8 + {} unresolved{}",
                        run.unresolved_tasks_included,
                        if run.unresolved_tasks_omitted > 0 {
                            format!(
                                " · {} older unresolved hidden",
                                run.unresolved_tasks_omitted
                            )
                        } else {
                            String::new()
                        }
                    )
                } else {
                    format!(
                        " · newest {} of {} task receipts",
                        run.tasks.len(),
                        run.task_count.unwrap_or(run.tasks.len())
                    )
                }
            } else {
                String::new()
            }
        ),
    };
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0,
            layout.title[3],
        ],
        &title,
        match run.view {
            RunView::Timeline => Some(run.timeline.len()),
            RunView::Tasks => Some(run.task_count.unwrap_or(run.tasks.len()) + run.approvals.len()),
            _ => None,
        },
        Some(&hint),
        kit::HeaderStyle::Group,
        colors,
    );
    match run.view {
        RunView::Now => draw_now(scene, layout, state, run, colors),
        RunView::Timeline => draw_timeline(scene, layout, state, run, pointer, colors),
        RunView::Reply => draw_reply(scene, layout, state, run, colors),
        RunView::Tasks => draw_tasks(scene, layout, state, run, colors),
        RunView::Changes => draw_unloaded_changes(scene, layout, run, colors),
    }
}

fn draw_reply(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let mut rows = vec![if run.reply_loading {
        "Loading qualified reply…".into()
    } else {
        format!(
            "{}{}{}",
            run.reply_availability,
            run.reply_source
                .as_ref()
                .map(|source| format!(" · {source}"))
                .unwrap_or_default(),
            run.reply_provenance
                .as_ref()
                .map(|provenance| format!(" · {provenance}"))
                .unwrap_or_default()
        )
    }];
    let prompt = run
        .reply_generation
        .and_then(|generation| {
            run.prompt_excerpts
                .iter()
                .find(|(candidate, _)| *candidate == generation)
                .map(|(_, text)| (generation, text))
        })
        .map(|(generation, text)| format!("Prompt · turn {generation} · {}", plain(text, 320)))
        .unwrap_or_else(|| "Prompt excerpt unavailable in the loaded retained events".into());
    rows.push(prompt);
    if let Some(error) = &run.reply_error {
        rows.push(format!("Unavailable · {}", plain(error, 160)));
    }
    if let Some(text) = &run.reply_text {
        rows.extend(text.lines().take(64).map(|line| plain(line, 320)));
    } else if !run.reply_loading && run.reply_error.is_none() {
        rows.push("Core retained no qualified reply text for this run.".into());
    }
    rows.push("Reply text is untrusted input; it cannot change workspace state.".into());
    draw_rows(scene, layout, rows, state.first, state.selected, colors);
}

fn draw_now(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let mut state_parts = vec![
        known(&run.run_state).then(|| plain(&run.run_state, 24)),
        known(&run.disposition).then(|| plain(&run.disposition, 24)),
        known(&run.source).then(|| plain(&run.source, 24)),
        (run.pinned_known && run.pinned).then(|| "pinned".into()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if state_parts.is_empty() {
        state_parts.push("Run state not recorded".into());
    }
    let mut rows = vec![state_parts.join(" · ")];
    if let Some(age) = run.state_since_ms.map(elapsed_label) {
        rows.push(format!("In this state for {age}"));
    }
    if let Some(age) = run.last_activity_ms.map(elapsed_label) {
        rows.push(format!("Last activity {age} ago"));
    }
    if run.stalled == Some(true) {
        rows.push("Stalled · no recent progress recorded".into());
    }
    let mut run_stats = Vec::new();
    if let Some(driver) = &run.driver
        && !driver.eq_ignore_ascii_case("unknown")
    {
        run_stats.push(format!("Driver {}", plain(driver, 24)));
    }
    if let Some(turns) = run.turns {
        run_stats.push(format!("{turns} turn{}", if turns == 1 { "" } else { "s" }));
    }
    if let Some(tools) = run.tools {
        run_stats.push(format!("{tools} tool{}", if tools == 1 { "" } else { "s" }));
    }
    if !run_stats.is_empty() {
        rows.push(run_stats.join(" · "));
    }
    if let Some(parent) = run
        .parent_run_id
        .as_ref()
        .filter(|parent| !parent.is_empty())
    {
        rows.push(format!(
            "Parent {} · root {}",
            parent.chars().take(12).collect::<String>(),
            run.root_run_id.chars().take(12).collect::<String>()
        ));
    } else if !run.root_run_id.is_empty() {
        rows.push(format!(
            "Root {}",
            run.root_run_id.chars().take(12).collect::<String>()
        ));
    }
    if run.worktrees_known {
        if run.worktrees == 0 {
            rows.push("Git evidence not recorded".into());
        } else {
            let path = std::path::Path::new(&run.path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            rows.push(format!(
                "Worktree {}/{}{}",
                run.worktree + 1,
                run.worktrees,
                if path.is_empty() {
                    String::new()
                } else {
                    format!(" · {path}")
                }
            ));
            rows.push(if run.link_kind.is_empty() {
                "Git evidence recorded".into()
            } else {
                format!("Git evidence recorded · link {}", plain(&run.link_kind, 20))
            });
        }
    }
    if let Some(home) = &run.home_path {
        let name = std::path::Path::new(home)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(home);
        rows.push(format!("Run home · {name}"));
    }
    if let Some(count) = run.repo_count {
        rows.push(format!(
            "{} repo{} recorded",
            count,
            if count == 1 { "" } else { "s" }
        ));
    }
    if let Some(count) = run.task_count {
        let status = run
            .tasks
            .iter()
            .find(|task| known(&task.status))
            .map(|task| format!(" · recent status {}", plain(&task.status, 20)))
            .unwrap_or_default();
        rows.push(format!(
            "{count} task receipt{} recorded{status}",
            if count == 1 { "" } else { "s" }
        ));
    }
    if !run.known_files.is_empty() {
        let names = run
            .known_files
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(format!(
            "Known files · {}{}",
            names,
            if run.known_files.len() > 3 {
                " · more"
            } else {
                ""
            }
        ));
    }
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

fn elapsed_label(since_ms: u64) -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        });
    let seconds = now_ms.saturating_sub(since_ms) / 1_000;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3_600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3_600)
    } else {
        format!("{}d", seconds / 86_400)
    }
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
        .map(|task| task_label(task, &run.run_id))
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

fn task_label(task: &RunTask, selected_run_id: &str) -> String {
    let mut parts = vec![plain(&task.id, 24)];
    for value in [&task.status, &task.delivery, &task.source] {
        if known(value) {
            parts.push(plain(value, 18));
        }
    }
    if let Some(child) = task
        .child_run_id
        .as_deref()
        .filter(|child| !child.is_empty() && *child != selected_run_id)
    {
        parts.push(format!("run {}", child.chars().take(8).collect::<String>()));
    }
    parts.join(" · ")
}

fn known(value: &str) -> bool {
    !value.is_empty() && !value.eq_ignore_ascii_case("unknown")
}

fn draw_unloaded_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    run: &RunEvidence,
    colors: ChromeColors,
) {
    let title = if run.details_loading {
        "Loading run details"
    } else if run.worktrees_known && run.worktrees == 0 {
        "No recorded Git evidence"
    } else if !run.worktrees_known {
        "Git evidence unavailable"
    } else {
        "Changes not loaded"
    };
    let message = if run.details_loading {
        "Run history and timeline are loading.".to_owned()
    } else if let Some(error) = &run.git_error {
        error.clone()
    } else if run.worktrees_known && run.worktrees == 0 {
        if let Some(home) = &run.home_path {
            format!(
                "Core recorded a working location at {} but has no Git evidence for this run. History and tasks remain available.",
                plain(
                    std::path::Path::new(home)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(home),
                    48
                )
            )
        } else {
            "Core has no Git evidence for this run. History and tasks remain available.".into()
        }
    } else if !run.worktrees_known {
        "Core did not return Git evidence metadata. History and tasks remain available.".into()
    } else {
        "Press R to refresh this run's recorded Git evidence.".into()
    };
    empty(scene, layout, title, &message, colors);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_task_label_keeps_known_fields_and_omits_its_own_run_lineage() {
        let task = RunTask {
            id: "t5".into(),
            status: "done".into(),
            delivery: "delivered".into(),
            source: "hook".into(),
            child_run_id: Some("run-current".into()),
            detail: Some("private prompt is excluded".into()),
        };
        assert_eq!(
            task_label(&task, "run-current"),
            "t5 · done · delivered · hook"
        );
        assert_eq!(
            task_label(
                &RunTask {
                    child_run_id: Some("run-other".into()),
                    ..task
                },
                "run-current"
            ),
            "t5 · done · delivered · hook · run run-othe"
        );
    }
}
