//! Ownership follows the creating session, independently of agent detection and layout focus.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use serde_json::Value;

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
}

impl Origin {
    pub(crate) fn check_pane(
        &self,
        model: &crate::layout::Model,
        target: &str,
    ) -> Result<(), crate::layout::LayoutError> {
        if target == self.pane
            && model
                .panes
                .iter()
                .any(|pane| pane.id == target && pane.session == self.session)
        {
            Ok(())
        } else {
            Err(crate::layout::LayoutError::NotFound(
                "the source pane or session changed".into(),
            ))
        }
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

impl Runtime {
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

    pub(crate) fn pane_spawn_gate(
        &self,
        c: &Caller,
        method: &str,
        p: &Value,
    ) -> Option<Result<(), ErrorBody>> {
        let (pane, session) = crate::access::spawn_source(c)?;
        let denied = |reason: &str| Some(Err(err("denied", format!("{method}: {reason}"))));
        match method {
            "pane.new" | "session.create" => {
                crate::orch_view::explicit_intent(method, p).map_or(Some(Ok(())), denied)
            }
            "pane.split" if !p["env"].is_null() => {
                denied("a pane token cannot set the split environment")
            }
            "pane.split" if self.anchor_in_tree(pane, session, p["pane"].as_str()) => Some(Ok(())),
            "pane.split" => denied("a pane token may split only its own pane or a pane it started"),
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
            "session.read" | "session.screen" | "session.wait" | "session.send_text"
            | "session.send_key" | "session.type_text" | "session.close" => {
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
            None => origin.check_pane(&model, &origin.pane).and_then(|()| {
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

    pub(crate) fn invoke_pane_spawn(
        self: &Arc<Self>,
        caller: &Caller,
        method: &str,
        p: Value,
        approved: bool,
    ) -> CallResult {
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
        };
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
        let result = with_origin(&self.pane_tree, origin, || self.call(method, p));
        // Any early failure before a program started (a refusal, a bad parameter, a taken name, a
        // failed fork) gives the person's yes back: they are not asked twice for nothing.
        if result.is_err()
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
