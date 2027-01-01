//! Ownership follows the creating session, independently of agent detection and layout focus.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use serde_json::{Value, json};

use crate::{
    access::{Caller, SPAWN_SCOPE},
    agents::spawn::Occupant,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

#[derive(Clone)]
pub(crate) struct Origin {
    pub pane: String,
    session: String,
    reserved: bool,
    activity_creator: Option<Occupant>,
    token: Option<String>,
    /// Where a hidden agent's panes and tabs go (its lead's workspace and tab).
    pub(crate) home: Option<Home>,
}

/// The place a hidden agent works from: its lead's workspace, and the lead's pane when that
/// tab has room for a split (only the request's own panes, fewer than two).
#[derive(Clone, Debug)]
pub(crate) struct Home {
    pub workspace: String,
    pub lead_pane: Option<String>,
    pub can_split: bool,
}

impl Origin {
    pub(crate) fn check_pane(
        &self,
        model: &crate::layout::Model,
        target: &str,
    ) -> Result<(), crate::layout::LayoutError> {
        // A pane of the layout, or the id held for a hidden agent's session.
        if target == self.pane && model.pane_seats(target, &self.session) {
            Ok(())
        } else {
            Err(crate::layout::LayoutError::NotFound(
                "the source pane or session changed".into(),
            ))
        }
    }

    /// Whether the source is a hidden agent: its id is held for the session and no pane of the
    /// layout has it.
    pub(crate) fn is_held(&self, model: &crate::layout::Model) -> bool {
        !model.panes.iter().any(|p| p.id == self.pane)
            && model.reserved_pane(&self.session) == Some(self.pane.as_str())
    }

    /// The pane a new pane is placed beside: the source pane, or a pane the source started.
    pub(crate) fn check_anchor(
        &self,
        model: &crate::layout::Model,
        tree: &crate::lockrank::Ranked<Tree>,
        target: &str,
    ) -> Result<(), crate::layout::LayoutError> {
        if target == self.pane {
            return self.check_pane(model, target);
        }
        // A hidden agent may place beside its lead's pane.
        if self
            .home
            .as_ref()
            .is_some_and(|h| h.lead_pane.as_deref() == Some(target))
            && self.check_pane(model, &self.pane).is_ok()
        {
            return Ok(());
        }
        if self.check_pane(model, &self.pane).is_ok()
            && model
                .panes
                .iter()
                .find(|p| p.id == target)
                .is_some_and(|p| tree.locked().owns_pane(&self.session, p))
        {
            Ok(())
        } else {
            Err(crate::layout::LayoutError::NotFound(
                "the anchor pane is not the source pane or one it started".into(),
            ))
        }
    }

    pub(crate) fn check_workspace(
        &self,
        model: &crate::layout::Model,
        workspace: &str,
    ) -> Result<(), crate::layout::LayoutError> {
        self.check_pane(model, &self.pane)?;
        // A hidden agent opens tabs in its lead's workspace.
        if self.home.as_ref().is_some_and(|h| h.workspace == workspace) {
            return Ok(());
        }
        if let Some(tab) = model.tab_id_of_pane(&self.pane)
            && model
                .workspaces
                .iter()
                .any(|w| w.id == workspace && w.tabs.iter().any(|t| t.id == tab))
        {
            Ok(())
        } else {
            Err(crate::layout::LayoutError::NotFound(
                "the source workspace changed".into(),
            ))
        }
    }
}

thread_local! {
    static ORIGIN: RefCell<Option<Origin>> = const { RefCell::new(None) };
}

thread_local! {
    static ACP_TASK_PERMIT: RefCell<Option<crate::agents::acp::managed::PaneTaskGrant>> = const { RefCell::new(None) };
}

fn with_acp_task_permit<T>(
    permit: Option<crate::agents::acp::managed::PaneTaskGrant>,
    run: impl FnOnce() -> T,
) -> T {
    struct Reset(Option<crate::agents::acp::managed::PaneTaskGrant>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACP_TASK_PERMIT.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let previous = ACP_TASK_PERMIT.with(|slot| slot.replace(permit));
    let _reset = Reset(previous);
    run()
}

pub(crate) fn current_acp_task_permit() -> Option<crate::agents::acp::managed::PaneTaskGrant> {
    ACP_TASK_PERMIT.with(|slot| slot.borrow().clone())
}

pub(crate) fn bind_acp_task_id(task_id: &str) -> bool {
    ACP_TASK_PERMIT.with(|slot| {
        let mut current = slot.borrow_mut();
        let Some(permit) = current.as_mut() else {
            return false;
        };
        if permit.task_id.is_some() || task_id.is_empty() {
            return false;
        }
        permit.task_id = Some(task_id.to_owned());
        true
    })
}

fn exact_one(items: Option<&[String]>, expected: &str) -> bool {
    items.is_some_and(|items| items.len() == 1 && items[0] == expected)
}

/// What a call under the pane-spawn gate knows about the yes that covers it.
#[derive(Default)]
struct GateCall {
    approved: bool,
    /// The request whose yes the gate spent for this call.
    yes: Option<String>,
    /// A program was started (a PTY was forked) by this call.
    started: bool,
}

thread_local! {
    static APPROVED_CALL: RefCell<GateCall> = RefCell::new(GateCall::default());
}

/// True while a call runs that a person's yes already covered (a redeemed approval, or a retry
/// that consumed one): limits inside it are not asked about a second time.
pub(crate) fn call_was_approved() -> bool {
    APPROVED_CALL.with(|c| c.borrow().approved)
}

/// Says that a program was started: a yes spent for this call is spent for good.
pub(crate) fn mark_started() {
    APPROVED_CALL.with(|c| c.borrow_mut().started = true);
}

/// Whether this call has started a program, and the same thing reset: `x_task` clears it before it
/// starts anything, so a stale flag from an earlier call on this thread never counts.
pub(crate) fn started() -> bool {
    APPROVED_CALL.with(|c| c.borrow().started)
}
pub(crate) fn clear_started() {
    APPROVED_CALL.with(|c| c.borrow_mut().started = false);
}

struct ApprovedCall(GateCall);
impl ApprovedCall {
    fn set(approved: bool, yes: Option<String>) -> ApprovedCall {
        ApprovedCall(APPROVED_CALL.with(|c| {
            c.replace(GateCall {
                approved,
                yes,
                started: false,
            })
        }))
    }
    /// The yes to give back: the gate spent one and nothing was started.
    fn unused_yes(&self) -> Option<String> {
        APPROVED_CALL.with(|c| {
            let c = c.borrow();
            c.yes.clone().filter(|_| !c.started)
        })
    }
}
impl Drop for ApprovedCall {
    fn drop(&mut self) {
        APPROVED_CALL.with(|c| *c.borrow_mut() = std::mem::take(&mut self.0));
    }
}

pub(crate) fn origin() -> Option<Origin> {
    ORIGIN.with(|slot| slot.borrow().clone())
}

fn with_origin<T>(
    tree: &crate::lockrank::Ranked<Tree>,
    origin: Origin,
    run: impl FnOnce() -> T,
) -> T {
    struct Reset<'a> {
        tree: &'a crate::lockrank::Ranked<Tree>,
        previous: Option<Origin>,
    }
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            let origin = ORIGIN.with(|slot| slot.replace(self.previous.take()));
            if let Some(origin) = origin.filter(|origin| origin.reserved) {
                self.tree.locked().release(&origin.session);
            }
        }
    }
    let previous = ORIGIN.with(|slot| slot.replace(Some(origin)));
    let _reset = Reset { tree, previous };
    run()
}

