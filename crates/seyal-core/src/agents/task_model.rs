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

/// One-use handover evidence that binds task admission to the exact source occupant and reply
/// the person reviewed. The task path checks this while it holds the agent and Teamwork locks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExpectedSourceIdentity {
    pub agent: String,
    pub pane: String,
    pub session: String,
    pub run_id: String,
    pub submission_generation: u64,
    pub source_cwd: String,
    pub source_directory_identity: (u64, u64),
    pub reply_task: Option<String>,
    pub reply_source: String,
    pub reply_digest: Option<String>,
}

impl ExpectedSourceIdentity {
    pub(crate) fn parse(value: &Value) -> Result<Option<Self>, crate::proto::ErrorBody> {
        if value.is_null() {
            return Ok(None);
        }
        let object = value.as_object().ok_or_else(|| {
            crate::runtime::err(
                "invalid_params",
                "expected_source_identity must be an object",
            )
        })?;
        const KEYS: [&str; 10] = [
            "agent",
            "pane",
            "session",
            "run_id",
            "submission_generation",
            "source_cwd",
            "source_directory_identity",
            "reply_task",
            "reply_source",
            "reply_digest",
        ];
        if object.len() != KEYS.len() || KEYS.iter().any(|key| !object.contains_key(*key)) {
            return Err(crate::runtime::err(
                "invalid_params",
                "expected_source_identity has an invalid shape",
            ));
        }
        let required = |key: &str| {
            object[key]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    crate::runtime::err(
                        "invalid_params",
                        format!("expected_source_identity.{key} must be a non-empty string"),
                    )
                })
        };
        let agent = required("agent")?;
        let pane = required("pane")?;
        let session = required("session")?;
        let run_id = required("run_id")?;
        let submission_generation = object["submission_generation"].as_u64().ok_or_else(|| {
            crate::runtime::err(
                "invalid_params",
                "expected_source_identity.submission_generation must be an integer",
            )
        })?;
        let source_cwd = object["source_cwd"]
            .as_str()
            .filter(|path| std::path::Path::new(path).is_absolute())
            .map(str::to_owned)
            .ok_or_else(|| {
                crate::runtime::err(
                    "invalid_params",
                    "expected_source_identity.source_cwd must be an absolute path",
                )
            })?;
        let source_directory_identity = object["source_directory_identity"]
            .as_array()
            .filter(|identity| identity.len() == 2)
            .and_then(|identity| Some((identity[0].as_u64()?, identity[1].as_u64()?)))
            .ok_or_else(|| crate::runtime::err("invalid_params", "expected_source_identity.source_directory_identity must contain device and inode"))?;
        let reply_task = match &object["reply_task"] {
            Value::Null => None,
            Value::String(value) if !value.trim().is_empty() => Some(value.clone()),
            _ => {
                return Err(crate::runtime::err(
                    "invalid_params",
                    "expected_source_identity.reply_task must be null or a non-empty string",
                ));
            }
        };
        let reply_source = required("reply_source")?;
        let reply_digest = match &object["reply_digest"] {
            Value::Null => None,
            Value::String(value)
                if value.len() == 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
            {
                Some(value.clone())
            }
            _ => {
                return Err(crate::runtime::err(
                    "invalid_params",
                    "expected_source_identity.reply_digest must be null or lowercase SHA-256",
                ));
            }
        };
        if reply_task.is_none() {
            if reply_source != "unavailable" || reply_digest.is_some() {
                return Err(crate::runtime::err(
                    "invalid_params",
                    "an unavailable source reply must use null task and digest",
                ));
            }
        } else if !matches!(
            reply_source.as_str(),
            "acp" | "hook" | "transcript" | "screen" | "result"
        ) || reply_digest.is_none()
        {
            return Err(crate::runtime::err(
                "invalid_params",
                "a qualified source reply needs its recognized source and digest",
            ));
        }
        Ok(Some(Self {
            agent,
            pane,
            session,
            run_id,
            submission_generation,
            source_cwd,
            source_directory_identity,
            reply_task,
            reply_source,
            reply_digest,
        }))
    }
}

/// What a task carries beyond the fields every delegation has.
#[derive(Clone, Default)]
pub(crate) struct TaskExt {
    /// Short display label for this assignment, available only for the live task.
    pub title: Option<String>,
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
    /// The task as its giver wrote it, kept in memory only (never written to the journal), so a
    /// failed task can be tried again. Gone after a restart.
    pub ask: String,
    /// What else the giver chose (limits, verify command, notes, files), kept in memory only
    /// beside `ask` so a retry gives the same task the same way.
    pub keep: Option<Value>,
    /// The new task that replaced this one after a retry. `Some("")` is a retry in progress.
    pub retried_as: Option<String>,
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
    /// Durable exact provider-stop evidence that releases a writer without rewriting task status.
    pub writer_release: Option<Value>,
    /// Exact provider-stop evidence observed before delivery registered its submission generation.
    pub writer_stop_pending: Option<Value>,
    /// Exact-session close intent staged until its canonical terminal receipt is durable.
    pub close_pending: Option<Value>,
    /// Durable exact-session close receipt; preserves a failed or uncertain task status.
    pub close_receipt: Option<Value>,
    /// Admission is not replayable until the complete intent snapshot has been synced.
    pub admission_pending: bool,
    /// The durable admission still reads `reserving`; this volatile claim serializes the
    /// transition into the first launch effect without hiding the reservation from limits.
    pub launch_claimed: bool,
    pub shared_writer: bool,
    pub mixed_changes: bool,
    pub writer_warning: bool,
    pub wake: bool,
    pub root: String,
    pub cancel: Option<Value>,
    pub cancel_in_progress: bool,
    pub close_note: Option<Value>,
    /// The journal proves the task was orphaned by a restart.
    pub orphaned_at_restart: bool,
    /// Original parent identity for matching an archived reservation with no child run yet.
    pub restart_parent_session: Option<String>,
    /// Last task status before a handover's delivery receipt became uncertain.
    pub status_before_uncertain: Option<String>,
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
    /// Durable acceptance time, even if replay has no result body.
    pub restored_result_at_ms: Option<u64>,
    /// Read back from the journal at this start: the agent that had it belongs to an earlier run
    /// of the service (a live handoff clears it for an agent that came through).
    pub cold_restored: bool,
    /// What the system saw when the child's turn settled with no report (never a report).
    pub inferred: Option<Inferred>,
    /// Volatile opt-in set only for managed task/handover shapes; never restored from disk.
    pub correlate_reply: bool,
    /// Volatile claim preventing explicit result admission while inferred verification settles.
    pub inference_claimed: bool,
    /// A witnessed PTY failure can still be superseded by new work or an accepted result.
    pub failed_turn: Option<super::task_watch::FailedTurn>,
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
