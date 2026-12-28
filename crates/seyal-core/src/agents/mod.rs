//! Agent orchestration actions layered on `agent.*` (M05/M06/M07).
//!
//! Every result separates what was *observed* (screen, process table, git) from what an agent or
//! client *claimed* (reports, metadata, mail, results): look for the `source` field. Nothing here
//! approves anything by itself; a blocked prompt is answered only by an explicit action bound to the
//! exact prompt the caller saw.
//!
//! Layout: this file holds shared state, dispatch and helpers; `ext/*` hold one feature family each.

pub(crate) mod acp;
pub(crate) mod hook_join;
pub(crate) mod screen_reply;

use crate::sync::LockExt;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    agent::{Source, State},
    agents_api::StateEvidence,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
};

pub(crate) mod approval;
pub mod attrib;
pub mod discover;
pub mod dispatch;
mod drivers;
mod handover;
mod handover_preview;
pub mod identify;
pub mod integ;
pub(crate) mod launch;
pub(crate) mod lifecycle;
pub(crate) mod live_adoption;
pub mod manifest;
pub mod mcp_registration;
mod meta;
mod ops;
mod orch;
pub(crate) mod places;
pub mod profile;
mod profile_store;
pub(crate) mod runs;
pub(crate) mod ship;
pub(crate) mod spawn;
pub(crate) mod task;
mod task_await;
mod task_borrowed;
mod task_budget;
mod task_cancel;
mod task_limits;
mod task_model;
mod task_ready;
mod task_receipt;
mod task_reply;
mod task_scope;
mod task_shape;
mod task_store;
mod task_table;
mod task_verify;
mod task_view;
mod task_watch;
pub(crate) mod team;
pub(crate) mod transcript;
pub(crate) mod workflow;

/// Automation will not type into a prompt a person touched this recently.
pub(crate) const HUMAN_GRACE: Duration = Duration::from_secs(3);

pub(crate) const NAMES: &[&str] = &[
    "run.list",
    "run.get",
    "run.timeline",
    "run.reply",
    "run.changes",
    "run.scan",
    "run.export",
    "run.pin",
    "run.resume",
    "run.takeover",
    "run.prune",
    // wrapped existing actions (guards, report-file polling, env injection)
    "agent.start",
    "agent.get",
    "agent.list",
    "agent.wait",
    "agent.prompt",
    "agent.screen_reply_challenge",
    "agent.interrupt",
    "agent.close",
    "agent.close_impact",
    "agent.handover",
    "agent.handover.preview",
    "agent.handovers",
    "agent.await",
    "agent.reply",
    "agent.result",
    "agent.guide",
    "agent.task",
    "agent.await",
    "agent.task_cancel",
    // new
    "agent.label",
    "agent.rename",
    "agent.describe",
    "agent.meta",
    "agent.read",
    "agent.keys",
    "agent.blocked",
    "agent.answer",
    "agent.grant",
    "agent.approvals",
    "agent.attach",
    "agent.release",
    "agent.focus",
    "agent.manifest",
    "agent.manifest_load",
    "agent.manifest_rollback",
    "agent.explain",
    "agent.discover",
    "agent.auto_detect",
    "agent.presets",
    "agent.start_preset",
    "agent.delegate",
    "agent.delegation",
    "agent.delegation_result",
    "agent.cancel",
    "agent.children",
    "agent.rollup",
    "agent.inbox",
    "agent.settle",
    "agent.mark_unread",
    "agent.snooze",
    "agent.queue_reply",
    "agent.queue_list",
    "agent.mail_send",
    "agent.mail_read",
    "agent.mail_ack",
    "agent.mail_policy",
    "agent.mail_grant",
    "fan.start",
    "fan.status",
    "fan.compare",
    "fan.select",
    "fan.verify",
    "review.comment",
    "review.list",
    "review.send",
    "ship.preview",
    "ship.commit",
    "ship.push",
    "ship.pr",
    "ship.merge_check",
    "ship.merge",
];

pub fn handles(m: &str) -> bool {
    NAMES.contains(&m)
}

thread_local! {
    static SPAWN_ENV: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Environment for the session being created on this thread (set only around `agent.start`).
pub(crate) fn spawn_env() -> Vec<(String, String)> {
    SPAWN_ENV.with(|e| e.borrow().clone())
}

struct EnvGuard<'a> {
    rt: &'a Runtime,
    id: String,
    previous: Vec<(String, String)>,
}
impl<'a> EnvGuard<'a> {
    fn set(rt: &'a Runtime, id: String, env: Vec<(String, String)>) -> Self {
        let previous = SPAWN_ENV.with(|e| e.replace(env));
        Self { rt, id, previous }
    }
}
impl Drop for EnvGuard<'_> {
    fn drop(&mut self) {
        self.rt.forget_launch(&self.id);
        SPAWN_ENV.with(|e| e.replace(std::mem::take(&mut self.previous)));
    }
}

pub(crate) use crate::platform::now_ms;

/// Strips control characters (keeping `\n` and `\t` only when `multiline`) and bounds length.
pub(crate) fn sanitize(s: &str, max: usize, multiline: bool) -> String {
    crate::redact::sanitize_text(s, max, multiline)
}