struct Child {
    parent: String,
    pane: Option<String>,
    depth: usize,
    closed: bool,
    /// The tracked agent at creation, or the creator inherited through a plain shell. Activity
    /// uses this separately from the session ancestry that grants pane access.
    activity_creator: Option<Occupant>,
}

#[derive(Default)]
pub(crate) struct Tree {
    children: HashMap<String, Child>,
    pending: HashMap<String, usize>,
}

impl Tree {
    /// Pane grants cannot survive without the live ancestry that bounds their use.
    pub(crate) fn blocks_live_handoff(&self) -> bool {
        !self.pending.is_empty() || self.children.values().any(|child| !child.closed)
    }

    fn ancestors<'a>(&'a self, session: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        std::iter::successors(Some(session), |id| {
            self.children.get(*id).map(|child| child.parent.as_str())
        })
    }

    /// The spawn ancestors of a session, nearest first (not the session itself).
    pub(crate) fn ancestors_of(&self, session: &str) -> Vec<String> {
        self.ancestors(session).skip(1).map(String::from).collect()
    }

    /// The tracked creator for the Activity view, pinned before the child started.
    pub(crate) fn activity_creator(&self, session: &str) -> Option<&Occupant> {
        self.children
            .get(session)
            .filter(|child| !child.closed)?
            .activity_creator
            .as_ref()
    }

    pub(crate) fn owns(&self, owner: &str, session: &str) -> bool {
        self.children
            .get(session)
            .is_some_and(|child| !child.closed)
            && self.descends_from(owner, session)
    }

    fn descends_from(&self, owner: &str, session: &str) -> bool {
        self.ancestors(session).skip(1).any(|id| id == owner)
    }

    pub(crate) fn owns_pane(&self, owner: &str, pane: &crate::layout::Pane) -> bool {
        self.owns(owner, &pane.session)
            && self.children[&pane.session].pane.as_deref() == Some(pane.id.as_str())
    }

    fn reserve(&mut self, session: &str) {
        *self.pending.entry(session.into()).or_default() += 1;
    }

    fn release(&mut self, session: &str) {
        if let Some(n) = self.pending.get_mut(session) {
            *n -= 1;
            if *n == 0 {
                self.pending.remove(session);
                self.prune(session);
            }
        }
    }

    pub(crate) fn record(&mut self, session: &str, pane: Option<String>) {
        let source = ORIGIN.with(|slot| {
            slot.borrow_mut().as_mut().and_then(|origin| {
                std::mem::take(&mut origin.reserved)
                    .then(|| (origin.session.clone(), origin.activity_creator.take()))
            })
        });
        if let Some((parent, activity_creator)) = source {
            let depth = self.depth(&parent) + 1;
            self.children.insert(
                session.into(),
                Child {
                    parent: parent.clone(),
                    pane,
                    depth,
                    closed: false,
                    activity_creator,
                },
            );
            self.release(&parent);
        }
    }

    pub(crate) fn end(&mut self, session: &str) {
        if let Some(child) = self.children.get_mut(session) {
            child.closed = true;
            self.prune(session);
        }
    }

    fn prune(&mut self, session: &str) {
        // Keep the lineage until all reservations from this session are reconciled.
        if !self.pending.contains_key(session)
            && self.children.get(session).is_some_and(|c| c.closed)
            && let Some(ended) = self.children.remove(session)
        {
            for child in self.children.values_mut().filter(|c| c.parent == session) {
                child.parent.clone_from(&ended.parent);
            }
        }
    }

    fn depth(&self, session: &str) -> usize {
        self.children.get(session).map_or(0, |child| child.depth)
    }

    fn limited(&self, session: &str, max_children: usize, max_depth: usize) -> bool {
        self.depth(session) >= max_depth
            || self.ancestors(session).any(|ancestor| {
                let live = self
                    .children
                    .keys()
                    .filter(|child| self.owns(ancestor, child))
                    .count();
                let pending: usize = self
                    .pending
                    .iter()
                    .filter(|(source, _)| {
                        *source == ancestor || self.descends_from(ancestor, source)
                    })
                    .map(|(_, n)| n)
                    .sum();
                live + pending >= max_children
            })
    }
}

