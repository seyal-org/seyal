//! The Needs you badge and keyboard jump use the inbox attention projection.

use super::*;

impl App {
    /// What needs a person: agents waiting, requests nobody has answered, problems not cleared.
    /// The badge on the bell and the inbox's Needs-you group count the same things.
    pub(in crate::app) fn attention_count(&self) -> usize {
        let requests = self.pending_total.max(self.pending_requests.len());
        if self.overlay == Overlay::Bell && !self.panels.bell.is_empty() {
            let needs_you = self
                .inbox_entries()
                .iter()
                .filter(|entry| entry.group == panels::Group::NeedsYou)
                .count();
            let loaded = self
                .panels
                .bell
                .iter()
                .filter(|row| row["type"] == "request")
                .count();
            return needs_you.saturating_add(requests.saturating_sub(loaded));
        }
        let panes = self.inbox_request_panes();
        let agents = if let Some(agents) = self.agents.as_array() {
            agents
                .iter()
                .filter(|agent| panels::agent_needs_you(agent, panes.iter().map(String::as_str)))
                .count()
        } else {
            self.agent_status
                .iter()
                .filter(|(pane, (_, state, _))| state == "blocked" && !panes.contains(pane))
                .count()
        };
        requests
            .saturating_add(agents)
            .saturating_add(self.notices.open_errors())
    }

    fn inbox_request_panes(&self) -> Vec<String> {
        self.pending_requests
            .iter()
            .filter_map(|request| super::super::request_card::Card::from_request(request).pane())
            .collect()
    }

    /// Visits the panes represented in Needs you, including exact recipients of unwoken mail.
    /// The established Core action is the fallback for a service that can't provide these rows.
    pub(in crate::app) fn jump_from_inbox_projection(&mut self) -> bool {
        let Some(agents) = self.read_answer("agent.list", json!({})) else {
            return false;
        };
        let Some(agents) = agents.as_array() else {
            return false;
        };
        if self.overlay != Overlay::Bell {
            self.replace_pending(|app| app.refresh_pending_items(None));
        }
        use super::super::dispatch::FocusTarget;
        let request_panes = self.inbox_request_panes();
        let mut targets = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in agents
            .iter()
            .filter(|row| panels::agent_needs_you(row, request_panes.iter().map(String::as_str)))
        {
            if let Some(pane) = row["pane"]
                .as_str()
                .or(row["held_pane"].as_str())
                .filter(|p| !p.is_empty())
                && seen.insert(pane)
            {
                let target = match (row["agent"].as_str(), row["session"].as_str()) {
                    (Some(agent), Some(session)) => FocusTarget::Agent {
                        agent: agent.to_owned(),
                        session: session.to_owned(),
                        pane: pane.to_owned(),
                    },
                    _ if panels::unwoken_mail(row) && row["state"] != "blocked" => continue,
                    _ => FocusTarget::Pane(pane.to_owned()),
                };
                targets.push((pane, target));
            }
        }
        for pane in &request_panes {
            if seen.insert(pane.as_str()) {
                targets.push((pane.as_str(), FocusTarget::Pane(pane.clone())));
            }
        }
        // After the pane in front, or after the one the last jump went for when that could not be
        // shown (nothing moved since): never the same first target again.
        let after = match &self.jump_attempt {
            Some((tried, front)) if *front == self.focused && *tried != self.focused => tried,
            _ => &self.focused,
        };
        let next = targets
            .iter()
            .position(|(p, _)| p == after)
            .map_or(0, |at| (at + 1) % targets.len());
        if let Some((pane, target)) = targets.into_iter().nth(next) {
            self.jump_attempt = Some((pane.to_owned(), self.focused.clone()));
            if self.overlay == Overlay::Bell {
                self.set_overlay(Overlay::None);
            }
            // The jump takes the keys to the pane: they are not in the Agents list any more.
            self.panels.focus = None;
            self.panels.agent_keyboard = None;
            self.change_focus(target);
            self.settle_agent_list();
            self.force_dirty = true;
            return true;
        }
        false
    }
}
