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
    /// The row that folds an opened request again.
    Closer(String, Vec<String>),
}

/// How long the pointer resting over the list keeps its rows where they are.
pub(in crate::app) const HOLD: std::time::Duration = std::time::Duration::from_secs(5);

/// What the list remembers about folded requests.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct RequestFold {
    /// Requests the person opened, by lead name, with how many of their agents were not finished
    /// then: a request that takes up more work folds again when it finishes.
    opened: HashMap<String, usize>,
    /// The whole list before folding, in its order.
    full: Vec<usize>,
    /// The rows in order: an agent, or the fold of a request (see `Item::fold`).
    rows: Vec<agents::Item>,
    /// Lead (index in `activity.agents`) to the finished agents folded under it, or shown
    /// under its closing row.
    folded: HashMap<usize, Vec<usize>>,
    keys: Vec<Key>,
    /// Names of the agents that needed the person when the rows were last set. They are pinned
    /// in a list that does not fit, and stay as they were while the list is held.
    needs: HashSet<String>,
    /// Names of the leads: agents that started others (or hold tasks). Others are not pinned.
    leads: HashSet<String>,
    /// The list as the last refresh gave it, and how many agents it had (held rows add ended
    /// ones behind them).
    received: Option<Activity>,
    raw_agents: usize,
    /// Agents of the held rows as they were, to keep a place for one that ended.
    last_agents: HashMap<String, AgentNode>,
    /// For each request of more than [`FOLD_OVER`] agents, how many were not finished.
    unfinished: HashMap<String, usize>,
    /// The agents that were kept as rows for being selected or in the focused pane.
    kept: HashSet<String>,
    held: bool,
    /// When the pointer last moved over the list.
    touched: Option<std::time::Instant>,
}

/// Whether two lists differ in nothing but the seconds that passed in a state or a job: that
/// alone is no reason to draw the list again.
fn same_but_the_clock(last: &Activity, new: &Activity) -> bool {
    let mut probe = new.clone();
    if probe.agents.len() != last.agents.len() || probe.background.len() != last.background.len() {
        return false;
    }
    for (p, l) in probe.agents.iter_mut().zip(&last.agents) {
        p.state_secs = l.state_secs;
    }
    for (p, l) in probe.background.iter_mut().zip(&last.background) {
        p.secs = l.secs;
    }
    probe == *last
}

impl PanelsState {
    fn agent_done(&self, agent: &AgentNode) -> bool {
        matches!(
            self.agent_state_words(agent).1,
            Status::Completed | Status::Succeeded
        )
    }

    /// The list as a refresh gave it. False (and nothing redrawn) when it is the list already
    /// held; otherwise the rows are set from it, held or not.
    /// Returns whether the rows changed, and whether only the clock did.
    pub(in crate::app) fn receive_activity(
        &mut self,
        activity: Activity,
        held: bool,
    ) -> (bool, bool) {
        if self
            .fold
            .received
            .as_ref()
            .is_some_and(|last| same_but_the_clock(last, &activity))
        {
            // Only the time moved: keep the new times (a card that is open shows them) and draw
            // nothing by itself.
            for (mine, new) in self.activity.agents.iter_mut().zip(&activity.agents) {
                mine.state_secs = new.state_secs;
            }
            for (mine, new) in self
                .activity
                .background
                .iter_mut()
                .zip(&activity.background)
            {
                mine.secs = new.secs;
            }
            self.fold.received = Some(activity);
            return (false, true);
        }
        self.fold.received = Some(activity.clone());
        self.activity = activity;
        self.fold.held = held;
        self.fold_finished_requests();
        (true, false)
    }

    /// Tells the list whether the pointer or the keys are in it. Held, a refresh changes what the
    /// rows say but not which rows there are or where.
    #[cfg(test)]
    pub(in crate::app) fn set_list_held(&mut self, held: bool) {
        self.fold.held = held;
    }

    /// Whether the list is held (the pointer or the keys were in it at the last refresh).
    pub(in crate::app) fn list_is_held(&self) -> bool {
        self.fold.held
    }

    /// The pointer moved over the list.
    pub(in crate::app) fn touch_list(&mut self, now: std::time::Instant) {
        self.fold.touched = Some(now);
    }

    /// A click, or anything else that ends the pointer's hold on the rows.
    pub(in crate::app) fn end_pointer_hold(&mut self) {
        self.fold.touched = None;
    }

    /// When the pointer's hold runs out.
    pub(in crate::app) fn hold_until(&self) -> Option<std::time::Instant> {
        self.fold.touched.map(|at| at + HOLD)
    }

    /// Whether the pointer moved over the list within [`HOLD`] of `now`.
    pub(in crate::app) fn pointer_hold_live(&self, now: std::time::Instant) -> bool {
        self.fold
            .touched
            .is_some_and(|at| now.saturating_duration_since(at) < HOLD)
    }

