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

/// What a tool gets when the agent cannot go beside its lead.
enum Refusal {
    Error(ErrorBody),
    Reply(Value),
}

struct Reply(Value);

impl From<ErrorBody> for Refusal {
    fn from(e: ErrorBody) -> Self {
        Refusal::Error(e)
    }
}

impl From<Reply> for Refusal {
    fn from(r: Reply) -> Self {
        Refusal::Reply(r.0)
    }
}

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

    /// Undo of a move put the pane back: what the person took away is given back, so the mark
    /// no longer keeps tools from showing an agent that is on screen again.
    pub(in crate::runtime) fn forget_dismissed_shown(&self) {
        let shown: Vec<(String, String)> = {
            let agents = self.agents.locked();
            let model = self.model.locked();
            agents
                .values()
                .filter(|a| model.panes.iter().any(|p| p.session == a.session))
                .map(|a| (a.run.root.clone(), a.session.clone()))
                .collect()
        };
        self.layout_dismissed
            .0
            .locked()
            .retain(|key| !shown.contains(key));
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
        let lead = rows.iter().find(|r| r.run == chosen.root);
        if !a.all && self.request_tab_is_narrow(&rows, &chosen.root) {
            return self.show_alone(&rows, chosen, person);
        }
        if lead.is_some_and(|lead| lead.session == chosen.session) {
            let original = self.model.locked().clone();
            // A lead with no pane at all (started without one, or paged out): the person's
            // pick gives it a tab of its own. Otherwise it is in front already.
            if person && pane_of_session(&original, &chosen.session).is_none() {
                return self.cannot_go_beside_lead(
                    person,
                    &original,
                    &rows,
                    chosen,
                    err("invalid_params", "the lead is always shown"),
                );
            }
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
        // An agent that has a pane already: the person goes there, nothing else changes.
        if let Some(own) = pane_of(&chosen.session) {
            let beside = lead
                .and_then(|lead| pane_of(&lead.session))
                .and_then(|lead_pane| original.tab_id_of_pane(&lead_pane))
                .is_some_and(|tab| original.tab_id_of_pane(&own).as_deref() == Some(tab.as_str()));
            if beside {
                return Ok(json!({"shown": true, "changed": false, "pane": own}));
            }
            return if person {
                self.reveal_pane(&original, &own)
            } else {
                Err(err(
                    "invalid_state",
                    "that agent already has a pane of its own in another tab",
                ))
            };
        }
        let lead_pane = lead.and_then(|lead| pane_of(&lead.session));
        let Some(lead_pane) = lead_pane else {
            let why = if lead.is_some() {
                "the lead has no pane to show beside"
            } else {
                "the request's lead is gone"
            };
            return self.cannot_go_beside_lead(
                person,
                &original,
                &rows,
                chosen,
                err("invalid_state", why),
            );
        };
        let Some(tab_id) = original.tab_id_of_pane(&lead_pane) else {
            return self.cannot_go_beside_lead(
                person,
                &original,
                &rows,
                chosen,
                err("invalid_state", "the lead's pane is in no tab"),
            );
        };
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
            return self.cannot_go_beside_lead(
                person,
                &original,
                &rows,
                chosen,
                Reply(json!({"shown": false, "reason": "arranged_by_hand"})),
            );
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
                self.hold_undone_id(&mut edited, &row.session);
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
            self.hold_undone_id(&mut edited, &chosen.session);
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
            return self.cannot_go_beside_lead(
                person,
                &original,
                &rows,
                chosen,
                Reply(json!({"shown": false, "reason": "no_room", "placement": placement})),
            );
        }
        self.publish_shown(&original, edited, &chosen.root)?;
        Ok(json!({"shown": true, "changed": true, "pane": new_pane}))
    }

    /// Publishes a layout change made for a request, then gives each agent of the request the
    /// pane it has now (a hidden agent keeps the id held for it: its hooks report through it).
    fn publish_shown(&self, original: &Model, edited: Model, root: &str) -> Result<(), ErrorBody> {
        let had_pane: Vec<String> = original.panes.iter().map(|p| p.session.clone()).collect();
        self.publish_layout_candidate(original, edited)?;
        // An agent that had a pane and lost it to the page is asked about when closed, as its
        // pane would have been.
        let paged: Vec<String> = {
            let model = self.model.locked();
            had_pane
                .into_iter()
                .filter(|session| !model.panes.iter().any(|p| &p.session == session))
                .collect()
        };
        for agent in self.agents.locked().values_mut() {
            if paged.contains(&agent.session) {
                agent.unplaced_start = false;
            }
        }
        // Whatever Undo still offered for an agent that is on screen again is gone, so the
        // timer cannot end it and Undo cannot add a second pane for the session.
        {
            let sessions: Vec<String> = self
                .model
                .locked()
                .panes
                .iter()
                .map(|p| p.session.clone())
                .collect();
            let mut undo = self.undo_closed.locked();
            undo.retain(|c| !sessions.contains(&c.pane.session));
        }
        {
            let mut agents = self.agents.locked();
            let model = self.model.locked();
            for agent in agents.values_mut() {
                if agent.run.root == root
                    && let Some(pane) = pane_of_session(&model, &agent.session)
                    && agent.pane.as_deref() != Some(pane.as_str())
                {
                    agent.pane = Some(pane);
                }
            }
        }
        self.save_layout();
        self.emit("layout.changed", json!({"action": ACTION}));
        Ok(())
    }

    /// An agent whose pane the person just closed still runs while Undo offers it. Showing it
    /// again gives it that pane's id, so the id its hooks and token use stays the same.
    fn hold_undone_id(&self, model: &mut Model, session: &str) {
        if !self.sessions.locked().contains_key(session) {
            return;
        }
        let id = self
            .undo_closed
            .locked()
            .iter()
            .find(|c| c.pane.session == session)
            .map(|c| c.pane.id.clone());
        if let Some(id) = id
            && !model.panes.iter().any(|p| p.id == id)
        {
            model.hold_pane(session, &id);
        }
    }

    /// Takes the person to a pane that exists: its tab in front, the pane focused.
    fn reveal_pane(&self, original: &Model, pane: &str) -> CallResult {
        let mut edited = original.clone();
        edited.reveal(pane).map_err(le)?;
        if edited != *original {
            self.publish_layout_candidate(original, edited)?;
            self.save_layout();
            self.emit("layout.changed", json!({"action": ACTION}));
        }
        Ok(json!({"shown": true, "changed": false, "pane": pane}))
    }

    /// The chosen agent cannot go beside its lead (the lead or its tab is gone, the tab was
    /// arranged by hand, there is no room). A tool keeps `refusal`. When the person picked,
    /// it opens in a tab of its own, with the id held for it, in the lead's workspace, and is
    /// focused: no running agent is ever without a way to see it.
    fn cannot_go_beside_lead(
        &self,
        person: bool,
        original: &Model,
        rows: &[Row],
        chosen: &Row,
        refusal: impl Into<Refusal>,
    ) -> CallResult {
        let refusal = refusal.into();
        if !person {
            return match refusal {
                Refusal::Error(e) => Err(e),
                Refusal::Reply(v) => Ok(v),
            };
        }
        let of_request = |r: &&Row| r.root == chosen.root;
        let workspace = rows
            .iter()
            .filter(of_request)
            .filter(|r| r.run == chosen.root)
            .chain(rows.iter().filter(of_request))
            .find_map(|r| {
                pane_of_session(original, &r.session)
                    .and_then(|pane| original.workspace_of_pane(&pane))
            })
            .or_else(|| {
                original
                    .workspaces
                    .get(original.active_workspace)
                    .map(|w| w.id.clone())
            })
            .ok_or_else(|| err("not_found", "no workspace is open to show the agent in"))?;
        let mut edited = original.clone();
        self.hold_undone_id(&mut edited, &chosen.session);
        let (tab, pane) = edited
            .create_tab(&workspace, &chosen.name, &chosen.session)
            .map_err(le)?;
        self.title_shown_agent(&mut edited, &pane, &chosen.name);
        edited.activate_tab(&tab).map_err(le)?;
        edited.focus(&pane).map_err(le)?;
        self.publish_shown(original, edited, &chosen.root)?;
        Ok(json!({"shown": true, "changed": true, "pane": pane, "tab": tab, "own_tab": true}))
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
        // An agent that has a pane already: only go there. Nothing is closed for it.
        if let Some(own) = pane_of_session(&original, &chosen.session) {
            // Only the person is taken to a pane; a tool never moves the focus or the tab in
            // front (an agent never takes the keys).
            if person {
                return self.reveal_pane(&original, &own);
            }
            let same_tab = pane_of_session(&original, &chosen.session)
                .and_then(|pane| original.tab_id_of_pane(&pane))
                .zip(
                    rows.iter()
                        .filter(|r| r.root == chosen.root && r.run == r.root)
                        .find_map(|r| pane_of_session(&original, &r.session))
                        .and_then(|lead| original.tab_id_of_pane(&lead)),
                )
                .is_some_and(|(mine, lead)| mine == lead);
            return if same_tab {
                Ok(json!({"shown": true, "changed": false, "pane": own}))
            } else {
                Err(err(
                    "invalid_state",
                    "that agent already has a pane of its own in another tab",
                ))
            };
        }
        let members: Vec<&Row> = rows.iter().filter(|r| r.root == chosen.root).collect();
        // The lead's tab, or the tab of the member that has the pane now (the lead may be the
        // one paged out).
        let lead_pane = members
            .iter()
            .filter(|r| r.run == chosen.root)
            .chain(members.iter())
            .find_map(|r| pane_of_session(&original, &r.session));
        let Some(lead_pane) = lead_pane else {
            return self.cannot_go_beside_lead(
                person,
                &original,
                rows,
                chosen,
                err("invalid_state", "the request's lead has no pane"),
            );
        };
        let Some(tab_id) = original.tab_id_of_pane(&lead_pane) else {
            return self.cannot_go_beside_lead(
                person,
                &original,
                rows,
                chosen,
                err("invalid_state", "the request's pane is in no tab"),
            );
        };
        let mut in_tab = Vec::new();
        if let Some(root) = &original.tab_ref(&tab_id).map_err(le)?.root {
            root.panes(&mut in_tab);
        }
        let of_request = |pane: &String| {
            original
                .panes
                .iter()
                .find(|x| &x.id == pane)
                .is_some_and(|x| members.iter().any(|r| r.session == x.session))
        };
        // The lead's tab holds at most the lead and one agent of the request, and nothing
        // else: a tab arranged by hand is not rearranged.
        if in_tab.len() > 2 || !in_tab.iter().all(of_request) {
            return self.cannot_go_beside_lead(
                person,
                &original,
                rows,
                chosen,
                Reply(json!({"shown": false, "reason": "arranged_by_hand"})),
            );
        }
        let mut edited = original.clone();
        self.hold_undone_id(&mut edited, &chosen.session);
        let new_pane = edited
            .split(&in_tab[0], Dir::Right, 0.5, &chosen.session)
            .map_err(le)?;
        self.title_shown_agent(&mut edited, &new_pane, &chosen.name);
        for old in &in_tab {
            let (session, _) = edited.close_pane(old).map_err(le)?;
            edited.hold_pane(&session, old);
        }
        edited.focus(&new_pane).map_err(le)?;
        self.publish_shown(&original, edited, &chosen.root)?;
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