/// Why a hidden agent cannot open a tab elsewhere.
const HIDDEN_TABS: &str = "a hidden agent opens tabs only in its lead's workspace";

impl Runtime {
    /// Where a hidden agent (its id held, no pane in the layout) works: its lead's workspace
    /// (else the workspace of another agent of the request, else the one in front) and, when the
    /// lead's tab holds only the request's own panes and fewer than two, the lead's pane.
    pub(crate) fn hidden_home(&self, session: &str, pane: &str) -> Option<Home> {
        if !{
            let m = self.model.locked();
            !m.panes.iter().any(|p| p.id == pane) && m.reserved_pane(session) == Some(pane)
        } {
            return None;
        }
        let (lead_session, request): (Option<String>, Vec<String>) = {
            let agents = self.agents.locked();
            match agents.values().find(|a| a.session == session) {
                Some(me) => (
                    agents
                        .values()
                        .find(|a| a.run.id == me.run.root)
                        .map(|a| a.session.clone()),
                    agents
                        .values()
                        .filter(|a| a.run.root == me.run.root)
                        .map(|a| a.session.clone())
                        .collect(),
                ),
                None => (None, vec![session.to_owned()]),
            }
        };
        let m = self.model.locked();
        let pane_of = |s: &str| {
            m.panes
                .iter()
                .find(|p| p.session == s)
                .map(|p| p.id.clone())
        };
        let lead_pane = lead_session.as_deref().and_then(pane_of);
        let workspace = lead_pane
            .as_deref()
            .and_then(|p| m.workspace_of_pane(p))
            .or_else(|| {
                request
                    .iter()
                    .find_map(|s| pane_of(s).and_then(|p| m.workspace_of_pane(&p)))
            })
            .or_else(|| m.workspaces.get(m.active_workspace).map(|w| w.id.clone()))?;
        let can_split = lead_pane.as_deref().is_some_and(|lead| {
            let Some(tab) = m.tab_id_of_pane(lead).and_then(|t| m.tab_ref(&t).ok()) else {
                return false;
            };
            let mut ids = Vec::new();
            if let Some(root) = &tab.root {
                root.panes(&mut ids);
            }
            ids.len() < 2
                && ids.iter().all(|id| {
                    m.panes
                        .iter()
                        .find(|p| &p.id == id)
                        .is_some_and(|p| request.contains(&p.session))
                })
        });
        Some(Home {
            workspace,
            lead_pane,
            can_split,
        })
    }

