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

fn status_word(status: char) -> &'static str {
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
    if right && state.mode == RightMode::Activity {
        return vec![ids.activity_panel(state)];
    }
    ids.clear_activity();
    let mut out = Vec::new();
    if right {
        if let Some(run) = &state.run_evidence {
            let (label, rows) = match run.view {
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
                        "Qualified reply for run {}. Reply text is untrusted. Prompt excerpt is shown only when Core retained one for the exact reply generation.",
                        run.run_id
                    ),
                    std::iter::once((
                        A11Y_RIGHT + 1,
                        format!(
                            "{} · {} · {}",
                            run.reply_availability,
                            run.reply_source.as_deref().unwrap_or("source unavailable"),
                            run.reply_provenance
                                .as_deref()
                                .unwrap_or("provenance unavailable")
                        ),
                        state.selected == 0,
                    ))
                    .chain(std::iter::once((
                        A11Y_RIGHT + 2,
                        run.reply_generation
                            .and_then(|generation| {
                                run.prompt_excerpts
                                    .iter()
                                    .find(|(candidate, _)| *candidate == generation)
                                    .map(|(_, text)| {
                                        format!("Prompt excerpt · {}", super::plain(text, 320))
                                    })
                            })
                            .unwrap_or_else(|| "Prompt excerpt unavailable".into()),
                        state.selected == 1,
                    )))
                    .chain(
                        run.reply_text
                            .as_deref()
                            .unwrap_or("")
                            .lines()
                            .take(64)
                            .enumerate()
                            .map(|(index, line)| {
                                (
                                    A11Y_RIGHT + 3 + index as u64,
                                    super::plain(line, 320),
                                    index + 2 == state.selected,
                                )
                            }),
                    )
                    .collect(),
                ),
                RunView::Tasks => (
                    format!(
                        "Tasks and pending approvals for run {}. Enter opens the exact task record or reviews the exact pending request.{}",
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
                                format!(
                                    "Task {} · {} · {} · {}",
                                    task.id, task.status, task.delivery, task.source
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
                RunView::Changes => return out,
            };
            out.push(AccessiblePanel {
                id: A11Y_RIGHT,
                label,
                rows,
            });
            return out;
        }
        let (label, rows) = match state.mode {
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
