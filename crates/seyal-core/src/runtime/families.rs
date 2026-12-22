//! Remaining breadth families (M05-M10): history/resume, scheduling and job matching, handoff
//! snapshots, integrations and agent gates, workflow and dispatch, scripting/compat surfaces,
//! security tooling and remote-adjacent helpers. Each family is one file with its own specs and
//! dispatch; this file holds the shared persisted state and the registry.
//!
//! Everything here is composed from existing actions (`Runtime::call`); state is one JSON file
//! under the state directory, written atomically. Without a state directory it lives in memory.

use crate::sync::LockExt;
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    agents::{attrib, dispatch, integ},
    events::{alerts, notify, sched, script},
    persistence::{handoff, restore},
    plugins::{compat, market},
    power,
    remote::modes as remote,
    runtime::capability,
    runtime::{ActionSpec, CallResult, Runtime, err},
    security::{gittrust, secure},
    work::{flow, tools},
    workspace::views,
};

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    #[serde(default)]
    pub restore: restore::Data,
    #[serde(default)]
    pub sched: sched::Data,
    #[serde(default)]
    pub integ: integ::Data,
    #[serde(default)]
    pub attrib: attrib::Data,
    #[serde(default)]
    pub flow: flow::Data,
    #[serde(default)]
    pub dispatch: dispatch::Data,
    #[serde(default)]
    pub secure: secure::Data,
    #[serde(default)]
    pub remote: remote::Data,
    #[serde(default)]
    pub notify: notify::Data,
    #[serde(default)]
    pub market: market::Data,
    #[serde(default)]
    pub tools: tools::Data,
    #[serde(default)]
    pub gittrust: gittrust::Data,
    /// Repositories where a worktree was created, newest first (`worktree_repos`).
    #[serde(default)]
    pub worktree_repos: Vec<String>,
}

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    /// Versioned-file status of more.json (resume rules, schedules, ...).
    pub(crate) store: Mutex<crate::store_schema::StoreStatus>,
    pub(crate) d: Mutex<Data>,
    /// Keep Mac Awake: a live child, never saved (`power.rs`).
    pub(crate) power: crate::power::KeepAwake,
    pub(crate) live: Mutex<integ::Live>,
    pub(crate) plive: Mutex<dispatch::Live>,
    pub(crate) rlive: Mutex<remote::Live>,
    /// Schedules and subscriptions with a firing on the worker pool right now.
    pub(crate) inflight: Mutex<std::collections::HashSet<String>>,
    /// JSON type of the last successful result per action (capability registry evidence).
    pub(crate) observed: std::sync::RwLock<std::collections::HashMap<String, &'static str>>,
    /// Serializes saved-history writes with privacy deletion and invalidates in-flight snapshots.
    pub(crate) history_gate: Mutex<()>,
    pub(crate) history_epoch: std::sync::atomic::AtomicU64,
    /// Orders `more.json` snapshots (taken under `d`); see `save`.
    save_ticket: std::sync::atomic::AtomicU64,
    /// Highest ticket written; held only around the file write (a leaf lock).
    save_written: crate::lockrank::Ranked<u64>,
}

/// On-disk schema of more.json (0 was the bare data object).
pub const STORE_SCHEMA: u32 = 1;

impl State {
    pub fn new(dir: Option<PathBuf>) -> State {
        let dir = dir.map(|d| d.join("more"));
        let (payload, store) = match &dir {
            Some(d) => {
                crate::store_schema::open_as::<Data>(&d.join("more.json"), STORE_SCHEMA, &|_, p| {
                    Some(p)
                })
            }
            None => (None, Default::default()),
        };
        let data = payload.unwrap_or_default();
        State {
            dir,
            store: Mutex::new(store),
            d: Mutex::new(data),
            power: Default::default(),
            live: Mutex::default(),
            plive: Mutex::default(),
            rlive: Mutex::default(),
            inflight: Mutex::default(),
            observed: Default::default(),
            history_gate: Mutex::new(()),
            history_epoch: std::sync::atomic::AtomicU64::new(0),
            save_ticket: std::sync::atomic::AtomicU64::new(0),
            save_written: crate::lockrank::Ranked::new(
                crate::lockrank::rank::MORE_SAVE_WRITTEN,
                "more.save_written",
                0,
            ),
        }
    }