    /// When the pointer last moved over the list.
    pub(in crate::app) fn touched_at(&self) -> Option<std::time::Instant> {
        self.fold.touched
    }

    /// The pointer or the keys left the list: the rows settle at once, from the list as last
    /// received, with what ended gone and what is new in. True when they changed.
    pub(in crate::app) fn settle_list(&mut self) -> bool {
        if !std::mem::take(&mut self.fold.held) {
            return false;
        }
        let before = (self.fold.rows.clone(), self.fold.needs.clone());
        self.activity.agents.truncate(self.fold.raw_agents);
        self.refold();
        before != (self.fold.rows.clone(), self.fold.needs.clone())
    }

    /// The agent the person selected or is in changed since the rows were set (the pane rows
    /// arrive after the list): fold again so a finished agent in that pane is a row. True when the
    /// rows changed.
    pub(in crate::app) fn refold_for_selection(&mut self) -> bool {
        if self.fold.held || self.kept_names() == self.fold.kept {
            return false;
        }
        let before = self.fold.rows.clone();
        self.activity.agents.truncate(self.fold.raw_agents);
        self.refold();
        before != self.fold.rows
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

    /// Whether the row is an agent that ended while the list was held: it keeps its place, but
    /// there is nothing behind it to open.
    pub(in crate::app) fn item_has_ended(&self, item: agents::Item) -> bool {
        item.agent()
            .is_some_and(|i| i >= self.fold.raw_agents && i < self.activity.agents.len())
    }

    /// The finished agents folded into the row of `lead` (or shown above its closing row).
    pub(in crate::app) fn folded_agents(&self, lead: usize) -> &[usize] {
        self.fold.folded.get(&lead).map_or(&[], Vec::as_slice)
    }

    /// Whether the agent needed the person when the rows were last set.
    pub(in crate::app) fn pinned_for_you(&self, agent: &AgentNode) -> bool {
        self.fold.needs.contains(&agent.name)
    }

    /// Whether the agent leads a request: it started others or holds tasks.
    pub(in crate::app) fn is_lead(&self, agent: &AgentNode) -> bool {
        agent.depth == 0 && self.fold.leads.contains(&agent.name)
    }

    /// Folds the finished agents of a list just received.
    pub(in crate::app) fn fold_finished_requests(&mut self) {
        // A list just received has no ended agents behind it yet; a held one adds them.
        self.fold.raw_agents = self.activity.agents.len();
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
        if held {
            self.keep_ended_agents();
        }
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
            let names: HashSet<&str> = self
                .activity
                .agents
                .iter()
                .map(|agent| agent.name.as_str())
                .collect();
            self.fold.leads = self
                .activity
                .agents
                .iter()
                .filter_map(|agent| agent.parent.as_deref())
                .filter(|parent| names.contains(parent))
                .map(str::to_owned)
                .chain(
                    self.activity
                        .agents
                        .iter()
                        .filter(|agent| agent.owned_tasks.is_some())
                        .map(|agent| agent.name.clone()),
                )
                .collect();
        }
        let agents = &self.activity.agents;
        let names = |lead: usize| {
            folded[&lead]
                .iter()
                .map(|&i| agents[i].name.clone())
                .collect::<Vec<_>>()
        };
        self.fold.keys = rows
            .iter()
            .map(|item| match (item.folded_lead(), item.closing_lead()) {
                (Some(lead), _) => Key::Folded(agents[lead].name.clone(), names(lead)),
                (_, Some(lead)) => Key::Closer(agents[lead].name.clone(), names(lead)),
                _ => Key::Agent(agents[item.0].name.clone()),
            })
            .collect();
        self.fold.last_agents = agents
            .iter()
            .map(|agent| (agent.name.clone(), agent.clone()))
            .collect();
        self.activity.tree = rows.iter().filter_map(|item| item.agent()).collect();
        self.fold.full = full;
        self.fold.rows = rows;
        self.fold.folded = folded;
    }

    /// An agent of the held rows that is not in the list any more keeps its place, with no state
    /// mark, until the list is let go.
    fn keep_ended_agents(&mut self) {
        let present: HashSet<String> = self
            .activity
            .agents
            .iter()
            .map(|agent| agent.name.clone())
            .collect();
        let gone: Vec<String> = self
            .fold
            .keys
            .iter()
            .flat_map(|key| match key {
                Key::Agent(name) => vec![name.clone()],
                Key::Folded(_, names) | Key::Closer(_, names) => names.clone(),
            })
            .filter(|name| !present.contains(name))
            .collect();
        for name in gone {
            if let Some(mut agent) = self.fold.last_agents.get(&name).cloned() {
                agent.dot = Dot::Unknown;
                agent.has_projection = false;
                agent.projection = None;
                self.activity.agents.push(agent);
            }
        }
    }

