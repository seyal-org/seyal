//! Changes for one agent, opened from its row: the window's side of
//! [`AgentChanges`](super::super::panels::AgentChanges).

use super::*;
use crate::app::panels::AgentChanges;

impl App {
    /// Opens Changes for the agent a sidebar item names (`agent:NAME`, as the screen reader
    /// keys it) and shows the right panel's Changes view.
    pub(super) fn open_agent_changes(&mut self, key: &str) {
        let Some(name) = key.strip_prefix("agent:") else {
            return;
        };
        let Some(node) = self
            .panels
            .activity
            .agents
            .iter()
            .find(|agent| agent.name == name)
        else {
            return;
        };
        let opened_from = self.panels.focused_row().map(|row| row.pane.clone());
        self.panels.agent_changes = Some(AgentChanges::new(node, opened_from));
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.changes_at = None;
        self.set_panel("changes", true, true);
    }

    /// Back to the focused pane's changes. False when no agent's were shown.
    pub(super) fn close_agent_changes(&mut self) -> bool {
        if self.panels.agent_changes.take().is_none() {
            return false;
        }
        self.panels.changes_request_id = self.panels.changes_request_id.wrapping_add(1);
        self.panels.changes_request_pane = None;
        self.panels.loading = None;
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.changes_at = None;
        self.panels.changes = Default::default();
        self.force_dirty = true;
        true
    }

    /// Keeps an agent's view current. True while one is shown (the focused pane's repository is
    /// then left alone). Moving focus to another pane ends it.
    pub(super) fn refresh_agent_changes(&mut self) -> bool {
        let Some(view) = &self.panels.agent_changes else {
            return false;
        };
        let focused = self.panels.focused_row().map(|row| row.pane.clone());
        if focused != view.opened_from {
            self.close_agent_changes();
            return false;
        }
        let due = !view.loaded
            || self
                .panels
                .changes_at
                .is_none_or(|at| at.elapsed() >= REFRESH_SHOWN);
        if due && !view.requested {
            let key = view.key();
            let agent = view.agent.clone();
            if let Some(view) = self.panels.agent_changes.as_mut() {
                view.requested = true;
            }
            self.panels.changes_at = Some(Instant::now());
            self.request_changes_with(key, json!({"agent": agent}));
        }
        true
    }

    /// Core's reading of the agent's repositories arrived (`key` is [`AgentChanges::key`]).
    pub(super) fn apply_agent_changes(&mut self, key: &str, value: &Value) {
        if let Some(view) = self.panels.agent_changes.as_mut()
            && view.key() == key
        {
            view.apply(value);
            self.force_dirty = true;
            self.clamp_panel_scroll();
        }
    }
}
