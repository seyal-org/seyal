//! What the Teamwork pack holds about work between agents: tasks and who awaits them, fans, mail,
//! and per agent its queued replies, wake policy and mail grants.
//!
//! The tables are behind one lock of the pack ([`Runtime::x_team`]), a leaf: nothing else is taken
//! while it is held. What belongs to one agent is that agent's [`TeamSlot`], in core's record of
//! the agent and under core's lock (`agents` > `ext.inner` > `tokens`), because a reply is typed
//! only while nobody holds the agent and its grant stands.
//!
//! Core tells the pack when an agent is closed or renamed, with the `agents` lock held, so mail
//! that is being delivered finds either the old occupant or the new name, never half of a change.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    time::Instant,
};

use serde_json::{Value, json};

use super::{Per, task, task_model::RequestReceipts};
use crate::{
    packs::{
        hooks::{AgentClosed, AgentFacts, CurrentTask, InboxEntry, MailFacts},
        slots::Slots,
    },
    runtime::Runtime,
};

/// Delegation states that still wait on the child.
const LIVE_TASK: &[&str] = &[
    "running",
    "queued",
    "cancel_requested",
    "waiting",
    "blocked",
    "needs_attention",
    "uncertain",
    "suspended",
];

fn queue_close_intent(pending: &mut Option<Value>, intent: Value) -> bool {
    let Some(existing) = pending.as_mut() else {
        *pending = Some(intent);
        return true;
    };
    if existing == &intent {
        return false;
    }
    if let Some(items) = existing.as_array_mut() {
        if items.contains(&intent) {
            return false;
        }
        items.push(intent);
    } else {
        *existing = json!([existing.clone(), intent]);
    }
    true
}

pub(crate) struct Queued {
    pub id: u64,
    /// The grant it was queued under, checked again at delivery.
    pub grant: Option<String>,
    pub text: String,
    pub queued_ms: u64,
    pub delivered_ms: Option<u64>,
    pub status: &'static str,
}

/// What the pack keeps about one agent. Gone with the agent's record.
pub(crate) struct TeamSlot {
    /// Full launch-time manifest snapshot hash. This pack-owned evidence cannot be enabled later
    /// by reloading a profile onto an already running process.
    pub screen_reply_profile: Option<String>,
    /// Exact direct child identity observed at launch, never a client-supplied PID.
    pub screen_reply_peer: Option<ScreenReplyPeer>,
    pub screen_reply_submit: Option<(String, u64)>,
    pub children_settled_emitted: bool,
    pub queue: VecDeque<Queued>,
    pub next_queue: u64,
    /// A typing attempt failed just now: the next is not made at once (each attempt is written).
    pub last_refused: Option<Instant>,
    pub wake: String,
    pub wake_budget: u32,
    pub last_wake: Option<Instant>,
    /// Who may write mail to this agent beyond its parent and children.
    pub grants: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScreenReplyPeer {
    pub pid: u32,
    pub start: (u64, u64),
}

impl Default for TeamSlot {
    fn default() -> TeamSlot {
        TeamSlot {
            screen_reply_profile: None,
            screen_reply_peer: None,
            screen_reply_submit: None,
            children_settled_emitted: false,
            queue: VecDeque::new(),
            next_queue: 0,
            last_refused: None,
            wake: "hook".into(),
            wake_budget: 5,
            last_wake: None,
            grants: HashSet::new(),
        }
    }
}

impl Per {
    /// This agent's Teamwork slot.
    pub(crate) fn team(&mut self) -> &mut TeamSlot {
        self.slots.get_mut()
    }
}

impl TeamSlot {
    /// Replies still waiting to be typed.
    pub(crate) fn waiting(&self) -> usize {
        self.queue.iter().filter(|q| q.status == "queued").count()
    }
}

pub(crate) struct Mail {
    pub id: u64,
    pub thread: String,
    pub from: String,
    pub verified: bool,
    pub kind: String,
    pub subject: String,
    pub body: String,
    pub at_ms: u64,
    pub seen: bool,
    pub wake: Option<MailWake>,
}

pub(crate) struct MailWake {
    pub mode: String,
    pub woken: bool,
    pub reason: Option<String>,
}

#[derive(Default)]
pub(crate) struct MailSummary {
    pub unread_count: usize,
    /// Message id to bounded wake failure reason; pending delivery starts as `pending`.
    pub unwoken: BTreeMap<u64, String>,
}

pub(crate) struct Task {
    pub parent: String,
    pub child: String,
    pub parent_session: String,
    pub child_session: String,
    pub depth: usize,
    pub status: String,
    pub result: Option<(String, u64)>,
    pub created_ms: u64,
    /// First line of the task, for lists and the handover card.
    pub summary: String,
    /// `none`, `queued`, `delivered`, `undelivered`: whether the prompt reached the receiver.
    pub delivery: String,
    /// `delegate` or `handover`.
    pub kind: &'static str,
    /// What an orchestration task (`agent.task`) adds; `None` for delegations and handovers.
    pub ext: Option<Box<task::TaskExt>>,
}

pub(crate) struct Attempt {
    pub idx: usize,
    pub agent: String,
    pub kind: String,
    pub launch: Option<super::launch::Resolved>,
    pub launch_profile_sha256: Option<String>,
    pub command_path: String,
    pub worktree: std::path::PathBuf,
    pub worktree_identity: (u64, u64),
    pub branch: String,
    pub baseline: String,
    pub status: String,
    /// Session created by the successful `agent.start` call, for exact liveness checks.
    pub session: Option<String>,
    /// Set only after the exact session is observed settled or absent.
    pub ended: bool,
    pub error: Option<String>,
    /// Last observed verification run (`fan.verify`).
    pub verify: Option<Value>,
    /// Preset options applied to this attempt (model, effort, permission) as validated.
    pub options: Vec<Value>,
}

pub(crate) struct Fan {
    /// When it was made: the oldest finished fan is the first to go when the table is full.
    pub created_ms: u64,
    pub prompt: String,
    /// The admission caller owns deferred launches; a later status poller cannot widen it.
    pub caller: crate::access::Caller,
    pub max_parallel: usize,
    pub attempts: Vec<Attempt>,
    pub selected: Option<(usize, String, u64)>,
    /// Serializes advancement without holding the Teamwork lock across agent launch.
    pub advancing: bool,
    #[cfg(test)]
    pub advance_gate: Option<std::sync::Arc<FanTestGate>>,
    #[cfg(test)]
    pub prompt_gate: Option<std::sync::Arc<FanTestGate>>,
}

/// A bounded test-only rendezvous. Unlike a barrier, a failed assertion or a test timeout cannot
/// leave the worker parked forever; the test's drop guard releases it on every path.
#[cfg(test)]
pub(crate) struct FanTestGate {
    state: std::sync::Mutex<(bool, bool)>, // (entered, released)
    changed: std::sync::Condvar,
}

#[cfg(test)]
impl FanTestGate {
    pub(crate) fn new() -> Self {
        Self {
            state: std::sync::Mutex::new((false, false)),
            changed: std::sync::Condvar::new(),
        }
    }

