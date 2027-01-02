//! The Teamwork pack: delegation, handover, results, mail, fan-out, dispatch, tasks, threads,
//! context and the usage ledger. With the pack on, its actions behave as they did before packs
//! existed.
//!
//! What it owns: the tables of tasks, fans and mail behind one leaf lock (`agents::team`, reached
//! by `Runtime::x_team`), each agent's queued replies, wake policy and mail grants (in that agent's
//! slot), the task records on disk (`runs/tasks.jsonl`), the routing of its actions, the
//! automatic-dispatch timer (the supervisor no longer names it), the usage ledger, its `more/` file
//! (`teamwork.json`, the dispatch policy), the publish confirmations, its live objects, its store
//! report and the thaw after a handoff that did not happen. Approval routing, grants and decisions
//! are core's: a prompt that waits for a person is routed and answered with the pack off as well.
//!
//! Turning the pack off stops coordination, not agents: the agents a task started are core
//! agents and keep running; no timer of this pack runs while it is off and its actions refuse.

use std::{
    path::Path,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::ctx::PackRunCtx;
use serde_json::{Value, json};

use super::{
    Owner,
    hooks::{AgentClosed, AgentFacts, PackHooks, StoreStatus},
    owner_of,
    slots::Slots,
    store_files::TeamworkData,
};
use crate::{
    agents::{dispatch, task::is_terminal, team::TeamState},
    lockrank::{Ranked, rank},
    runtime::{CallResult, HANDED_OFF, Runtime, more_store::Pack},
    sync::LockExt,
};

/// How often automatic dispatch is considered (the supervisor ticks every 100 ms).
const DISPATCH_EVERY: Duration = Duration::from_secs(5);

pub(crate) struct TeamworkPack {
    /// The runtime, noted at boot: `thaw` writes the task records through it. Weak: the runtime
    /// owns the pack.
    rt: OnceLock<Weak<Runtime>>,
    /// Tasks, fans and mail. A leaf (`Runtime::x_team`).
    pub(crate) team: Ranked<TeamState>,
    /// The thread that types queued replies is running.
    pub(crate) pump: AtomicBool,
    /// The usage ledger (`usage/`), read from disk on first use.
    pub(crate) usage: crate::usage::Usage,
    /// `more/teamwork.json`.
    file: Arc<Pack<TeamworkData>>,
    /// The open publish confirmations (`publish.confirm`): in memory only, single use.
    confirms: Mutex<dispatch::Live>,
    /// An automatic dispatch pass is on the worker pool right now.
    dispatching: AtomicBool,
    /// The file of waiting messages and task texts: one writer, none after a handoff.
    pub(crate) waiting_io: Mutex<crate::agents::waiting_store::Io>,
    /// Waiting messages of agents whose record went away: the next write keeps them as unsent.
    /// Only pushed to and taken whole, never held while another lock is taken.
    pub(crate) retired: Mutex<Vec<crate::agents::waiting_store::Retired>>,
}

impl TeamworkPack {
    pub(crate) fn new(state_dir: Option<&Path>, file: Arc<Pack<TeamworkData>>) -> Self {
        Self {
            rt: OnceLock::new(),
            team: Ranked::with_default(rank::PACK_LEAF, "teamwork.team"),
            pump: AtomicBool::new(false),
            usage: crate::usage::Usage::new(state_dir.map(Path::to_path_buf)),
            file,
            confirms: Mutex::default(),
            dispatching: AtomicBool::new(false),
            waiting_io: Mutex::default(),
            retired: Mutex::default(),
        }
    }

    /// Marks an automatic dispatch pass as in flight; false when one already is.
    pub(crate) fn begin_dispatch(&self) -> bool {
        !self.dispatching.swap(true, Ordering::AcqRel)
    }

    pub(crate) fn end_dispatch(&self) {
        self.dispatching.store(false, Ordering::Release);
    }

    fn runtime(&self) -> Option<Arc<Runtime>> {
        self.rt.get().and_then(Weak::upgrade)
    }
}

impl Runtime {
    /// Teamwork's `more/` file (the dispatch policy).
    pub(crate) fn teamwork_file(&self) -> &Pack<TeamworkData> {
        &self.packs.teamwork().file
    }

    /// The open publish confirmations.
    pub(crate) fn publish_confirms(&self) -> &Mutex<dispatch::Live> {
        &self.packs.teamwork().confirms
    }
}

/// Whether the pack's own routes serve `action`. The `task.*` work-item actions that Teamwork
/// owns but the work store serves (`work_api`) are not routed here: they stay with the dispatch
/// arm that always served them, and the owner gate still refuses them when the pack is off.
fn routed(action: &str) -> bool {
    crate::usage::handles(action)
        || crate::runtime::families::handles(action)
        || ((crate::agents::handles(action) || action.starts_with("agent."))
            && !crate::work_api::handles(action))
}

impl PackHooks for TeamworkPack {
    fn id(&self) -> &'static str {
        "teamwork"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn boot(&self, ctx: &PackRunCtx) {
        let rt = ctx.as_runtime_arc();
        let _ = self.rt.set(Arc::downgrade(rt));
        // On or off, and before any task id is handed out, so a new task never reuses a finished
        // one's. Only the owner of the directory reads it back as its own (and later writes it).
        if rt.owns_state_dir() {
            rt.restore_tasks();
            rt.load_waiting();
        }
    }

    fn handles(&self, action: &str) -> bool {
        owner_of(action) == Some(Owner::Pack("teamwork")) && routed(action)
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        // The order the actions were served in before: the ledger, the families
        // (dispatch, tasks, context), the agent extension table, then the rest of `agent.*`.
        if crate::usage::handles(action) {
            rt.usage_call(action, params)
        } else if crate::runtime::families::handles(action) {
            rt.more_call(action, params)
        } else if crate::agents::handles(action) {
            rt.ext_call(action, params)
        } else {
            rt.agent_call(action, params)
        }
    }

    fn tick_interval(&self) -> Option<Duration> {
        Some(DISPATCH_EVERY)
    }

    /// The one place automatic dispatch is driven from. It runs under admission like every other
    /// background pass, so a runtime that is shutting down starts nothing.
    fn tick(&self, ctx: &PackRunCtx) {
        if let Ok(admission) = ctx.admit() {
            let _scope = admission.enter();
            dispatch::auto_tick(ctx.as_runtime_arc());
        }
    }

    fn health(&self) -> Option<Value> {
        Some(json!(if self.team.is_poisoned() {
            "poisoned"
        } else {
            "ok"
        }))
    }

    fn store_status(&self) -> StoreStatus {
        // The pack's `more/` file is reported by core under `more`, with the other five.
        StoreStatus {
            poisoned: if self.team.is_poisoned() {
                vec!["teamwork"]
            } else {
                vec![]
            },
            ..Default::default()
        }
    }

    fn repair(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        crate::unpoison!(out, "more_plive" => self.confirms, "teamwork" => self.team);
        out
    }

    fn standing_work(&self) -> bool {
        self.file.d.locked().dispatch.policy.mode == "auto"
    }

    /// Task records (`runs/tasks.jsonl`) are written only by the runtime that owns the state
    /// directory, so a handoff needs no action for them (`owns_state_dir`). The usage ledger has
    /// no such guard — it writes `usage.json` on every record — so it must be sealed here, or the
    /// old daemon would write over the successor's file after a live handoff.
    fn freeze(&self, reason: &str) {
        self.usage.freeze(reason);
        if let Ok(mut io) = self.waiting_io.lock() {
            io.handed_off = true;
        }
    }

    /// A handoff that did not happen: what changed while the directory was not ours was not
    /// written, so the usage ledger and every task record are written again.
    fn thaw(&self, reason: &str) {
        if reason != HANDED_OFF {
            return;
        }
        self.usage.thaw(reason);
        if let Ok(mut io) = self.waiting_io.lock() {
            // The file may have changed while it was not ours: write it again.
            io.handed_off = false;
            io.last = None;
        }
        if let Some(rt) = self.runtime() {
            rt.persist_all_tasks();
            rt.persist_waiting();
        }
    }

    fn privacy_delete(&self, kind: &str) -> Option<Vec<String>> {
        if kind != "agent_tasks" {
            return None;
        }
        Some(match self.runtime() {
            Some(rt) => {
                let mut problems: Vec<String> = rt
                    .erase_task_bodies_preserving_requests()
                    .err()
                    .map(|e| vec![format!("tasks: could not erase task bodies safely ({e})")])
                    .unwrap_or_default();
                problems.extend(rt.erase_waiting());
                problems
            }
            None => vec!["tasks: Teamwork runtime is unavailable".into()],
        })
    }

    fn live_objects(&self) -> Vec<Value> {
        let i = self.team.locked();
        let mut out: Vec<Value> = i
            .tasks
            .iter()
            .filter(|(_, t)| !is_terminal(&t.status) || t.status == "suspended")
            .map(|(id, t)| {
                let kind = match (&t.ext, t.kind) {
                    (Some(_), _) => "task",
                    (None, "handover") => "handover",
                    (None, _) => "delegation",
                };
                json!({"kind": kind, "id": id, "status": t.status})
            })
            .collect();
        out.extend(
            i.fans
                .iter()
                .filter(|(_, f)| {
                    f.attempts
                        .iter()
                        .any(|a| matches!(a.status.as_str(), "pending" | "started"))
                })
                .map(|(id, _)| json!({"kind": "fan", "id": id})),
        );
        out.sort_by_key(|v| v["id"].as_str().map(str::to_owned));
        out
    }

    fn on_agent_closed(&self, name: &str, session: &str) -> AgentClosed {
        self.team.locked().agent_closed(name, session)
    }

    fn on_agent_renamed(&self, from: &str, to: &str) {
        self.team.locked().agent_renamed(from, to);
    }

    fn on_agent_cancel(&self, session: &str, task: &str, confirmed: bool) {
        self.team.locked().agent_cancelled(session, task, confirmed);
    }

    fn agent_facts(&self, name: &str, session: &str, slots: Option<&Slots>) -> AgentFacts {
        self.team.locked().facts(name, session, slots)
    }

    fn mail_facts(&self, name: &str) -> Option<super::hooks::MailFacts> {
        self.team.locked().mail_facts(name)
    }

    fn inbox_items(&self) -> Vec<super::hooks::InboxEntry> {
        self.team.locked().unread_mail()
    }

    fn assigned_objective(&self, ag: &crate::agent::Agent) -> Option<(String, String)> {
        let team = self.team.locked();
        let (id, task) = team.current_assignment(&ag.name, &ag.session)?;
        let ext = task.ext.as_ref()?;
        if ext.run_id.as_deref() != Some(ag.run.id.as_str())
            || ext
                .submission
                .is_some_and(|g| g != ag.submission_generation)
            || task.summary.is_empty()
        {
            return None;
        }
        Some((id.clone(), task.summary.clone()))
    }

    fn task_ends(&self, task: &str) -> Option<(String, String)> {
        let i = self.team.locked();
        let t = i.tasks.get(task)?;
        Some((t.parent_session.clone(), t.child_session.clone()))
    }

    /// Task history is durable, but live drivers, private mail and dispatch are process-owned.
    fn handoff_blockers(&self) -> Vec<String> {
        let state = self.team.locked();
        let unfinished = state.tasks.values().any(|task| {
            !(is_terminal(&task.status)
                || matches!(task.status.as_str(), "closed" | "parent_closed"))
        });
        let live_fan = state.fans.values().any(|fan| {
            fan.advancing
                || fan.attempts.iter().any(|attempt| {
                    attempt.status == "pending" || (attempt.status == "started" && !attempt.ended)
                })
        });
        let unread = state.mail.values().flatten().any(|mail| !mail.seen);
        // Said on its own when that is all there is: a message waits for an agent that is busy.
        let waiting_messages = self.pump.load(Ordering::Acquire);
        if waiting_messages
            && !(unfinished || state.bare_deliveries != 0 || live_fan || unread)
            && !self.dispatching.load(Ordering::Acquire)
        {
            return vec![
                "A message is waiting for a busy agent; it is kept, and the update can go ahead once it has been sent"
                    .into(),
            ];
        }
        if unfinished
            || state.bare_deliveries != 0
            || live_fan
            || unread
            || self.pump.load(Ordering::Acquire)
            || self.dispatching.load(Ordering::Acquire)
        {
            vec![
                "Teamwork has unfinished work or unread mail; reconcile it before handing off"
                    .into(),
            ]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack-routed action is never one an arm after the pack's would have served first, and
    /// everything the pack owns is served by the pack or by the work-item arm.
    #[test]
    fn every_owned_action_has_exactly_the_route_it_had() {
        for a in crate::runtime::ACTIONS.iter() {
            let m = a.name;
            if owner_of(m) != Some(Owner::Pack("teamwork")) || !routed(m) {
                assert!(
                    owner_of(m) != Some(Owner::Pack("teamwork")) || crate::work_api::handles(m),
                    "{m} is owned by Teamwork but neither the pack nor the work arm serves it"
                );
                continue;
            }
            let between = crate::keyactions::handles(m)
                || crate::running::handles(m)
                || crate::screen_sync::handles(m)
                || crate::bulk::handles(m)
                || m.starts_with("request.")
                || crate::approvals::handles(m)
                || crate::remote::hosts::handles(m)
                || crate::runtime::scripting::handles(m)
                || m.starts_with("plugin.")
                || m.starts_with("settings.");
            assert!(
                !between,
                "{m} was served by an arm between the pack and the agent arms"
            );
        }
    }
}
