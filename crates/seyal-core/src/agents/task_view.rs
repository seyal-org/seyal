//! Task projections shared by task list and await paths.

use std::os::unix::fs::MetadataExt;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use serde_json::{Value, json};

use super::{now_ms, task::bounded, task::is_terminal};
use crate::{agents::task_receipt, runtime::Runtime};

pub(super) struct AwaitChangesBudget {
    deadline: Instant,
    cache: HashMap<AwaitChangesKey, Option<Value>>,
}

type AwaitChangesKey = (PathBuf, (u64, u64), Option<String>);

impl AwaitChangesBudget {
    pub(super) fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            cache: HashMap::new(),
        }
    }
}

fn bounded_git_status(root: &Path, deadline: Instant) -> Option<Value> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return None;
    }
    let mut command = crate::gitsafe::command(root, crate::gitsafe::Profile::Read);
    command.args(crate::gitsafe::read_args(&["status", "--porcelain"]));
    let output =
        crate::childenv::run_output(command, remaining, crate::childenv::OUTPUT_CAP).ok()?;
    if output.timed_out || !output.complete || !output.success() {
        return None;
    }
    Some(json!({"files": output.stdout_text().lines().count()}))
}

impl Runtime {
    /// One task as an await and a task list show it.
    pub(super) fn task_view(
        self: &Arc<Self>,
        id: &str,
        budget: &mut AwaitChangesBudget,
    ) -> Option<Value> {
        let t = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.parent.clone(),
                    t.child.clone(),
                    t.child_session.clone(),
                    t.status.clone(),
                    t.delivery.clone(),
                    t.result.clone(),
                    t.created_ms,
                    t.summary.clone(),
                    t.depth,
                    t.ext.clone().unwrap_or_default(),
                )
            })
        })?;
        let (parent, child, child_session, status, delivery, result, created, summary, depth, ext) =
            t;
        let summary = self.scrub_text(&summary);
        let shown = self.shown_status(id).unwrap_or_else(|| status.clone());
        let live = !child_session.is_empty();
        let provisional = result.is_some() && shown != "done";
        let result = result
            .filter(|_| !provisional)
            .map(|(text, at)| (bounded(&self.scrub_text(&text)), at));
        let inferred = ext.inferred.as_ref().map(|reply| {
            (
                bounded(&self.scrub_text(&reply.text)),
                reply.source,
                reply.at_ms,
            )
        });
        let now = if (is_terminal(&status) && status != "done") || !live {
            None
        } else {
            self.x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(v, _)| {
                    json!({"state": v["lifecycle_state"], "source": v["lifecycle_source"], "activity": v["activity"]})
                })
        };
        let changes = ext
            .cwd
            .as_deref()
            .and_then(|d| self.task_changes_with_budget(d, ext.verify_source.as_deref(), budget));
        let blocked = (status == "blocked").then(|| {
            let prompt = self
                .x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(v, _)| v["blocked_prompt"].clone());
            json!({"prompt": prompt,
                "note": "the person decides; an orchestrator cannot answer a child's prompt"})
        });
        let mut row = json!({
            "task": id, "status": shown, "from": parent, "to": child, "run": child,
            "run_id": ext.run_id,
            "summary": summary, "depth": depth, "delivery": delivery,
            "timed_out": delivery == "timed_out" || status == "deadline",
            "delivered": task_receipt::delivered_report(&delivery, ext.delivery_note.as_deref(), ext.ready_evidence.as_deref()),
            "result": result.map(|(text, at)| json!({"text": text, "source": if ext.source.is_empty() { "result" } else { ext.source.as_str() }, "inferred": !matches!(ext.source.as_str(), "" | "result" | "acp"), "untrusted": true, "at_ms": at,
                "task": id, "submission": ext.submission.map(|g| json!({"run_id": ext.run_id, "session": child_session, "generation": g}))})),
            "result_pending_settlement": provisional,
            "ignored_reports": ext.ignored_reports,
            "needs_attention": ext.attention.as_ref().map(|a| json!({"kind": a.kind, "reason": a.reason, "since_ms": a.since_ms,
                "note": "the person decides; an orchestrator cannot answer a child's question or lift its limit"})),
            "inferred": inferred.map(|(text, source, at_ms)| json!({"text": text, "inferred": true, "source": source, "untrusted": true, "at_ms": at_ms,
                "note": if source == "unavailable" { "reply text was unavailable; unbound transcript and screen text were not used" } else { "built from a provider reply joined to this exact settled turn; the agent did not report it" }})),
            "verify": ext.verified, "verified": ext.verified.as_ref().map(|v| v["passed"] == true),
            "now": now, "changes": changes, "blocked": blocked,
            "placement": ext.placement, "driver_note": ext.driver_note, "cancel": ext.cancel, "close": ext.close_note,
            "why": ext.close_note.as_ref().and_then(|n| n["why"].as_str().map(String::from)),
            "age_ms": now_ms().saturating_sub(created),
        });
        self.borrowed_row(id, &mut row);
        Some(row)
    }

    fn task_changes_with_budget(
        &self,
        directory: &str,
        expected_stamp: Option<&str>,
        budget: &mut AwaitChangesBudget,
    ) -> Option<Value> {
        if Instant::now() >= budget.deadline {
            return None;
        }
        let authorized = self.authorize_repo(Path::new(directory)).ok()?;
        let expected = expected_stamp.map(str::to_owned);
        let metadata = std::fs::symlink_metadata(&authorized).ok()?;
        if !metadata.is_dir() {
            return None;
        }
        if Instant::now() >= budget.deadline {
            return None;
        }
        let key = (
            authorized.clone(),
            (metadata.dev(), metadata.ino()),
            expected.clone(),
        );
        if let Some(cached) = budget.cache.get(&key) {
            return cached.clone();
        }
        let changes = (|| {
            if let Some(expected) = expected.as_deref()
                && self
                    .verification_source_for_await(directory, budget.deadline)?
                    .stamp
                    != expected
            {
                return None;
            }
            bounded_git_status(&authorized, budget.deadline)
        })();
        budget.cache.insert(key, changes.clone());
        changes
    }
}

