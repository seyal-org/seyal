//! `agent.show`: which agent of one request is shown beside its lead.
//!
//! The agents of a request share one tab: the lead on the left, one chosen agent on the right.
//! The others are sessions without a pane. They are running programs that keep their text,
//! their size and their own pane id, which is held for them while they are hidden (the same
//! hold a session has before its first pane exists). Showing one swaps it with the agent that
//! holds the right pane. Nothing restarts.

use super::*;
use crate::agents::titles::AgentPlacementTitle;
use crate::layout::Dir;
use std::collections::HashSet;

pub(in crate::runtime) const ACTION: &str = "agent.show";
pub(in crate::runtime) const SPEC: ActionSpec = ActionSpec {
    name: ACTION,
    description: "Show an agent of a request beside its lead (agent, or step next or previous); the agent it replaces keeps running. A tool needs a layout grant and is refused for a pane the person closed. all:true, person only, gives every agent a pane",
    scope: "control",
    params: "{agent?:string,step?:string,run?:string,all?:bool}",
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    agent: Option<String>,
    /// `next` or `previous`: the agent after or before the one in front of the person.
    step: Option<String>,
    run: Option<String>,
    #[serde(default)]
    all: bool,
}

/// Agents whose pane the person closed or moved, by request (the lead's run) and session.
#[derive(Default)]
pub(in crate::runtime) struct Dismissed(Mutex<HashSet<(String, String)>>);

struct Row {
    name: String,
    created: std::time::Instant,
    session: String,
    run: String,
    root: String,
}

impl Runtime {
    fn request_rows(&self) -> Vec<Row> {
        self.agents
            .locked()
            .values()
            .map(|a| Row {
                name: a.name.clone(),
                created: a.created,
                session: a.session.clone(),
                run: a.run.id.clone(),
                root: a.run.root.clone(),
            })
            .collect()
    }

    /// The request and session of the pane a person is about to close, detach or move, when it
    /// shows an agent that is not its lead. Remembered only once the action succeeded.
    pub(super) fn pane_leaving_by_person(
        &self,
        method: &str,
        p: &Value,
    ) -> Option<(String, String)> {
        if !crate::access::acts_for_person(&crate::access::current()) {
            return None;
        }
        let pane = match method {
            "pane.close" | "pane.detach" | "pane.terminate" | "pane.move" => p["pane"].as_str(),
            "layout.move" if p["source"]["kind"] == "pane" => p["source"]["pane"].as_str(),
            _ => None,
        }?;
        let session = self
            .model
            .locked()
            .panes
            .iter()
            .find(|x| x.id == pane)?
            .session
            .clone();
        let rows = self.request_rows();
        let row = rows.iter().find(|r| r.session == session)?;
        (row.run != row.root).then(|| (row.root.clone(), session))
    }

    pub(super) fn remember_dismissed(&self, key: (String, String)) {
        self.layout_dismissed.0.locked().insert(key);
    }

