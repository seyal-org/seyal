//! Remaining breadth families (M05-M10): history/resume, scheduling and job matching, handoff
//! snapshots, integrations and agent gates, workflow and dispatch, scripting/compat surfaces,
//! security tooling and remote-adjacent helpers. Each family is one file with its own specs and
//! dispatch; this file holds core's part of the persisted state and the registry.
//!
//! Everything here is composed from existing actions (`Runtime::call`). State is one JSON file per
//! owner under `more/`, each written atomically; without a state directory it lives in memory. Core
//! owns `core.json`; the other five belong to packs, which hold them with their types
//! (`packs::store_files` opens all six together).

use crate::runtime::more_store::{self, Pack, Spec, StoreFile};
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

type Extra = serde_json::Map<String, Value>;

/// Core's file (`more/core.json`): restore rules and records, notifications, secrets and the
/// update channel, the agent-integration switch and saved agent views, the authorized file roots
/// and the clipboard policy. `extra` keeps keys this build does not know.
#[derive(Serialize, Deserialize, Default)]
pub struct CoreData {
    #[serde(default)]
    pub restore: restore::Data,
    #[serde(default)]
    pub integ: integ::Data,
    #[serde(default)]
    pub flow: flow::Data,
    #[serde(default)]
    pub secure: secure::Data,
    #[serde(default)]
    pub notify: notify::Data,
    #[serde(default)]
    pub clipboard: remote::Policy,
    #[serde(flatten)]
    pub extra: Extra,
}

// Paths that are local to this machine (absolute paths, local ids, timestamps of local events);
// everything else is a shareable setting. See docs/core-more.md.
pub(crate) const CORE: Spec = Spec {
    name: "core",
    file: "core.json",
    local: &[
        &["restore", "allow"],
        &["restore", "records"],
        &["restore", "next_record"],
        &["notify", "seen"],
        &["notify", "log"],
        &["secure", "secrets"],
        &["flow", "roots"],
    ],
};

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    /// Status of `more.json`, the layout marker.
    pub(crate) marker: Mutex<crate::store_schema::StoreStatus>,
    pub(crate) core: Arc<Pack<CoreData>>,
    /// Core's file and each pack's, always in this order (`packs::store_files` opens them). What
    /// reaches all of them (save, retry, freeze, health, `state.info`, rollback) goes through here
    /// and knows only [`StoreFile`]; the packs hold their own file with its type.
    files: [Arc<dyn StoreFile>; 6],
    /// Keep Mac Awake: a live child, never saved (`power.rs`).
    pub(crate) power: crate::power::KeepAwake,
    /// Adapter checks (`integration.check`), used by `agent.cancel`.
    pub(crate) live: Mutex<integ::Live>,
    pub(crate) rlive: Mutex<remote::Live>,
    /// JSON type of the last successful result per action (capability registry evidence).
    pub(crate) observed: std::sync::RwLock<std::collections::HashMap<String, &'static str>>,
    /// Serializes saved-history writes with privacy deletion and invalidates in-flight snapshots.
    pub(crate) history_gate: Mutex<()>,
    pub(crate) history_epoch: std::sync::atomic::AtomicU64,
}

