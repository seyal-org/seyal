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
        if let Some(run) = state.run_evidence.as_ref().filter(|run| run.timeline_view) {
            out.push(AccessiblePanel {
                id: A11Y_RIGHT,
                label: format!(
                    "Run timeline for {}. Press T to return to changes{}",
                    run.run_id,
                    if run.timeline_more {
                        ". Page Down loads older events"
                    } else {
                        ""
                    }
                ),
                rows: run
                    .timeline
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
