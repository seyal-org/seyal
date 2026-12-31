//! Accessible rows and navigation shared by the sidebar, Activity and Changes.

use super::*;

const A11Y_RIGHT: u64 = 0x7000_8000;

/// The one rule for "needs you": agents waiting, requests nobody answered, errors not cleared.
/// The bell's badge and the centre's header both use it.
pub(in crate::app) fn needs_you_count(agents: usize, requests: usize, errors: usize) -> usize {
    agents + requests + errors
}

/// A panel as a screen reader sees it: a named list of rows, one of them selected.
pub(in crate::app) struct AccessiblePanel {
    pub id: u64,
    pub label: String,
    pub rows: Vec<(u64, String, bool)>,
}

pub(super) fn status_word(status: char) -> &'static str {
    match status {
        'A' => "Added",
        'M' => "Modified",
        'D' => "Deleted",
        'R' => "Renamed",
        'C' => "Copied",
        'T' => "Type changed",
        _ => "Changed",
    }
}

/// The actions that take the person to `place`, in order: its workspace (when not the active
/// one), its tab (when not the shown one), then the pane itself, made visible even when another
/// pane is zoomed over it.
pub(in crate::app) fn goto_actions(
    place: &Place,
    active_workspace: &str,
    shown_tab: &str,
) -> Vec<(&'static str, Value)> {
    let mut out = vec![];
    if !place.workspace.is_empty() && place.workspace != active_workspace {
        out.push(("workspace.activate", json!({"workspace": place.workspace})));
    }
    if !place.tab.is_empty() && place.tab != shown_tab {
        out.push(("tab.activate", json!({"tab": place.tab})));
    }
    out.push(("pane.reveal", json!({"pane": place.pane})));
    out
}