    /// A hidden agent's `pane.split` of its own pane: beside its lead when that tab has room
    /// (the normal rules apply), else a tab of its own in the background. Never an error for
    /// want of a pane, and never closing or replacing one.
    fn hidden_split(self: &Arc<Self>, home: &Home, method: &str, p: Value) -> CallResult {
        let mut fallback = serde_json::Map::new();
        fallback.insert("workspace".into(), json!(home.workspace));
        for key in ["argv", "cwd"] {
            if !p[key].is_null() {
                fallback.insert(key.into(), p[key].clone());
            }
        }
        if home.can_split
            && let Some(lead) = &home.lead_pane
        {
            let mut q = p;
            q["pane"] = json!(lead);
            if let Ok(made) = self.call(method, q)
                && !crate::agents::lifecycle::placement_refused(&made)
            {
                return Ok(made);
            }
        }
        self.call("tab.create", Value::Object(fallback))
    }

    pub(crate) fn check_spawn_session(&self, session: &str) -> Result<(), ErrorBody> {
        let caller = crate::access::current();
        if let Some((_, owner)) = crate::access::spawn_source(&caller)
            && owner != session
            && !self.pane_tree.locked().owns(owner, session)
        {
            return Err(err(
                "denied",
                "the session is outside the pane token's spawn tree",
            ));
        }
        Ok(())
    }

    pub(crate) fn check_owned_pane(&self, pane: &crate::layout::Pane) -> Result<(), ErrorBody> {
        let caller = crate::access::current();
        if let Some((_, session)) = crate::access::spawn_source(&caller)
            && !self.pane_tree.locked().owns_pane(session, pane)
        {
            return Err(err(
                "denied",
                "a pane token may close only panes in its own spawn tree",
            ));
        }
        Ok(())
    }

    pub(crate) fn placement_source_pane(&self) -> Option<String> {
        origin().map(|source| source.pane)
    }

    /// Whether the caller is a hidden agent: a pane token for an id held, not in the layout.
    pub(crate) fn placement_source_is_held(&self) -> bool {
        origin().is_some_and(|source| source.is_held(&self.model.locked()))
    }

    /// Classify the current caller for pane sizing only. A pane credential keeps all
    /// its ordinary scope, target, and spawn limits.
    pub(crate) fn tool_placement(&self) -> bool {
        let source = origin();
        let caller = crate::access::current();
        if source.is_none() && crate::access::acts_for_person(&caller) {
            return false;
        }
        let Some((pane, session)) = source
            .as_ref()
            .map(|source| (source.pane.as_str(), source.session.as_str()))
            .or_else(|| crate::access::spawn_source(&caller))
        else {
            return true;
        };
        let token = source
            .as_ref()
            .and_then(|source| source.token.as_deref())
            .or(caller.token.as_deref());
        let opened_by_person = token.is_some_and(|id| {
            self.tokens().items.iter().any(|grant| {
                grant.id == id
                    && grant.person_opened_pane
                    && matches!(&grant.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == session)
                    && grant.panes.as_deref().is_some_and(|panes| panes == [pane])
            })
        });
        if !opened_by_person {
            return true;
        }
        // The launch has already bound a run to this session even if the program
        // is quick enough to call before its agent record is published.
        self.has_pending_run_launch(session)
            || self
                .agents
                .locked()
                .values()
                .any(|agent| agent.session == session && agent.pane.as_deref() == Some(pane))
    }