    pub(crate) fn pause(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn wait_entered(&self, timeout: std::time::Duration) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| !state.0)
            .unwrap_or_else(|e| e.into_inner());
        state.0
    }

    pub(crate) fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.1 = true;
        self.changed.notify_all();
    }
}

/// The pack's tables, behind its one lock.
#[derive(Default)]
pub(crate) struct TeamState {
    pub wait: std::sync::Arc<TeamWaitSignal>,
    pub mail: HashMap<String, VecDeque<Mail>>,
    /// O(1) projection for `agent.list`/`agent.get`; never scans or copies mailbox bodies.
    pub mail_summary: HashMap<String, MailSummary>,
    pub next_mail: u64,
    pub tasks: HashMap<String, Task>,
    /// One over-capacity reservation may be syncing while its planned ended rows remain intact.
    pub task_eviction_syncing: Option<String>,
    /// Permanent bounded request tombstones; task bodies can be evicted independently.
    pub request_receipts: RequestReceipts,
    /// Serializes privacy erasure with new task admissions.
    pub task_erase_in_progress: bool,
    /// A damaged journal might have lost request keys; never admit a fresh keyed effect then.
    pub request_store_untrusted: bool,
    /// A malformed or exhausted durable task sequence prevents assigning reusable IDs.
    pub task_sequence_untrusted: bool,
    pub next_task: u64,
    /// Startup prompts and notices queued outside a managed task.
    pub bare_deliveries: usize,
    pub orch: task::OrchState,
    pub fans: HashMap<String, Fan>,
    /// IDs being admitted by `fan.start`, before worktree creation begins.
    pub fan_starts: HashSet<String>,
    /// Folders for which the lead/first-child shared-folder warning was already emitted.
    pub writer_warnings: HashSet<String>,
    /// Short-lived, one-use person confirmations for cross-folder hand-off previews.
    pub handover_previews: HashMap<String, super::handover_preview::Preview>,
    /// Messages that were not sent, and what the saved file held (`waiting_store`).
    pub waiting: super::waiting_store::Mem,
}

#[derive(Default)]
pub(crate) struct TeamWaitSignal {
    generation: std::sync::atomic::AtomicU64,
    lock: std::sync::Mutex<()>,
    changed: std::sync::Condvar,
}

