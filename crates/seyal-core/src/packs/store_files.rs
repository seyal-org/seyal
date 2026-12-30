//! The one opener of the `more/` files (docs/core-more.md): core's and the five that belong to
//! packs. Each owner holds its own file with its type; the split of the single file an older build
//! wrote needs all six at once, so it happens here, before any owner has its file.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    agents::{attrib, dispatch, integ, review},
    events::{notify, sched},
    persistence::restore,
    plugins::market,
    remote::modes as remote,
    runtime::{
        families::{self, CORE, CoreData},
        more_store::{self, Pack, Probe, Spec, StoreFile},
    },
    security::{gittrust, secure},
    store_schema::StoreStatus,
    sync::LockExt,
    work::{flow, tools},
};

type Extra = serde_json::Map<String, Value>;

/// Review's file (`more/review.json`): quality gates, trusted repositories, worktree repositories
/// and review comments.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct ReviewData {
    #[serde(default)]
    pub attrib: attrib::Data,
    #[serde(default)]
    pub gittrust: gittrust::Data,
    /// Repositories where a worktree was created, newest first.
    #[serde(default)]
    pub worktree_repos: Vec<String>,
    /// Review line comments, at most 256.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_comments: Vec<review::Stored>,
    /// The last comment id given out, so none is used again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_next_id: Option<u64>,
    /// The checkouts that may keep a snapshot of their last review send, at most 256.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent_roots: Vec<SentRoot>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Where the snapshot of one checkout's last review send is kept, so that it can be removed when
/// the checkout is gone.
#[derive(Serialize, Deserialize, Default, Clone)]
pub(crate) struct SentRoot {
    #[serde(default)]
    pub root: String,
    /// The repository that holds the ref: the git common directory.
    #[serde(default)]
    pub common: String,
    /// The commit that stands for the last send; empty once it no longer does.
    #[serde(default)]
    pub commit: String,
}

/// Automation's file (`more/automation.json`): schedules, subscriptions and saved tools.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct AutomationData {
    #[serde(default)]
    pub sched: sched::Data,
    #[serde(default)]
    pub tools: tools::Data,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Teamwork's file (`more/teamwork.json`): the dispatch policy.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct TeamworkData {
    #[serde(default)]
    pub dispatch: dispatch::Data,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Remote's file (`more/remote.json`): the composed items.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct RemoteData {
    #[serde(default)]
    pub items: Vec<remote::Item>,
    #[serde(default)]
    pub next: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Plugins' file (`more/plugins.json`): the pinned market index.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct PluginsData {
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

// Paths that are local to this machine; everything else is a shareable setting (see `CORE`).
const REVIEW: Spec = Spec {
    name: "review",
    file: "review.json",
    local: &[
        &["attrib"],
        &["gittrust"],
        &["worktree_repos"],
        &["review_comments"],
        &["review_next_id"],
        &["sent_roots"],
    ],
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
            review_comments: Vec::new(),
            review_next_id: None,
            sent_roots: Vec::new(),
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

/// The packs' files, each for the pack that owns it.
pub(crate) struct PackFiles {
    pub(crate) review: Arc<Pack<ReviewData>>,
    pub(crate) remote: Arc<Pack<RemoteData>>,
    pub(crate) plugins: Arc<Pack<PluginsData>>,
    pub(crate) teamwork: Arc<Pack<TeamworkData>>,
    pub(crate) automation: Arc<Pack<AutomationData>>,
}

type Packs = (
    Pack<CoreData>,
    Pack<ReviewData>,
    Pack<RemoteData>,
    Pack<PluginsData>,
    Pack<TeamworkData>,
    Pack<AutomationData>,
);

/// Opens the six files under `<state_dir>/more` (in memory without one): core's state, which also
/// reaches every file by its [`StoreFile`] side, and the packs' files.
pub(crate) fn open(state_dir: Option<PathBuf>) -> (families::State, PackFiles) {
    let dir = state_dir.map(|d| d.join("more"));
    let mut marker = StoreStatus::default();
    let (core, review, remote, plugins, teamwork, automation) = match &dir {
        None => (
            Pack::memory(&CORE),
            Pack::memory(&REVIEW),
            Pack::memory(&REMOTE),
            Pack::memory(&PLUGINS),
            Pack::memory(&TEAMWORK),
            Pack::memory(&AUTOMATION),
        ),
        Some(d) => open_layout(d, &mut marker),
    };
    let core = Arc::new(core);
    let packs = PackFiles {
        review: Arc::new(review),
        remote: Arc::new(remote),
        plugins: Arc::new(plugins),
        teamwork: Arc::new(teamwork),
        automation: Arc::new(automation),
    };
    // The order saves, health and `state.info` have always listed them in.
    let files: [Arc<dyn StoreFile>; 6] = [
        core.clone(),
        packs.review.clone(),
        packs.remote.clone(),
        packs.plugins.clone(),
        packs.teamwork.clone(),
        packs.automation.clone(),
    ];
    (families::State::new(dir, marker, core, files), packs)
}

/// Reads `more.json`; splits it into the owner files first if it is the single file of an
/// older build. The split is atomic as a whole: the exact old file is kept, every owner file
/// is written and synced, and only then does `more.json` become the marker (a newer schema,
/// so an older build leaves the layout alone). A crash before that leaves the old file
/// authoritative and the next start splits again.
fn open_layout(dir: &Path, marker: &mut StoreStatus) -> Packs {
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
