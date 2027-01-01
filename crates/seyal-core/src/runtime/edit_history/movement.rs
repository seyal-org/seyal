//! Inverses for moving live panes and tabs. Only placement and view state are restored.

use std::collections::BTreeSet;

use super::*;
use crate::layout::Workspace;

#[derive(Clone, Copy)]
pub(in crate::runtime) enum MoveKind {
    Pane,
    Tab,
}

pub(super) fn handles(method: &str) -> bool {
    method == "layout.move" || MoveKind::legacy(method).is_some()
}

impl MoveKind {
    fn legacy(method: &str) -> Option<Self> {
        match method {
            "pane.move" | "pane.break_out" | "pane.retile" | "pane.swap" | "pane.reorder" => {
                Some(Self::Pane)
            }
            "tab.move" | "tab.reorder" => Some(Self::Tab),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq)]
struct MovePlace {
    workspaces: Vec<Workspace>,
    active_workspace: usize,
    selection: BTreeSet<String>,
    tab_history: (Vec<String>, usize),
}

impl MovePlace {
    fn capture(model: &Model) -> Self {
        Self {
            workspaces: model.workspaces.clone(),
            active_workspace: model.active_workspace,
            selection: Self::selection(model),
            tab_history: model.tab_history_snapshot(),
        }
    }

    fn matches_after_navigation(&self, model: &Model) -> bool {
        self.workspaces.len() == model.workspaces.len()
            && self
                .workspaces
                .iter()
                .zip(&model.workspaces)
                .all(|(expected, current)| {
                    if expected == current {
                        return true;
                    }
                    // Activating a tab or focusing a pane is often part of finishing a drag.
                    // Check the layout while allowing those view changes.
                    let mut expected = expected.clone();
                    expected.active_tab = current.active_tab;
                    for (old, now) in expected.tabs.iter_mut().zip(&current.tabs) {
                        old.focus.clone_from(&now.focus);
                        old.focus_history.clone_from(&now.focus_history);
                        old.zoomed.clone_from(&now.zoomed);
                        old.zoomed_by.clone_from(&now.zoomed_by);
                    }
                    expected == *current
                })
    }

    fn selection(model: &Model) -> BTreeSet<String> {
        model
            .panes
            .iter()
            .filter(|pane| pane.selected)
            .map(|pane| pane.id.clone())
            .collect()
    }
}

/// Both sides of one move. Sharing a snapshot with the immediate receipt lets history keep
/// its own copy of the inverse after that receipt is consumed or superseded.
#[derive(Clone)]
pub(in crate::runtime) struct Movement {
    kind: MoveKind,
    expected: Arc<MovePlace>,
    restore: Arc<MovePlace>,
}

impl Movement {
    pub(in crate::runtime) fn between(kind: MoveKind, before: &Model, after: &Model) -> Self {
        Self {
            kind,
            expected: Arc::new(MovePlace::capture(after)),
            restore: Arc::new(MovePlace::capture(before)),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self.kind {
            MoveKind::Pane => "Move Pane",
            MoveKind::Tab => "Move Tab",
        }
    }

    pub(in crate::runtime) fn matches_layout(&self, model: &Model) -> bool {
        self.expected.workspaces == model.workspaces
    }

    pub(in crate::runtime) fn restore(&self, model: &mut Model) {
        model.workspaces.clone_from(&self.restore.workspaces);
        model.active_workspace = self.restore.active_workspace;
        for pane in &mut model.panes {
            pane.selected = self.restore.selection.contains(&pane.id);
        }
        model.restore_tab_history(&self.restore.tab_history);
    }

    pub(super) fn replay(mut self, rt: &Runtime) -> Result<Self, ErrorBody> {
        rt.apply_history_layout("layout.changed", "layout.move", |model| {
            if !self.expected.matches_after_navigation(model) {
                return Err(stale("The layout"));
            }
            let observed = MovePlace::capture(model);
            if observed.selection != self.expected.selection {
                if !observed.selection.is_empty()
                    || observed.active_workspace == self.expected.active_workspace
                {
                    return Err(stale("The broadcast selection"));
                }
                // Crossing workspaces clears selection on activation. Keep that clear when
                // reversing the move so navigation cannot reselect broadcast destinations.
                Arc::make_mut(&mut self.restore).selection.clear();
            }
            self.expected = Arc::new(observed);
            self.restore(model);
            Ok(())
        })?;
        std::mem::swap(&mut self.expected, &mut self.restore);
        Ok(self)
    }
}

impl Runtime {
    pub(in crate::runtime) fn capture_legacy_move(&self, method: &str) -> Option<Model> {
        (MoveKind::legacy(method).is_some()
            && CALL_DEPTH.with(Cell::get) == 1
            && self.edit_person())
        .then(|| self.model.locked().clone())
    }

    /// Called while both the edit and layout gates order the move with other history entries
    /// and keep its receipt and layout current. Refused moves never reach this point.
    pub(in crate::runtime) fn record_layout_move(
        &self,
        method: &str,
        before: Option<&Model>,
        reply: &Value,
    ) {
        if !handles(method) || CALL_DEPTH.with(Cell::get) != 1 || !self.edit_person() {
            return;
        }
        let movement = match method {
            "layout.move" => {
                let Some(revision) = reply["undo"].as_u64() else {
                    return;
                };
                let receipt = self.layout_move_undo.locked();
                let Some(receipt) = receipt.as_ref().filter(|r| r.revision == revision) else {
                    return;
                };
                receipt.movement.clone()
            }
            _ => {
                let (Some(kind), Some(before)) = (MoveKind::legacy(method), before) else {
                    return;
                };
                Movement::between(kind, before, &self.model.locked())
            }
        };
        if movement.expected != movement.restore {
            self.push_edit(Edit::Move(movement));
        }
    }
}