impl TeamWaitSignal {
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn publish(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.changed.notify_all();
    }

    pub(crate) fn wait(&self, observed: u64, timeout: std::time::Duration) {
        let guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.generation() != observed {
            return;
        }
        let _ = self
            .changed
            .wait_timeout_while(guard, timeout, |_| self.generation() == observed)
            .unwrap_or_else(|e| e.into_inner());
    }
}

impl TeamState {
    pub(crate) fn mail_facts(&self, name: &str) -> Option<MailFacts> {
        self.mail_summary.get(name).map(|summary| MailFacts {
            unread_count: summary.unread_count,
            unwoken_count: summary.unwoken.len(),
            last_unwoken_reason: summary
                .unwoken
                .last_key_value()
                .map(|(_, reason)| reason.clone()),
        })
    }

    /// One metadata-only inbox entry per recipient with unread mail. New mail changes the key;
    /// message bodies remain in the mailbox and never enter the people-facing inbox projection.
    pub(crate) fn unread_mail(&self) -> Vec<InboxEntry> {
        self.mail
            .iter()
            .filter_map(|(agent, messages)| {
                let unread = messages
                    .iter()
                    .filter(|message| !message.seen)
                    .collect::<Vec<_>>();
                let latest = unread.iter().max_by_key(|message| message.id)?;
                Some(InboxEntry {
                    key: format!("mail:{agent}:{}", latest.id),
                    kind: "mail",
                    id: agent.clone(),
                    title: format!("{} unread message(s) for agent {agent}", unread.len()),
                    at_ms: latest.at_ms,
                })
            })
            .collect()
    }

    /// The agent `name` in `session` is gone: its mailbox goes, and the open tasks at either end
    /// of it are marked and named.
    pub(crate) fn agent_closed(&mut self, name: &str, session: &str) -> AgentClosed {
        self.handover_previews
            .retain(|_, preview| preview.agent != name || preview.session != session);
        let mut out = AgentClosed::default();
        for (id, t) in self.tasks.iter_mut() {
            let live = LIVE_TASK.contains(&t.status.as_str());
            if !live && !super::task_table::writer_held(id, t) {
                continue;
            }
            if t.child_session == session {
                if let Some(e) = t.ext.as_mut() {
                    if queue_close_intent(
                        &mut e.close_pending,
                        json!({"role":"child","session":session}),
                    ) {
                        out.persist_tasks.push(id.clone());
                    }
                } else if live {
                    if matches!(t.delivery.as_str(), "queued" | "waiting") {
                        t.delivery = "agent_gone".into();
                    }
                    t.status = "orphaned".into();
                }
                if live {
                    out.as_child.push(json!({"task": id, "parent": t.parent}));
                }
            } else if t.parent_session == session && (live || super::task_table::writer_held(id, t))
            {
                if let Some(e) = t.ext.as_mut() {
                    if queue_close_intent(
                        &mut e.close_pending,
                        json!({"role":"parent","session":session}),
                    ) {
                        out.persist_tasks.push(id.clone());
                    }
                } else {
                    t.status = "orphaned".into();
                    if matches!(t.delivery.as_str(), "queued" | "waiting") {
                        t.delivery = "refused".into();
                    }
                }
                out.as_parent.push(json!({"task": id, "child": t.child}));
            }
        }
        self.mail.remove(name);
        self.mail_summary.remove(name);
        out
    }

    /// The agent `from` is called `to` now.
    pub(crate) fn agent_renamed(&mut self, from: &str, to: &str) {
        if let Some(v) = self.mail.remove(from) {
            self.mail.insert(to.to_string(), v);
        }
        if let Some(v) = self.mail_summary.remove(from) {
            self.mail_summary.insert(to.to_string(), v);
        }
        for (_, waiter, _) in &mut self.orch.awaiting {
            if let Some(waiter) = waiter
                && waiter.name == from
            {
                waiter.name = to.into();
            }
        }
        for t in self.tasks.values_mut() {
            if t.parent == from {
                t.parent = to.into();
            }
            if t.child == from {
                t.child = to.into();
            }
        }
        for f in self.fans.values_mut() {
            for a in f.attempts.iter_mut().filter(|a| a.agent == from) {
                a.agent = to.into();
            }
        }
    }

