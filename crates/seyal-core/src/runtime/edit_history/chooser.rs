//! A chosen arrangement records one history entry, regardless of how many panes moved.

use super::*;

use crate::layout::Tab;

#[derive(Clone)]
pub(super) struct ChosenLayout {
    workspace: String,
    expected: Vec<Tab>,
    restore: Vec<Tab>,
    bindings: Vec<(String, String)>,
    /// Panes the choice itself showed (hidden agents): Undo hides them again, holding their ids.
    shown: Vec<(String, String)>,
}

impl ChosenLayout {
    pub(super) fn replay(mut self, rt: &Runtime) -> Result<Self, ErrorBody> {
        // A shown pane whose agent ended (its terminal stays) has no owner to hide it for.
        let ownerless = {
            let agents = rt.agents.locked();
            self.shown
                .iter()
                .any(|(_, session)| !agents.values().any(|a| &a.session == session))
        };
        if ownerless {
            return Err(stale("The layout"));
        }
        rt.apply_history_layout("layout.changed", "layout.choose", |model| {
            if self.bindings.iter().any(|(id, session)| {
                !model
                    .panes
                    .iter()
                    .any(|pane| &pane.id == id && &pane.session == session)
            }) {
                return Err(stale("The layout"));
            }
            if self.restore[1..]
                .iter()
                .any(|spill| model.tab_ref(&spill.id).is_ok())
            {
                return Err(stale("The layout"));
            }
            if !self.shown.is_empty() {
                // Undo hides them; a redo would have to show them again, which it cannot.
                if self.shown.iter().any(|(id, session)| {
                    !model
                        .panes
                        .iter()
                        .any(|p| &p.id == id && &p.session == session)
                }) {
                    return Err(stale("The layout"));
                }
            }
            let workspace = model
                .ws_mut(&self.workspace)
                .map_err(|_| stale("The layout"))?;
            for expected in &mut self.expected {
                let current = workspace
                    .tabs
                    .iter()
                    .find(|tab| tab.id == expected.id)
                    .ok_or_else(|| stale("The layout"))?;
                // Navigation after Keep does not invalidate the layout's inverse.
                expected.focus.clone_from(&current.focus);
                expected.focus_history.clone_from(&current.focus_history);
                expected.zoomed.clone_from(&current.zoomed);
                expected.zoomed_by.clone_from(&current.zoomed_by);
                if expected != current {
                    return Err(stale("The layout"));
                }
            }
            let active = workspace
                .tabs
                .get(workspace.active_tab)
                .map(|tab| tab.id.clone());
            let source = &self.restore[0];
            let source_at = workspace
                .tabs
                .iter()
                .position(|tab| tab.id == source.id)
                .ok_or_else(|| stale("The layout"))?;
            workspace.tabs[source_at] = source.clone();
            workspace
                .tabs
                .retain(|tab| !self.expected[1..].iter().any(|spill| spill.id == tab.id));
            workspace.tabs.extend_from_slice(&self.restore[1..]);
            workspace.active_tab = active
                .and_then(|id| workspace.tabs.iter().position(|tab| tab.id == id))
                .or_else(|| workspace.tabs.iter().position(|tab| tab.id == source.id))
                .unwrap_or_default();
            for (id, session) in &self.shown {
                model.panes.retain(|pane| &pane.id != id);
                model.hold_pane(session, id);
            }
            Ok(())
        })?;
        std::mem::swap(&mut self.expected, &mut self.restore);
        Ok(self)
    }
}

impl Runtime {
    pub(in crate::runtime) fn record_chosen_layout(
        &self,
        workspace: &str,
        source: &str,
        spill: &[String],
        before: &Model,
        after: &Model,
    ) {
        if CALL_DEPTH.with(Cell::get) != 1 || !self.edit_person() {
            return;
        }
        let Ok(tab) = before.tab_ref(source) else {
            return;
        };
        let mut panes = Vec::new();
        if let Some(root) = &tab.root {
            root.panes(&mut panes);
        }
        let bindings = before
            .panes
            .iter()
            .filter(|pane| panes.contains(&pane.id))
            .map(|pane| (pane.id.clone(), pane.session.clone()))
            .collect();
        let expected = std::iter::once(source)
            .chain(spill.iter().map(String::as_str))
            .map(|id| after.tab_ref(id).cloned())
            .collect::<Result<Vec<_>, _>>();
        if let Ok(expected) = expected {
            self.push_edit(Edit::ChosenLayout(ChosenLayout {
                workspace: workspace.into(),
                expected,
                restore: vec![tab.clone()],
                bindings,
                shown: after
                    .panes
                    .iter()
                    .filter(|pane| !before.panes.iter().any(|old| old.id == pane.id))
                    .map(|pane| (pane.id.clone(), pane.session.clone()))
                    .collect(),
            }));
        }
    }

    pub(in crate::runtime) fn record_new_layout_tab(&self, tab: &str) {
        if CALL_DEPTH.with(Cell::get) == 1
            && self.edit_person()
            && let Some(close) = layout::Close::opened_layout(self, tab)
        {
            self.push_edit(Edit::OpenedLayout(close));
        }
    }
}

pub(super) fn new_tab_undo_question(
    edit: &Edit,
    undo: bool,
    params: &Value,
    revision: u64,
) -> Option<Value> {
    (undo && matches!(edit, Edit::OpenedLayout(_)) && params["confirm"] != true)
        .then(|| json!({"layout_close_confirmation":true, "revision":revision}))
}