    /// Remembers the JSON type of a successful result; the first sighting takes the lock.
    pub(crate) fn note_result(&self, method: &str, v: &Value) {
        let t = capability::type_name(v);
        // Almost every call finds its type already recorded: a shared read, no writer lock.
        {
            let g = self.observed.read().unwrap_or_else(|e| e.into_inner());
            if g.get(method) == Some(&t) || g.len() >= 4096 {
                return;
            }
        }
        let mut g = self.observed.write().unwrap_or_else(|e| e.into_inner());
        if g.get(method) != Some(&t) && g.len() < 4096 {
            g.insert(method.to_string(), t);
        }
    }

    /// The write lock, for a test that needs a save "in progress".
    #[cfg(test)]
    pub(crate) fn save_written_for_test(&self) -> crate::lockrank::RankGuard<'_, u64> {
        self.save_written.locked()
    }

    /// Puts the schema-0 backup back and freezes saving: frozen first,
    /// with the write lock held throughout, so no save can land between the two or after them. A
    /// failed restore unfreezes.
    pub(crate) fn rollback(&self) -> Result<PathBuf, String> {
        let Some(dir) = &self.dir else {
            return Err("no state directory".into());
        };
        let _writes = self.save_written.locked();
        let prev = self.store.locked().frozen.replace("rolled back".into());
        crate::store_schema::rollback(&dir.join("more.json")).inspect_err(|_| {
            self.store.locked().frozen = prev;
        })
    }

    /// Persists after a mutation. Failure is not fatal: state stays in memory.
    pub(crate) fn save(&self) {
        let Some(dir) = &self.dir else { return };
        {
            let mut st = self.store.locked();
            if st.frozen.is_some() {
                st.note_dropped();
                return;
            }
        }
        // Copy under the data lock, write after releasing it; a ticket taken under the lock
        // drops a snapshot older than the one already on disk. Whether a panic poisoned the lock
        // is read under it too: a check before taking it could pass while another thread is
        // half-way through a change that then panics.
        let (snap, ticket, poisoned) = {
            let d = self.d.locked();
            (
                serde_json::to_value(&*d),
                self.save_ticket
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1,
                self.d.is_poisoned(),
            )
        };
        if poisoned {
            // The data may be half-changed: never written (see `runtime::POISONED`).
            let mut st = self.store.locked();
            st.frozen
                .get_or_insert_with(|| crate::runtime::POISONED.into());
            st.note_dropped();
            return;
        }
        let Ok(v) = snap else { return };
        let mut written = self.save_written.locked();
        if ticket <= *written {
            return;
        }
        // Checked under the write lock, which `rollback` holds across freezing and restoring.
        if self.store.locked().frozen.is_some() {
            self.store.locked().note_dropped();
            return;
        }
        *written = ticket;
        let r = crate::store_schema::write(&dir.join("more.json"), STORE_SCHEMA, &v);
        self.store.locked().note_write(&r);
    }
}

static ALL: LazyLock<Vec<ActionSpec>> = LazyLock::new(|| {
    let mut v = vec![];
    for f in FAMILIES {
        v.extend_from_slice(f);
    }
    v
});

pub fn specs() -> &'static [ActionSpec] {
    &ALL
}

pub fn handles(m: &str) -> bool {
    ALL.iter().any(|s| s.name == m)
}

/// Guards run before any action: disabled agent mode.
pub(crate) fn intercept(rt: &Arc<Runtime>, m: &str) -> Option<CallResult> {
    integ::intercept(rt, m)
}

/// The families, listed once: their specs, and the routing of an action to its owner.
macro_rules! families {
    ($($fam:ident),+ $(,)?) => {
        const FAMILIES: &[&[ActionSpec]] = &[$($fam::SPECS),+];

        impl Runtime {
            pub(crate) fn more_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
                $( if $fam::handles(m) && let Some(r) = $fam::call(self, m, p.clone()) { return r; } )+
                Err(err("unknown_method", format!("no action {m}")))
            }
        }
    };
}

families!(
    restore, sched, script, handoff, integ, attrib, flow, dispatch, secure, compat, remote, views,
    notify, market, alerts, capability, tools, gittrust, power,
);

pub(crate) fn digest(action: &str, params: &Value) -> String {
    let mut h = Sha256::new();
    h.update(action.as_bytes());
    h.update([0]);
    h.update(params.to_string().as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Marks `id` as having a firing in flight; false when it already has one.
pub(crate) fn mark_inflight(rt: &Runtime, id: &str) -> bool {
    rt.more
        .inflight
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string())
}

pub(crate) fn clear_inflight(rt: &Runtime, id: &str) {
    rt.more
        .inflight
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
}
