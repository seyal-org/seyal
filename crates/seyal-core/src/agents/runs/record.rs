//! The bounded, owner-only history of one occupancy. Core publishes the same decisions it
//! gives live readers. This projection never drives input, replays effects, or authorizes a path.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Identity;
use crate::{agent::State, platform::now_ms};

pub(super) const SCHEMA: u16 = 1;
pub(super) const MAX_RECORDS: usize = 2048;
pub(super) const MAX_EVENTS: usize = 256;
pub(super) const MAX_EVENT_BYTES: usize = 4096;
pub(super) const MAX_LOG_BYTES: usize = 128 << 10;
pub(super) const MAX_FILE_BYTES: usize = 512 << 10;

#[derive(Default)]
pub(crate) struct Book {
    pub(super) rows: BTreeMap<String, Record>,
    /// Task recovery evidence awaiting a complete archive scan.
    pub(super) interrupted_tasks: BTreeMap<String, super::InterruptedTask>,
    /// Journal evidence that cannot be compacted until each matching archive row is saved.
    pub(super) restart_writes: BTreeMap<String, BTreeSet<String>>,
    /// Run ids whose bounded projection changed since the last owner event cycle.
    pub(super) pending_updates: std::collections::BTreeSet<String>,
    /// Core-issued, scoped to the launch guard. Never copied from extra_env or a report.
    pub(super) starting: BTreeMap<String, String>,
    pub(super) scanner: std::sync::Weak<()>,
    pub(super) unreadable: usize,
    pub(super) capacity_reached: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Disposition {
    Live,
    Closed,
    Orphaned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    Seyal,
    Observed,
    Reported,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Event {
    pub run_id: String,
    pub seq: u64,
    pub at_ms: u64,
    pub source: Source,
    pub kind: String,
    pub data: Value,
}

/// The event tail and its projection are replaced in one atomic, durable write. A crash can
/// lose an unflushed observation, but cannot mix the state and timeline of different revisions.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub schema: u16,
    pub run_id: String,
    pub root_run_id: String,
    pub parent_run_id: Option<String>,
    pub agent: String,
    pub kind: String,
    pub driver: String,
    pub profile_sha256: String,
    pub starter: String,
    pub session: String,
    pub pane: Option<String>,
    pub provider_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<super::acp::Session>,
    pub disposition: Disposition,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub state: State,
    pub source: Source,
    pub state_since_ms: u64,
    pub last_activity_ms: u64,
    pub wait: Option<String>,
    pub submission_generation: Option<u64>,
    pub submission_settled: bool,
    pub turn_started_ms: Option<u64>,
    pub turns: u64,
    pub tools: u64,
    pub activity: Option<Value>,
    pub usage: Option<Value>,
    pub plan: Option<Value>,
    pub adapter_health: Option<String>,
    pub home: Value,
    pub repos: Vec<String>,
    #[serde(skip)]
    pub evidence: super::edit_store::Evidence,
    /// Owner-authorized roots captured at launch with their original directory identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch_roots: Vec<super::git::AuthorizedRoot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<super::git::Link>,
    /// A durable ref transaction is unresolved. `worktrees` remains the original state and
    /// this contains the proposed replacement, including an empty list for deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_git: Option<Vec<super::git::Link>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_error: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub git_final: bool,
    #[serde(skip)]
    pub git_scan: std::sync::Arc<std::sync::Mutex<()>>,
    #[serde(skip)]
    pub scan_due: u64,
    pub subagents: BTreeMap<String, Value>,
    pub tasks: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tasks_truncated: bool,
    pub pinned: bool,
    /// The title of the task this run was given, kept only while run text is kept.
    /// Kept beside run.json (title_store), never inside it.
    #[serde(skip)]
    pub title: Option<String>,
    pub revision: u64,
    pub dropped_events: u64,
    pub events: VecDeque<Event>,
    #[serde(skip)]
    pub log_bytes: usize,
    #[serde(skip)]
    pub dirty: bool,
    #[serde(skip)]
    pub persistent: bool,
    #[serde(skip)]
    pub problem: Option<String>,
    #[serde(skip)]
    pub pruning: bool,
}

impl Record {
    pub(super) fn new(
        ag: &crate::agent::Agent,
        starter: &str,
        profile: String,
        persistent: bool,
    ) -> Self {
        let now = now_ms();
        let started_ms = now.saturating_sub(ag.created.elapsed().as_millis() as u64);
        let mut row = Self {
            schema: SCHEMA,
            run_id: ag.run.id.clone(),
            root_run_id: ag.run.root.clone(),
            parent_run_id: ag.run.parent.clone(),
            agent: ag.name.clone(),
            kind: ag.kind.clone(),
            driver: if starter == "acp" { "acp" } else { "pty" }.into(),
            profile_sha256: profile,
            starter: starter.into(),
            session: ag.session.clone(),
            pane: ag.pane.clone(),
            provider_session: None,
            acp: None,
            disposition: Disposition::Live,
            started_ms,
            ended_ms: None,
            state: State::Unknown,
            source: Source::Seyal,
            state_since_ms: started_ms,
            last_activity_ms: started_ms,
            wait: None,
            submission_generation: None,
            submission_settled: false,
            turn_started_ms: None,
            turns: 0,
            tools: 0,
            activity: None,
            usage: None,
            plan: None,
            adapter_health: None,
            home: Value::Null,
            repos: Vec::new(),
            evidence: super::edit_store::Evidence::default(),
            launch_roots: Vec::new(),
            worktrees: Vec::new(),
            pending_git: None,
            git_error: None,
            git_final: false,
            git_scan: Default::default(),
            scan_due: 0,
            subagents: BTreeMap::new(),
            tasks: BTreeMap::new(),
            tasks_truncated: false,
            pinned: false,
            title: None,
            revision: 0,
            dropped_events: 0,
            events: VecDeque::new(),
            log_bytes: 0,
            dirty: false,
            persistent,
            problem: None,
            pruning: false,
        };
        let src = if starter == "observed" {
            Source::Observed
        } else {
            Source::Seyal
        };
        row.append(
            src,
            "started",
            json!({"agent":row.agent,"kind":row.kind,"driver":row.driver,"starter":starter}),
        );
        row
    }