    pub(crate) fn pane_spawn_gate(
        &self,
        c: &Caller,
        method: &str,
        p: &Value,
    ) -> Option<Result<(), ErrorBody>> {
        let (pane, session) = crate::access::spawn_source(c)?;
        let denied = |reason: &str| Some(Err(err("denied", format!("{method}: {reason}"))));
        // A hidden agent has no pane in the layout: it works from its lead's workspace and tab.
        if matches!(method, "pane.split" | "pane.split_auto" | "tab.create")
            && let Some(home) = self.hidden_home(session, pane)
        {
            let target = p["pane"].as_str();
            match method {
                "tab.create" if p["workspace"].as_str() == Some(home.workspace.as_str()) => {
                    if !p["env"].is_null() {
                        return denied("a pane token cannot set the tab environment");
                    }
                    return Some(Ok(()));
                }
                "tab.create" => return denied(HIDDEN_TABS),
                _ if target == Some(pane)
                    || (target.is_some() && target == home.lead_pane.as_deref()) =>
                {
                    if !p["env"].is_null() {
                        return denied("a pane token cannot set the split environment");
                    }
                    return Some(Ok(()));
                }
                _ => {}
            }
        }
        match method {
            "pane.new" | "session.create" => {
                crate::orch_view::explicit_intent(method, p).map_or(Some(Ok(())), denied)
            }
            "pane.split" if !p["env"].is_null() => {
                denied("a pane token cannot set the split environment")
            }
            "pane.split" if self.anchor_in_tree(pane, session, p["pane"].as_str()) => Some(Ok(())),
            "pane.split" => denied("a pane token may split only its own pane or a pane it started"),
            "pane.split_auto" if Self::is_agent_split() && origin().is_some() => {
                if self.anchor_in_tree(pane, session, p["pane"].as_str()) {
                    Some(Ok(()))
                } else {
                    denied("a pane token may split only its own pane or a pane it started")
                }
            }
            "tab.create" if !p["env"].is_null() => {
                denied("a pane token cannot set the tab environment")
            }
            "tab.create" => {
                let workspace = self.tab_of_pane_id(pane).map(|t| t.0);
                if workspace.is_some() && p["workspace"].as_str() == workspace.as_deref() {
                    Some(Ok(()))
                } else {
                    denied("a pane token may open a tab only in its own workspace")
                }
            }
            "session.read"
            | "session.command_results"
            | "session.copy_command"
            | "session.screen"
            | "session.wait"
            | "session.send_text"
            | "session.send_key"
            | "session.type_text"
            | "session.close" => {
                let scope = match method {
                    "session.close" => SPAWN_SCOPE,
                    "session.send_text" | "session.send_key" | "session.type_text" => "input",
                    _ => "read",
                };
                let target = p["session"].as_str()?;
                if c.has(scope) && self.pane_tree.locked().owns(session, target) {
                    Some(Ok(()))
                } else {
                    None // The ordinary gate still handles the caller's own session.
                }
            }
            "agent.list" | "session.list" | "layout.get" => self.listing_gate(c, method, p),
            "pane.close" | "pane.terminate" => {
                if p["close_empty_workspace"] == true {
                    return denied("a pane token may not close a workspace");
                }
                let target = p["pane"].as_str()?;
                let model = self.model.locked();
                let child = model.panes.iter().find(|p| p.id == target)?;
                let tree = self.pane_tree.locked();
                if tree.owns_pane(session, child) {
                    Some(Ok(()))
                } else {
                    denied("a pane token may close only panes in its own spawn tree")
                }
            }
            _ => None,
        }
    }

    fn reserve_pane_spawn(
        &self,
        origin: &Origin,
        workspace: Option<&str>,
        limits: Option<(usize, usize)>,
    ) -> Result<bool, ErrorBody> {
        // Session teardown removes the live entry before updating the tree. Keep that
        // lock through reservation so an intermediate creator cannot disappear between
        // validation and recording the pending child.
        let sessions = self.sessions.locked();
        if !sessions.contains_key(&origin.session) {
            return Err(err("denied", "the pane token's source session has ended"));
        }
        let model = self.model.locked();
        let source = match workspace {
            Some(workspace) => origin.check_workspace(&model, workspace),
            // A hidden agent (its id held, no pane in the layout) may start helpers: they are
            // held too (`place_agent`).
            None => origin.check_pane(&model, &origin.pane).and_then(|()| {
                if origin.is_held(&model) {
                    return Ok(());
                }
                model
                    .tab_id_of_pane(&origin.pane)
                    .ok_or_else(|| {
                        crate::layout::LayoutError::NotFound(
                            "the source pane is no longer attached".into(),
                        )
                    })
                    .map(|_| ())
            }),
        };
        source.map_err(|_| {
            err(
                "denied",
                "the pane token's source pane or workspace changed",
            )
        })?;
        let mut tree = self.pane_tree.locked();
        if limits.is_some_and(|(children, depth)| tree.limited(&origin.session, children, depth)) {
            return Ok(false);
        }
        tree.reserve(&origin.session);
        Ok(true)
    }

