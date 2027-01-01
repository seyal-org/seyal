//! Accessible rows and navigation shared by the sidebar, Activity and Changes.

use super::*;

const A11Y_RIGHT: u64 = 0x7000_8000;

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

/// Beyond the capped reply rows and their truncation notice.
pub(in crate::app) const A11Y_RUN_PANEL: u64 = 0x7000_B000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RunControl {
    Segment(usize),
    Needs,
    View(RunView),
    Details,
    /// Export, Pin or Prune under Details.
    Action(run_now::RunAction),
    /// Review or Ask for a Change under the Summary.
    Button(run_now::NowButtonKind),
}

#[derive(Clone, Copy)]
pub(in crate::app) struct RunControlState {
    pub action: RunControl,
    pub disabled: bool,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
}

fn run_nav_rows(
    ids: &mut crate::app::accessibility::AccessibilityIds,
    run: &RunEvidence,
) -> Vec<(u64, String, bool)> {
    let mut rows = vec![(
        crate::app::accessibility::A11Y_RUN_BACK.0,
        "Back to Activity".into(),
        false,
    )];
    rows.extend(
        run_now::run_segments(run)
            .iter()
            .enumerate()
            .map(|(i, segment)| {
                let current = segment.view == run.view;
                let id = ids.run_control_id(RunControlState {
                    action: RunControl::Segment(i),
                    disabled: !segment.enabled,
                    selected: Some(current),
                    expanded: None,
                });
                (id, segment.spoken(current), current)
            }),
    );
    rows
}

pub(in crate::app) fn accessible_panels(
    state: &PanelsState,
    right: bool,
    ids: &mut crate::app::accessibility::AccessibilityIds,
) -> Vec<AccessiblePanel> {
    ids.set_run_scope(right.then_some(state.run_evidence.as_ref()).flatten());
    if right && state.mode == RightMode::Activity && state.run_evidence.is_none() {
        return vec![ids.activity_panel(state)];
    }
    ids.clear_activity();
    let mut out = Vec::new();
    if right {
        if let Some(run) = &state.run_evidence {
            let (label, rows) = match run.view {
                RunView::Now => {
                    let summary = run_now::now_summary(run, run_now::now_ms());
                    let mut rows = vec![(
                        A11Y_RIGHT + 1,
                        format!(
                            "{}, {}. State: {}.{}",
                            summary.name,
                            run.run_id.chars().take(12).collect::<String>(),
                            summary.pill.words,
                            if summary.context.is_empty() {
                                String::new()
                            } else {
                                format!(" {}.", summary.context)
                            }
                        ),
                        false,
                    )];
                    if let Some(needs) = &summary.needs {
                        let id = if needs.hint.is_some() {
                            ids.run_control_id(RunControlState {
                                action: RunControl::Needs,
                                disabled: false,
                                selected: None,
                                expanded: None,
                            })
                        } else {
                            A11Y_RIGHT + 2
                        };
                        rows.push((
                            id,
                            format!(
                                "Needs you: {}.{}",
                                needs.title,
                                if needs.hint.is_some() {
                                    " Press K to review, or click to open Tasks."
                                } else {
                                    ""
                                }
                            ),
                            false,
                        ));
                    }
                    if let Some(note) = &summary.nothing_note {
                        rows.push((A11Y_RIGHT + 3, note.clone(), false));
                    }
                    rows.extend(summary.rows.iter().enumerate().map(|(i, row)| {
                        let text = match row.kind {
                            run_now::NowRowKind::Toggle => format!(
                                "Details, {}. Press Enter to {}.",
                                if summary.details_open {
                                    "expanded"
                                } else {
                                    "collapsed"
                                },
                                if summary.details_open {
                                    "collapse"
                                } else {
                                    "expand"
                                }
                            ),
                            run_now::NowRowKind::Detail => row.value.clone(),
                            run_now::NowRowKind::Action(_) => {
                                format!("{}: {}. Press Enter.", row.label, row.value)
                            }
                            run_now::NowRowKind::Fact => format!(
                                "{}: {}.{}",
                                row.label,
                                row.value,
                                row.link.map_or(String::new(), |view| format!(
                                    " Press Enter to open {}.",
                                    run_now::RUN_SEGMENTS
                                        .iter()
                                        .find(|segment| segment.0 == view)
                                        .map_or("", |segment| segment.1)
                                ))
                            ),
                        };
                        let action = match row.kind {
                            run_now::NowRowKind::Toggle => Some(RunControl::Details),
                            run_now::NowRowKind::Action(act) => Some(RunControl::Action(act)),
                            _ => row.link.map(RunControl::View),
                        };
                        let id = action.map_or(A11Y_RIGHT + 16 + i as u64, |action| {
                            ids.run_control_id(RunControlState {
                                action,
                                disabled: false,
                                selected: None,
                                expanded: (action == RunControl::Details)
                                    .then_some(summary.details_open),
                            })
                        });
                        (id, text, i == state.selected)
                    }));
                    let story = summary
                        .story
                        .iter()
                        .map(|block| format!("{}: {}", block.heading, block.text))
                        .chain(summary.story_note.clone())
                        .collect::<Vec<_>>();
                    if !story.is_empty() {
                        rows.insert(0, (A11Y_RIGHT + 14, story.join(" "), false));
                    }
                    for button in &summary.buttons {
                        let action = RunControl::Button(button.kind);
                        let id = ids.run_control_id(RunControlState {
                            action,
                            disabled: !button.enabled,
                            selected: None,
                            expanded: None,
                        });
                        let label = if button.enabled {
                            button.label.clone()
                        } else {
                            format!("{}, not possible now", button.label)
                        };
                        rows.push((id, label, false));
                    }
                    (
                        format!(
                            "Run summary for {}. Left and Right, or N, T, C, V and K, change the view.",
                            run.agent
                        ),
                        rows,
                    )
                }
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
                                event.spoken(),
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
            let rows = run_nav_rows(ids, run).into_iter().chain(rows).collect();
            out.push(AccessiblePanel {
                id: A11Y_RUN_PANEL,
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