    pub(super) fn is_live(&self) -> bool {
        self.disposition == Disposition::Live
    }

    pub(super) fn append(&mut self, source: Source, kind: &str, mut data: Value) {
        if encoded_size(&data) > MAX_EVENT_BYTES {
            data = json!({"omitted":"event_too_large"});
        }
        let now = now_ms();
        self.revision = self.revision.saturating_add(1);
        if !matches!(
            kind,
            "pin" | "renamed" | "worktree" | "scanned" | "task" | "approval" | "checkout_verified"
        ) {
            self.last_activity_ms = now;
        }
        let entry = Event {
            run_id: self.run_id.clone(),
            seq: self.revision,
            at_ms: now,
            source,
            kind: kind.into(),
            data,
        };
        self.log_bytes = self.log_bytes.saturating_add(encoded_size(&entry));
        self.events.push_back(entry);
        while self.events.len() > MAX_EVENTS || self.log_bytes > MAX_LOG_BYTES {
            let Some(oldest) = self.events.pop_front() else {
                break;
            };
            self.log_bytes = self.log_bytes.saturating_sub(encoded_size(&oldest));
            self.dropped_events = self.dropped_events.saturating_add(1);
        }
        self.dirty = self.persistent;
    }

    pub(super) fn finish(&mut self, disposition: Disposition, reason: &str) {
        if !self.is_live() {
            return;
        }
        self.disposition = disposition;
        self.ended_ms = Some(now_ms());
        self.turn_started_ms = None;
        let kind = if disposition == Disposition::Orphaned {
            "orphaned"
        } else {
            "closed"
        };
        self.append(Source::Seyal, kind, json!({"reason":reason}));
    }

    pub(super) fn validate(&mut self, id: &str) -> bool {
        let identity = Identity {
            id: self.run_id.clone(),
            root: self.root_run_id.clone(),
            parent: self.parent_run_id.clone(),
        };
        if self.schema != SCHEMA
            || id != self.run_id
            || !identity.valid()
            || self.revision == u64::MAX
            || self.events.len() > MAX_EVENTS
            || self.repos.len() > super::super::places::MAX_REPOS
            || self.launch_roots.len() > super::git::MAX_AUTHORIZED_ROOTS
            || self.launch_roots.iter().any(|root| !root.valid())
            || self.worktrees.len() > super::git::MAX_LINKS
            || self.worktrees.iter().any(|w| !w.valid())
            || self.pending_git.as_ref().is_some_and(|links| {
                links.len() > super::git::MAX_LINKS || links.iter().any(|link| !link.valid())
            })
            || self.tasks.len() > 64
            || self.subagents.len() > 64
            || self.is_live() != self.ended_ms.is_none()
            || self.events.is_empty()
            || self.events.back().is_none_or(|e| e.seq != self.revision)
            || !matches!(self.driver.as_str(), "pty" | "acp")
        {
            return false;
        }
        let mut last = self.dropped_events;
        self.log_bytes = 0;
        for event in &self.events {
            if event.run_id != id
                || last.checked_add(1) != Some(event.seq)
                || encoded_size(&event.data) > MAX_EVENT_BYTES
            {
                return false;
            }
            self.log_bytes += encoded_size(event);
            last = event.seq;
        }
        self.log_bytes <= MAX_LOG_BYTES
    }

