//! The Review pack: work items, receipts, artifacts, attachments, verification, review comments,
//! shipping and worktrees. It owns the work store (`work/work.json` and its blobs) and its
//! writer. Nothing is read from disk until the first action, diagnostic or privacy request that
//! needs the store; an unused pack holds nothing.
//!
//! It also owns its `more/` file (`review.json`: gates, trusted repositories, worktree
//! repositories; opened at start by `packs::store_files`) and the worktree leases (which agent a
//! worktree was made for). Both are reachable with the pack off: core and Teamwork use them.
//! Review comments are stored in `review.json` (`agents::review`). Shipping plans in progress are
//! in memory only, behind one leaf lock (`Runtime::x_drafts`); the directory to checkpoint at an agent's turn end is in that agent's slot.
//!
//! ## The accessor interface tasks use
//! The `task.*` actions (Teamwork pack) live in the same file and use the same store. They keep
//! using it through exactly three `Runtime` methods, so Teamwork never names the Review pack:
//! * [`Runtime::work`]: the store behind its lock (opens it on first use, also with Review off:
//!   a switch hides actions, it never makes data unreachable),
//! * [`Runtime::work_w`]: the store's writer (`store_writer`: `mark`, `covered`, `upto_now`),
//! * [`Runtime::flush_work`]: returns once the file covers a change number.
//!
//! Core's own periodic and shutdown writes reach the store through the hooks below (`flush`,
//! `freeze`, `thaw`, `store_status`, `privacy_delete`, `rollback`), never through the field.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use super::ctx::PackRunCtx;
use serde_json::{Value, json};

use super::{
    hooks::{PackHooks, StoreStatus},
    slots::Slots,
    store_files::{ReviewData, SentRoot},
};
use crate::{
    agents::{
        review::Stored,
        ship::{CheckpointSlot, Drafts},
    },
    lockrank::{Hooked, Ranked, rank},
    runtime::{
        CallResult, POISONED, Runtime,
        more_store::{Pack, StoreFile},
    },
    store_writer::Writer,
    sync::LockExt,
    vcs::worktree::Start,
    work::Store,
};

/// The work store and its writer: the pack's state.
pub(crate) struct WorkState {
    pub(crate) store: Hooked<Store>,
    pub(crate) w: Writer,
}

impl WorkState {
    /// Returns when the work file covers change `upto`; then removes the blobs of records that
    /// write removed (never before: a blob is deleted only once the record that named it is gone
    /// from disk).
    pub(crate) fn flush(&self, upto: u64) {
        self.w.flush(
            upto,
            || self.store.locked().snapshot(),
            |r| self.store.locked().commit_write(r),
        );
        let covered = self.w.covered();
        self.store.locked().reap_blobs(covered);
    }
}

#[derive(Default)]
struct Gate {
    /// A freeze asked for before the store was opened; applied when it is.
    freeze: Option<String>,
}

pub(crate) struct ReviewPack {
    /// The work store directory (`<state>/work`); `None` for an in-memory runtime.
    dir: Option<PathBuf>,
    state: OnceLock<WorkState>,
    /// Held while the store is opened and while a freeze is recorded, so a handoff that lands
    /// during the first open cannot be missed.
    gate: Mutex<Gate>,
    /// `more/review.json`.
    file: Arc<Pack<ReviewData>>,
    /// Worktree directory -> the one agent it was made for (provenance for attribution).
    leases: Mutex<BTreeMap<String, String>>,
    /// Shipping plans in progress. A leaf.
    drafts: Ranked<Drafts>,
    /// One change to the snapshots of sends at a time. Held over git, never with `file`'s data
    /// lock.
    markers: Mutex<()>,
}

impl ReviewPack {
    pub(crate) fn new(state_dir: Option<&Path>, file: Arc<Pack<ReviewData>>) -> ReviewPack {
        ReviewPack {
            dir: state_dir.map(|d| d.join("work")),
            state: OnceLock::new(),
            gate: Mutex::new(Gate::default()),
            file,
            leases: Mutex::default(),
            drafts: Ranked::with_default(rank::PACK_LEAF, "review.drafts"),
            markers: Mutex::default(),
        }
    }

