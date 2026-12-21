//! Durable work state: work records, execution receipts, the artifact registry, the
//! content-addressed attachment store, tasks (stages, blocking, claims) and the inbox model.
//!
//! This module is pure state and rules: callers pass the time in, nothing here spawns a process
//! or touches the event log. `work_api` maps actions onto it. State is one JSON file under the
//! state directory, written atomically after each successful mutation; attachment bytes live in
//! `blobs/<sha256>`. Every collection is bounded.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const MAX_RECORDS: usize = 4096;
pub const MAX_RECEIPTS: usize = 4096;
pub const MAX_ARTIFACTS: usize = 4096;
pub const MAX_TASKS: usize = 4096;
pub const MAX_LINKS: usize = 256;
pub const MAX_JOURNAL: usize = 64;
pub const MAX_TEXT: usize = 64 * 1024;
pub const MAX_ATTACHMENT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ATTACHMENT_TOTAL: u64 = 64 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 1024;
const MAX_HASH_FILE: u64 = 1024 * 1024 * 1024;
const MAX_DISMISSALS: usize = 2048;
const MAX_AUDIT: usize = 256;
const DEFAULT_CLAIM_TTL_MS: u64 = 15 * 60 * 1000;
const MAX_CLAIM_TTL_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug)]
pub struct WorkErr {
    pub code: &'static str,
    pub msg: String,
}
pub type R<T> = Result<T, WorkErr>;

pub(crate) fn fail<T>(code: &'static str, msg: impl Into<String>) -> R<T> {
    Err(WorkErr {
        code,
        msg: msg.into(),
    })
}

mod attachments;
mod decisions;
pub mod flow;
mod inbox;
mod records;
mod tasks;
#[cfg(test)]
mod tests;
pub mod tools;
pub(crate) mod util;
pub use util::*;

// ------------------------------------------------------------- work records

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Links {
    pub sessions: Vec<String>,
    pub agents: Vec<String>,
    pub worktrees: Vec<String>,
    pub tasks: Vec<String>,
    /// Commit ids or branch names the work produced (references only, never fetched).
    pub changes: Vec<String>,
    pub artifacts: Vec<String>,
    pub receipts: Vec<String>,
    pub decisions: Vec<Decision>,
}

/// A decision taken on a work record: who decided what, and why.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Decision {
    pub at_ms: u64,
    pub actor: String,
    pub text: String,
    pub rationale: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Record {
    pub id: String,
    pub objective: String,
    pub owner: String,
    pub links: Links,
    /// open | closed | archived
    pub status: String,
    pub outcome: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

// ----------------------------------------------------------------- receipts

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    TransportError,
    Unknown,
    Verified,
}

impl Outcome {
    /// Outcome is not known: the action may or may not have happened.
    pub fn uncertain(self) -> bool {
        matches!(self, Outcome::TransportError | Outcome::Unknown)
    }
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Queued => "queued",
            Outcome::Running => "running",
            Outcome::Succeeded => "succeeded",
            Outcome::Failed => "failed",
            Outcome::Cancelled => "cancelled",
            Outcome::TransportError => "transport_error",
            Outcome::Unknown => "unknown",
            Outcome::Verified => "verified",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Receipt {
    pub id: String,
    pub work: Option<String>,
    pub actor: String,
    pub target: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    /// Redacted before storage.
    pub inputs: Value,
    pub outcome: Outcome,
    pub exit: Option<i32>,
    /// Reference to the evidence (job id, artifact id, ...).
    pub evidence: Option<String>,
    pub note: Option<String>,
    /// The connection (client and origin) that started the receipt.
    #[serde(default)]
    pub started_by: Option<Value>,
    /// The connection that finished or resolved it.
    #[serde(default)]
    pub ended_by: Option<Value>,
    /// Host the action ran on (`local` = this daemon's host).
    #[serde(default = "local_host")]
    pub host: String,
    /// The action changes state somewhere: an unknown outcome must be resolved, never retried blind.
    #[serde(default)]
    pub mutation: bool,
    /// Earlier attempt this one retries (mutations only).
    #[serde(default)]
    pub retry_of: Option<String>,
    #[serde(default)]
    pub attempt: u32,
    /// Hash of actor, target, host and redacted inputs: the identity of "the same operation".
    #[serde(default)]
    pub fp: String,
}

pub(super) fn local_host() -> String {
    "local".into()
}

/// Arguments of [`Store::receipt_open`].
pub struct ROpen<'a> {
    pub actor: &'a str,
    pub target: &'a str,
    pub inputs: &'a Value,
    pub work: Option<String>,
    pub queued: bool,
    pub host: Option<String>,
    pub mutation: bool,
    pub retry_of: Option<String>,
}