pub(crate) fn sha_hex(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A new report token. An error means the system has no randomness: nothing is started or
/// issued with a guessable one.
pub(crate) fn random_token() -> std::io::Result<String> {
    crate::private::random_hex(16)
}

/// Whether a presented agent token is the stored one. A record with no token (its randomness
/// failed) matches nothing, not even an empty presentation.
pub(crate) fn token_matches(stored: &str, presented: &str) -> bool {
    !stored.is_empty() && crate::private::ct_eq(stored.as_bytes(), presented.as_bytes())
}

/// The furthest a caller that is neither the agent's pane nor holder of its token may move a
/// report or metadata `seq` ahead of the last one kept (HNB-10).
pub(crate) const SEQ_JUMP_MAX: u64 = 1 << 20;

/// Whether `seq` is 0 (unsequenced) or at most [`SEQ_JUMP_MAX`] past `last`.
pub(crate) fn seq_in_bounds(last: u64, seq: u64) -> bool {
    seq == 0 || seq <= last.saturating_add(SEQ_JUMP_MAX)
}

// ---------------------------------------------------------------- state

pub(crate) struct Meta {
    pub value: Value,
    pub expires: Option<Instant>,
}

#[derive(Clone)]
pub(crate) struct InitialPromptReceipt {
    pub run_id: String,
    pub status: String,
    pub reason: String,
}

/// Per-agent extension state. Tied to one session: when a different session occupies the same
/// agent name, this is dropped (names and labels expire with their occupant).
pub(crate) struct Per {
    pub session: String,
    pub child_pid: Option<u32>,
    pub alias: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub private: bool,
    pub meta: BTreeMap<String, Meta>,
    pub meta_seq: u64,
    pub holder: Option<String>,
    pub token: String,
    pub report_path: Option<std::path::PathBuf>,
    pub report_file_disabled: bool,
    pub report_offset: u64,
    pub report_file_epoch: u64,
    pub report_seq: u64,
    pub report_append_seq: u64,
    pub report_done: bool,
    pub control_path: Option<std::path::PathBuf>,
    pub control_seq: u64,
    /// Last turn id the agent reported (`turn` field), when it negotiated turn_ids.
    pub turn: Option<String>,
    pub cancel_acked: bool,
    pub turns: u64,
    pub reports_rejected: u64,
    pub last_state: Option<String>,
    pub saw_work: bool,
    pub unread: bool,
    pub settled_by: Option<(String, u64)>,
    pub unread_by: Option<(String, u64)>,
    pub snoozed_until: Option<u64>,
    pub stopped_since: Option<u64>,
    pub initial_prompt: Option<InitialPromptReceipt>,
    /// Where the agent works: its fixed home and the repositories its process entered.
    pub places: places::Places,
    /// What packs keep about this agent: theirs to read, not core's. Same lock, same lifetime.
    pub slots: crate::packs::slots::Slots,
}

impl Per {
    fn new(session: &str) -> Per {
        Per {
            session: session.into(),
            child_pid: None,
            alias: None,
            labels: BTreeMap::new(),
            private: false,
            meta: BTreeMap::new(),
            meta_seq: 0,
            holder: None,
            // No randomness: no token, which `token_matches` never accepts.
            token: random_token().unwrap_or_default(),
            report_path: None,
            report_file_disabled: false,
            report_offset: 0,
            report_file_epoch: 0,
            report_seq: 0,
            report_append_seq: 0,
            report_done: false,
            control_path: None,
            control_seq: 0,
            turn: None,
            cancel_acked: false,
            turns: 0,
            reports_rejected: 0,
            last_state: None,
            saw_work: false,
            unread: false,
            settled_by: None,
            unread_by: None,
            snoozed_until: None,
            stopped_since: None,
            initial_prompt: None,
            places: places::Places::default(),
            slots: Default::default(),
        }
    }
}

/// Core's agent state, behind `ext.inner`. What a pack keeps is in the pack, or in an agent's
/// `slots` when it belongs to one agent.
#[derive(Default)]
pub(crate) struct Inner {
    pub per: HashMap<String, Per>,
    pub manifest: manifest::Store,
    /// Pane a pane was opened from (by an agent or on its behalf).
    pub pane_parent: HashMap<String, String>,
    /// Subagents each agent reported (claims), by the session they were claimed in.
    pub subagents: crate::activity::Subs,
    /// What the supervisor tick last looked at per agent; unchanged agents are not sampled again.
    pub observed: HashMap<String, crate::activity::Obs>,
    /// Approval routing of child agents' prompts: grants, open routes, decisions (AGT-069).
    pub approvals: approval::Routes,
    /// What probing an installed program printed (`--help`, `--version`), by probe: a `control`
    /// caller runs the program and refreshes it, a read caller is served this (HND-05).
    pub probes: HashMap<String, Option<String>>,
}

#[derive(Default)]
pub struct Ext {
    pub(crate) inner: Mutex<Inner>,
}

impl Ext {
    /// Agent state that starts from `manifest` (the bundled profiles plus the person's own).
    pub(crate) fn new(manifest: manifest::Store) -> Ext {
        Ext {
            inner: Mutex::new(Inner {
                manifest,
                ..Default::default()
            }),
        }
    }
}

impl Runtime {
    pub(crate) fn x_session(&self, name: &str) -> Result<String, ErrorBody> {
        let sid = self
            .agents
            .locked()
            .get(name)
            .map(|a| a.session.clone())
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &sid, None)?;
        Ok(sid)
    }

    pub(crate) fn check_agent_session(
        &self,
        name: &str,
        sid: &str,
        expected: Option<&str>,
    ) -> Result<(), ErrorBody> {
        if expected.is_some_and(|expected| expected != sid) {
            return Err(err(
                "agent_replaced",
                format!("agent {name} changed sessions"),
            ));
        }
        // Sampling may already hold the registry. The exact session, including a headless
        // one, must pass the same caller-ownership check without re-entering that lock.
        self.check_spawn_session(sid)
    }

    /// The existing `agent.get` view (state, source, text); no ext hooks.
    /// Manifest detection can only *raise* a block (a safety signal); it never hides one.
    pub(crate) fn x_view(self: &Arc<Self>, name: &str) -> CallResult {
        let mut view = match self.agent_json(name, true, None) {
            Ok(view) => view,
            Err(error) if error.code == "foreground_changed" => {
                let agents = self.agents.locked();
                let agent = agents
                    .get(name)
                    .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
                let mut view = self.agent_view_identity(agent);
                view["text"] = json!("");
                view["state"] = json!(State::Unknown);
                view["source"] = json!(Source::Observed);
                view["lifecycle_state"] = json!(State::Unknown);
                view["lifecycle_source"] = json!(Source::Observed);
                view["process"] = json!({"exited": false});
                view["submission_settled"] = json!(false);
                view["wait"] = agent
                    .report
                    .as_ref()
                    .and_then(|report| report.wait.as_ref())
                    .map(|wait| wait.to_json(0))
                    .unwrap_or(Value::Null);
                view
            }
            Err(error) => return Err(error),
        };
        if let Some(session) = view["session"].as_str() {
            let facts = self.packs.agent_facts(self, name, session, None);
            if let Some(mail) = facts.mail {
                view["mail"] = json!({
                    "unread_count": mail.unread_count,
                    "unwoken_count": mail.unwoken_count,
                    "last_unwoken_reason": mail.last_unwoken_reason,
                });
            }
        }
        if view["driver"] == "acp" {
            self.add_initial_prompt(&mut view);
            return Ok(view);
        }
        view["approval_pending"] = json!(
            self.agents
                .locked()
                .get(name)
                .is_some_and(|agent| agent.approval_guard.is_some())
        );
        self.add_reported_turn(name, &mut view);
        self.add_initial_prompt(&mut view);
        self.add_blocked_request(&mut view);
        Ok(view)
    }

    fn x_view_in_session(self: &Arc<Self>, name: &str, expected: Option<&str>) -> CallResult {
        self.retry_agent_sample(name, expected, |sid| {
            self.x_view_with_evidence(name, Some(sid))
                .map(|(view, _)| view)
        })
    }

    fn x_view_with_evidence(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(Value, StateEvidence), ErrorBody> {
        let (mut v, evidence) = self.agent_json_with_evidence(name, true, expected)?;
        self.add_reported_turn(name, &mut v);
        self.add_initial_prompt(&mut v);
        self.add_blocked_request(&mut v);
        Ok((v, evidence))
    }

    fn add_initial_prompt(&self, view: &mut Value) {
        let (Some(name), Some(session), Some(run_id)) = (
            view["agent"].as_str(),
            view["session"].as_str(),
            view["run_id"].as_str(),
        ) else {
            return;
        };
        let receipt = self
            .ext
            .inner
            .locked()
            .per
            .get(name)
            .filter(|per| per.session == session)
            .and_then(|per| per.initial_prompt.as_ref())
            .filter(|receipt| receipt.run_id == run_id)
            .cloned();
        if let Some(receipt) = receipt {
            view["initial_prompt"] = json!({"status": receipt.status, "reason": receipt.reason});
        }
    }

    fn add_reported_turn(&self, name: &str, v: &mut Value) {
        let turn = self
            .ext
            .inner
            .locked()
            .per
            .get(name)
            .filter(|p| v["session"].as_str() == Some(p.session.as_str()))
            .and_then(|p| p.turn.clone());
        if let Some(t) = turn {
            v["turn"] = json!({"id": t, "source": "reported"});
        }
    }

    /// Runs `f` on the agent's ext state, replacing it when another session now holds the name.
    pub(crate) fn x_per<T>(&self, name: &str, session: &str, f: impl FnOnce(&mut Per) -> T) -> T {
        crate::lockrank::before_unranked("ext.inner", crate::lockrank::rank::PACK_LEAF);
        let mut g = self.ext.inner.locked();
        let p = g
            .per
            .entry(name.to_string())
            .or_insert_with(|| Per::new(session));
        if p.session != session {
            *p = Per::new(session);
        }
        f(p)
    }

    /// Like [`Self::x_per`] for a caller that looked the session up earlier: does nothing when
    /// `name` has another occupant by now, whose record `x_per` would replace.
    pub(crate) fn x_per_of<T>(
        &self,
        name: &str,
        session: &str,
        f: impl FnOnce(&mut Per) -> T,
    ) -> Option<T> {
        crate::lockrank::before_unranked("ext.inner", crate::lockrank::rank::PACK_LEAF);
        let mut g = self.ext.inner.locked();
        g.per.get_mut(name).filter(|p| p.session == session).map(f)
    }

    pub(crate) fn x_inner<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        crate::lockrank::before_unranked("ext.inner", crate::lockrank::rank::PACK_LEAF);
        f(&mut self.ext.inner.locked())
    }

    /// View plus ext bookkeeping (identity, unread transitions). Returns (view, session).
    fn lifecycle_settled(view: &Value) -> bool {
        view["process"]["exited"] == true || view["submission_settled"] == true
    }

    pub(crate) fn x_state(self: &Arc<Self>, name: &str) -> Result<(Value, String), ErrorBody> {
        self.x_state_in_session(name, None)
    }

    pub(super) fn x_state_in_session(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(Value, String), ErrorBody> {
        if self.is_acp(name) {
            let sid = self.x_session(name)?;
            self.check_agent_session(name, &sid, expected)?;
            return self
                .structured_view(name, Some(&sid), true)
                .map(|v| (v, sid));
        }
        self.x_state_with_evidence(name, expected)
            .map(|(view, session, _)| (view, session))
    }

    pub(crate) fn x_state_with_evidence(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(Value, String, StateEvidence), ErrorBody> {
        self.retry_agent_sample(name, expected, |sid| {
            self.sample_state_with_evidence(name, sid)
                .map(|(view, evidence)| (view, sid.to_owned(), evidence))
        })
    }

    fn sample_state_with_evidence(
        self: &Arc<Self>,
        name: &str,
        sid: &str,
    ) -> Result<(Value, StateEvidence), ErrorBody> {
        self.poll_report(name, Some(sid))?;
        let (v, evidence) = self.x_view_with_evidence(name, Some(sid))?;
        let session = self.get(sid)?;
        let st = v["lifecycle_state"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        let agents = self.agents.locked();
        let agent = agents
            .get(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &agent.session, Some(sid))?;
        evidence.check_agent(agent)?;
        if st == "idle" && !session.matches_screen(evidence.screen_generation, false) {
            return Err(err(
                "screen_changed",
                "terminal changed during state sampling",
            ));
        }
        let can_finish = v["lifecycle_source"] == "observed"
            || agent.submission_report.as_ref().is_some_and(|report| {
                report.state.to_string_lower() == st
                    && report.is_fresh(Instant::now(), self.report_limits())
            });
        self.x_per(name, sid, |_| ());
        let checkpoint = self.note_state(name, sid, &st, can_finish);
        drop(agents);
        if let Some((dir, turn)) = checkpoint {
            self.queue_checkpoint(name, &st, dir, turn);
        }
        Ok((v, evidence))
    }

    /// The state last recorded for this agent's session: set as soon as a report arrives (see
    /// `note_reported`) and when the state is looked at. `None` before either.
    pub(crate) fn x_last_state(&self, name: &str, sid: &str) -> Option<crate::agent::State> {
        use crate::agent::State;
        let last = self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == sid)
                .and_then(|p| p.last_state.clone())
        })?;
        Some(match last.as_str() {
            "idle" => State::Idle,
            "working" => State::Working,
            "blocked" => State::Blocked,
            "done" => State::Done,
            "failed" => State::Failed,
            _ => State::Unknown,
        })
    }

    /// Records a state the agent was seen in or reported, and what follows from a turn that
    /// ended (unread mark, turn count, the opt-in checkpoint). Only touches the record of this
    /// exact session: a replaced agent's record is never reset from here.
    fn note_state(
        &self,
        name: &str,
        sid: &str,
        st: &str,
        can_finish: bool,
    ) -> Option<(std::path::PathBuf, u64)> {
        self.x_inner(|i| {
            let p = i.per.get_mut(name).filter(|p| p.session == sid)?;
            // A screen not yet settled reads `unknown` for a moment between working and idle;
            // that is not the end of the turn, and it must not hide the turn's end behind it.
            if st == "unknown" && p.last_state.as_deref() == Some("working") {
                return None;
            }
            let prev = p.last_state.replace(st.to_string());
            let mut fired = None;
            if st == "working" {
                p.saw_work = true;
                p.settled_by = None;
                p.unread = false;
            } else if can_finish
                && prev.as_deref() != Some(st)
                && p.saw_work
                && matches!(st, "idle" | "done" | "failed")
                && prev.as_deref() == Some("working")
            {
                p.unread = true;
                p.unread_by = None;
                p.turns += 1;
                fired = self
                    .packs
                    .checkpoint_dir(self, &p.slots)
                    .map(|d| (d, p.turns));
            }
            if can_finish && st == "done" && prev.as_deref() != Some("done") {
                p.unread |= p.saw_work;
            }
            fired
        })
    }

    /// A report arrived (agent.report, report file or in-band): apply its state transition now.
    pub(crate) fn note_reported(
        &self,
        name: &str,
        sid: &str,
        state: crate::agent::State,
        correlated: bool,
    ) -> Option<(std::path::PathBuf, u64)> {
        if matches!(
            state,
            crate::agent::State::Working
                | crate::agent::State::Idle
                | crate::agent::State::Blocked
                | crate::agent::State::Done
                | crate::agent::State::Failed
        ) {
            self.note_state(name, sid, state.to_string_lower(), correlated)
        } else {
            None
        }
    }

    /// A turn boundary was seen: snapshot the directory the agent asked to have kept. The Git
    /// work runs on its own short thread (at most a few at once), never on the caller's.
    pub(crate) fn queue_checkpoint(
        self: &Arc<Self>,
        name: &str,
        st: &str,
        dir: std::path::PathBuf,
        turn: u64,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        const MAX_RUNNING: usize = 4;
        if RUNNING.fetch_add(1, SeqCst) >= MAX_RUNNING {
            RUNNING.fetch_sub(1, SeqCst);
            self.emit(
                "checkpoint.auto_failed",
                json!({"agent": name, "error": "too many checkpoints in progress"}),
            );
            return;
        }
        let (rt, name, st) = (self.clone(), name.to_string(), st.to_string());
        // Tracked: shutdown joins it (it runs git and emits events).
        crate::runtime::lifecycle::spawn_tracked_in(&self.life, move || {
            let note =
                json!({"agent": name, "state": st, "turn_count": turn, "source": "observed"})
                    .to_string();
            match crate::vcs::checkpoint_create_noted(&dir, &format!("turn-{turn}"), &note) {
                Ok(id) => rt.emit(
                    "checkpoint.auto",
                    json!({"agent": name, "id": id, "turn": turn}),
                ),
                Err(e) => rt.emit(
                    "checkpoint.auto_failed",
                    json!({"agent": name, "error": sanitize(&e, 300, false)}),
                ),
            }
            RUNNING.fetch_sub(1, SeqCst);
        });
    }

    /// Turns automatic turn-boundary checkpoints on (a directory) or off (None) for an agent.
    pub(crate) fn set_auto_checkpoint(
        &self,
        name: &str,
        dir: Option<std::path::PathBuf>,
    ) -> Result<(), ErrorBody> {
        let sid = self.x_session(name)?;
        if let Some(d) = &dir
            && !d.is_dir()
        {
            return Err(err("invalid_params", "path must be an existing directory"));
        }
        self.x_per(name, &sid, |p| {
            p.slots.get_mut::<ship::CheckpointSlot>().dir = dir;
        });
        Ok(())
    }

    /// Refuses when another holder controls the agent (AGT-011).
    pub(crate) fn x_guard(
        self: &Arc<Self>,
        name: &str,
        holder: Option<&str>,
    ) -> Result<(Value, String), ErrorBody> {
        self.x_guard_in_session(name, holder, None)
    }

    fn x_guard_in_session(
        self: &Arc<Self>,
        name: &str,
        holder: Option<&str>,
        expected: Option<&str>,
    ) -> Result<(Value, String), ErrorBody> {
        if self.is_acp(name) {
            let (view, sid) = self.x_state_in_session(name, expected)?;
            self.x_check_holder(name, &sid, holder)?;
            return Ok((view, sid));
        }
        self.x_guard_with_evidence(name, holder, expected)
            .map(|(view, session, _)| (view, session))
    }

    fn x_guard_with_evidence(
        self: &Arc<Self>,
        name: &str,
        holder: Option<&str>,
        expected: Option<&str>,
    ) -> Result<(Value, String, StateEvidence), ErrorBody> {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        self.x_check_holder(name, &sid, holder)?;
        let (view, sid, evidence) = self.x_state_with_evidence(name, Some(&sid))?;
        self.x_check_holder(name, &sid, holder)?;
        Ok((view, sid, evidence))
    }

    pub(crate) fn x_check_holder(
        &self,
        name: &str,
        sid: &str,
        holder: Option<&str>,
    ) -> Result<(), ErrorBody> {
        let h = self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == sid)
                .and_then(|p| p.holder.clone())
        });
        if let Some(h) = h
            && holder != Some(h.as_str())
        {
            return Err(err(
                "taken_over",
                format!("{name} is controlled by {h}; automation is refused until it is released"),
            ));
        }
        Ok(())
    }

    /// Whether `force` (accept merging into a person's text) is honoured: only for a person. A
    /// token, an MCP grant or a pane's own token is automation and gets `denied`.
    pub(crate) fn force_allowed(force: bool) -> Result<bool, ErrorBody> {
        let caller = crate::access::current();
        if force && (caller.is_grant() || caller.restricted() || !caller.has("approve")) {
            return Err(err(
                "denied",
                "force merges text into a person's draft and is only for a person (it needs the approve scope)",
            ));
        }
        Ok(force)
    }

    /// Refuses to type over a person's draft unless forced.
    pub(crate) fn x_human_check(&self, sid: &str, force: bool) -> Result<(), ErrorBody> {
        let force = Self::force_allowed(force)?;
        let s = self.get(sid)?;
        if !force && s.human_idle().is_some_and(|d| d < HUMAN_GRACE) {
            return Err(err(
                "human_active",
                "a person is typing in this session; retry later",
            ));
        }
        Ok(())
    }

    pub(crate) fn ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        if m == "run.resume" {
            self.require_run_owner()?;
            return self.resume_acp(&json!({"run_id":p["run_id"],"agent":p["agent"]}));
        }
        if m == "run.takeover" {
            self.require_run_owner()?;
            return self.takeover_acp(&p);
        }
        if m.starts_with("run.") {
            return self.run_call(m, &p);
        }
        // Read-only enumeration on a saved host goes through the host bridge (the same scopes,
        // argv quoting and blocked-host rules as `host.api`); the answer is the remote's own.
        if matches!(m, "agent.list" | "agent.get")
            && let Some(h) = p["host_id"].as_str()
        {
            let mut inner = p.clone();
            if let Some(o) = inner.as_object_mut() {
                o.remove("host_id");
                o.remove("forward_id");
            }
            let bridge =
                json!({"host_id": h, "method": m, "params": inner, "forward_id": p["forward_id"]});
            // The caller needs the scope of the bridge, not just of a read.
            self.gate(&crate::access::current(), "host.api", &bridge)?;
            let mut r = self.call("host.api", bridge)?;
            if let Some(a) = r.as_array_mut() {
                for v in a {
                    v["host_id"] = json!(h);
                }
            } else if r.is_object() {
                r["host_id"] = json!(h);
                // A page: the agents are in `items`; each says which host it is from.
                if let Some(items) = r["items"].as_array_mut() {
                    for v in items {
                        v["host_id"] = json!(h);
                    }
                }
            }
            return Ok(r);
        }
        match m {
            "agent.screen_reply_challenge" => return self.x_screen_reply_challenge(p),
            "agent.start" => return self.ext_start(p),
            "agent.get" => {
                let name = p["agent"].as_str().unwrap_or("");
                let sid = self.x_session(name)?;
                if let Err(error) = self.poll_report(name, Some(&sid))
                    && !crate::agents::transient_state_error(&error)
                {
                    return Err(error);
                }
                let mut v = self.x_view(name)?;
                if v["session"].as_str() != Some(sid.as_str()) {
                    return Err(err("stale", "agent occupant changed while reading"));
                }
                if let Some(session) = v["session"].as_str() {
                    let places = self.scoped_agent_places(name, session);
                    v["home"] = places["home"].clone();
                    v["repos"] = places["repos"].clone();
                    v["repos_more"] = places["repos_more"].clone();
                }
                self.guard_screen_text(name, &mut v);
                return Ok(v);
            }
            "agent.list" => {
                self.poll_reports();
                let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
                names.sort();
                let mut places_cache = places::PlacesRequestCache::new();
                let mut result = json!(
                    names
                        .iter()
                        .filter_map(|n| self.x_view(n).ok())
                        .map(|mut v| {
                            if let Some(name) = v["agent"].as_str()
                                && let Some(session) = v["session"].as_str()
                            {
                                let places = self.scoped_agent_places_cached(
                                    name,
                                    session,
                                    &mut places_cache,
                                );
                                v["home"] = places["home"].clone();
                                v["repos"] = places["repos"].clone();
                                v["repos_more"] = places["repos_more"].clone();
                            }
                            if let Some(o) = v.as_object_mut() {
                                o.remove("text");
                                if o.get("driver").and_then(Value::as_str) == Some("acp") {
                                    o.remove("events");
                                    o.remove("reply");
                                }
                            }
                            v
                        })
                        .collect::<Vec<_>>()
                );
                if !places_cache.still_current()
                    && let Some(rows) = result.as_array_mut()
                {
                    for row in rows {
                        if let Some(object) = row.as_object_mut() {
                            object.insert("home".into(), Value::Null);
                            object.insert("repos".into(), json!([]));
                            object.insert("repos_more".into(), json!(0));
                        }
                    }
                }
                return Ok(result);
            }
            "agent.wait" => {
                self.poll_reports();
                return self.agent_call(m, p);
            }
            // It may wait for the screen to settle first: the caller's grant is checked again when
            // the text is handed over.
            "agent.prompt" => {
                return self.ext_prompt(p, None, false, Self::grant_token().as_deref());
            }
            "agent.interrupt" => {
                let holder = p["holder"].as_str().map(String::from);
                if let Some(name) = p["agent"].as_str().filter(|a| self.is_acp(a)) {
                    return self.structured_cancel(name, &p, None, None);
                }
                self.x_guard(p["agent"].as_str().unwrap_or(""), holder.as_deref())?;
                return self.agent_call(m, p);
            }
            _ => {}
        }
        if let Some(r) = self.agent_lifecycle_call(m, &p) {
            return r;
        }
        if let Some(r) = self.handover_call(m, &p) {
            return r;
        }
        if let Some(r) = self.meta_call(m, &p) {
            return r;
        }
        if let Some(r) = self.route_call(m, &p) {
            return r;
        }
        if let Some(r) = self.ops_call(m, &p) {
            return r;
        }
        if let Some(r) = self.discover_call(m, &p) {
            return r;
        }
        if let Some(r) = self.task_call(m, &p) {
            return r;
        }
        if let Some(r) = self.orch_call(m, &p) {
            return r;
        }
        if let Some(r) = self.workflow_call(m, &p) {
            return r;
        }
        if let Some(r) = self.ship_call(m, &p) {
            return r;
        }
        Err(err("unknown_method", format!("no action {m}")))
    }

    fn ext_start(self: &Arc<Self>, mut p: Value) -> CallResult {
        let (driver, decision) = self.choose_driver(&p, &p["driver"])?;
        self.start_defaults(&mut p)?;
        launch::bind_name(self, p["name"].as_str().unwrap_or_default())?;
        if driver == drivers::Driver::Acp {
            return self.launch_structured(p);
        }
        let made = p["worktree_created"].clone();
        let mut started = self.ext_start_made(p);
        if let (Ok(reply), Some(note)) = (&mut started, decision) {
            reply["driver_note"] = json!(note);
        }
        // A worktree made for a start that then failed goes again (it is new and clean; its
        // branch stays), so the same request can be retried as it is.
        if started.is_err()
            && let (Some(repo), Some(name)) = (made["repo"].as_str(), made["name"].as_str())
        {
            let _ = self.call("worktree.remove", json!({"repo": repo, "name": name}));
        }
        started
    }

    fn ext_start_made(self: &Arc<Self>, p: Value) -> CallResult {
        self.ext_start_made_with_run(p, None)
    }

    pub(crate) fn ext_start_made_with_run(
        self: &Arc<Self>,
        p: Value,
        stable_identity: Option<&runs::Identity>,
    ) -> CallResult {
        let prompt = p["prompt"].as_str().map(String::from);
        let name = p["agent_name"]
            .as_str()
            .or_else(|| p["name"].as_str())
            .unwrap_or("")
            .to_string();
        let prior_session = self.agents.locked().get(&name).map(|a| a.session.clone());
        // Validate the program before anything starts: it must exist and be runnable, and the
        // arguments must be sane. A kind's own command is checked the same way.
        let explicit = launch::explicit_argv(&p["argv"])?;
        // Resolved once, here, and handed on as the argv to run: what is checked is what starts.
        // A kind that cannot be resolved (no command, no argv) is left to `agent.start`, which
        // reports it; a resume request that cannot be resolved fails here, before anything runs.
        let kind_name = p["kind"].as_str().unwrap_or("").to_string();
        let active_profile = self.x_inner(|i| i.manifest.active.clone());
        let resume = p["resume"].as_str().map(String::from);
        if !p["resume"].is_null() && resume.is_none() {
            return Err(err("invalid_params", "resume must be a string"));
        }
        let launch_override = launch::take_resolved(
            self,
            &name,
            &kind_name,
            explicit.as_deref(),
            &active_profile.sha256,
        )?;
        let screen_reply_profile = if explicit.is_none() {
            active_profile
                .kind(&kind_name)
                .and_then(crate::agents::screen_reply::profile_fingerprint)
        } else {
            None
        };
        let launch = match launch_override.map(Ok).unwrap_or_else(|| {
            active_profile.resolve_launch(&kind_name, explicit.as_deref(), resume.as_deref())
        }) {
            Ok(mut launch) => {
                launch.argv[0] = self.resolve_program(&launch.argv[0], launch.origin)?;
                Some(launch)
            }
            Err(e) if resume.is_none() && e.code == "invalid_params" && explicit.is_none() => None,
            Err(e) => return Err(e),
        };
        let ready_wait = p["wait_ready"].as_bool().unwrap_or(false);
        let ready_ms = p["ready_timeout_ms"]
            .as_u64()
            .unwrap_or(READY_TIMEOUT_MS)
            .min(60_000);
        let token = random_token().map_err(|e| {
            err(
                "internal",
                format!("no randomness for the agent token: {e}"),
            )
        })?;
        let dir = report_dir(self.st.dir.as_deref())?;
        let path = dir.join(format!("{name}-{}.rep", &token[..8]));
        let kind = p["kind"].as_str().unwrap_or("").to_string();
        let control = dir.join(format!("{name}-{}.ctl", &token[..8]));
        let run_id = if let Some(identity) = stable_identity {
            if !identity.valid() {
                return Err(err("invalid_params", "run id is invalid"));
            }
            identity.id.clone()
        } else {
            runs::fresh_id()?
        };
        let mut env = vec![
            ("SEYAL_RUN".to_string(), run_id.clone()),
            ("SEYAL_AGENT_NAME".to_string(), name.clone()),
            ("SEYAL_AGENT_KIND".to_string(), kind),
            ("SEYAL_AGENT_TOKEN".to_string(), token.clone()),
            ("SEYAL_AGENT_REPORT".to_string(), path.display().to_string()),
            (
                "SEYAL_AGENT_CONTROL".to_string(),
                control.display().to_string(),
            ),
            ("SEYAL_AGENT_PROTOCOL".to_string(), "1".to_string()),
        ];
        if let Some(identity) = stable_identity {
            env.push(("SEYAL_ROOT_RUN".into(), identity.root.clone()));
            env.push((
                "SEYAL_PARENT_RUN".into(),
                identity.parent.clone().unwrap_or_default(),
            ));
        }
        // The agent's own PATH is the user's, not the app's short one.
        if let Some(path) = crate::agent_path::child_path_for(
            &self.setting_str("agents.command_path"),
            launch
                .as_ref()
                .is_some_and(|launch| launch.origin != launch::Origin::Explicit),
        ) {
            env.push(("PATH".to_string(), path));
        }
        let initial = stable_identity
            .is_none()
            .then(|| self.prepare_run_git(&p))
            .flatten();
        let r = {
            let _g = EnvGuard::set(self, run_id.clone(), env);
            self.start_agent_pty(p.clone(), launch)
        };
        let mut r = r?;
        let sid = r["session"].as_str().unwrap_or("").to_string();
        if let Some(prior) = prior_session.filter(|prior| prior != &sid) {
            self.discard_screen_reply(&prior, None);
        }
        let (child, _) = self.get(&sid).map(|s| s.pids()).unwrap_or((None, None));
        let screen_reply_peer = child.and_then(|pid| {
            crate::platform::process::start_identity(pid)
                .map(|start| team::ScreenReplyPeer { pid, start })
        });
        let rp = path.clone();
        let teamwork_active = self.pack_state("teamwork") != crate::packs::PackState::Off;
        self.x_per(&name, &sid, |per| {
            per.token = token;
            per.report_path = Some(rp);
            per.control_path = Some(control);
            per.child_pid = child;
            if teamwork_active {
                per.team().screen_reply_profile = screen_reply_profile;
                per.team().screen_reply_peer = screen_reply_peer;
            }
        });
        self.note_agent_home(&name, &sid, &p);
        if let Some(initial) = initial {
            self.install_run_git(&run_id, Some(initial));
        }
        if ready_wait {
            r["ready"] = self.wait_ready(&name, &sid, ready_ms);
        }
        if let Some(w) = p["worktree_created"].as_object() {
            r["worktree"] = json!(w);
        }
        // A first prompt is written when the agent is idle, never into a half-booted screen.
        if let Some(text) = prompt {
            self.deliver_initial_prompt_when_ready(&name, &sid, &run_id, &text, 120);
            r["prompt"] = json!("queued");
            r["initial_prompt"] = json!({"status":"waiting", "reason":"awaiting_readiness"});
        }
        r["report_channel"] = json!({"protocol": 1, "env": ["SEYAL_RUN", "SEYAL_AGENT_NAME", "SEYAL_AGENT_TOKEN", "SEYAL_AGENT_REPORT", "SEYAL_AGENT_CONTROL"],
            "format": "append one JSON object per line: {token, seq, state, message?, turn?, ack?, submission?, reply?}", "source": "reported"});
        Ok(r)
    }

    /// Resolve a manifest program to the exact path checked, independently of the PTY's cwd and
    /// PATH. Explicit argv keeps its existing lookup behavior.
    pub(crate) fn resolve_program(
        &self,
        cmd: &str,
        origin: launch::Origin,
    ) -> Result<String, ErrorBody> {
        let setting = self.setting_str("agents.command_path");
        let refuse = |dirs: &[std::path::PathBuf]| {
            err(
                "not_installed",
                sanitize(
                    &crate::agent_path::not_found_message(cmd, dirs),
                    1200,
                    false,
                ),
            )
        };
        let resolved = |path: std::path::PathBuf| {
            if origin == launch::Origin::Explicit {
                return Ok(path.display().to_string());
            }
            std::path::absolute(path)
                .map_err(|e| {
                    err(
                        "not_installed",
                        format!("cannot resolve the agent program path: {e}"),
                    )
                })?
                .into_os_string()
                .into_string()
                .map_err(|_| {
                    err(
                        "not_installed",
                        "the resolved agent program path is not UTF-8",
                    )
                })
        };
        if cmd.contains('/') {
            if origin != launch::Origin::Explicit && !std::path::Path::new(cmd).is_absolute() {
                return Err(err(
                    "not_installed",
                    "profile launch programs with a path must use an absolute path",
                ));
            }
            return crate::agent_path::find_in(cmd, &[])
                .ok_or_else(|| refuse(&[]))
                .and_then(resolved);
        }
        let absolute_only = origin != launch::Origin::Explicit;
        let own = crate::agent_path::search_dirs_for(&setting, false, absolute_only);
        if let Some(path) = crate::agent_path::find_in(cmd, &own) {
            return if origin == launch::Origin::Explicit && setting.trim().is_empty() {
                Ok(cmd.to_string())
            } else {
                resolved(path)
            };
        }
        let all = crate::agent_path::search_dirs_for(&setting, true, absolute_only);
        crate::agent_path::find_in(cmd, &all)
            .ok_or_else(|| refuse(&all))
            .and_then(resolved)
    }

    /// Waits for a quiet prompt or dialog, process exit, or timeout.
    fn wait_ready(self: &Arc<Self>, name: &str, sid: &str, timeout_ms: u64) -> Value {
        let Ok(s) = self.get(sid) else {
            return json!({"ready": false, "reason": "no_session"});
        };
        let start = Instant::now();
        let end = start + Duration::from_millis(timeout_ms);
        let mut ready_evidence = None;
        loop {
            let snap = s.snapshot();
            let sample = self
                .poll_report(name, Some(sid))
                .and_then(|()| self.x_view_in_session(name, Some(sid)));
            let view = match sample {
                Ok(view) => view,
                Err(ref e) if transient_state_error(e) && Instant::now() < end => {
                    s.wait_change(
                        snap.generation,
                        end.saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(100)),
                    );
                    continue;
                }
                Err(ref e) if transient_state_error(e) => {
                    return json!({"ready": false, "reason": "timeout"});
                }
                Err(_) => return json!({"ready": false, "reason": "no_session"}),
            };
            let (ready, reason) = if view["process"]["exited"] == true {
                (false, "exited")
            } else if view["lifecycle_state"] == "blocked" {
                (false, "blocked")
            } else if let Some(evidence) = self.readiness_evidence(&view) {
                ready_evidence = Some(evidence);
                (true, "settled")
            } else if Instant::now() >= end {
                (false, "timeout")
            } else {
                s.wait_change(
                    snap.generation,
                    end.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(100)),
                );
                continue;
            };
            let mut out = json!({"ready": ready, "reason": reason, "waited_ms": start.elapsed().as_millis() as u64, "source": view["lifecycle_source"], "evidence": ready_evidence});
            if reason == "blocked" {
                out["prompt"] = view["blocked_prompt"].clone();
            }
            return out;
        }
    }

    /// `grant`: the grant the prompt was asked under (see `prompt_session`).
    pub(crate) fn ext_prompt(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        require_ready: bool,
        grant: Option<&str>,
    ) -> CallResult {
        self.ext_prompt_inner(p, expected, require_ready, grant, None)
    }

    pub(crate) fn ext_task_prompt(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        require_ready: bool,
        grant: Option<&str>,
        task_id: &str,
    ) -> CallResult {
        self.ext_prompt_inner(p, expected, require_ready, grant, Some(task_id))
    }

    fn ext_prompt_inner(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        require_ready: bool,
        grant: Option<&str>,
        managed_task_id: Option<&str>,
    ) -> CallResult {
        let name = p["agent"].as_str().unwrap_or("").to_string();
        self.poll_reports();
        let sid = self.x_session(&name)?;
        self.check_agent_session(&name, &sid, expected)?;
        if self.is_acp(&name) {
            return self.structured_prompt(p, &sid, grant);
        }
        let turn_before = self.x_inner(|inner| {
            inner
                .per
                .get(&name)
                .filter(|per| per.session == sid)
                .and_then(|per| per.turn.clone())
        });
        let mut r = self.prompt_session(p, Some(&sid), require_ready, grant, managed_task_id)?;
        if let Ok(v) = self.x_view_in_session(&name, Some(&sid))
            && let Some(turn) = v["turn"]["id"].as_str()
            && Some(turn) != turn_before.as_deref()
        {
            r["turn"] = v["turn"].clone();
        }
        Ok(r)
    }

    /// Drops everything core keeps about a closed agent, with the slots of its record.
    pub(crate) fn x_forget(&self, name: &str, session: &str) {
        self.clear_hook_join(name, session);
        let mut g = self.ext.inner.locked();
        g.subagents.remove(session);
        g.observed.remove(name);
        if let Some(p) = g.per.remove(name)
            && let Some(f) = p.report_path
        {
            let _ = std::fs::remove_file(f);
            if let Some(c) = p.control_path {
                let _ = std::fs::remove_file(c);
            }
        }
    }
}

