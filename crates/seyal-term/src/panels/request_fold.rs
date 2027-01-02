//! Which agents of a request are rows of the Agents list and which are folded.
//!
//! The lead of a request and every agent that works, waits, needs the person or failed is always
//! a row. Only finished agents fold, into one row ("5 done") that opens, and only in a request
//! with more than [`FOLD_OVER`] agents. The agent the person selected, with the keys or in the
//! pane, stays a row even when it is done.
//!
//! While the pointer or the keys are in the list the rows keep their order and their set: the
//! states in them change, nothing moves. What changed shows once the person leaves the list.

use super::*;
use std::collections::{HashMap, HashSet};

/// A request folds its finished agents only when it has more agents than this.
pub(in crate::app) const FOLD_OVER: usize = 6;

/// A row as the list last showed it, by name, so a held list can be rebuilt.
#[derive(Clone, Debug, PartialEq)]
enum Key {
    Agent(String),
    Folded(String, Vec<String>),
}

/// What the list remembers about folded requests.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct RequestFold {
    /// Requests the person opened, by lead name.
    opened: HashSet<String>,
    /// The whole list before folding, in its order.
    full: Vec<usize>,
    /// The rows in order: an agent, or the fold of a request (see `Item::fold`).
    rows: Vec<agents::Item>,
    /// Lead (index in `activity.agents`) to the finished agents folded under it.
    folded: HashMap<usize, Vec<usize>>,
    keys: Vec<Key>,
    /// Names of the agents that needed the person when the rows were last set. They are pinned
    /// in a list that does not fit, and stay as they were while the list is held.
    needs: HashSet<String>,
    held: bool,
}

impl PanelsState {
    fn agent_done(&self, agent: &AgentNode) -> bool {
        matches!(
            self.agent_state_words(agent).1,
            Status::Completed | Status::Succeeded
        )
    }

    /// Tells the list whether the pointer or the keys are in it. Held, a refresh changes what the
    /// rows say but not which rows there are or where.
    pub(in crate::app) fn set_list_held(&mut self, held: bool) {
        self.fold.held = held;
    }

    /// The rows of the list: `activity.tree` with each request's finished agents folded.
    pub(in crate::app) fn agent_rows(&self) -> Vec<agents::Item> {
        let tree = &self.activity.tree;
        if self
            .fold
            .rows
            .iter()
            .filter_map(|item| item.agent())
            .eq(tree.iter().copied())
        {
            return self.fold.rows.clone();
        }
        tree.iter().map(|&i| agents::Item(i)).collect()
    }

    /// The finished agents folded into the row of `lead`.
    pub(in crate::app) fn folded_agents(&self, lead: usize) -> &[usize] {
        self.fold.folded.get(&lead).map_or(&[], Vec::as_slice)
    }

    /// Whether the agent needed the person when the rows were last set.
    pub(in crate::app) fn pinned_for_you(&self, agent: &AgentNode) -> bool {
        self.fold.needs.contains(&agent.name)
    }

    /// Folds the finished agents of a list just received.
    pub(in crate::app) fn fold_finished_requests(&mut self) {
        self.fold.full = self.activity.tree.clone();
        self.refold();
    }

    fn kept_names(&self) -> HashSet<String> {
        let mut keep = HashSet::new();
        if let Some(selected) = &self.agent_keyboard {
            keep.insert(selected.name.clone());
        }
        keep.extend(
            self.activity
                .agents
                .iter()
                .filter(|agent| self.agent_is_in_focused_pane(agent))
                .map(|agent| agent.name.clone()),
        );
        keep
    }