    pub(in crate::runtime) fn show_agent(&self, p: Value) -> CallResult {
        let mut a: Request = params(p)?;
        let person = crate::access::acts_for_person(&crate::access::current());
        let agent = match (a.agent.take(), a.step.as_deref()) {
            (Some(agent), None) => agent,
            (None, Some(step)) => self.stepped_agent(step)?,
            _ => {
                return Err(err(
                    "invalid_params",
                    "give an agent, or a step and no agent",
                ));
            }
        };
        if a.all && !person {
            return Err(err(
                "denied",
                "only the person gives every agent its own pane",
            ));
        }
        let rows = self.request_rows();
        let chosen = rows
            .iter()
            .find(|r| r.name == agent)
            .ok_or_else(|| err("not_found", format!("no agent {agent}")))?;
        if a.run.as_deref().is_some_and(|run| run != chosen.run) {
            return Err(err("not_found", "that run of the agent has ended"));
        }
        let lead = rows
            .iter()
            .find(|r| r.run == chosen.root)
            .ok_or_else(|| err("not_found", "the request's lead is gone"))?;
        if !a.all && self.request_tab_is_narrow(&rows, &chosen.root) {
            return self.show_alone(&rows, chosen, person);
        }
        if lead.session == chosen.session {
            return Err(err("invalid_params", "the lead is always shown"));
        }
        let key = (chosen.root.clone(), chosen.session.clone());
        if person {
            self.layout_dismissed.0.locked().remove(&key);
        } else if self.layout_dismissed.0.locked().contains(&key) {
            return Ok(json!({"shown": false, "reason": "closed_by_person"}));
        }
        let original = self.model.locked().clone();
        let pane_of = |session: &str| {
            original
                .panes
                .iter()
                .find(|x| x.session == session)
                .map(|x| x.id.clone())
        };
        let lead_pane = pane_of(&lead.session)
            .ok_or_else(|| err("invalid_state", "the lead has no pane to show beside"))?;
        let tab_id = original
            .tab_id_of_pane(&lead_pane)
            .ok_or_else(|| err("invalid_state", "the lead's pane is in no tab"))?;
        if let Some(own) = pane_of(&chosen.session) {
            return if original.tab_id_of_pane(&own).as_deref() == Some(tab_id.as_str()) {
                Ok(json!({"shown": true, "changed": false, "pane": own}))
            } else {
                Err(err(
                    "invalid_state",
                    "that agent already has a pane of its own in another tab",
                ))
            };
        }
        let tab = original.tab_ref(&tab_id).map_err(le)?;
        let mut in_tab = Vec::new();
        if let Some(root) = &tab.root {
            root.panes(&mut in_tab);
        }
        let of_request = |pane: &String| {
            original
                .panes
                .iter()
                .find(|x| &x.id == pane)
                .and_then(|x| rows.iter().find(|r| r.session == x.session))
                .is_some_and(|r| r.root == chosen.root && r.run != r.root)
        };
        let shown: Vec<String> = in_tab.iter().filter(|p| of_request(p)).cloned().collect();
        let by_hand = in_tab.iter().any(|p| *p != lead_pane && !of_request(p));
        if !a.all && (by_hand || shown.len() > 1) {
            // The person arranged this tab; it stays as arranged.
            return Ok(json!({"shown": false, "reason": "arranged_by_hand"}));
        }
        let focus_before = tab.focus.clone();
        let mut edited = original.clone();
        let mut new_pane = String::new();
        if a.all {
            let mut last = in_tab.last().cloned().unwrap_or_else(|| lead_pane.clone());
            for row in rows
                .iter()
                .filter(|r| r.root == chosen.root && r.run != r.root)
            {
                if pane_of(&row.session).is_some() {
                    continue;
                }
                last = edited
                    .split(&last, Dir::Right, 0.5, &row.session)
                    .map_err(le)?;
                if row.session == chosen.session {
                    new_pane = last.clone();
                }
                self.title_shown_agent(&mut edited, &last, &row.name);
            }
        } else {
            let mut target = lead_pane.clone();
            if let Some(old) = shown.first() {
                let (session, _) = edited.close_pane(old).map_err(le)?;
                edited.hold_pane(&session, old);
                target = lead_pane.clone();
            }
            new_pane = edited
                .split(&target, Dir::Right, 0.5, &chosen.session)
                .map_err(le)?;
            self.title_shown_agent(&mut edited, &new_pane, &chosen.name);
        }
        let old_focus_gone = focus_before
            .as_ref()
            .is_some_and(|f| !edited.panes.iter().any(|x| &x.id == f));
        let keep = match (&focus_before, old_focus_gone) {
            (Some(f), false) => Some(f.clone()),
            (Some(_), true) => Some(new_pane.clone()),
            (None, _) => None,
        };
        if let Some(f) = keep.filter(|f| !f.is_empty()) {
            edited.focus(&f).map_err(le)?;
        }
        edited.settle_topology(&original.shapes(), self.autobalance());
        if !a.all
            && let Some(placement) =
                self.placement_guard(&original, &edited, Some(PlacementTarget::Pane(&new_pane)))
            && placement.refused()
        {
            return Ok(json!({"shown": false, "reason": "no_room", "placement": placement}));
        }
        self.publish_layout_candidate(&original, edited)?;
        {
            let mut agents = self.agents.locked();
            for agent in agents.values_mut() {
                let pane = pane_of_session(&self.model.locked(), &agent.session);
                // A hidden agent keeps the pane id held for it: its hooks report through it.
                if agent.run.root == chosen.root && pane.is_some() && agent.pane != pane {
                    agent.pane = pane;
                }
            }
        }
        self.save_layout();
        self.emit("layout.changed", json!({"action": ACTION}));
        Ok(json!({"shown": true, "changed": true, "pane": new_pane}))
    }

    /// The agent `step` (next or previous) of the one in front of the person, in the order the
    /// request started them. In a tab with room the lead is always shown, so it is not a stop.
    fn stepped_agent(&self, step: &str) -> Result<String, ErrorBody> {
        let forward = match step {
            "next" => true,
            "previous" => false,
            _ => return Err(err("invalid_params", "step is next or previous")),
        };
        let rows = self.request_rows();
        let (focus_session, shown, narrow) = {
            let model = self.model.locked();
            let tab = model
                .workspaces
                .get(model.active_workspace)
                .and_then(|w| w.tabs.get(w.active_tab))
                .ok_or_else(|| err("not_found", "no tab is open"))?;
            let mut in_tab = Vec::new();
            if let Some(root) = &tab.root {
                root.panes(&mut in_tab);
            }
            let session_of = |pane: &String| {
                model
                    .panes
                    .iter()
                    .find(|p| &p.id == pane)
                    .map(|p| p.session.clone())
            };
            let focus = tab.focus.as_ref().and_then(session_of);
            let shown: Vec<String> = in_tab.iter().filter_map(session_of).collect();
            (focus, shown, tab.id.clone())
        };
        let narrow = self.tab_is_narrow(&narrow);
        let me = focus_session
            .as_deref()
            .and_then(|s| rows.iter().find(|r| r.session == s))
            .ok_or_else(|| err("not_found", "no agent is in front of the person"))?;
        let mut members: Vec<&Row> = rows
            .iter()
            .filter(|r| r.root == me.root && (narrow || r.run != r.root))
            .collect();
        members.sort_by_key(|r| (r.run != r.root, r.created, r.name.clone()));
        if members.len() < 2 {
            return Err(err("not_found", "this request has no other agent to show"));
        }
        let at = members
            .iter()
            .position(|r| r.session == me.session)
            .or_else(|| members.iter().position(|r| shown.contains(&r.session)));
        let n = members.len();
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        Ok(members[next].name.clone())
    }

