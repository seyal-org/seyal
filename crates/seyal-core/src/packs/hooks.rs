//! The extension points core offers a pack, and the registry core iterates. Core never names a
//! pack here: it asks every registered pack that is switched on, or every one where a hook says so.
//!
//! ## Migrating a pack to hooks (checklist)
//! 1. Put the pack's runtime state in one struct owned by a type implementing [`PackHooks`]
//!    (allocate it lazily, on the first action or event: an unused pack holds nothing). Remove
//!    its field from `Runtime`.
//! 2. Implement `handles` + `call` for its actions, and delete its arm in `Runtime::call_core`.
//! 3. Move each direct call into the matching hook: events (`on_event`), session end
//!    (`on_session_end`), input to and closing of a session (`on_session_input`,
//!    `on_session_forget`), timers (`tick`, with `tick_interval`), `flush`/`retry_saves`,
//!    `shutdown`, `privacy_delete`, `health`, `live_objects` and `handoff_blockers`, plus
//!    `action_scope` for dynamic actions. Delete the direct call site.
//! 4. Register it in [`builtin`]: one line. Its owner rules and `packs.<id>` setting already exist.
//! 5. With the pack on, behaviour must be identical to before; with it off its hooks never run,
//!    except those documented as asked of every pack.
//!    Add the off/on cases to `tests/packs.rs`.
//!
//! Hooks are called with no runtime lock held, from any thread, and a panic in one is contained
//! to the pack. The exception is the hooks about one agent (`on_agent_closed`, `on_agent_renamed`,
//! `agent_facts`, `checkpoint_dir`): core calls them while it changes or reads the agent, with
//! `agents` or `ext.inner` held, so that a pack's part of a change is never seen without core's.
//! They take the pack's own leaf lock (`rank::PACK_LEAF`) at most, and nothing else: no settings,
//! no event, no file. They must not assume the Unix socket transport and receive a caller by reference
//! so identity can grow without changing a signature.

