//! When every agent of a request is done, the request is one row in the Agents list: the lead,
//! saying how many agents finished. A click opens it again, and it folds again the next time
//! everything in it is done.

use super::*;
use std::collections::{HashMap, HashSet};

/// What the list remembers about folded requests.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct RequestFold {
    /// Requests the person opened, by lead name.
    opened: HashSet<String>,
    /// The whole list before folding, in its order.
    full: Vec<usize>,
    /// Lead (index in `activity.agents`) to the number of agents folded into it.
    folded: HashMap<usize, usize>,
}

impl PanelsState {
    fn agent_done(&self, agent: &AgentNode) -> bool {
        matches!(
            self.agent_state_words(agent).1,
            Status::Completed | Status::Succeeded
        )
    }

    /// Folds the finished requests of a list just received.
    pub(in crate::app) fn fold_finished_requests(&mut self) {
        self.fold.full = self.activity.tree.clone();
        self.refold();
    }

    fn refold(&mut self) {
        let agents = &self.activity.agents;
        let full = std::mem::take(&mut self.fold.full);
        let mut tree = Vec::with_capacity(full.len());
        let mut folded = HashMap::new();
        let mut still_done = HashSet::new();
        let mut at = 0;
        while at < full.len() {
            let lead = full[at];
            let end = full[at + 1..]
                .iter()
                .position(|&i| agents[i].depth == 0)
                .map_or(full.len(), |n| at + 1 + n);
            let family = &full[at..end];
            tree.push(lead);
            let all_done = family.len() > 1 && family.iter().all(|&i| self.agent_done(&agents[i]));
            if all_done {
                still_done.insert(agents[lead].name.clone());
            }
            if all_done && !self.fold.opened.contains(&agents[lead].name) {
                folded.insert(lead, family.len());
            } else {
                tree.extend_from_slice(&family[1..]);
            }
            at = end;
        }
        // A request that is busy again folds once more when it finishes.
        self.fold.opened.retain(|name| still_done.contains(name));
        self.fold.full = full;
        self.fold.folded = folded;
        self.activity.tree = tree;
    }

    /// The words under a folded lead, or nothing.
    pub(in crate::app) fn folded_note(&self, agent: &AgentNode) -> Option<String> {
        let index = self
            .activity
            .agents
            .iter()
            .position(|other| std::ptr::eq(other, agent))?;
        let n = *self.fold.folded.get(&index)?;
        Some(format!("{n} agents done"))
    }

    /// Opens a folded request. True when `item` was one.
    pub(in crate::app) fn open_folded_request(&mut self, item: agents::Item) -> bool {
        if !self.fold.folded.contains_key(&item.0) {
            return false;
        }
        let name = self.activity.agents[item.0].name.clone();
        self.fold.opened.insert(name);
        self.activity.tree = self.fold.full.clone();
        self.fold.full = self.activity.tree.clone();
        self.refold();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(state: &str) -> PanelsState {
        let row = |name: &str, parent: Option<&str>, state: &str| {
            json!({"agent":name,"parent":parent,"state_id":state,"state_word":state,
                   "session":format!("s-{name}"),"pane":format!("p-{name}")})
        };
        let mut agents = vec![row("lead", None, state)];
        agents.extend((1..=5).map(|i| row(&format!("w{i}"), Some("lead"), state)));
        let mut panels = PanelsState::new();
        panels.activity = parse_activity(&json!({"activity":{"agents":agents}}));
        panels.fold_finished_requests();
        panels
    }

    #[test]
    fn six_finished_agents_are_one_row_and_a_click_opens_them() {
        let mut panels = request("completed");
        assert_eq!(panels.agents_count(), 1);
        let lead = &panels.activity.agents[panels.activity.tree[0]];
        assert_eq!(panels.folded_note(lead).as_deref(), Some("6 agents done"));
        assert!(panels.open_folded_request(agents::Item(panels.activity.tree[0])));
        assert_eq!(panels.agents_count(), 6);
        // Opened stays opened on the next refresh while they are all still done.
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 6);
    }

    #[test]
    fn a_request_with_work_left_is_never_folded() {
        let panels = request("working");
        assert_eq!(panels.agents_count(), 6);
        assert!(panels.fold.folded.is_empty());
    }

    #[test]
    fn a_single_finished_agent_has_nothing_to_fold() {
        let mut panels = PanelsState::new();
        panels.activity = parse_activity(&json!({"activity":{"agents":[
            {"agent":"solo","state_id":"completed","state_word":"Done"}]}}));
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 1);
        assert!(panels.fold.folded.is_empty());
    }
}