#[cfg(test)]
mod await_changes_budget_tests {
    use super::{AwaitChangesBudget, bounded_git_status};
    use serde_json::json;
    use std::{path::PathBuf, time::Instant};

    #[test]
    fn cache_is_exact_to_canonical_cwd_and_expected_verification_stamp() {
        let mut budget =
            AwaitChangesBudget::new(Instant::now() + std::time::Duration::from_secs(1));
        let first = PathBuf::from("/checkout/one");
        let sibling = PathBuf::from("/checkout/two");
        let identity = (7, 11);
        let changes = Some(json!({"files": 3}));
        budget
            .cache
            .insert((first.clone(), identity, None), changes.clone());
        budget.cache.insert(
            (first.clone(), identity, Some("verified-a".into())),
            Some(json!({"files": 4})),
        );
        budget
            .cache
            .insert((sibling.clone(), (8, 12), None), Some(json!({"files": 8})));

        assert_eq!(
            budget.cache.get(&(first.clone(), identity, None)),
            Some(&changes)
        );
        assert_eq!(
            budget
                .cache
                .get(&(first.clone(), identity, Some("verified-a".into()))),
            Some(&Some(json!({"files": 4})))
        );
        assert!(
            !budget
                .cache
                .contains_key(&(first.clone(), identity, Some("verified-b".into())))
        );
        assert!(!budget.cache.contains_key(&(first, (99, 100), None)));
        assert!(budget.cache.contains_key(&(sibling, (8, 12), None)));
    }

    #[test]
    fn exhausted_await_git_budget_falls_back_to_no_changes() {
        assert!(bounded_git_status(PathBuf::from("/").as_path(), Instant::now()).is_none());
    }
}