    pub(super) fn summary(&self, quiet_secs: u64) -> Value {
        let now = now_ms();
        let quiet = now.saturating_sub(self.last_activity_ms);
        let stalled = self.is_live()
            && self.state == State::Working
            && quiet >= quiet_secs.saturating_mul(1000);
        let mut summary = json!({
            "run_id":self.run_id,"root_run_id":self.root_run_id,"parent_run_id":self.parent_run_id,
            "agent":self.agent,"kind":self.kind,"driver":self.driver,"starter":self.starter,
            "session":self.session,"pane":self.pane,"started_ms":self.started_ms,"ended_ms":self.ended_ms,
            "disposition":self.disposition,"state":self.state,"source":self.source,"state_since_ms":self.state_since_ms,
            "last_activity_ms":self.last_activity_ms,"wait":self.wait,"stalled":stalled,"activity":self.activity,
            "turn_started_ms":self.turn_started_ms,"turn_elapsed_ms":self.turn_started_ms.map(|ms|now.saturating_sub(ms)),
            "submission_generation":self.submission_generation,"submission_settled":self.submission_settled,
            "turns":self.turns,"tools":self.tools,"adapter_health":self.adapter_health,"pinned":self.pinned,
            "revision":self.revision,"dropped_events":self.dropped_events,"persistent":self.persistent,
            "save_pending":self.dirty,"save_error":self.problem,"child_sessions":self.subagents.len(),
            "task_count":self.tasks.len(),"tasks_truncated":self.tasks_truncated,"repo_count":self.repos.len(),"worktree_count":self.worktrees.len(),
            "git_transaction_pending":self.pending_git.is_some(),
            "files_touched":self.worktrees.iter().filter_map(|l|l.anchor.as_ref()).map(|a|a.changes.files.len()).sum::<usize>(),
        });
        if let Some(title) = &self.title {
            summary["title"] = json!(title);
        }
        // What this run's own task receipts prove: that a task was given to it, and that one failed.
        let own = |data: &&Value| data["run_id"] == self.run_id.as_str();
        summary["task_given"] = json!(self.tasks.values().any(|data| own(&data)));
        // Failed is Core's own word for a task: the statuses its state table maps to it.
        // Only the run's newest own receipt counts, by task number: a failure that a later task
        // of the same run followed with success is not the run's outcome.
        summary["task_failed"] = json!(
            self.tasks
                .iter()
                .filter(|(_, data)| own(data))
                .max_by_key(|(id, _)| super::capture::task_number(id).unwrap_or(0))
                .is_some_and(|(_, data)| {
                    data["status"]
                        .as_str()
                        .is_some_and(crate::agents::task::is_failed_status)
                })
        );
        summary
    }

    pub(super) fn view(&self, quiet_secs: u64) -> Value {
        let mut v = self.summary(quiet_secs);
        v["profile_sha256"] = json!(self.profile_sha256);
        v["provider_session"] = json!(self.provider_session);
        v["home"] = self.home.clone();
        if let Some(acp) = &self.acp {
            v["stop_confirmed"] = json!(acp.stopped);
            v["resume_claimed"] = json!(acp.claimed);
        }
        v["repos"] = json!(self.repos);
        v["worktrees"] = Value::Array(
            self.worktrees
                .iter()
                .enumerate()
                .map(|(i, w)| w.view(&self.run_id, i))
                .collect(),
        );
        v["git_error"] = json!(self.git_error);
        v["git_final"] = json!(self.git_final);
        v["subagents"] = json!(self.subagents);
        v["tasks"] = json!(self.tasks);
        if let Some(rows) = v["tasks"].as_object_mut() {
            for receipt in rows.values_mut() {
                super::task_projection::project_task_receipt(receipt);
            }
        }
        v["usage"] = json!(self.usage);
        v["plan"] = json!(self.plan);
        v
    }
}

pub(super) fn encoded_size(data: &impl Serialize) -> usize {
    serde_json::to_vec(data).map_or(usize::MAX, |v| v.len())
}