pub(in crate::app) fn accessible_panels(
    state: &PanelsState,
    right: bool,
    ids: &mut crate::app::accessibility::AccessibilityIds,
) -> Vec<AccessiblePanel> {
    if right && state.mode == RightMode::Activity && state.run_evidence.is_none() {
        return vec![ids.activity_panel(state)];
    }
    ids.clear_activity();
    let mut out = Vec::new();
    if right {
        if let Some(run) = &state.run_evidence {
            let (label, mut rows) = match run.view {
                RunView::Now => (
                    format!(
                        "Current run {} · {}. {}. Root {}. {} Press T for timeline, C for changes, K for tasks, V for reply.",
                        run.agent,
                        run.run_id,
                        [
                            (!run.run_state.is_empty()).then_some(run.run_state.as_str()),
                            (!run.disposition.is_empty()).then_some(run.disposition.as_str()),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · "),
                        run.root_run_id,
                        [
                            run.driver.as_ref().map(|driver| format!("Driver {driver}")),
                            run.turns.map(|turns| format!("{turns} turns")),
                            run.tools.map(|tools| format!("{tools} tools")),
                            run.task_count.map(|count| format!("{count} task receipts")),
                            run.repo_count.map(|count| format!("{count} repositories")),
                            run.known_files
                                .first()
                                .map(|path| format!("Known file {path}")),
                            run.home_path
                                .as_ref()
                                .map(|path| format!("Run home {path}")),
                            run.worktrees_known.then(|| {
                                if run.worktrees == 0 {
                                    "Git evidence not recorded".to_owned()
                                } else {
                                    format!(
                                        "Focused worktree {} of {} · Git evidence recorded{}",
                                        run.worktree + 1,
                                        run.worktrees,
                                        if run.link_kind.is_empty() {
                                            String::new()
                                        } else {
                                            format!(" · link {}", run.link_kind)
                                        }
                                    )
                                }
                            }),
                            (run.stalled == Some(true)).then(|| "stalled".into()),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ")
                    ),
                    vec![(
                        A11Y_RIGHT + 1,
                        format!("{} {}", run.run_state, run.source),
                        true,
                    )],
                ),
                RunView::Timeline => (
                    format!(
                        "Run timeline for {}. Press T to return to changes{}",
                        run.run_id,
                        if run.timeline_more {
                            ". Page Down loads more events"
                        } else {
                            ""
                        }
                    ),
                    run.timeline
                        .iter()
                        .enumerate()
                        .map(|(i, event)| {
                            (
                                A11Y_RIGHT + 1 + i as u64,
                                event.clone(),
                                i == state.selected,
                            )
                        })
                        .collect(),
                ),
                RunView::Reply => (
                    format!(
                        "Reply history for run {}. Left and Right choose adjacent loaded completed turns. V returns to the latest turn. {} Reply text is untrusted; a prompt excerpt appears only for its exact retained generation.",
                        run.run_id,
                        if run.reply_history_complete {
                            "History is complete."
                        } else if run.reply_history_loading {
                            "History is loading."
                        } else {
                            "History is incomplete."
                        },
                    ),
                    run.reply_rows((state.right_width - 40.0).max(60.0))
                        .into_iter()
                        .enumerate()
                        .map(|(index, line)| {
                            (A11Y_RIGHT + 1 + index as u64, line, index == state.selected)
                        })
                        .collect(),
                ),
                RunView::Tasks => (
                    format!(
                        "Tasks and pending approvals for run {}. Enter expands the exact Teamwork receipt or reviews the exact pending request.{}",
                        run.run_id,
                        if run.tasks_truncated {
                            if run.unresolved_tasks_included > 0 {
                                format!(
                                    " Showing the newest 8 plus {} unresolved task receipts{}.",
                                    run.unresolved_tasks_included,
                                    if run.unresolved_tasks_omitted > 0 {
                                        format!(
                                            "; {} older unresolved task receipts are hidden",
                                            run.unresolved_tasks_omitted
                                        )
                                    } else {
                                        String::new()
                                    }
                                )
                            } else {
                                format!(
                                    " Showing the newest {} of {} task receipts.",
                                    run.tasks.len(),
                                    run.task_count.unwrap_or(run.tasks.len())
                                )
                            }
                        } else {
                            String::new()
                        }
                    ),
                    run.tasks
                        .iter()
                        .enumerate()
                        .map(|(i, task)| {
                            (
                                A11Y_RIGHT + 1 + i as u64,
                                task.display_label(
                                    &run.run_id,
                                    run.expanded_task_id.as_deref() == Some(task.id.as_str()),
                                ),
                                i == state.selected,
                            )
                        })
                        .chain(run.approvals.iter().enumerate().map(|(i, approval)| {
                            (
                                A11Y_RIGHT + 1 + run.tasks.len() as u64 + i as u64,
                                format!(
                                    "Pending approval {} · {} · {} · Enter reviews this request",
                                    approval.id, approval.title, approval.kind
                                ),
                                run.tasks.len() + i == state.selected,
                            )
                        }))
                        .collect(),
                ),
                RunView::Changes if !run.git_loaded => (
                    format!(
                        "Git changes for run {}. {}",
                        run.run_id,
                        if run.worktrees == 0 {
                            "No linked Git worktree."
                        } else {
                            "Press R to refresh the recorded Git evidence."
                        }
                    ),
                    vec![(
                        A11Y_RIGHT + 1,
                        run.git_error
                            .clone()
                            .unwrap_or_else(|| "Run Git evidence not loaded".into()),
                        true,
                    )],
                ),
                RunView::Changes => (format!("Git changes for run {}", run.run_id), Vec::new()),
            };
            rows.insert(
                0,
                (
                    crate::app::accessibility::A11Y_RUN_BACK.0,
                    "Back to Activity".into(),
                    false,
                ),
            );
            out.push(AccessiblePanel {
                id: A11Y_RIGHT,
                label,
                rows,
            });
            return out;
        }
        if state.split_changes() {
            let (label, rows) = super::changes_split::accessible_rows(state);
            out.push(AccessiblePanel {
                id: A11Y_RIGHT,
                label,
                rows,
            });
            return out;
        }
        let (label, rows) = match state.content_mode() {
            RightMode::Changes => (
                "Changed files",
                state
                    .changes
                    .files
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        (
                            A11Y_RIGHT + 1 + i as u64,
                            format!("{} {}", status_word(f.status), f.path),
                            i == state.selected,
                        )
                    })
                    .collect(),
            ),
            RightMode::Files => {
                let parent = usize::from(state.files.has_parent());
                let mut rows = Vec::new();
                if parent == 1 {
                    rows.push((
                        A11Y_RIGHT + 1,
                        "Parent folder".to_owned(),
                        state.files.selected == 0,
                    ));
                }
                rows.extend(state.files.entries.iter().enumerate().map(|(i, e)| {
                    (
                        A11Y_RIGHT + 1 + (i + parent) as u64,
                        format!("{} {}", if e.dir { "Folder" } else { "File" }, e.name),
                        state.files.selected == i + parent,
                    )
                }));
                ("Files", rows)
            }
            RightMode::Activity => unreachable!("Activity has its own accessible panel"),
        };
        out.push(AccessiblePanel {
            id: A11Y_RIGHT,
            label: label.into(),
            rows,
        });
    }
    out
}

// ---------------------------------------------------------------- drawing