    fn pane_acp_task_permit(
        &self,
        caller: &Caller,
        method: &str,
        params: &Value,
        origin: &Origin,
    ) -> Option<crate::agents::acp::managed::PaneTaskGrant> {
        if method != "agent.task"
            || params["new"]["driver"] != "acp"
            || !params["new"]["from"].is_null()
            || !params["task"]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
            || caller.trust != crate::access::Trust::Managed
            || caller.approved_for.is_some()
            || caller.remote_grant.is_some()
            || caller.hosts.is_some()
            || caller.kube_contexts.is_some()
            || caller.families.is_some()
            || caller.scopes.len() != 3
            || !["read", "input", SPAWN_SCOPE]
                .iter()
                .all(|scope| caller.scopes.iter().any(|actual| actual == scope))
            || !exact_one(caller.sessions.as_deref(), &origin.session)
            || !exact_one(caller.panes.as_deref(), &origin.pane)
        {
            return None;
        }
        let token_id = caller.token.as_deref()?;
        let kind = params["new"]["kind"].as_str()?.to_owned();
        let cwd = params["new"]["cwd"].as_str()?;
        let cwd = std::path::Path::new(cwd);
        if !cwd.is_absolute() || !cwd.is_dir() {
            return None;
        }
        let cwd = std::fs::canonicalize(cwd)
            .ok()?
            .to_string_lossy()
            .into_owned();

        // The parent identity and the pane credential are checked together in the normal agents
        // to tokens lock order. A caller-authored caller object is never enough.
        let agents = self.agents.locked();
        let mut parents = agents.values().filter(|agent| {
            agent.session == origin.session && agent.pane.as_deref() == Some(&origin.pane)
        });
        let parent = parents.next()?;
        if parents.next().is_some() || !parent.run.valid() {
            return None;
        }
        let tokens = self.tokens();
        let grant = tokens.items.iter().find(|grant| grant.id == token_id)?;
        if !crate::agents::acp::managed::pane_token_matches(
            grant,
            token_id,
            &origin.session,
            &origin.pane,
        ) {
            return None;
        }
        Some(crate::agents::acp::managed::PaneTaskGrant {
            token_id: token_id.to_owned(),
            pane: origin.pane.clone(),
            session: origin.session.clone(),
            parent: parent.name.clone(),
            parent_run: parent.run.id.clone(),
            kind,
            cwd,
            child_name: params["new"]["name"].as_str().map(str::to_owned),
            task_id: None,
        })
    }

    /// Recheck a private permit immediately before an ACP launch or delivery. The token table,
    /// exact parent occupancy, launch identity and checkout must still match their admission
    /// values; a stale or replaced name never inherits this permit.
    pub(crate) fn validate_pane_acp_task_permit(
        &self,
        permit: &crate::agents::acp::managed::PaneTaskGrant,
        params: &Value,
        require_task: bool,
    ) -> bool {
        if permit.task_id.is_none() == require_task
            || params["kind"].as_str() != Some(permit.kind.as_str())
            || params["parent"]
                .as_str()
                .is_some_and(|parent| parent != permit.parent)
            || params["name"].as_str().is_some_and(|name| {
                permit
                    .child_name
                    .as_deref()
                    .is_some_and(|expected| expected != name)
            })
            || require_task
                && (params["parent"].as_str() != Some(permit.parent.as_str())
                    || permit
                        .child_name
                        .as_deref()
                        .is_some_and(|name| params["name"].as_str() != Some(name)))
        {
            return false;
        }
        let Some(cwd) = params["cwd"].as_str() else {
            return false;
        };
        let Ok(canonical) = std::fs::canonicalize(cwd) else {
            return false;
        };
        if canonical.to_string_lossy() != permit.cwd {
            return false;
        }
        let Some(current_token) = Self::grant_token() else {
            return false;
        };
        if current_token != permit.token_id {
            return false;
        }
        let agents = self.agents.locked();
        let Some(parent) = agents.get(&permit.parent) else {
            return false;
        };
        if parent.session != permit.session
            || parent.run.id != permit.parent_run
            || parent.pane.as_deref() != Some(permit.pane.as_str())
        {
            return false;
        }
        let tokens = self.tokens();
        tokens.items.iter().any(|grant| {
            crate::agents::acp::managed::pane_token_matches(
                grant,
                &permit.token_id,
                &permit.session,
                &permit.pane,
            )
        })
    }

