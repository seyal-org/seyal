//! Durable and in-memory fields carried by a Teamwork task.

use serde_json::Value;
use std::collections::BTreeMap;

/// Replay keys are permanent until the user explicitly erases task history. The bound leaves
/// room for thousands of clients while keeping the private journal bounded.
pub(crate) const MAX_REQUEST_RECEIPTS: usize = 2048;

/// Metadata-only record retained after its task body is compacted or erased.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestReceipt {
    pub fingerprint: String,
    pub task_id: String,
    pub outcome: String,
    pub erased: bool,
}

pub(crate) type RequestReceipts = BTreeMap<String, RequestReceipt>;

/// What a task carries beyond the fields every delegation has.
#[derive(Clone, Default)]
pub(crate) struct TaskExt {
    /// Stable execution identity returned by agent.start/get, when available.
    pub run_id: Option<String>,
    /// Optional client idempotency key, scoped to the caller authority below.
    pub request_id: Option<String>,
    /// Digest of the canonical request and caller scope; mismatched key reuse is refused.
    pub request_fingerprint: Option<String>,
    pub request_scope: Option<String>,
    /// Bounded, metadata-only target intent retained to reconcile a partial launch after restart.
    pub requested_target: Option<String>,
    pub thread: Option<String>,
    pub after: Vec<String>,
    pub reply: String,
    pub close: String,
    pub deadline_ms: Option<u64>,
    pub verify: Option<(String, u64)>,
    /// Survives restart without retaining the command, so dependencies fail closed.
    pub verify_required: bool,
    /// The grant that created the task with `verify`: the command runs only while it stands.
    pub verify_grant: Option<String>,
    /// In-memory authority for the caller-chosen verification command; never persisted.
    pub verify_caller: Option<crate::access::Caller>,
    /// Physical checkout bound before the worker can receive this turn.
    pub verify_source: Option<String>,
    pub verified: Option<Value>,
    pub text: String,
    pub delivery_secs: u64,
    pub source: String,
    pub cwd: Option<String>,
    /// Canonical owning folder held by this task's writer reservation.
    pub folder: Option<String>,
    /// Device/inode of the exact launch cwd, independent of the owning folder identity.
    pub directory_identity: Option<(u64, u64)>,
    pub folder_identity: Option<(u64, u64)>,
    pub access_read: bool,
    /// Explicit reservation state; `None` is a legacy/unknown held writer.
    pub writer_held: Option<bool>,
    /// Admission is not replayable until the complete intent snapshot has been synced.
    pub admission_pending: bool,
    pub shared_writer: bool,
    pub mixed_changes: bool,
    pub writer_warning: bool,
    pub wake: bool,
    pub root: String,
    pub cancel: Option<Value>,
    pub cancel_in_progress: bool,
    pub close_note: Option<Value>,
    pub finished: bool,
    pub placement: Value,
    pub driver_note: Option<String>,
    /// This task (or the thread it follows) started its agent, so it may close it.
    pub created: bool,
    /// Tasks whose results this one carries (named by `context.results`).
    pub results: Vec<String>,
    /// The error code that refused the text, when delivery ended `refused`.
    pub delivery_note: Option<String>,
    /// What ended the wait for the agent to be ready (`report`, `rule:<id>`, `settled`, or what
    /// the agent last showed when the deadline ended it).
    pub ready_evidence: Option<String>,
    /// Why the child needs a person right now (a question, an approval, a rate limit).
    pub attention: Option<Attention>,
    /// The submission generation the text went in under: a result belongs to this turn only.
    pub submission: Option<u64>,
    /// Reports for this task that came after its one result and were ignored.
    pub ignored_reports: u32,
    /// What the system saw when the child's turn settled with no report (never a report).
    pub inferred: Option<Inferred>,
    /// Volatile opt-in set only for managed task/handover shapes; never restored from disk.
    pub correlate_reply: bool,
    /// Volatile claim preventing explicit result admission while inferred verification settles.
    pub inference_claimed: bool,
}

/// A child that cannot go on without a person.
#[derive(Clone)]
pub(crate) struct Attention {
    /// `approval`, `input` or `rate_limited`.
    pub kind: &'static str,
    pub reason: String,
    pub since_ms: u64,
}

/// A result built from observation, kept apart from what the child reported.
#[derive(Clone)]
pub(crate) struct Inferred {
    pub text: String,
    /// `hook` (the agent's own end-of-turn reply), `transcript` or `screen`.
    pub source: &'static str,
    pub at_ms: u64,
}