    fn fresh_rows(&mut self, full: &[usize]) -> (Vec<agents::Item>, HashMap<usize, Vec<usize>>) {
        let keep = self.kept_names();
        self.fold.kept = keep.clone();
        let agents = &self.activity.agents;
        let mut rows = Vec::with_capacity(full.len());
        let mut folded = HashMap::new();
        let mut unfinished_by_lead = HashMap::new();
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
            let mut closer = false;
            if family.len() > FOLD_OVER {
                let unfinished = family
                    .iter()
                    .filter(|&&i| !self.agent_done(&agents[i]))
                    .count();
                unfinished_by_lead.insert(agents[lead].name.clone(), unfinished);
                let opened = self
                    .fold
                    .opened
                    .get(&agents[lead].name)
                    .is_some_and(|&at_open| unfinished <= at_open);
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
                let finished = retained.iter().filter(|kept| !**kept).count();
                if finished < 2 {
                    retained.fill(true);
                } else if opened {
                    retained.fill(true);
                    closer = true;
                }
                if closer {
                    // The ones that are finished stay listed (as rows) under a closing row.
                    let done: Vec<usize> = family
                        .iter()
                        .copied()
                        .filter(|&i| self.agent_done(&agents[i]) && i != lead)
                        .collect();
                    folded.insert(lead, done);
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
            if closer {
                rows.push(agents::Item::close(lead));
            } else if !members.is_empty() {
                rows.push(agents::Item::fold(lead));
                folded.insert(lead, members);
            }
        }
        // A request that took up more work since it was opened folds again when it finishes.
        self.fold.opened.retain(|name, at_open| {
            unfinished_by_lead
                .get(name)
                .is_some_and(|now| now <= at_open)
        });
        self.fold.unfinished = unfinished_by_lead;
        (rows, folded)
    }

    /// The rows as they were, with what is in them now: gone agents stay (see
    /// `keep_ended_agents`), new ones wait, and one that is not finished any more leaves its fold.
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
                Key::Folded(lead, members) | Key::Closer(lead, members) => {
                    let Some(&lead) = by_name.get(lead.as_str()) else {
                        continue;
                    };
                    let all: Vec<usize> = members
                        .iter()
                        .filter_map(|name| by_name.get(name.as_str()).copied())
                        .collect();
                    let closer = matches!(key, Key::Closer(..));
                    let (done, busy): (Vec<usize>, Vec<usize>) = all
                        .into_iter()
                        .partition(|&i| self.agent_done(&self.activity.agents[i]));
                    // An agent that works again comes out of the fold.
                    if !closer {
                        rows.extend(busy.iter().map(|&i| agents::Item(i)));
                    }
                    if closer {
                        rows.push(agents::Item::close(lead));
                        folded.insert(lead, done);
                    } else if !done.is_empty() {
                        rows.push(agents::Item::fold(lead));
                        folded.insert(lead, done);
                    }
                }
            }
        }
        (rows, folded)
    }

    /// A click on the row of a folded request opens it; on its closing row, folds it again.
    /// True when `item` was one of those rows.
    pub(in crate::app) fn open_folded_request(&mut self, item: agents::Item) -> bool {
        let (Some(lead), opening) = (
            item.folded_lead().or(item.closing_lead()),
            item.folded_lead().is_some(),
        ) else {
            return false;
        };
        if !self.fold.folded.contains_key(&lead) {
            return false;
        }
        let name = self.activity.agents[lead].name.clone();
        if opening {
            let unfinished = self.fold.unfinished.get(&name).copied().unwrap_or(0);
            self.fold.opened.insert(name, unfinished);
        } else {
            self.fold.opened.remove(&name);
        }
        let held = std::mem::replace(&mut self.fold.held, false);
        self.activity.agents.truncate(self.fold.raw_agents);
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
        assert_eq!(panels.agents_count(), 8, "seven agents and a closing row");
        // Opened stays opened on the next refresh.
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 8);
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
    fn leaving_the_list_settles_the_rows_at_once() {
        let mut panels = request("working", 7);
        panels.set_list_held(true);
        let rows: Vec<serde_json::Value> = std::iter::once(json!({"agent":"lead","state_id":"working","state_word":"x"}))
            .chain((1..=8).map(|i| {
                json!({"agent":format!("w{i}"),"parent":"lead","state_id":"working","state_word":"x"})
            }))
            .collect();
        panels.activity = parse_activity(&json!({"activity":{"agents":rows}}));
        panels.fold_finished_requests();
        assert_eq!(panels.agents_count(), 8, "held: the new agent waits");
        assert!(panels.settle_list());
        assert_eq!(panels.agents_count(), 9);
        assert!(!panels.settle_list(), "nothing held any more");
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