    /// The tab where a member of the request is shown, when the window reported it too narrow
    /// for two readable panes.
    fn request_tab_is_narrow(&self, rows: &[Row], root: &str) -> bool {
        let tab = {
            let model = self.model.locked();
            rows.iter()
                .filter(|r| r.root == root)
                .find_map(|r| pane_of_session(&model, &r.session))
                .and_then(|pane| model.tab_id_of_pane(&pane))
        };
        tab.is_some_and(|tab| self.tab_is_narrow(&tab))
    }

    /// A tab too narrow for two readable panes shows one pane of the request: the member the
    /// person picked (the lead included), with the pager to page through the others. The
    /// members it replaces keep running with their ids held, as in the wide case. A tab the
    /// person split by hand is left alone.
    fn show_alone(&self, rows: &[Row], chosen: &Row, person: bool) -> CallResult {
        let key = (chosen.root.clone(), chosen.session.clone());
        if person {
            self.layout_dismissed.0.locked().remove(&key);
        } else if self.layout_dismissed.0.locked().contains(&key) {
            return Ok(json!({"shown": false, "reason": "closed_by_person"}));
        }
        let original = self.model.locked().clone();
        let members: Vec<&Row> = rows.iter().filter(|r| r.root == chosen.root).collect();
        let panes_of = |m: &Model| -> Vec<(String, String)> {
            m.panes
                .iter()
                .filter(|p| members.iter().any(|r| r.session == p.session))
                .map(|p| (p.id.clone(), p.session.clone()))
                .collect()
        };
        let mine = panes_of(&original);
        let Some(first) = mine.first() else {
            return Err(err("invalid_state", "no member of the request has a pane"));
        };
        let tab_id = original
            .tab_id_of_pane(&first.0)
            .ok_or_else(|| err("invalid_state", "the request's pane is in no tab"))?;
        let mut in_tab = Vec::new();
        if let Some(root) = &original.tab_ref(&tab_id).map_err(le)?.root {
            root.panes(&mut in_tab);
        }
        if in_tab.iter().any(|p| !mine.iter().any(|(id, _)| id == p)) {
            return Ok(json!({"shown": false, "reason": "arranged_by_hand"}));
        }
        if in_tab.len() == 1
            && mine
                .iter()
                .any(|(id, s)| *s == chosen.session && *id == in_tab[0])
        {
            return Ok(json!({"shown": true, "changed": false, "pane": in_tab[0]}));
        }
        let mut edited = original.clone();
        let new_pane = match mine.iter().find(|(_, s)| *s == chosen.session) {
            Some((own, _)) => own.clone(),
            None => {
                let pane = edited
                    .split(&in_tab[0], Dir::Right, 0.5, &chosen.session)
                    .map_err(le)?;
                self.title_shown_agent(&mut edited, &pane, &chosen.name);
                pane
            }
        };
        for old in in_tab.iter().filter(|p| **p != new_pane) {
            let (session, _) = edited.close_pane(old).map_err(le)?;
            edited.hold_pane(&session, old);
        }
        edited.focus(&new_pane).map_err(le)?;
        self.publish_layout_candidate(&original, edited)?;
        {
            let mut agents = self.agents.locked();
            let model = self.model.locked();
            for agent in agents.values_mut() {
                if agent.run.root == chosen.root
                    && let Some(pane) = pane_of_session(&model, &agent.session)
                    && agent.pane.as_deref() != Some(pane.as_str())
                {
                    agent.pane = Some(pane);
                }
            }
        }
        self.save_layout();
        self.emit("layout.changed", json!({"action": ACTION}));
        Ok(json!({"shown": true, "changed": true, "pane": new_pane}))
    }

    fn title_shown_agent(&self, model: &mut Model, pane: &str, name: &str) {
        let _ = model.set_title_with_provenance(
            pane,
            Some(name.to_owned()),
            Some(AgentPlacementTitle::Generated),
        );
    }
}

fn pane_of_session(model: &Model, session: &str) -> Option<String> {
    model
        .panes
        .iter()
        .find(|x| x.session == session)
        .map(|x| x.id.clone())
}