    pub(crate) fn invoke_pane_spawn(
        self: &Arc<Self>,
        caller: &Caller,
        method: &str,
        p: Value,
        approved: bool,
    ) -> CallResult {
        crate::schema::validate_call(method, &p)
            .map_err(|message| err("invalid_params", message))?;
        self.gate(caller, method, &p)?;
        let (pane, session) = crate::access::spawn_source(caller)
            .ok_or_else(|| err("denied", "pane spawning requires a pane token"))?;
        // Serialize quota checks with reservations, including across connections in the
        // same tree. Release before starting the PTY or waiting for agent readiness.
        let serial = self.pane_spawn_serial.locked();
        let mut origin = Origin {
            pane: pane.into(),
            session: session.into(),
            reserved: true,
            activity_creator: None,
            home: None,
            token: caller.token.clone(),
        };
        origin.home = self.hidden_home(session, pane);
        let workspace = if method == "tab.create" {
            Some(crate::runtime::need(&p, "workspace")?)
        } else {
            None
        };
        let max_children = self.setting_u64("agents.spawn_max_children", 4) as usize;
        let max_depth = self.setting_u64("agents.spawn_max_depth", 2) as usize;
        let limits = (!approved).then_some((max_children, max_depth));
        let mut consumed: Option<String> = None;
        if !self.reserve_pane_spawn(&origin, workspace, limits)? {
            match self.pane_spawn_approval_id(method, &p)? {
                crate::approvals::SpawnApproval::Pending(request) => {
                    // The yes covers every limit this call would meet, so the text names them.
                    let also = if method == "agent.task" {
                        " and the parallel turns (agents.max_parallel_turns) under the same root"
                    } else {
                        ""
                    };
                    return Err(err(
                        "approval_required",
                        format!(
                            "{method}: this connection (a pane token) may open up to {max_children} panes within depth {max_depth}{also}; ask the user to approve more (request {request}), then retry the same call. The yes lifts these limits for that one call"
                        ),
                    ));
                }
                crate::approvals::SpawnApproval::Spent(yes) => {
                    if let Err(e) = self.reserve_pane_spawn(&origin, workspace, None) {
                        self.pane_spawn_refund(&yes);
                        return Err(e);
                    }
                    consumed = Some(yes);
                }
            }
        }
        drop(serial);
        let acp_permit = self.pane_acp_task_permit(caller, method, &p, &origin);
        // Record the occupant before running the authorized launch. Identifying the creator
        // during a later Activity refresh would give new occupants credit for older panes.
        let creator = self
            .agents
            .locked()
            .values()
            .find(|agent| agent.session == origin.session && agent.pane.as_deref() == Some(pane))
            .map(|agent| (agent.session.clone(), agent.created));
        origin.activity_creator =
            creator.or_else(|| self.pane_tree.locked().activity_creator(session).cloned());
        // A call a person's yes covered is not asked about again by what it does inside.
        let approved_call = ApprovedCall::set(approved || consumed.is_some(), consumed);
        let home = origin.home.clone();
        let own = pane.to_owned();
        let result = with_origin(&self.pane_tree, origin, || {
            with_acp_task_permit(acp_permit, || match &home {
                Some(home)
                    if matches!(method, "pane.split" | "pane.split_auto")
                        && p["pane"].as_str() == Some(own.as_str()) =>
                {
                    self.hidden_split(home, method, p)
                }
                _ => self.call(method, p),
            })
        });
        // Any early failure before a program started (a refusal, a bad parameter, a taken name, a
        // failed fork) gives the person's yes back: they are not asked twice for nothing.
        if (result.is_err()
            || result
                .as_ref()
                .is_ok_and(crate::agents::lifecycle::placement_refused))
            && let Some(yes) = approved_call.unused_yes()
        {
            self.pane_spawn_refund(&yes);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forking_a_program_marks_the_call_as_started() {
        let rt = Runtime::new();
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
            let seen = Arc::clone(&seen);
            move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    seen.store(started(), std::sync::atomic::Ordering::SeqCst);
                }
            }
        }));
        clear_started();
        rt.call(
            "pane.new",
            serde_json::json!({"argv":["/bin/sh", "-c", "sleep 5"]}),
        )
        .unwrap();
        assert!(
            seen.load(std::sync::atomic::Ordering::SeqCst),
            "a fork marks the call, so a yes spent for it stays spent"
        );
        clear_started();
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_spent_yes_is_given_back_only_while_no_program_has_started() {
        let call = ApprovedCall::set(true, Some("r7".into()));
        assert_eq!(call.unused_yes().as_deref(), Some("r7"));
        mark_started();
        assert_eq!(
            call.unused_yes(),
            None,
            "a program ran: the yes is spent for good"
        );
        clear_started();
        assert_eq!(call.unused_yes().as_deref(), Some("r7"));
        drop(call);
        assert!(!call_was_approved(), "the previous state is back");
    }

    #[test]
    fn overlapping_restored_resumes_keep_one_incumbent_and_its_pane_tree_record() {
        let rt = Runtime::new();
        let root = rt
            .call(
                "pane.new",
                serde_json::json!({"argv":["/bin/sh", "-c", "sleep 30"]}),
            )
            .unwrap();
        let parent_session = root["session"].as_str().unwrap().to_string();
        let parent_pane = root["pane"].as_str().unwrap().to_string();
        let child = with_origin(
            &rt.pane_tree,
            Origin {
                pane: parent_pane,
                session: parent_session.clone(),
                reserved: true,
                activity_creator: None,
                home: None,
                token: None,
            },
            || {
                rt.call(
                    "pane.new",
                    serde_json::json!({"argv":["/bin/sh", "-c", "sleep 30"]}),
                )
            },
        )
        .unwrap();
        let session = child["session"].as_str().unwrap().to_string();
        let pane = child["pane"].as_str().unwrap().to_string();
        rt.st.meta.locked().get_mut(&session).unwrap().origin = Some("restored");

        let gate = Arc::new(std::sync::Barrier::new(2));
        *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
            let gate = Arc::clone(&gate);
            move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    gate.wait();
                }
            }
        }));
        let resume = || {
            let rt = Arc::clone(&rt);
            let session = session.clone();
            std::thread::spawn(move || {
                rt.call(
                    "session.resume",
                    serde_json::json!({"session":session,"argv":["/bin/sh", "-c", "sleep 30"]}),
                )
            })
        };
        let first = resume();
        let second = resume();
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(rt.pane_tree.locked().owns(&parent_session, &session));
        assert!(rt.pane_tree.locked().children[&session].pane.as_deref() == Some(pane.as_str()));
        assert!(
            rt.model
                .locked()
                .panes
                .iter()
                .any(|p| p.id == pane && p.session == session)
        );
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn closing_a_creator_preserves_in_flight_descendants_and_their_depth() {
        let tree = crate::lockrank::Ranked::new(
            crate::lockrank::rank::PANE_TREE,
            "pane_tree",
            Tree::default(),
        );
        let spawn = |parent: &str, child: &str| {
            with_origin(
                &tree,
                Origin {
                    pane: "pane".into(),
                    session: parent.into(),
                    reserved: true,
                    activity_creator: None,
                    home: None,
                    token: None,
                },
                || {
                    tree.locked().record(child, None);
                },
            );
        };
        assert!(!tree.locked().blocks_live_handoff());
        tree.locked().reserve("root");
        assert!(
            tree.locked().blocks_live_handoff(),
            "reservation alone blocks transfer"
        );
        spawn("root", "first");
        assert!(
            tree.locked().blocks_live_handoff(),
            "the surviving child needs ancestry"
        );
        tree.locked().reserve("first");
        tree.locked().end("first");
        assert!(tree.locked().limited("root", 1, 2));
        spawn("first", "second");
        let mut tree = tree.locked();
        assert!(tree.owns("root", "second"));
        assert!(!tree.owns("first", "second"));
        assert!(tree.limited("second", 4, 2));
        assert!(tree.blocks_live_handoff());
        tree.end("second");
        assert!(!tree.blocks_live_handoff());
    }

    #[test]
    fn a_headless_child_consumes_its_spawn_reservation_and_ends_cleanly() {
        let tree = crate::lockrank::Ranked::new(
            crate::lockrank::rank::PANE_TREE,
            "pane_tree",
            Tree::default(),
        );
        tree.locked().reserve("lead-session");
        with_origin(
            &tree,
            Origin {
                pane: "lead-pane".into(),
                session: "lead-session".into(),
                reserved: true,
                activity_creator: None,
                home: None,
                token: None,
            },
            || tree.locked().record("headless-acp-session", None),
        );
        assert!(tree.locked().owns("lead-session", "headless-acp-session"));
        assert!(
            tree.locked().children["headless-acp-session"]
                .pane
                .is_none()
        );
        tree.locked().end("headless-acp-session");
        assert!(!tree.locked().owns("lead-session", "headless-acp-session"));
        assert!(!tree.locked().blocks_live_handoff());
    }

    #[test]
    fn a_layout_row_for_an_ended_session_cannot_reserve_a_spawn() {
        use serde_json::json;

        let rt = Runtime::new();
        let pane = rt
            .call("pane.new", json!({"argv":["/bin/sh","-c","exec cat"]}))
            .unwrap();
        let origin = Origin {
            pane: pane["pane"].as_str().unwrap().into(),
            session: pane["session"].as_str().unwrap().into(),
            reserved: true,
            activity_creator: None,
            home: None,
            token: None,
        };
        rt.call("session.close", json!({"session":origin.session}))
            .unwrap();
        assert!(rt.model.locked().panes.iter().any(|p| p.id == origin.pane));
        let error = rt
            .reserve_pane_spawn(&origin, None, Some((4, 2)))
            .unwrap_err();
        assert_eq!(error.code, "denied");
        assert!(error.message.contains("source session has ended"));
    }
}