use std::{
    any::Any,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::Value;

use super::{
    PackState,
    ctx::{PackCtx, PackRunCtx},
    slots::Slots,
};
use crate::{
    access::Caller,
    proto::Event,
    runtime::{CallResult, Runtime, err, state::PaneOrigin},
    sync::LockExt,
};

/// What a pack's stores say about themselves, for `core.health`: lock poisoned, frozen (with
/// the reason) or the last save failed (with the error kind). Names are the store names core
/// already reports (`hosts`).
#[derive(Default)]
pub(crate) struct StoreStatus {
    pub poisoned: Vec<&'static str>,
    pub frozen: Vec<(&'static str, String)>,
    pub failing: Vec<(&'static str, String)>,
}

impl StoreStatus {
    /// Removes and returns what is reported for store `name`. `core.health` lists the work store
    /// before the core `more` store and every other pack store after it, as it always has.
    pub(crate) fn take(&mut self, name: &str) -> StoreStatus {
        fn split<T>(v: &mut Vec<(&'static str, T)>, name: &str) -> Vec<(&'static str, T)> {
            let (out, keep) = std::mem::take(v).into_iter().partition(|(n, _)| *n == name);
            *v = keep;
            out
        }
        let poisoned = std::mem::take(&mut self.poisoned);
        let (out, keep) = poisoned.into_iter().partition(|n| *n == name);
        self.poisoned = keep;
        StoreStatus {
            poisoned: out,
            frozen: split(&mut self.frozen, name),
            failing: split(&mut self.failing, name),
        }
    }
}

/// One broadcast group: its key, what to show for it, and a detail that tells two groups with one
/// shown name apart.
pub(crate) type BroadcastGroup = (String, (String, Option<String>));

/// What a pack marked when an agent ended, for the `orphaned_tasks` of `agent.closed`.
#[derive(Default)]
pub(crate) struct AgentClosed {
    /// Open work the agent had been given.
    pub as_child: Vec<Value>,
    /// Open work the agent had given.
    pub as_parent: Vec<Value>,
    /// Exact task receipts changed by closure, including terminal writer holds.
    pub persist_tasks: Vec<String>,
}

/// A live assignment tied to one exact worker. No submitted text or results cross this boundary.
#[derive(serde::Serialize)]
pub(crate) struct CurrentTask {
    pub id: String,
    pub run_id: String,
    pub submission_generation: Option<u64>,
    pub parent: String,
    pub thread: Option<String>,
    pub status: String,
    pub delivery: String,
    pub needs_attention: Option<Value>,
}

/// What a pack knows about one agent that core's own agent views show.
#[derive(Default)]
pub(crate) struct AgentFacts {
    pub unread_mail: usize,
    /// Metadata-only unread/wake summary. Message content stays in Teamwork.
    pub mail: Option<MailFacts>,
    pub queued_replies: usize,
    /// Ids of open tasks at either end of which the agent is.
    pub open_tasks: Vec<String>,
    pub current_task: Option<CurrentTask>,
}

#[derive(Clone, Default)]
pub(crate) struct MailFacts {
    pub unread_count: usize,
    pub unwoken_count: usize,
    pub last_unwoken_reason: Option<String>,
}

/// One entry a pack adds to the person's inbox (`inbox.list`).
pub(crate) struct InboxEntry {
    /// What marks it read: a new key is unread again.
    pub key: String,
    pub kind: &'static str,
    pub id: String,
    pub title: String,
    pub at_ms: u64,
}

/// What a pack gives core. Every method defaults to doing nothing. `freeze`, `rollback`, `repair`
/// and `get` have no core call site yet: each arrives with the first pack that needs it.
#[allow(dead_code)]
pub(crate) trait PackHooks: Any + Send + Sync {
    /// The pack id in [`super::PACKS`].
    fn id(&self) -> &'static str;
    /// Typed access to the pack's own state, for its tests and nothing else (core never downcasts).
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
    /// Once, at the end of `Runtime::new`, for every registered pack (on or off). A pack notes what
    /// it needs from the runtime and, when it is on, starts the standing work it already has in its
    /// own store (jobs to restore, a persisted schedule). Nothing else starts here: an idle pack
    /// allocates and runs nothing.
    fn boot(&self, _ctx: &PackRunCtx) {}
    /// Whether this pack serves `action` (one of its owned actions).
    fn handles(&self, _action: &str) -> bool {
        false
    }
    /// Runs one of its actions. Only called when `handles(action)` and the pack is on.
    fn call(&self, _ctx: &PackRunCtx, action: &str, _params: Value) -> CallResult {
        Err(err("unknown_method", format!("no action {action}")))
    }
    /// An event was emitted.
    fn on_event(&self, _ctx: &PackCtx, _event: &Event) {}
    /// A terminal session ended.
    fn on_session_end(&self, _ctx: &PackCtx, _session: &str) {}
    /// Input is about to be sent to a session through an action (`typed`: as keystrokes). The input
    /// path: asked of every pack, on or off, so that it costs no settings lock; an implementation
    /// returns at once when it has nothing to do with the session, reads no pack state, and takes
    /// no lock ranked before `sessions`.
    fn on_session_input(&self, _ctx: &PackCtx, _session: &str, _bytes: &[u8], _typed: bool) {}
    /// A person or program asked to close a session: drop what is kept about it. Asked of every
    /// pack, on or off, before the close proceeds (`on_session_end` comes after a session ended by
    /// itself or by the close, and only reaches packs that are on).
    fn on_session_forget(&self, _ctx: &PackCtx, _session: &str) {}
    /// Core removed the agent `name` in `session` from its table: mark what was open with it, drop
    /// what is kept under its name, and say what was marked. Asked of every pack, on or off, with
    /// `agents` held (see the module doc). The agent's slots go with core's record of it.
    fn on_agent_closed(&self, _name: &str, _session: &str) -> AgentClosed {
        AgentClosed::default()
    }
    /// The agent `from` is called `to` now. Asked of every pack, on or off, with `agents` held.
    /// The agent's slots have moved already.
    fn on_agent_renamed(&self, _from: &str, _to: &str) {}
    /// An `agent.cancel` that named one of the pack's tasks was carried out on `session`; the agent
    /// was seen to stop, or not. Asked of every pack, on or off.
    fn on_agent_cancel(&self, _session: &str, _task: &str, _confirmed: bool) {}
    /// What the pack knows about an agent; `slots` when the caller has its record (and holds
    /// `ext.inner`). Asked of every pack, on or off.
    fn agent_facts(&self, _name: &str, _session: &str, _slots: Option<&Slots>) -> AgentFacts {
        AgentFacts::default()
    }
    /// Exact-session mail summary for agent list/get. This must stay independent of broader pack
    /// facts so these views do not scan task state for each listed agent.
    fn mail_facts(&self, _name: &str) -> Option<MailFacts> {
        None
    }
    /// The directory to snapshot as the agent these slots belong to ends a turn. Asked of every
    /// pack, on or off, with `ext.inner` held: the turn is counted in the same step.
    fn checkpoint_dir(&self, _slots: &Slots) -> Option<PathBuf> {
        None
    }
    /// The sessions that gave and received task `task`, if it is this pack's: what the gate of a
    /// pane's own token decides by. Asked of every pack, on or off.
    fn task_ends(&self, _task: &str) -> Option<(String, String)> {
        None
    }
    /// Targeted local pane context only. Never add this label to broad agent facts.
    fn assigned_objective(&self, _agent: &crate::agent::Agent) -> Option<(String, String)> {
        None
    }
    /// What the pack has to tell the person. Asked of every pack, on or off.
    fn inbox_items(&self) -> Vec<InboxEntry> {
        Vec::new()
    }
    /// How often `tick` should run; `None` registers no timer at all.
    fn tick_interval(&self) -> Option<Duration> {
        None
    }
    /// Called about every `tick_interval` (rounded to the supervisor's 100 ms) while the pack is on.
    fn tick(&self, _ctx: &PackRunCtx) {}
    /// Store health for `packs.list`.
    fn health(&self) -> Option<Value> {
        None
    }
    /// Write durable state now.
    fn flush(&self) {}
    /// Write again what an earlier failed save left in memory.
    fn retry_saves(&self) {}
    /// Make its poisoned locks usable again; names the ones that were poisoned. Asked of every
    /// pack, on or off: an off pack still holds its locks, and core may take one of them. Called
    /// while a panic is being contained, so it must not panic and must not load a lazy state.
    fn repair(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// The one per-pack store report, for `core.health` (`poisoned_locks`, `frozen_stores`,
    /// `write_failures`): one entry per store the pack owns, named as core names it (`work`,
    /// `hosts`). Asked of every pack, on or off, since a store outlives the switch; a pack may
    /// open its store to answer (a damaged file is set aside and shown, as at boot). `health` is
    /// the separate, cheaper summary `packs.list` shows and never opens a store.
    fn store_status(&self) -> StoreStatus {
        StoreStatus::default()
    }
    /// Stores that dropped a change because they are frozen, once each: (store, reason). Never
    /// loads a store that is not loaded.
    fn take_dropped_changes(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
    /// How a pane this pack launched is grouped when text is broadcast to several panes at once.
    /// `host` is the machine the session runs on. `None`: no opinion (core groups by machine).
    fn broadcast_target(
        &self,
        _origin: &PaneOrigin,
        _host: Option<&str>,
    ) -> Option<BroadcastGroup> {
        None
    }
    /// Stop writing its stores (state lock, handoff).
    fn freeze(&self, _reason: &str) {}
    /// Lift a freeze that was set with this `reason` (a handoff that did not happen).
    fn thaw(&self, _reason: &str) {}
    /// Put store `store` of this pack back from its backup in state directory `dir`; `None` when
    /// the store is not this pack's. Returns the file it restored from.
    fn rollback(&self, _store: &str, _dir: &Path) -> Option<Result<PathBuf, String>> {
        None
    }
    /// Delete the stored data of `kind` if it is this pack's; `None` when it is not.
    fn privacy_delete(&self, _kind: &str) -> Option<Vec<String>> {
        None
    }
    /// Service shutdown: stop what it runs, waiting up to `grace` for processes, and say how many
    /// objects that stopped (a job is stopped here, not twice).
    fn stop_work(&self, _grace: Duration) -> usize {
        0
    }
    /// The data of an export `kind` it owns (`privacy.export`), or `None` when it owns none.
    fn privacy_export(&self, _kind: &str) -> Option<Value> {
        None
    }
    /// Names of its locks a panic poisoned; with `repair` the poison is cleared as well.
    fn locks(&self, _repair: bool) -> Vec<&'static str> {
        Vec::new()
    }
    /// Stores that could not write what they hold (shown in `core.health.write_failures`).
    fn write_failures(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Stop everything it runs (service shutdown, or the pack being turned off with `confirm`).
    fn shutdown(&self) {}
    /// The scope of a dynamic action only this pack knows (for example a plugin action).
    fn action_scope(&self, _caller: &Caller, _action: &str) -> Option<String> {
        None
    }
    /// What it is running now, one entry per object (job, forward, browser instance, task).
    fn live_objects(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Whether it holds work that runs by itself (a schedule, automatic dispatch), for
    /// `power.report`. Asked of every pack, on or off.
    fn standing_work(&self) -> bool {
        false
    }
    /// Reasons a live handoff must not go ahead.
    fn handoff_blockers(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The registered packs. Built once with the runtime.
pub(crate) struct PackRegistry {
    all: Vec<Arc<dyn PackHooks>>,
    review: Arc<super::review::ReviewPack>,
    teamwork: Arc<super::teamwork::TeamworkPack>,
    automation: Arc<super::automation::AutomationPack>,
}

/// Every pack that has been moved onto hooks. Add one line per migrated pack. `state_dir` is the
/// runtime's state directory and `ext_dir` its `ext` subdirectory (`None` when it keeps nothing
/// on disk); `files` are the packs' own `more/` files, already open.
pub(crate) fn builtin(
    state_dir: Option<&Path>,
    ext_dir: Option<PathBuf>,
    files: super::store_files::PackFiles,
) -> PackRegistry {
    let review = Arc::new(super::review::ReviewPack::new(state_dir, files.review));
    let teamwork = Arc::new(super::teamwork::TeamworkPack::new(
        state_dir,
        files.teamwork,
    ));
    let automation = Arc::new(super::automation::AutomationPack::new(files.automation));
    PackRegistry {
        all: vec![
            Arc::new(super::browser::BrowserPack::default()),
            review.clone(),
            Arc::new(super::remote::RemotePack::new(
                ext_dir.clone(),
                files.remote,
            )),
            Arc::new(super::plugins::PluginsPack::new(ext_dir, files.plugins)),
            automation.clone(),
            teamwork.clone(),
        ],
        review,
        teamwork,
        automation,
    }
}

impl PackRegistry {
    /// The Review pack, concretely: it owns the work store that `Runtime::work` hands out.
    pub(crate) fn review(&self) -> &super::review::ReviewPack {
        &self.review
    }

    /// The Teamwork pack, concretely: it owns the usage ledger.
    pub(crate) fn teamwork(&self) -> &super::teamwork::TeamworkPack {
        &self.teamwork
    }

    /// The Automation pack, concretely: it owns the schedules and what is firing.
    pub(crate) fn automation(&self) -> &super::automation::AutomationPack {
        &self.automation
    }

    /// Whether any pack, on or off, holds work that runs by itself.
    pub(crate) fn standing_work(&self) -> bool {
        self.all.iter().any(|h| h.standing_work())
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Arc<dyn PackHooks>> {
        self.all.iter().find(|h| h.id() == id)
    }

    /// The registered pack `id` as its own type (a pack's own code reaching its own state).
    pub(crate) fn typed<T: PackHooks>(&self, id: &str) -> Option<&T> {
        let hooks: &dyn Any = &**self.get(id)?;
        hooks.downcast_ref::<T>()
    }

    /// The packs that are on, as hooks.
    fn on<'a>(&'a self, rt: &'a Runtime) -> impl Iterator<Item = &'a Arc<dyn PackHooks>> {
        self.all
            .iter()
            .filter(|h| rt.pack_state(h.id()) == PackState::On)
    }

    /// Starts each pack's standing work. Every pack is told, on or off: it checks for itself.
    pub(crate) fn boot(&self, rt: &Arc<Runtime>) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.boot(&PackRunCtx::new(rt)));
        }
    }

    /// Typed state of pack `id` (tests only).
    #[cfg(test)]
    pub(crate) fn state<T: 'static>(&self, id: &str) -> Option<&T> {
        self.get(id)?.as_any()?.downcast_ref()
    }

    /// Service shutdown: how many objects the packs stopped. Reaches every pack, on or off.
    pub(crate) fn stop_work(&self, rt: &Runtime, grace: Duration) -> usize {
        self.all
            .iter()
            .map(|h| crate::runtime::state::contain(rt, h.id(), || h.stop_work(grace)).unwrap_or(0))
            .sum()
    }

    /// What every pack runs now. Not filtered by state: an off pack has stopped its objects, and
    /// callers on a hot path must not take the settings lock.
    pub(crate) fn live_objects(&self) -> Vec<Value> {
        self.all.iter().flat_map(|h| h.live_objects()).collect()
    }

    pub(crate) fn privacy_export(&self, kind: &str) -> Option<Value> {
        self.all.iter().find_map(|h| h.privacy_export(kind))
    }

    pub(crate) fn locks(&self, repair: bool) -> Vec<&'static str> {
        self.all.iter().flat_map(|h| h.locks(repair)).collect()
    }

    pub(crate) fn write_failures(&self) -> Vec<Value> {
        self.all.iter().flat_map(|h| h.write_failures()).collect()
    }

    pub(crate) fn handler(&self, action: &str) -> Option<&Arc<dyn PackHooks>> {
        self.all.iter().find(|h| h.handles(action))
    }

    /// Runs `action` in the pack that serves it.
    pub(crate) fn call(&self, rt: &Arc<Runtime>, action: &str, params: Value) -> CallResult {
        match self.handler(action) {
            Some(h) => h.call(&PackRunCtx::new(rt), action, params),
            None => Err(err("unknown_method", format!("no action {action}"))),
        }
    }

    pub(crate) fn on_event(&self, rt: &Runtime, ev: &Event) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || h.on_event(&PackCtx::new(rt), ev));
        }
    }

    pub(crate) fn on_session_end(&self, rt: &Runtime, session: &str) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || {
                h.on_session_end(&PackCtx::new(rt), session)
            });
        }
    }

    /// Input for a session, told to every pack. Not filtered by state: this is the input path, and
    /// asking takes the settings lock.
    pub(crate) fn on_session_input(&self, rt: &Runtime, session: &str, bytes: &[u8], typed: bool) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || {
                h.on_session_input(&PackCtx::new(rt), session, bytes, typed)
            });
        }
    }

    /// A session is about to be closed on request, told to every pack.
    pub(crate) fn on_session_forget(&self, rt: &Runtime, session: &str) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || {
                h.on_session_forget(&PackCtx::new(rt), session)
            });
        }
    }

    /// Tells every pack an agent was closed, and gathers what they marked.
    pub(crate) fn on_agent_closed(&self, rt: &Runtime, name: &str, session: &str) -> AgentClosed {
        let mut all = AgentClosed::default();
        for h in &self.all {
            let one =
                crate::runtime::state::contain(rt, h.id(), || h.on_agent_closed(name, session))
                    .unwrap_or_default();
            all.as_child.extend(one.as_child);
            all.as_parent.extend(one.as_parent);
            all.persist_tasks.extend(one.persist_tasks);
        }
        all
    }

    pub(crate) fn on_agent_renamed(&self, rt: &Runtime, from: &str, to: &str) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.on_agent_renamed(from, to));
        }
    }

    pub(crate) fn on_agent_cancel(&self, rt: &Runtime, session: &str, task: &str, confirmed: bool) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || {
                h.on_agent_cancel(session, task, confirmed)
            });
        }
    }

    pub(crate) fn agent_facts(
        &self,
        rt: &Runtime,
        name: &str,
        session: &str,
        slots: Option<&Slots>,
    ) -> AgentFacts {
        let mut all = AgentFacts::default();
        for h in &self.all {
            let one =
                crate::runtime::state::contain(rt, h.id(), || h.agent_facts(name, session, slots))
                    .unwrap_or_default();
            all.unread_mail += one.unread_mail;
            if all.mail.is_none() {
                all.mail = one.mail;
            }
            all.queued_replies += one.queued_replies;
            all.open_tasks.extend(one.open_tasks);
            all.current_task = all.current_task.or(one.current_task);
        }
        all
    }

    pub(crate) fn mail_facts(&self, rt: &Runtime, name: &str, session: &str) -> Option<MailFacts> {
        let agents = rt.agents.locked();
        if agents
            .get(name)
            .is_none_or(|agent| agent.session != session)
        {
            return None;
        }
        self.all.iter().find_map(|hook| {
            crate::runtime::state::contain(rt, hook.id(), || hook.mail_facts(name)).flatten()
        })
    }

    pub(crate) fn checkpoint_dir(&self, rt: &Runtime, slots: &Slots) -> Option<PathBuf> {
        self.all.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.checkpoint_dir(slots)).flatten()
        })
    }

    pub(crate) fn task_ends(&self, rt: &Runtime, task: &str) -> Option<(String, String)> {
        self.all.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.task_ends(task)).flatten()
        })
    }

    pub(crate) fn assigned_objective(
        &self,
        rt: &Runtime,
        ag: &crate::agent::Agent,
    ) -> Option<(String, String)> {
        self.all.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.assigned_objective(ag)).flatten()
        })
    }

    pub(crate) fn inbox_items(&self, rt: &Runtime) -> Vec<InboxEntry> {
        self.all
            .iter()
            .flat_map(|h| {
                crate::runtime::state::contain(rt, h.id(), || h.inbox_items()).unwrap_or_default()
            })
            .collect()
    }

    /// Runs each on pack's `tick` when its declared interval has come round. `count` is the
    /// supervisor's 100 ms tick number.
    pub(crate) fn tick(&self, rt: &Arc<Runtime>, count: u32) {
        for h in self.on(rt) {
            let Some(every) = h.tick_interval() else {
                continue;
            };
            let every = (every.as_millis() / 100).max(1) as u32;
            if count.is_multiple_of(every) {
                crate::runtime::state::contain(rt, h.id(), || h.tick(&PackRunCtx::new(rt)));
            }
        }
    }

    /// Pending writes reach disk whether the pack is on or off: a store can outlive the switch
    /// (another pack may still use it) and a write never waits for it.
    pub(crate) fn flush(&self, rt: &Runtime) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.flush());
        }
    }

    pub(crate) fn retry_saves(&self, rt: &Runtime) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.retry_saves());
        }
    }

    /// A state-directory handoff reaches every pack's stores, on or off.
    pub(crate) fn freeze(&self, rt: &Runtime, reason: &str) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.freeze(reason));
        }
    }

    pub(crate) fn thaw(&self, rt: &Runtime, reason: &str) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.thaw(reason));
        }
    }

    pub(crate) fn rollback(
        &self,
        rt: &Runtime,
        store: &str,
        dir: &Path,
    ) -> Option<Result<PathBuf, String>> {
        self.all.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.rollback(store, dir)).flatten()
        })
    }

    /// Service shutdown reaches every pack, on or off: an off pack holds nothing, and the call is
    /// cheap for one that never started.
    pub(crate) fn shutdown(&self, rt: &Runtime) {
        for h in &self.all {
            crate::runtime::state::contain(rt, h.id(), || h.shutdown());
        }
    }

    pub(crate) fn privacy_delete(&self, rt: &Runtime, kind: &str) -> Option<Vec<String>> {
        // Privacy deletion reaches an off pack's stores too.
        self.all.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.privacy_delete(kind)).flatten()
        })
    }

    pub(crate) fn handoff_blockers(&self, _rt: &Runtime) -> Vec<String> {
        // Switching a pack off can leave work or unread evidence in its existing tables.
        self.all.iter().flat_map(|h| h.handoff_blockers()).collect()
    }

    pub(crate) fn action_scope(
        &self,
        rt: &Runtime,
        caller: &Caller,
        action: &str,
    ) -> Option<String> {
        // Every pack answers, on or off: a scope is metadata, and the call itself refuses with
        // `disabled` for a pack that is off (a plugin action must not read as unknown).
        let _ = rt;
        self.all.iter().find_map(|h| h.action_scope(caller, action))
    }
}