/// What a blocked agent is asking, for whoever must decide: the last lines of its screen
/// (masked, bounded) and how to answer. It is never answered for the person.
pub(crate) fn blocked_prompt(screen: &str, rule: Option<&str>) -> Value {
    const LINES: usize = 14;
    let mut tail: Vec<String> = screen
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.chars().all(|c| matches!(c, '─' | '━' | '-' | '═')))
        .take(LINES)
        .map(|l| manifest::redact(l).0.chars().take(200).collect())
        .collect();
    tail.reverse();
    json!({
        "rule": rule,
        "lines": tail,
        "answer": "Seyal never answers this for you: ask the person, or let them answer in the agent's own pane (agent.focus). agent.blocked lists what can be answered safely.",
    })
}

const READY_TIMEOUT_MS: u64 = 10_000;

/// Below the state directory, where agent report and control files live.
pub(crate) const REPORT_DIR: &str = "agent-reports";

/// The private directory an agent's report and control files go in: `agent-reports` in the state
/// directory, or `seyal-agent-<pid>` in the temporary directory for a runtime without one. It is
/// created 0700. One that already exists is used only if it is a directory (not a link) this user
/// owns with no group or other access; it is never tightened or followed, so one someone else
/// prepared is refused and nothing is started.
fn report_dir(
    state: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, crate::proto::ErrorBody> {
    use std::os::unix::fs::DirBuilderExt;
    let d = match state {
        Some(s) => s.join(REPORT_DIR),
        None => std::env::temp_dir().join(format!("seyal-agent-{}", std::process::id())),
    };
    match std::fs::DirBuilder::new().mode(0o700).create(&d) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Err(err(
                "denied",
                format!(
                    "cannot create the agent report directory {}: {e}; nothing was started",
                    d.display()
                ),
            ));
        }
    }
    if !crate::platform::private_dir_ok(&d) {
        return Err(err(
            "denied",
            format!(
                "the agent report directory {} is not a private directory of this user (owner-only, not a link); remove it and try again; nothing was started",
                d.display()
            ),
        ));
    }
    Ok(d)
}