    fn refold(&mut self) {
        let full = std::mem::take(&mut self.fold.full);
        let held = self.fold.held && !self.fold.keys.is_empty();
        let (rows, folded) = if held {
            self.held_rows()
        } else {
            self.fresh_rows(&full)
        };
        if !held {
            self.fold.needs = self
                .activity
                .agents
                .iter()
                .filter(|agent| Self::agent_status(agent).is_some_and(Status::needs_you))
                .map(|agent| agent.name.clone())
                .collect();
        }
        let agents = &self.activity.agents;
        self.fold.keys = rows
            .iter()
            .map(|item| match item.folded_lead() {
                Some(lead) => Key::Folded(
                    agents[lead].name.clone(),
                    folded[&lead]
                        .iter()
                        .map(|&i| agents[i].name.clone())
                        .collect(),
                ),
                None => Key::Agent(agents[item.0].name.clone()),
            })
            .collect();
        self.activity.tree = rows.iter().filter_map(|item| item.agent()).collect();
        self.fold.full = full;
        self.fold.rows = rows;
        self.fold.folded = folded;
    }

    fn fresh_rows(&mut self, full: &[usize]) -> (Vec<agents::Item>, HashMap<usize, Vec<usize>>) {
        let keep = self.kept_names();
        let agents = &self.activity.agents;
        let mut rows = Vec::with_capacity(full.len());
        let mut folded = HashMap::new();
        let mut large = HashSet::new();
        let mut at = 0;
        while at < full.len() {
            let lead = full[at];
            let end = full[at + 1..]
                .iter()
                .position(|&i| agents[i].depth == 0)
                .map_or(full.len(), |n| at + 1 + n);
            let family = &full[at..end];
            at = end;
            let mut retained = vec![true; family.len()];
            if family.len() > FOLD_OVER {
                large.insert(agents[lead].name.clone());
                if !self.fold.opened.contains(&agents[lead].name) {
                    for j in (1..family.len()).rev() {
                        let agent = &agents[family[j]];
                        let own = !self.agent_done(agent) || keep.contains(&agent.name);
                        // A finished agent keeps its row while something under it does.
                        let below = family[j + 1..]
                            .iter()
                            .zip(&retained[j + 1..])
                            .take_while(|(i, _)| agents[**i].depth > agent.depth)
                            .any(|(_, kept)| *kept);
                        retained[j] = own || below;
                    }
                    if retained.iter().filter(|kept| !**kept).count() < 2 {
                        retained.fill(true);
                    }
                }
            }
            let mut members = Vec::new();
            for (&index, &kept) in family.iter().zip(&retained) {
                if kept {
                    rows.push(agents::Item(index));
                } else {
                    members.push(index);
                }
            }
            if !members.is_empty() {
                rows.push(agents::Item::fold(lead));
                folded.insert(lead, members);
            }
        }
        // A request that is busy again folds once more when it finishes.
        self.fold.opened.retain(|name| large.contains(name));
        (rows, folded)
    }

    /// The rows as they were, with what is in them now: gone agents drop out, new ones wait.
    fn held_rows(&self) -> (Vec<agents::Item>, HashMap<usize, Vec<usize>>) {
        let by_name: HashMap<&str, usize> = self
            .activity
            .agents
            .iter()
            .enumerate()
            .map(|(i, agent)| (agent.name.as_str(), i))
            .collect();
        let mut rows = Vec::new();
        let mut folded = HashMap::new();
        for key in &self.fold.keys {
            match key {
                Key::Agent(name) => {
                    if let Some(&i) = by_name.get(name.as_str()) {
                        rows.push(agents::Item(i));
                    }
                }
                Key::Folded(lead, members) => {
                    let members: Vec<usize> = members
                        .iter()
                        .filter_map(|name| by_name.get(name.as_str()).copied())
                        .collect();
                    if let Some(&lead) = by_name.get(lead.as_str())
                        && !members.is_empty()
                    {
                        rows.push(agents::Item::fold(lead));
                        folded.insert(lead, members);
                    }
                }
            }
        }
        (rows, folded)
    }