    /// The store, opened on first use.
    pub(crate) fn state(&self) -> &WorkState {
        if let Some(s) = self.state.get() {
            return s;
        }
        let g = self.gate.locked();
        self.state.get_or_init(|| {
            let mut store = Store::load(self.dir.clone());
            if let Some(why) = &g.freeze {
                store.store.frozen.get_or_insert_with(|| why.clone());
            }
            let w = Writer::new(store.dirty.clone());
            WorkState {
                w,
                store: Hooked::new(store, |s| {
                    s.store.frozen.get_or_insert_with(|| POISONED.into());
                }),
            }
        })
    }

    /// The store if something already opened it.
    pub(crate) fn opened(&self) -> Option<&WorkState> {
        self.state.get()
    }
}

/// The most checkouts whose snapshot is on record; past it no new one is taken.
const MAX_SENT_ROOTS: usize = 256;

impl ReviewPack {
    /// `{begin, at_ms}` of the last send of the checkout at `root`.
    fn sent_since(&self, root: &Path) -> Option<Value> {
        let key = root.to_string_lossy();
        let commit = self
            .file
            .d
            .locked()
            .sent_roots
            .iter()
            .find(|s| s.root == key && !s.commit.is_empty())
            .map(|s| s.commit.clone())?;
        crate::vcs::worktree::sent_since(root, &commit)
    }

    /// Keeps `start` as the snapshot of the send of `ids` from `root`, after it went through.
    /// Without one, or when none of those comments is left, the older snapshot stops standing
    /// for the last send and is removed.
    fn keep_sent(&self, root: &Path, start: Option<&Start>, ids: &[u64]) -> bool {
        let _one = self.markers.locked();
        let key = root.to_string_lossy().into_owned();
        let kept = start.is_some_and(|start| self.name_sent(root, &key, start, ids));
        if !kept {
            let _ = self.remove_sent(|s| s.root == key);
        }
        kept
    }

    fn name_sent(&self, root: &Path, key: &str, start: &Start, ids: &[u64]) -> bool {
        let Ok(common) = crate::vcs::worktree::common_dir(root)
            .and_then(|c| std::fs::canonicalize(c).map_err(|e| e.to_string()))
        else {
            return false;
        };
        {
            let Ok(mut d) = self.file.edit() else {
                return false;
            };
            let left = d
                .review_comments
                .iter()
                .filter_map(Stored::known)
                .any(|r| ids.contains(&r.id));
            let full = d.sent_roots.len() >= MAX_SENT_ROOTS;
            if !left || (full && d.sent_roots.iter().all(|s| s.root != key)) {
                return false;
            }
            d.sent_roots.retain(|s| s.root != key);
            d.sent_roots.push(SentRoot {
                root: key.into(),
                common: common.to_string_lossy().into_owned(),
                commit: start.commit.clone(),
            });
        }
        // On record before the ref exists.
        self.file.commit().is_ok()
            && crate::vcs::worktree::name_start(root, &crate::vcs::worktree::sent_id(root), start)
                .is_ok()
    }

    /// Removes the snapshots of checkouts that have no comment left, and those that no longer
    /// stand for a send. Returns what could not be removed.
    fn sweep_sent(&self) -> Vec<String> {
        let _one = self.markers.locked();
        let held: BTreeSet<String> = self
            .file
            .d
            .locked()
            .review_comments
            .iter()
            .filter_map(Stored::known)
            .map(|r| r.path.clone())
            .collect();
        self.remove_sent(|s| s.commit.is_empty() || !held.contains(&s.root))
    }

    /// Removes the snapshots on record that `which` picks. Call it with `markers` held.
    fn remove_sent(&self, which: impl Fn(&SentRoot) -> bool) -> Vec<String> {
        let chosen: Vec<SentRoot> = {
            let Ok(mut d) = self.file.edit() else {
                return Vec::new();
            };
            d.sent_roots
                .iter_mut()
                .filter(|s| which(s))
                .map(|s| {
                    s.commit.clear();
                    s.clone()
                })
                .collect()
        };
        if chosen.is_empty() {
            return Vec::new();
        }
        let (mut gone, mut problems) = (BTreeSet::new(), Vec::new());
        for s in chosen {
            let common = Path::new(&s.common);
            let repository_gone = std::fs::symlink_metadata(common)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            let dropped = if repository_gone {
                Ok(())
            } else {
                crate::vcs::worktree::drop_sent(common, Path::new(&s.root))
            };
            match dropped {
                Ok(()) => {
                    gone.insert(s.root);
                }
                Err(e) => problems.push(format!(
                    "review_comments: the snapshot of {} could not be removed ({e})",
                    s.root
                )),
            }
        }
        if let Ok(mut d) = self.file.edit() {
            d.sent_roots.retain(|s| !gone.contains(&s.root));
        }
        if let Err(e) = self.file.commit() {
            problems.push(format!("review_comments: {}", e.message));
        }
        problems
    }