/// Removes the report and control files an earlier run left in the state directory. Called only
/// by a runtime that holds the directory's one-writer claim, so none belongs to a live agent; only
/// inside a private directory, and at most 4096 entries.
pub(crate) fn sweep_report_dir(state: &std::path::Path) {
    sweep_report_dir_except(state, &[]);
}

/// Removes prior-run report and control files except channels held by agents already restored
/// from a validated live handoff. This is called only by the state-directory owner after the
/// successor has crossed its release handshake.
pub(crate) fn sweep_report_dir_except(state: &std::path::Path, retained: &[std::path::PathBuf]) {
    let d = state.join(REPORT_DIR);
    if !crate::platform::private_dir_ok(&d) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&d) else {
        return;
    };
    for e in entries.flatten().take(4096) {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if (name.ends_with(".rep") || name.ends_with(".ctl"))
            && e.file_type().is_ok_and(|t| !t.is_dir())
            && !retained.iter().any(|path| path == &e.path())
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub(crate) fn git_out(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    git_out_as(dir, args, crate::gitsafe::Profile::Read)
}

/// Like `git_out`, for the steps that publish work: the repository's own hooks run (they are
/// never bypassed), so callers must have checked `require_publishable` first.
pub(crate) fn git_out_publish(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    git_out_as(dir, args, crate::gitsafe::Profile::Publish)
}

fn git_out_as(
    dir: &std::path::Path,
    args: &[&str],
    profile: crate::gitsafe::Profile,
) -> Result<String, String> {
    let args = if profile == crate::gitsafe::Profile::Read {
        crate::gitsafe::read_args(args)
    } else {
        args.to_vec()
    };
    let mut c = crate::gitsafe::command(dir, profile);
    c.args(args);
    // A publish step may reach a network (a push, hooks): it gets the longer deadline.
    let limit = if profile == crate::gitsafe::Profile::Read {
        crate::childenv::LOCAL_TIMEOUT
    } else {
        crate::childenv::NETWORK_TIMEOUT
    };
    let o = crate::childenv::run_output(c, limit, crate::childenv::OUTPUT_CAP)
        .map_err(|e| format!("git: {e}"))?;
    if o.timed_out {
        return Err(format!(
            "git did not finish within {} s and was stopped",
            limit.as_secs()
        ));
    }
    if o.success() && !o.complete {
        return Err(
            "git completed but its output was incomplete; reconcile before retrying".into(),
        );
    }
    if o.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
    } else {
        let mut m = String::from_utf8_lossy(&o.stderr).trim().to_string();
        if m.is_empty() {
            m = String::from_utf8_lossy(&o.stdout).trim().to_string();
        }
        // Child text can carry escapes and a remote's credentials: never shown raw (BIN-01).
        Err(sanitize(&m, 2000, true))
    }
}

pub(crate) fn req_str<'a>(p: &'a Value, k: &str) -> Result<&'a str, ErrorBody> {
    p[k].as_str()
        .ok_or_else(|| err("invalid_params", format!("{k} is required")))
}

/// The agent has finished: it reported `done`, or its process has exited (an exited agent may
/// read `done` or `failed`; the process is what says it is gone).
pub(crate) fn ended(view: &Value) -> bool {
    view["lifecycle_state"] == "done" || view["process"]["exited"] == true
}

/// The shared lifecycle projection found affirmative readiness evidence.
pub(crate) fn ready(view: &Value) -> bool {
    view["lifecycle_state"] == "idle"
}

pub(crate) fn transient_state_error(error: &ErrorBody) -> bool {
    matches!(
        error.code.as_str(),
        "busy" | "foreground_changed" | "report_changed" | "screen_changed" | "turn_replaced"
    )
}