    /// An `agent.cancel` that named `task` was seen through (or not): the task is marked if it
    /// still runs in `session`.
    pub(crate) fn agent_cancelled(&mut self, session: &str, task: &str, confirmed: bool) {
        if let Some(t) = self.tasks.get_mut(task)
            && t.child_session == session
            && (!task::is_terminal(&t.status) || super::task_table::writer_held(task, t))
        {
            if confirmed {
                if let Some(ext) = t.ext.as_mut() {
                    ext.writer_held = Some(false);
                    let mut receipt = ext.cancel.take().unwrap_or_else(|| json!({}));
                    receipt["confirmed"] = json!(true);
                    receipt["session"] = json!(session);
                    receipt["run_id"] = json!(ext.run_id);
                    receipt["submission"] = json!(ext.submission);
                    ext.cancel = Some(receipt);
                }
                if !task::is_terminal(&t.status) {
                    t.status = "cancelled".into();
                }
            } else if !task::is_terminal(&t.status) {
                t.status = "cancel_requested".into();
            }
        }
    }

    /// Only one live assignment can supply a label. A queued follow-up must not
    /// replace an active task, and an uncertain delivery must not guess ownership.
    pub(crate) fn current_assignment(&self, name: &str, session: &str) -> Option<(&String, &Task)> {
        self.assignment(name, session, false)
    }

    pub(super) fn assignment_for_state(
        &self,
        name: &str,
        session: &str,
    ) -> Option<(&String, &Task)> {
        self.assignment(name, session, true)
    }

    fn assignment(
        &self,
        name: &str,
        session: &str,
        include_settled_handover: bool,
    ) -> Option<(&String, &Task)> {
        let mut active = self.tasks.iter().filter(|(_, task)| {
            task.child == name
                && task.child_session == session
                && LIVE_TASK.contains(&task.status.as_str())
                && task.ext.as_ref().is_some_and(|e| {
                    !e.finished
                        && (e.inferred.is_none()
                            || (include_settled_handover
                                && super::task_borrowed::settled_handover_reply(task).is_some()))
                })
        });
        let first = active.next()?;
        (active.next().is_none()
            && !matches!(
                first.1.status.as_str(),
                "uncertain" | "suspended" | "cancel_requested"
            ))
        .then_some(first)
    }

    /// What core shows about the agent `name` in `session`.
    pub(crate) fn facts(&self, name: &str, session: &str, slots: Option<&Slots>) -> AgentFacts {
        let current_task = self
            .current_assignment(name, session)
            .and_then(|(id, task)| {
                let ext = task.ext.as_ref()?;
                Some(CurrentTask {
                    id: id.clone(),
                    run_id: ext.run_id.clone()?,
                    submission_generation: ext.submission,
                    parent: task.parent.clone(),
                    thread: ext.thread.clone(),
                    status: task.status.clone(),
                    delivery: task.delivery.clone(),
                    needs_attention: ext
                        .attention
                        .as_ref()
                        .map(|a| json!({"kind":a.kind, "since_ms":a.since_ms})),
                })
            });
        AgentFacts {
            current_task,
            unread_mail: self
                .mail_summary
                .get(name)
                .map_or(0, |summary| summary.unread_count),
            queued_replies: slots
                .and_then(|s| s.get::<TeamSlot>())
                .map_or(0, TeamSlot::waiting),
            open_tasks: self
                .tasks
                .iter()
                .filter(|(_, t)| {
                    LIVE_TASK.contains(&t.status.as_str())
                        && (t.child_session == session || t.parent_session == session)
                })
                .map(|(id, _)| id.clone())
                .collect(),
        }
    }
}

impl Runtime {
    /// Runs `f` on the pack's tables. `f` takes no lock.
    pub(crate) fn x_team<T>(&self, f: impl FnOnce(&mut TeamState) -> T) -> T {
        f(&mut self.packs.teamwork().team.locked())
    }

    pub(crate) fn team_wait_generation(&self) -> u64 {
        self.packs.teamwork().team.locked().wait.generation()
    }

    pub(crate) fn publish_team_wait(&self) {
        self.packs.teamwork().team.locked().wait.publish();
    }

    pub(crate) fn wait_team_change(&self, observed: u64, timeout: std::time::Duration) {
        let signal = self.packs.teamwork().team.locked().wait.clone();
        signal.wait(observed, timeout);
    }
}

#[cfg(test)]
mod wait_signal_tests {
    use super::TeamWaitSignal;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    #[test]
    fn publication_before_wait_is_not_lost_and_wait_is_cancellable_by_deadline() {
        let signal = Arc::new(TeamWaitSignal::default());
        let observed = signal.generation();
        signal.publish();
        let start = Instant::now();
        signal.wait(observed, Duration::from_secs(1));
        assert!(start.elapsed() < Duration::from_millis(100));

        let same = signal.generation();
        let start = Instant::now();
        signal.wait(same, Duration::from_millis(10));
        assert!(start.elapsed() >= Duration::from_millis(8));
    }
}
