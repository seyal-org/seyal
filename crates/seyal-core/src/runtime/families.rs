//! Remaining breadth families (M05-M10): history/resume, scheduling and job matching, handoff
//! snapshots, integrations and agent gates, workflow and dispatch, scripting/compat surfaces,
//! security tooling and remote-adjacent helpers. Each family is one file with its own specs and
//! dispatch; this file holds the shared persisted state and the registry.
//!
//! Everything here is composed from existing actions (`Runtime::call`); state is one JSON file
//! under the state directory, written atomically. Without a state directory it lives in memory.

use crate::runtime::more_store::{self, Pack, Probe, Spec, StoreFile};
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

/// Review's file (`more/review.json`): quality gates, trusted repositories, worktree repositories.
#[derive(Serialize, Deserialize, Default)]
pub struct ReviewData {
    #[serde(default)]
    pub attrib: attrib::Data,
    #[serde(default)]
    pub gittrust: gittrust::Data,
    /// Repositories where a worktree was created, newest first.
    #[serde(default)]
    pub worktree_repos: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Automation's file (`more/automation.json`): schedules, subscriptions and saved tools.
#[derive(Serialize, Deserialize, Default)]
pub struct AutomationData {
    #[serde(default)]
    pub sched: sched::Data,
    #[serde(default)]
    pub tools: tools::Data,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Teamwork's file (`more/teamwork.json`): the dispatch policy.
#[derive(Serialize, Deserialize, Default)]
pub struct TeamworkData {
    #[serde(default)]
    pub dispatch: dispatch::Data,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Remote's file (`more/remote.json`): the composed items.
#[derive(Serialize, Deserialize, Default)]
pub struct RemoteData {
    #[serde(default)]
    pub items: Vec<remote::Item>,
    #[serde(default)]
    pub next: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Plugins' file (`more/plugins.json`): the pinned market index.
#[derive(Serialize, Deserialize, Default)]
pub struct PluginsData {
    #[serde(default)]
    pub market: market::Data,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `remote` as the single file stored it: the clipboard policy and the compose items together.
#[derive(Deserialize, Default)]
struct LegacyRemote {
    #[serde(default)]
    clipboard: remote::Policy,
    #[serde(default)]
    items: Vec<remote::Item>,
    #[serde(default)]
    next: u64,
}

/// The single shared file (`more/more.json`, schema 0 and 1), read once to split it.
#[derive(Deserialize, Default)]
struct LegacyData {
    #[serde(default)]
    restore: restore::Data,
    #[serde(default)]
    sched: sched::Data,
    #[serde(default)]
    integ: integ::Data,
    #[serde(default)]
    attrib: attrib::Data,
    #[serde(default)]
    flow: flow::Data,
    #[serde(default)]
    dispatch: dispatch::Data,
    #[serde(default)]
    secure: secure::Data,
    #[serde(default)]
    remote: LegacyRemote,
    #[serde(default)]
    notify: notify::Data,
    #[serde(default)]
    market: market::Data,
    #[serde(default)]
    tools: tools::Data,
    #[serde(default)]
    gittrust: gittrust::Data,
    #[serde(default)]
    worktree_repos: Vec<String>,
    /// Keys no field above names: kept in core's file.
    #[serde(flatten)]
    extra: Extra,
}

// Paths that are local to this machine (absolute paths, local ids, timestamps of local events);
// everything else is a shareable setting. See docs/core-more.md.
const CORE: Spec = Spec {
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
const REVIEW: Spec = Spec {
    name: "review",
    file: "review.json",
    local: &[&["attrib"], &["gittrust"], &["worktree_repos"]],
};
const REMOTE: Spec = Spec {
    name: "remote",
    file: "remote.json",
    local: &[&["items"], &["next"]],
};
const PLUGINS: Spec = Spec {
    name: "plugins",
    file: "plugins.json",
    local: &[&["market"]],
};
const TEAMWORK: Spec = Spec {
    name: "teamwork",
    file: "teamwork.json",
    local: &[
        &["dispatch", "launched"],
        &["dispatch", "policy", "consecutive_failures"],
        &["dispatch", "policy", "paused"],
    ],
};
const AUTOMATION: Spec = Spec {
    name: "automation",
    file: "automation.json",
    local: &[&["sched"]],
};

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    /// Status of `more.json`, the layout marker.
    pub(crate) marker: Mutex<crate::store_schema::StoreStatus>,
    pub(crate) core: Pack<CoreData>,
    pub(crate) review: Pack<ReviewData>,
    pub(crate) remote: Pack<RemoteData>,
    pub(crate) plugins: Pack<PluginsData>,
    pub(crate) teamwork: Pack<TeamworkData>,
    pub(crate) automation: Pack<AutomationData>,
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
}

/// Splits the single file's data into the six owners.
fn split(
    l: LegacyData,
) -> (
    CoreData,
    ReviewData,
    RemoteData,
    PluginsData,
    TeamworkData,
    AutomationData,
) {
    (
        CoreData {
            restore: l.restore,
            integ: l.integ,
            flow: l.flow,
            secure: l.secure,
            notify: l.notify,
            clipboard: l.remote.clipboard,
            extra: l.extra,
        },
        ReviewData {
            attrib: l.attrib,
            gittrust: l.gittrust,
            worktree_repos: l.worktree_repos,
            extra: Extra::new(),
        },
        RemoteData {
            items: l.remote.items,
            next: l.remote.next,
            extra: Extra::new(),
        },
        PluginsData {
            market: l.market,
            extra: Extra::new(),
        },
        TeamworkData {
            dispatch: l.dispatch,
            extra: Extra::new(),
        },
        AutomationData {
            sched: l.sched,
            tools: l.tools,
            extra: Extra::new(),
        },
    )
}

const FILES: [&str; 6] = [
    "core.json",
    "review.json",
    "remote.json",
    "plugins.json",
    "teamwork.json",
    "automation.json",
];

impl State {
    pub fn new(dir: Option<PathBuf>) -> State {
        let dir = dir.map(|d| d.join("more"));
        let mut marker = crate::store_schema::StoreStatus::default();
        let packs = match &dir {
            None => (
                Pack::memory(&CORE),
                Pack::memory(&REVIEW),
                Pack::memory(&REMOTE),
                Pack::memory(&PLUGINS),
                Pack::memory(&TEAMWORK),
                Pack::memory(&AUTOMATION),
            ),
            Some(d) => Self::open_layout(d, &mut marker),
        };
        let (core, review, remote, plugins, teamwork, automation) = packs;
        State {
            dir,
            marker: Mutex::new(marker),
            core,
            review,
            remote,
            plugins,
            teamwork,
            automation,
            power: Default::default(),
            live: Mutex::default(),
            plive: Mutex::default(),
            rlive: Mutex::default(),
            inflight: Mutex::default(),
            observed: Default::default(),
            history_gate: Mutex::new(()),
            history_epoch: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Reads `more.json`; splits it into the owner files first if it is the single file of an
    /// older build. The split is atomic as a whole: the exact old file is kept, every owner file
    /// is written and synced, and only then does `more.json` become the marker (a newer schema,
    /// so an older build leaves the layout alone). A crash before that leaves the old file
    /// authoritative and the next start splits again.
    #[allow(clippy::type_complexity)]
    fn open_layout(
        dir: &std::path::Path,
        marker: &mut crate::store_schema::StoreStatus,
    ) -> (
        Pack<CoreData>,
        Pack<ReviewData>,
        Pack<RemoteData>,
        Pack<PluginsData>,
        Pack<TeamworkData>,
        Pack<AutomationData>,
    ) {
        let file = dir.join(more_store::MARKER_FILE);
        let frozen = |why: &str| {
            (
                Pack::frozen(&CORE, dir, why),
                Pack::frozen(&REVIEW, dir, why),
                Pack::frozen(&REMOTE, dir, why),
                Pack::frozen(&PLUGINS, dir, why),
                Pack::frozen(&TEAMWORK, dir, why),
                Pack::frozen(&AUTOMATION, dir, why),
            )
        };
        let open = || {
            (
                Pack::open(&CORE, dir),
                Pack::open(&REVIEW, dir),
                Pack::open(&REMOTE, dir),
                Pack::open(&PLUGINS, dir),
                Pack::open(&TEAMWORK, dir),
                Pack::open(&AUTOMATION, dir),
            )
        };
        let ensure_dir = || crate::private::create_dir(dir);
        match more_store::probe(&file) {
            Probe::Frozen(st) => {
                let why = st.frozen.clone().unwrap_or_default();
                *marker = st;
                frozen(&why)
            }
            Probe::Split(st) => {
                *marker = st;
                open()
            }
            Probe::Absent(st) => {
                *marker = st;
                // A fresh store (or a lost marker): claim the layout so an older build does not
                // start a single file beside it.
                let r = ensure_dir().and_then(|()| more_store::write_marker(&file, &FILES, false));
                marker.write_error = r.err().map(|e| format!("{:?}", e.kind()));
                open()
            }
            Probe::Legacy => {
                let (payload, mut st) =
                    crate::store_schema::open_as::<LegacyData>(&file, 1, &|_, p| Some(p));
                st.schema = more_store::MARKER_SCHEMA;
                let Some(legacy) = payload else {
                    // Corrupt: set aside by `open_as`; unreadable: frozen. Either way as before.
                    let why = st.frozen.clone();
                    *marker = st;
                    return match why {
                        Some(w) => frozen(&w),
                        None => {
                            let r = more_store::write_marker(&file, &FILES, false);
                            marker.write_error = r.err().map(|e| format!("{:?}", e.kind()));
                            open()
                        }
                    };
                };
                let owners = split(legacy);
                let done = ensure_dir()
                    .and_then(|()| more_store::keep_pre_split(dir))
                    .and_then(|()| Pack::write_new(&CORE, dir, &owners.0))
                    .and_then(|()| Pack::write_new(&REVIEW, dir, &owners.1))
                    .and_then(|()| Pack::write_new(&REMOTE, dir, &owners.2))
                    .and_then(|()| Pack::write_new(&PLUGINS, dir, &owners.3))
                    .and_then(|()| Pack::write_new(&TEAMWORK, dir, &owners.4))
                    .and_then(|()| Pack::write_new(&AUTOMATION, dir, &owners.5))
                    .and_then(|()| more_store::write_marker(&file, &FILES, true));
                st.migrated_from = st.found;
                st.backup = Some(dir.join(more_store::PRE_SPLIT_FILE));
                match done {
                    Ok(()) => {
                        *marker = st;
                        open()
                    }
                    Err(e) => {
                        // `more.json` is still the old file and stays authoritative: nothing is
                        // written until the next start, which splits again.
                        let why = format!(
                            "could not split the shared file ({:?}); the old file stays in use and is not written",
                            e.kind()
                        );
                        st.frozen = Some(why.clone());
                        *marker = st;
                        let (c, r, m, p, t, a) = frozen(&why);
                        // Memory still holds the data, so the session works as before.
                        *c.d.locked() = owners.0;
                        *r.d.locked() = owners.1;
                        *m.d.locked() = owners.2;
                        *p.d.locked() = owners.3;
                        *t.d.locked() = owners.4;
                        *a.d.locked() = owners.5;
                        (c, r, m, p, t, a)
                    }
                }
            }
        }
    }

    fn files(&self) -> [&dyn StoreFile; 6] {
        [
            &self.core,
            &self.review,
            &self.remote,
            &self.plugins,
            &self.teamwork,
            &self.automation,
        ]
    }

    /// Writes every owner file (shutdown; each save only writes when it has something newer).
    pub(crate) fn save(&self) {
        for f in self.files() {
            f.save();
        }
    }

    /// Writes again every file whose last save failed (the save-retry timer and shutdown).
    pub(crate) fn retry_saves(&self) {
        for f in self.files() {
            f.retry();
        }
    }

    /// Stops every owner file from being written, for `reason` (a state-directory handoff). Taken
    /// under each file's write lock: a write in progress finishes first, and none starts after.
    /// A file already frozen keeps its own reason.
    pub(crate) fn freeze(&self, reason: &str) {
        for f in self.files() {
            let _writes = f.write_lock().locked();
            f.store_status()
                .locked()
                .frozen
                .get_or_insert_with(|| reason.into());
        }
    }

    /// Refuses once any file belongs to a successor.
    pub(crate) fn refuse_if_handed_off(&self) -> Result<(), crate::proto::ErrorBody> {
        self.files().iter().try_for_each(|f| {
            crate::runtime::refuse_if_handed_off(&f.store_status().locked().frozen)
        })
    }

    /// Lifts [`State::freeze`] from the files frozen for that `reason`, and writes what memory
    /// holds.
    pub(crate) fn thaw(&self, reason: &str) {
        for f in self.files() {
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
        self.files().iter().any(|f| f.poisoned())
    }

    /// The reason each frozen file is frozen (a poisoned lock freezes its file), by file name.
    pub(crate) fn frozen_files(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![];
        if let Some(w) = self.marker.locked().frozen.clone() {
            out.push(("more", w));
        }
        for f in self.files() {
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
            self.files()
                .iter()
                .filter_map(|f| f.store_status().locked().write_error.clone()),
        );
        out
    }

    /// Freeze reasons of files that dropped a change, once each.
    pub(crate) fn take_drop_reports(&self) -> Vec<String> {
        self.files()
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
        for f in self.files() {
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
        for f in self.files() {
            let _writes = f.write_lock().locked();
            prev.push(
                f.store_status()
                    .locked()
                    .frozen
                    .replace("rolled back".into()),
            );
        }
        let paths: Vec<&std::path::Path> = self.files().iter().filter_map(|f| f.path()).collect();
        more_store::restore_pre_split(dir, &paths)
            .inspect_err(|_| {
                for (f, p) in self.files().iter().zip(prev) {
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