    /// Opens a folded request. True when `item` was its fold row.
    pub(in crate::app) fn open_folded_request(&mut self, item: agents::Item) -> bool {
        let Some(lead) = item.folded_lead() else {
            return false;
        };
        if !self.fold.folded.contains_key(&lead) {
            return false;
        }
        let name = self.activity.agents[lead].name.clone();
        self.fold.opened.insert(name);
        let held = std::mem::replace(&mut self.fold.held, false);
        self.refold();
        self.fold.held = held;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(state: &str, workers: usize) -> PanelsState {
        let row = |name: &str, parent: Option<&str>, state: &str| {
            json!({"agent":name,"parent":parent,"state_id":state,"state_word":state,
                   "session":format!("s-{name}"),"pane":format!("p-{name}")})
        };
        let mut agents = vec![row("lead", None, state)];
        agents.extend((1..=workers).map(|i| row(&format!("w{i}"), Some("lead"), state)));
        let mut panels = PanelsState::new();
        panels.activity = parse_activity(&json!({"activity":{"agents":agents}}));
        panels.fold_finished_requests();
        panels
    }

    #[test]
    fn six_agents_are_all_rows_whatever_their_state() {
        let panels = request("completed", 5);
        assert_eq!(panels.agents_count(), 6);
        assert!(panels.fold.folded.is_empty());
    }

    #[test]
    fn seven_finished_agents_keep_the_lead_and_fold_the_rest_and_a_click_opens_them() {
        let mut panels = request("completed", 6);
        assert_eq!(panels.agents_count(), 2);
        let rows = panels.agent_rows();
        assert_eq!(rows[0], agents::Item(0));
        assert_eq!(rows[1].folded_lead(), Some(0));
        assert_eq!(panels.folded_agents(0).len(), 6);
        assert!(panels.open_folded_request(rows[1]));
        assert_eq!(panels.agents_count(), 7);
        // Opened stays opened on the next refresh.
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 7);
    }

    #[test]
    fn agents_that_work_wait_or_failed_are_never_folded() {
        let row = |name: &str, state: &str| json!({"agent":name,"parent":"lead","state_id":state,"state_word":state});
        let mut agents = vec![json!({"agent":"lead","state_id":"working","state_word":"x"})];
        for (i, state) in [
            "completed",
            "completed",
            "completed",
            "working",
            "failed",
            "awaiting_input",
        ]
        .into_iter()
        .enumerate()
        {
            agents.push(row(&format!("w{i}"), state));
        }
        let mut panels = PanelsState::new();
        panels.activity = parse_activity(&json!({"activity":{"agents":agents}}));
        panels.fold_finished_requests();
        // Lead, the three that are not done, and one row for the three that are.
        assert_eq!(panels.agents_count(), 5);
        assert_eq!(panels.folded_agents(0).len(), 3);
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

    #[test]
    fn a_held_list_keeps_its_rows_while_states_change() {
        let mut panels = request("working", 7);
        let before = panels.agent_rows();
        panels.set_list_held(true);
        // The last worker now asks a question, and a new agent appears.
        let mut rows: Vec<serde_json::Value> = (0..8)
            .map(|i| {
                let (name, parent) = if i == 0 {
                    ("lead".to_owned(), None)
                } else {
                    (format!("w{i}"), Some("lead"))
                };
                let state = if i == 7 { "awaiting_input" } else { "working" };
                json!({"agent":name,"parent":parent,"state_id":state,"state_word":state})
            })
            .collect();
        rows.push(json!({"agent":"late","parent":"lead","state_id":"working","state_word":"w"}));
        let state = json!({"activity":{"agents":rows}});
        panels.activity = parse_activity(&state);
        panels.fold_finished_requests();
        assert_eq!(panels.agent_rows(), before);
        let asking = &panels.activity.agents[7];
        assert_eq!(
            PanelsState::agent_status(asking),
            Some(Status::AwaitingInput)
        );
        // Let go of the list and the next refresh shows the new agent.
        panels.set_list_held(false);
        panels.activity = parse_activity(&state);
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 9);
    }
}