impl State {
    pub(crate) fn new(
        dir: Option<PathBuf>,
        marker: crate::store_schema::StoreStatus,
        core: Arc<Pack<CoreData>>,
        files: [Arc<dyn StoreFile>; 6],
    ) -> State {
        State {
            dir,
            marker: Mutex::new(marker),
            core,
            files,
            power: Default::default(),
            live: Mutex::default(),
            rlive: Mutex::default(),
            observed: Default::default(),
            history_gate: Mutex::new(()),
            history_epoch: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Writes every owner file (shutdown; each save only writes when it has something newer).
    pub(crate) fn save(&self) {
        for f in &self.files {
            f.save();
        }
    }

    /// Writes again every file whose last save failed (the save-retry timer and shutdown).
    pub(crate) fn retry_saves(&self) {
        for f in &self.files {
            f.retry();
        }
    }

    /// Stops every owner file from being written, for `reason` (a state-directory handoff). Taken
    /// under each file's write lock: a write in progress finishes first, and none starts after.
    /// A file already frozen keeps its own reason.
    pub(crate) fn freeze(&self, reason: &str) {
        for f in &self.files {
            let _writes = f.write_lock().locked();
            f.store_status()
                .locked()
                .frozen
                .get_or_insert_with(|| reason.into());
        }
    }

    /// Refuses once any file belongs to a successor.
    pub(crate) fn refuse_if_handed_off(&self) -> Result<(), crate::proto::ErrorBody> {
        self.files.iter().try_for_each(|f| {
            crate::runtime::refuse_if_handed_off(&f.store_status().locked().frozen)
        })
    }

    /// Lifts [`State::freeze`] from the files frozen for that `reason`, and writes what memory
    /// holds.
    pub(crate) fn thaw(&self, reason: &str) {
        for f in &self.files {
            {
                let _writes = f.write_lock().locked();
                let mut st = f.store_status().locked();
                if st.frozen.as_deref() != Some(reason) {
                    continue;
                }
                st.frozen = None;
                // What was dropped is written below, so a later drop is news again.
                st.change_dropped = false;
                st.drop_reported = false;
            }
            f.save();
        }
    }

    /// The error kind of a failed save of any file, while memory holds state the disk does not.
    pub(crate) fn unsaved(&self) -> Option<String> {
        self.write_errors().into_iter().next()
    }

    /// Whether a panic poisoned the data lock of any owner file.
    pub(crate) fn poisoned(&self) -> bool {
        self.files.iter().any(|f| f.poisoned())
    }

    /// The reason each frozen file is frozen (a poisoned lock freezes its file), by file name.
    pub(crate) fn frozen_files(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![];
        if let Some(w) = self.marker.locked().frozen.clone() {
            out.push(("more", w));
        }
        for f in &self.files {
            let why = f
                .store_status()
                .locked()
                .frozen
                .clone()
                .or_else(|| f.poisoned().then(|| crate::runtime::POISONED.to_string()));
            out.extend(why.map(|w| (f.name(), w)));
        }
        out
    }

    /// Save failures by file (error kind only).
    pub(crate) fn write_errors(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .marker
            .locked()
            .write_error
            .clone()
            .into_iter()
            .collect();
        out.extend(
            self.files
                .iter()
                .filter_map(|f| f.store_status().locked().write_error.clone()),
        );
        out
    }

    /// Freeze reasons of files that dropped a change, once each.
    pub(crate) fn take_drop_reports(&self) -> Vec<String> {
        self.files
            .iter()
            .filter_map(|f| f.store_status().locked().take_drop_report())
            .collect()
    }

    /// `state.info`: the marker's status, with the first problem of any owner file lifted to the
    /// top (as when it was one file) and each file's own status under `files`.
    pub(crate) fn status_json(&self) -> Value {
        let m = self.marker.locked().clone();
        let mut top = serde_json::to_value(&m).unwrap_or_default();
        let mut files = serde_json::Map::new();
        for f in &self.files {
            let s = f.store_status().locked().clone();
            for k in ["frozen", "quarantined", "write_error"] {
                if top[k].is_null()
                    && let Ok(v) = serde_json::to_value(&s)
                    && !v[k].is_null()
                {
                    top[k] = v[k].clone();
                }
            }
            files.insert(
                f.name().into(),
                serde_json::to_value(&s).unwrap_or_default(),
            );
        }
        top["files"] = Value::Object(files);
        top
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

    /// The write lock of core's file, for a test that needs a save "in progress".
    #[cfg(test)]
    pub(crate) fn save_written_for_test(&self) -> crate::lockrank::RankGuard<'_, u64> {
        self.core.write_lock_for_test()
    }

    /// Puts the single file of before the split back as `more.json` and freezes every owner file.
    /// Each file is frozen first, under its own write lock (every save checks `frozen` there), so
    /// no snapshot can land after the restore; a failed restore unfreezes. Changes made since the
    /// split are not in the restored file.
    pub(crate) fn rollback(&self) -> Result<PathBuf, String> {
        let Some(dir) = &self.dir else {
            return Err("no state directory".into());
        };
        let mut prev = vec![];
        for f in &self.files {
            let _writes = f.write_lock().locked();
            prev.push(
                f.store_status()
                    .locked()
                    .frozen
                    .replace("rolled back".into()),
            );
        }
        let paths: Vec<&std::path::Path> = self.files.iter().filter_map(|f| f.path()).collect();
        more_store::restore_pre_split(dir, &paths)
            .inspect_err(|_| {
                for (f, p) in self.files.iter().zip(prev) {
                    f.store_status().locked().frozen = p;
                }
            })
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => format!(
                    "no pre-split copy at {}",
                    dir.join(more_store::PRE_SPLIT_FILE).display()
                ),
                k => format!("could not restore the single file ({k:?})"),
            })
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
                $( if $fam::handles(m) && let Some(r) = $fam::call(self, m, p.clone()) {
                    // A change the disk refused (full disk) is kept in memory and retried, and
                    // is not reported as saved.
                    return r.map(|mut v| {
                        if let (Some(why), Some(o)) = (self.more.unsaved(), v.as_object_mut()) {
                            o.insert("persisted".into(), false.into());
                            o.insert("persist_error".into(), why.into());
                        }
                        v
                    });
                } )+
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