    /// Removes every review comment and the older copies of their file. Gates, trusted
    /// repositories and the work store are not touched (the store is not even opened).
    fn delete_review_comments(&self) -> Vec<String> {
        match self.file.edit() {
            Ok(mut d) => d.review_comments.clear(),
            Err(e) => return vec![format!("review_comments: {}", e.message)],
        }
        // The snapshots hold the checkouts' files and dirty names: they go too, and one that
        // cannot go is kept on record for the next call.
        let mut problems = self.sweep_sent();
        if let Err(e) = self.file.commit() {
            problems.push(format!("review_comments: {}", e.message));
        }
        if let Some(path) = StoreFile::path(&*self.file)
            && let Err(e) = remove_older(path)
        {
            problems.push(format!(
                "review_comments: a backup copy could not be removed ({:?})",
                e.kind()
            ));
        }
        let store = self.file.store.locked();
        if let Some(why) = &store.frozen {
            problems.push(format!(
                "review_comments: store frozen ({}); the file is unchanged until restart",
                crate::store_schema::frozen_reason_code(why)
            ));
        }
        if let Some(e) = &store.write_error {
            problems.push(format!(
                "review_comments: could not be written ({e}); the data is still on disk until a retry succeeds"
            ));
        }
        problems
    }
}

/// The backups and set-aside copies of `file`, those a rollback left too.
fn remove_older(file: &Path) -> std::io::Result<()> {
    crate::private::remove_copies(file)?;
    let (Some(dir), Some(name)) = (file.parent(), file.file_name().and_then(|n| n.to_str())) else {
        return Ok(());
    };
    let rolled_back = format!("{name}.rolled-back-");
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&rolled_back))
        {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

impl Runtime {
    pub(crate) fn x_sent_since(&self, root: &Path) -> Option<Value> {
        self.packs.review().sent_since(root)
    }

    pub(crate) fn x_keep_sent(&self, root: &Path, start: Option<&Start>, ids: &[u64]) -> bool {
        self.packs.review().keep_sent(root, start, ids)
    }

    pub(crate) fn x_sweep_sent(&self) {
        // What stays is on record and tried again; `privacy.delete` reports it.
        let _ = self.packs.review().sweep_sent();
    }

    /// Review's `more/` file.
    pub(crate) fn review_file(&self) -> &Pack<ReviewData> {
        &self.packs.review().file
    }

    /// Which agent each leased worktree was made for (`attrib.lease`, `fan.start`).
    pub(crate) fn leases(&self) -> &Mutex<BTreeMap<String, String>> {
        &self.packs.review().leases
    }

    /// Runs `f` on the shipping plans. `f` takes no lock.
    pub(crate) fn x_drafts<T>(&self, f: impl FnOnce(&mut Drafts) -> T) -> T {
        f(&mut self.packs.review().drafts.locked())
    }

    /// The work store (see the module doc: the interface `task.*` keeps using).
    pub(crate) fn work(&self) -> &Hooked<Store> {
        &self.packs.review().state().store
    }

    /// The work store's writer.
    pub(crate) fn work_w(&self) -> &Writer {
        &self.packs.review().state().w
    }

    /// Returns when the work file covers change `upto`.
    pub(crate) fn flush_work(&self, upto: u64) {
        self.packs.review().state().flush(upto);
    }
}

/// The actions this pack serves itself. The attribution, gate, git, repo, publish and diff
/// actions keep their old routes (they are stored in or dispatched by the `more` store).
pub(crate) fn serves(m: &str) -> bool {
    m.starts_with("worktree.")
        || m.starts_with("changes.")
        || m.starts_with("checkpoint.")
        || is_work_api(m)
        || is_ext(m)
}

fn is_work_api(m: &str) -> bool {
    ["work.", "receipt.", "artifact.", "attachment.", "verify."]
        .iter()
        .any(|p| m.starts_with(p))
        || matches!(m, "review.decide" | "review.link" | "review.summary")
}

/// Served by the agent extension dispatcher (`agents::ext_call`).
fn is_ext(m: &str) -> bool {
    m.starts_with("ship.") || (m.starts_with("review.") && !is_work_api(m))
}

impl PackHooks for ReviewPack {
    fn id(&self) -> &'static str {
        "review"
    }

    fn handles(&self, action: &str) -> bool {
        serves(action)
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        if action.starts_with("worktree.")
            || action.starts_with("changes.")
            || action.starts_with("checkpoint.")
        {
            crate::vcs_api::call(rt, action, params)
        } else if is_work_api(action) {
            rt.work_call(action, params)
        } else {
            rt.ext_call(action, params)
        }
    }

    fn health(&self) -> Option<Value> {
        let s = self.state();
        let g = s.store.locked();
        Some(json!({
            "store": "work",
            "poisoned": s.store.is_poisoned(),
            "frozen": g.store.frozen,
            "write_error": g.store.write_error,
        }))
    }

    fn store_status(&self) -> StoreStatus {
        let s = self.state();
        let poisoned = s.store.is_poisoned();
        let g = s.store.locked();
        let frozen = g
            .store
            .frozen
            .clone()
            .or_else(|| poisoned.then(|| POISONED.to_string()));
        let mut names = if poisoned { vec!["work"] } else { vec![] };
        if self.drafts.is_poisoned() {
            names.push("review_drafts");
        }
        StoreStatus {
            poisoned: names,
            frozen: frozen.map(|why| ("work", why)).into_iter().collect(),
            failing: g
                .store
                .write_error
                .clone()
                .map(|e| ("work", e))
                .into_iter()
                .collect(),
        }
    }

    /// The leases (under the name the lock had when it was core's) and the drafts. The work store
    /// and the `more/` file stay poisoned: that keeps them frozen (see `POISONED`).
    fn repair(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        crate::unpoison!(out, "more_live" => self.leases, "review_drafts" => self.drafts);
        out
    }

    fn checkpoint_dir(&self, slots: &Slots) -> Option<PathBuf> {
        slots.get::<CheckpointSlot>()?.dir.clone()
    }

    fn flush(&self) {
        if let Some(s) = self.opened() {
            s.flush(s.w.upto_now());
        }
    }

    fn freeze(&self, reason: &str) {
        let mut g = self.gate.locked();
        match self.opened() {
            Some(s) => {
                let _w = s.w.hold();
                s.store
                    .locked()
                    .store
                    .frozen
                    .get_or_insert_with(|| reason.into());
            }
            None => {
                g.freeze.get_or_insert_with(|| reason.into());
            }
        }
    }

    fn thaw(&self, reason: &str) {
        let mut g = self.gate.locked();
        if g.freeze.as_deref() == Some(reason) {
            g.freeze = None;
        }
        if let Some(s) = self.opened() {
            let _w = s.w.hold();
            let mut st = s.store.locked();
            if st.store.frozen.as_deref() == Some(reason) {
                st.store.frozen = None;
                s.w.mark();
            }
        }
    }

    fn rollback(&self, store: &str, dir: &Path) -> Option<Result<PathBuf, String>> {
        if store != "work" {
            return None;
        }
        // Frozen before its file is put back, with the store's write lock held across both, so
        // no save can land between them or after them. A failed restore unfreezes.
        let s = self.state();
        let _writes = s.w.hold();
        let mut g = s.store.locked();
        let prev = g.store.frozen.replace("rolled back".into());
        Some(
            crate::store_schema::rollback(&dir.join("work").join("work.json"))
                .inspect_err(|_| g.store.frozen = prev),
        )
    }

    fn privacy_delete(&self, kind: &str) -> Option<Vec<String>> {
        if kind == "review_comments" {
            return Some(self.delete_review_comments());
        }
        if !matches!(
            kind,
            "work_records" | "receipts" | "tasks" | "artifacts" | "attachments"
        ) {
            return None;
        }
        let s = self.state();
        let mut problems = Vec::new();
        {
            let mut st = s.store.locked();
            if let Err(e) = st.purge(kind) {
                problems.push(format!("{kind}: {}", e.msg));
            }
            st.save();
            if let Some(why) = &st.store.frozen {
                problems.push(format!(
                    "{kind}: store frozen ({}); the file is unchanged until restart",
                    crate::store_schema::frozen_reason_code(why)
                ));
            }
        }
        // Deleted data is gone from disk before the reply (the writer runs with no lock held).
        s.flush(s.w.upto_now());
        if let Some(e) = s.store.locked().store.write_error.clone() {
            problems.push(format!(
                "{kind}: could not be written ({e}); the data is still on disk until a retry succeeds"
            ));
        }
        Some(problems)
    }
}