// ---------------------------------------------------------------- artifacts

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Artifact {
    pub id: String,
    pub work: Option<String>,
    pub host: String,
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub media_type: String,
    pub created_ms: u64,
    /// Retention: after this time `artifact.prune` removes the registration (never the file).
    #[serde(default)]
    pub expires_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Attachment {
    pub sha256: String,
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub created_ms: u64,
}

// -------------------------------------------------------------------- tasks

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Todo,
    Plan,
    Doing,
    Verify,
    Review,
    Shipped,
    Done,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Todo => "todo",
            Stage::Plan => "plan",
            Stage::Doing => "doing",
            Stage::Verify => "verify",
            Stage::Review => "review",
            Stage::Shipped => "shipped",
            Stage::Done => "done",
        }
    }
    pub fn parse(s: &str) -> Option<Stage> {
        [
            Stage::Todo,
            Stage::Plan,
            Stage::Doing,
            Stage::Verify,
            Stage::Review,
            Stage::Shipped,
            Stage::Done,
        ]
        .into_iter()
        .find(|x| x.name() == s)
    }
    fn next(self) -> Option<Stage> {
        Stage::parse(match self {
            Stage::Todo => "plan",
            Stage::Plan => "doing",
            Stage::Doing => "verify",
            Stage::Verify => "review",
            Stage::Review => "shipped",
            Stage::Shipped => "done",
            Stage::Done => return None,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Claim {
    pub holder: String,
    pub claimed_ms: u64,
    pub expires_ms: u64,
}

impl Claim {
    pub fn live(&self, now: u64) -> bool {
        self.expires_ms > now
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Verification {
    pub passed: bool,
    pub exit: Option<i32>,
    pub timed_out: bool,
    /// HEAD of the task worktree when verification ran.
    pub revision: String,
    /// Hash of HEAD + uncommitted state: review requires it to be unchanged.
    pub fingerprint: String,
    pub job: Option<String>,
    pub output_tail: String,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Journal {
    pub at_ms: u64,
    pub actor: String,
    pub event: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub repo: Option<String>,
    pub host: Option<String>,
    pub worktree: Option<String>,
    pub work: Option<String>,
    pub stage: Stage,
    pub blocked: Option<String>,
    pub claim: Option<Claim>,
    pub attachments: Vec<String>,
    pub verification: Option<Verification>,
    /// Bumped on every change: explicit ordering for event consumers.
    pub rev: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub journal: Vec<Journal>,
    /// Manual review decision, bound to the exact tree it was made on.
    #[serde(default)]
    pub review: Option<Review>,
    /// Artifacts and test runs a reviewer should look at.
    #[serde(default)]
    pub review_links: Vec<ReviewLink>,
    #[serde(skip)]
    pub verifying: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Review {
    /// approved | changes_requested
    pub decision: String,
    pub actor: String,
    pub note: Option<String>,
    pub revision: String,
    pub fingerprint: String,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ReviewLink {
    /// artifact | test
    pub kind: String,
    #[serde(rename = "ref")]
    pub target: String,
    pub note: Option<String>,
    pub at_ms: u64,
}

/// A task card that has not been created yet: what someone typed, kept so it survives a closed
/// window, a crash or a restart.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Draft {
    pub title: String,
    pub prompt: String,
    pub repo: Option<String>,
    pub host: Option<String>,
    pub attachments: Vec<String>,
    pub updated_ms: u64,
}

/// Human-set policy for stage changes.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Policy {
    /// `shipped` and `finish` need an approved review that still matches the tree.
    pub require_review: bool,
    /// Stages nobody may enter through `task.stage` (a human lifts the lock with task.policy).
    pub locked_stages: Vec<String>,
}

impl Task {
    fn live_claim(&self, now: u64) -> Option<&Claim> {
        self.claim.as_ref().filter(|c| c.live(now))
    }
    pub(crate) fn live_claim_holder(&self, now: u64) -> Option<&str> {
        self.live_claim(now).map(|c| c.holder.as_str())
    }
    pub(crate) fn touch(&mut self, now: u64, actor: &str, event: impl Into<String>) {
        self.rev += 1;
        self.updated_ms = now;
        self.journal.push(Journal {
            at_ms: now,
            actor: actor.into(),
            event: event.into(),
        });
        if self.journal.len() > MAX_JOURNAL {
            self.journal.remove(0);
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VerifyConfig {
    pub argv: Vec<String>,
    pub timeout_ms: u64,
}

#[derive(Debug)]
pub struct ClaimOutcome {
    pub claim: Claim,
    /// Same holder asked again: nothing changed except the expiry.
    pub repeated: bool,
    /// A stale holder that was released, as evidence.
    pub released_stale: Option<Claim>,
}

// -------------------------------------------------------------------- inbox

pub const GROUPS: [&str; 5] = ["blocked", "failed", "working", "done", "unknown"];

#[derive(Clone, Debug)]
pub struct Item {
    /// Stable per (source, id, state): a state change produces a new key and so is unread again.
    pub key: String,
    pub group: &'static str,
    pub kind: &'static str,
    pub id: String,
    pub title: String,
    pub at_ms: u64,
    /// Approvals and blocked work can never be dismissed or snoozed.
    pub dismissible: bool,
    /// Host the item belongs to; `local` for this daemon.
    pub host: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Hidden {
    pub at_ms: u64,
    /// None = dismissed; Some = snoozed until.
    pub until_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Audit {
    pub at_ms: u64,
    pub key: String,
    pub action: String,
}

// -------------------------------------------------------------------- store

#[derive(Serialize, Deserialize, Default)]
pub struct Store {
    next: BTreeMap<String, u64>,
    pub records: Vec<Record>,
    pub receipts: Vec<Receipt>,
    pub artifacts: Vec<Artifact>,
    pub attachments: Vec<Attachment>,
    pub tasks: Vec<Task>,
    pub verify: Option<VerifyConfig>,
    #[serde(default)]
    pub policy: Policy,
    /// Task cards being written, kept until created or discarded.
    #[serde(default)]
    pub drafts: BTreeMap<String, Draft>,
    pub hidden: HashMap<String, Hidden>,
    pub audit: Vec<Audit>,
    #[serde(skip)]
    dir: Option<PathBuf>,
    #[serde(skip)]
    pub store: crate::store_schema::StoreStatus,
    /// Counts changes not yet written; shared with the runtime's writer (`store_writer`).
    #[serde(skip)]
    pub(crate) dirty: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Blobs whose record was removed, with the change number of that removal: deleted once the
    /// file that no longer names them is on disk (`reap_blobs`), and never if the content is
    /// live again by then.
    #[serde(skip)]
    doomed: Vec<(u64, String)>,
    /// The attachment hashes the last snapshot names, and (once its write succeeded) the ones
    /// the file on disk names: a blob is deleted only when the file does not name it.
    #[serde(skip)]
    snap_live: std::collections::HashSet<String>,
    #[serde(skip)]
    written_live: std::collections::HashSet<String>,
    #[serde(skip)]
    mem_blobs: HashMap<String, Vec<u8>>,
}

pub(crate) fn find<'a, T>(
    v: &'a mut [T],
    id: &str,
    f: impl Fn(&T) -> &str,
    what: &str,
) -> R<&'a mut T> {
    v.iter_mut().find(|x| f(x) == id).ok_or(WorkErr {
        code: "not_found",
        msg: format!("no {what} {id}"),
    })
}

/// On-disk schema of work.json (0 was the bare store).
pub const STORE_SCHEMA: u32 = 1;

impl Store {
    /// `dir`: the state directory; None keeps everything in memory.
    pub fn load(dir: Option<PathBuf>) -> Store {
        let (payload, status) = match &dir {
            Some(d) => crate::store_schema::open_as::<Store>(
                &d.join("work.json"),
                STORE_SCHEMA,
                &|_, p| Some(p),
            ),
            None => (None, Default::default()),
        };
        let mut s: Store = payload.unwrap_or_default();
        s.store = status;
        s.dir = dir;
        // A receipt still running when the daemon stopped has an unknown outcome.
        for r in &mut s.receipts {
            if matches!(r.outcome, Outcome::Queued | Outcome::Running) {
                r.outcome = Outcome::Unknown;
                r.note = Some("daemon restarted before the outcome was recorded".into());
            }
        }
        s
    }

    /// Records a change for the writer and returns its number (`Runtime::flush_work` writes the
    /// file outside this store's lock and returns when a write covers that number). 0 when
    /// nothing will be written: no state directory, or the store is frozen (the change is noted
    /// as dropped).
    pub fn save(&mut self) -> u64 {
        if self.dir.is_none() {
            return 0;
        }
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            0
        } else {
            self.dirty.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
        }
    }

    /// Writes the file now, for tests that use a bare store (the runtime writes through its
    /// `Writer`).
    #[cfg(test)]
    pub(crate) fn write_now(&mut self) {
        use crate::store_writer::Snap;
        if let Snap::Write { file, bytes, .. } = self.snapshot() {
            let r = crate::private::write_durable(&file, &bytes);
            self.store.note_write(&r);
        }
    }

    /// The copy step of a write, called under the store's lock: the file to write and its bytes.
    pub(crate) fn snapshot(&mut self) -> crate::store_writer::Snap {
        use crate::store_writer::Snap;
        let seq = self.dirty.load(std::sync::atomic::Ordering::SeqCst);
        let Some(d) = self.dir.clone() else {
            return Snap::Skip { seq };
        };
        if self.store.frozen.is_some() {
            // A change that was waiting when a freeze landed is dropped, and says so.
            self.store.note_dropped();
            return Snap::Skip { seq };
        }
        match crate::store_schema::encode(STORE_SCHEMA, &*self) {
            Ok(bytes) => {
                self.snap_live = self.attachments.iter().map(|a| a.sha256.clone()).collect();
                Snap::Write {
                    seq,
                    file: d.join("work.json"),
                    bytes,
                }
            }
            Err(e) => Snap::Fail(e),
        }
    }

    /// Records the outcome of a write of this store (under the lock): after a good one, what that
    /// snapshot named is what the file on disk names.
    pub(crate) fn commit_write(&mut self, r: &std::io::Result<()>) {
        self.store.note_write(r);
        if r.is_ok() {
            self.written_live = self.snap_live.clone();
        }
    }

    /// Deletes the blobs of records whose removal is on disk (`covered`: the change number the
    /// file covers), under the store's lock so no `attachment_put` of the same content (which
    /// rewrites the content-addressed file and re-adds the record) can interleave. A blob whose
    /// content is live again is kept. A frozen store keeps every blob: the file that will be
    /// restored may still name them.
    pub(crate) fn reap_blobs(&mut self, covered: u64) {
        if self.store.frozen.is_some() {
            return;
        }
        let queue = std::mem::take(&mut self.doomed);
        for (seq, hash) in queue {
            if seq > covered {
                self.doomed.push((seq, hash));
            } else if !self.written_live.contains(&hash)
                && !self.attachments.iter().any(|a| a.sha256 == hash)
                && let Some(p) = self.blob_path(&hash)
            {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    pub(crate) fn id(&mut self, prefix: &str) -> String {
        let n = self.next.entry(prefix.into()).or_insert(0);
        *n += 1;
        format!("{prefix}{n}")
    }

    // ---- records
}
