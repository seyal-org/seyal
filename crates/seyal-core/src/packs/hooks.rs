//! The extension points core offers a pack, and the registry core iterates. Core never names a
//! pack here: it asks every registered pack that is switched on.
//!
//! ## Migrating a pack to hooks (checklist)
//! 1. Put the pack's runtime state in one struct owned by a type implementing [`PackHooks`]
//!    (allocate it lazily, on the first action or event: an unused pack holds nothing). Remove
//!    its field from `Runtime`.
//! 2. Implement `handles` + `call` for its actions, and delete its arm in `Runtime::call_core`.
//! 3. Move each direct call into the matching hook: events (`on_event`), session end
//!    (`on_session_end`), timers (`tick`, with `tick_interval`), `flush`/`retry_saves`, `shutdown`,
//!    `privacy_delete`, `health`, `live_objects` and `handoff_blockers`, plus `action_scope` for
//!    dynamic actions. Delete the direct call site.
//! 4. Register it in [`builtin`]: one line. Its owner rules and `packs.<id>` setting already exist.
//! 5. With the pack on, behaviour must be identical to before; with it off its hooks never run.
//!    Add the off/on cases to `tests/packs.rs`.
//!
//! Hooks are called with no runtime lock held, from any thread, and a panic in one is contained
//! to the pack. They must not assume the Unix socket transport and receive a caller by reference
//! so identity can grow without changing a signature.

use std::{sync::Arc, time::Duration};

use serde_json::Value;

use super::PackState;
use crate::{
    access::Caller,
    proto::ErrorBody,
    proto::Event,
    runtime::{CallResult, Runtime, err},
};

/// What a pack gives core. Every method defaults to doing nothing. `freeze`, `rollback`, `repair`
/// and `get` have no core call site yet: each arrives with the first pack that needs it.
#[allow(dead_code)]
pub(crate) trait PackHooks: std::any::Any + Send + Sync {
    /// The pack id in [`super::PACKS`].
    fn id(&self) -> &'static str;
    /// Whether this pack serves `action` (one of its owned actions).
    fn handles(&self, _action: &str) -> bool {
        false
    }
    /// Runs one of its actions. Only called when `handles(action)` and the pack is on.
    fn call(&self, _rt: &Arc<Runtime>, action: &str, _params: Value) -> CallResult {
        Err(err("unknown_method", format!("no action {action}")))
    }
    /// An event was emitted.
    fn on_event(&self, _rt: &Runtime, _event: &Event) {}
    /// A terminal session ended.
    fn on_session_end(&self, _rt: &Runtime, _session: &str) {}
    /// How often `tick` should run; `None` registers no timer at all.
    fn tick_interval(&self) -> Option<Duration> {
        None
    }
    /// Called about every `tick_interval` (rounded to the supervisor's 100 ms) while the pack is on.
    fn tick(&self, _rt: &Arc<Runtime>) {}
    /// Store health for `packs.list`.
    fn health(&self) -> Option<Value> {
        None
    }
    /// Write durable state now.
    fn flush(&self) {}
    /// Write again what an earlier failed save left in memory.
    fn retry_saves(&self) {}
    /// Repair its stores.
    fn repair(&self) -> Option<Value> {
        None
    }
    /// Stop writing its stores (state lock, handoff).
    fn freeze(&self, _reason: &str) {}
    /// Roll one of its stores back.
    fn rollback(&self, _store: &str) -> Result<(), ErrorBody> {
        Ok(())
    }
    /// Delete the stored data of `kind` if it is this pack's; `None` when it is not.
    fn privacy_delete(&self, _kind: &str) -> Option<Vec<String>> {
        None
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
    /// Reasons a live handoff must not go ahead.
    fn handoff_blockers(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The registered packs. Built once with the runtime.
pub(crate) struct PackRegistry(Vec<Arc<dyn PackHooks>>);

/// Every pack that has been moved onto hooks. Add one line per migrated pack.
pub(crate) fn builtin(data_dir: Option<std::path::PathBuf>) -> PackRegistry {
    PackRegistry(vec![
        Arc::new(super::browser::BrowserPack::default()),
        Arc::new(super::plugins::PluginsPack::new(data_dir)),
    ])
}

impl PackRegistry {
    pub(crate) fn get(&self, id: &str) -> Option<&Arc<dyn PackHooks>> {
        self.0.iter().find(|h| h.id() == id)
    }

    /// The registered pack of concrete type `T`, for the one place core needs its typed state.
    pub(crate) fn typed<T: 'static>(&self) -> Option<&T> {
        self.0.iter().find_map(|h| {
            let any: &dyn std::any::Any = h.as_ref();
            any.downcast_ref::<T>()
        })
    }

    /// The packs that are on, as hooks.
    fn on<'a>(&'a self, rt: &'a Runtime) -> impl Iterator<Item = &'a Arc<dyn PackHooks>> {
        self.0
            .iter()
            .filter(|h| rt.pack_state(h.id()) == PackState::On)
    }

    pub(crate) fn handler(&self, action: &str) -> Option<&Arc<dyn PackHooks>> {
        self.0.iter().find(|h| h.handles(action))
    }

    /// Runs `action` in the pack that serves it.
    pub(crate) fn call(&self, rt: &Arc<Runtime>, action: &str, params: Value) -> CallResult {
        match self.handler(action) {
            Some(h) => h.call(rt, action, params),
            None => Err(err("unknown_method", format!("no action {action}"))),
        }
    }

    pub(crate) fn on_event(&self, rt: &Runtime, ev: &Event) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || h.on_event(rt, ev));
        }
    }

    pub(crate) fn on_session_end(&self, rt: &Runtime, session: &str) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || h.on_session_end(rt, session));
        }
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
                crate::runtime::state::contain(rt, h.id(), || h.tick(rt));
            }
        }
    }

    pub(crate) fn flush(&self, rt: &Runtime) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || h.flush());
        }
    }

    pub(crate) fn retry_saves(&self, rt: &Runtime) {
        for h in self.on(rt) {
            crate::runtime::state::contain(rt, h.id(), || h.retry_saves());
        }
    }

    /// Service shutdown reaches every pack, on or off: an off pack holds nothing, and the call is
    /// cheap for one that never started.
    pub(crate) fn shutdown(&self, rt: &Runtime) {
        for h in &self.0 {
            crate::runtime::state::contain(rt, h.id(), || h.shutdown());
        }
    }

    pub(crate) fn privacy_delete(&self, rt: &Runtime, kind: &str) -> Option<Vec<String>> {
        // Privacy deletion reaches an off pack's stores too.
        self.0.iter().find_map(|h| {
            crate::runtime::state::contain(rt, h.id(), || h.privacy_delete(kind)).flatten()
        })
    }

    pub(crate) fn handoff_blockers(&self, rt: &Runtime) -> Vec<String> {
        self.on(rt).flat_map(|h| h.handoff_blockers()).collect()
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
        self.0.iter().find_map(|h| h.action_scope(caller, action))
    }
}