impl PackRegistry {
    /// Poisoned locks of every pack, on or off, made usable again. Not contained: `contain` itself
    /// calls this.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        self.all.iter().flat_map(|h| h.repair()).collect()
    }

    /// The store state of every pack, on or off, in registration order.
    pub(crate) fn store_status(&self, rt: &Runtime) -> StoreStatus {
        let mut all = StoreStatus::default();
        for h in &self.all {
            let s =
                crate::runtime::state::contain(rt, h.id(), || h.store_status()).unwrap_or_default();
            all.poisoned.extend(s.poisoned);
            all.frozen.extend(s.frozen);
            all.failing.extend(s.failing);
        }
        all
    }

    pub(crate) fn take_dropped_changes(&self, rt: &Runtime) -> Vec<(&'static str, String)> {
        self.on(rt)
            .flat_map(|h| {
                crate::runtime::state::contain(rt, h.id(), || h.take_dropped_changes())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// How the pack that launched `origin` groups it for a broadcast (only while that pack is on).
    pub(crate) fn broadcast_target(
        &self,
        rt: &Runtime,
        origin: &PaneOrigin,
        host: Option<&str>,
    ) -> Option<BroadcastGroup> {
        self.on(rt)
            .find(|h| h.id() == origin.pack)
            .and_then(|h| h.broadcast_target(origin, host))
    }
}
