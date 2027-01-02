//! Inverses for moving live panes and tabs. Only placement and view state are restored.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::layout::{Tab, Workspace};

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

    fn tabs(&self) -> BTreeMap<&str, (&str, &Tab)> {
        self.workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().map(|t| (t.id.as_str(), (w.id.as_str(), t))))
            .collect()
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
        self.restore_placement(model);
        for pane in &mut model.panes {
            pane.selected = self.restore.selection.contains(&pane.id);
        }
    }

    fn restore_placement(&self, model: &mut Model) {
        let expected = self.expected.tabs();
        let current: BTreeMap<_, _> = model
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .map(|t| (t.id.as_str(), t))
            .collect();
        let mut workspaces = self.restore.workspaces.clone();
        for workspace in &mut workspaces {
            for tab in &mut workspace.tabs {
                if expected.get(tab.id.as_str()) == Some(&(workspace.id.as_str(), &*tab))
                    && let Some(current) = current.get(tab.id.as_str())
                {
                    tab.focus.clone_from(&current.focus);
                    tab.focus_history.clone_from(&current.focus_history);
                    tab.zoomed.clone_from(&current.zoomed);
                    tab.zoomed_by.clone_from(&current.zoomed_by);
                }
            }
        }
        model.workspaces = workspaces;
        model.active_workspace = self.restore.active_workspace;
        model.restore_tab_history(&self.restore.tab_history);
    }

    pub(super) fn replay(mut self, rt: &Runtime) -> Result<Self, ErrorBody> {
        rt.apply_history_layout("layout.changed", "layout.move", |model| {
            if !self.expected.matches_after_navigation(model) {
                return Err(stale("The layout"));
            }
            let observed = MovePlace::capture(model);
            if observed.selection != self.expected.selection
                && (!observed.selection.is_empty()
                    || observed.active_workspace == self.expected.active_workspace)
            {
                return Err(stale("The broadcast selection"));
            }
            self.restore_placement(model);
            // The history can outlive the conditions under which broadcast was enabled.
            for pane in &mut model.panes {
                pane.selected &= self.restore.selection.contains(&pane.id);
            }
            self = self.reversed(observed, model);
            Ok(())
        })?;
        Ok(self)
    }

    fn reversed(&self, before: MovePlace, after: &Model) -> Self {
        Self {
            kind: self.kind,
            expected: Arc::new(MovePlace::capture(after)),
            restore: Arc::new(before),
        }
    }

    pub(in crate::runtime) fn reverse_receipt(&self, before: &Model, after: &Model) -> Self {
        self.reversed(MovePlace::capture(before), after)
    }
}

impl Runtime {
    pub(in crate::runtime) fn personal_legacy_move(&self, method: &str) -> Option<MoveKind> {
        MoveKind::legacy(method).filter(|_| CALL_DEPTH.with(Cell::get) == 1 && self.edit_person())
    }

    pub(in crate::runtime) fn record_movement(&self, movement: Movement) -> Option<u64> {
        (movement.expected != movement.restore).then(|| self.push_edit(Edit::Move(movement)))
    }

    /// Called while both the edit and layout gates order the move with other history entries
    /// and keep its receipt and layout current. Refused moves never reach this point.
    /// Returns the history revision of the edit it recorded, none when nothing changed.
    pub(in crate::runtime) fn record_layout_move(&self, reply: &Value) -> Option<u64> {
        if CALL_DEPTH.with(Cell::get) != 1 || !self.edit_person() {
            return None;
        }
        let revision = reply["undo"].as_u64()?;
        let receipt = self.layout_move_undo.locked();
        let receipt = receipt.as_ref().filter(|r| r.revision == revision)?;
        self.record_movement(receipt.movement.clone())
    }

    pub(in crate::runtime) fn record_move_receipt_restore(
        &self,
        original: &Movement,
        redo: Movement,
    ) {
        let labels = {
            let mut entries = self.edit_history.entries.locked();
            let Some(index) = entries.undo.iter().rposition(|edit| {
                matches!(edit, Edit::Move(movement) if Arc::ptr_eq(&movement.expected, &original.expected))
            }) else {
                return;
            };
            entries.undo.remove(index);
            entries.redo.push_back(Edit::Move(redo));
            entries.revision = entries.revision.saturating_add(1);
            entries.labels()
        };
        self.emit("edit.history", labels);
    }
}
