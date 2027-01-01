//! Task projections shared by task list and await paths.

use std::os::unix::fs::MetadataExt;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use serde_json::{Value, json};

use super::{
    now_ms,
    task::{add_task_state_fields, bounded, is_terminal},
};
use crate::{agents::task_receipt, runtime::Runtime};

pub(super) struct AwaitChangesBudget {
    deadline: Instant,
    cache: HashMap<AwaitChangesKey, Option<Value>>,
}

type AwaitChangesKey = (
    PathBuf,
    Option<(u64, u64)>,
    Option<PathBuf>,
    Option<(u64, u64)>,
    Option<String>,
);

impl AwaitChangesBudget {
    pub(super) fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            cache: HashMap::new(),
        }
    }
}

fn bounded_git_status(root: &Path, deadline: Instant) -> Option<Value> {
    let mut command = crate::gitsafe::read_command_until(root, deadline)?;
    command.args(crate::gitsafe::read_args(&["status", "--porcelain"]));
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return None;
    }
    let output =
        crate::childenv::run_output(command, remaining, crate::childenv::OUTPUT_CAP).ok()?;
    if output.timed_out || !output.complete || !output.success() {
        return None;
    }
    Some(json!({"files": output.stdout_text().lines().count()}))
}

fn admitted_paths_match(
    directory: &str,
    directory_identity: Option<(u64, u64)>,
    folder: Option<&str>,
    folder_identity: Option<(u64, u64)>,
    allow_legacy_stamp: bool,
) -> bool {
    let directory_matches = match directory_identity {
        Some(identity) => super::task_scope::physical_identity(directory) == Some(identity),
        None => allow_legacy_stamp && super::task_scope::physical_identity(directory).is_some(),
    };
    let folder_matches = match (folder, folder_identity) {
        (Some(path), Some(identity)) => {
            super::task_scope::physical_identity(path) == Some(identity)
        }
        (Some(path), None) => {
            allow_legacy_stamp && super::task_scope::physical_identity(path).is_some()
        }
        (None, None) => true,
        _ => false,
    };
    directory_matches && folder_matches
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
                    super::task_borrowed::settled_handover_reply(t).is_some(),
                )
            })
        })?;
        let (
            parent,
            child,
            child_session,
            status,
            delivery,
            result,
            created,
            summary,
            depth,
            ext,
            unreported,
        ) = t;
        let summary = self.scrub_text(&summary);
        let shown = if unreported {
            super::task_borrowed::HANDOVER_UNREPORTED.into()
        } else {
            self.shown_status(id).unwrap_or_else(|| status.clone())
        };
        let live = !child_session.is_empty();
        let accepted = result
            .as_ref()
            .map(|(_, at)| *at)
            .or(ext.restored_result_at_ms);
        let provisional = accepted.is_some() && shown != "done";
        let recovered =
            ext.orphaned_at_restart && crate::access::acts_for_person(&crate::access::current());
        let result = accepted
            .filter(|_| !provisional || recovered)
            .map(|at| (result.map(|(text, _)| bounded(&self.scrub_text(&text))), at));
        let inferred = ext.inferred.as_ref().map(|reply| {
            (
                bounded(&self.scrub_text(&reply.text)),
                reply.source,
                reply.at_ms,
            )
        });
        let live_view = if (is_terminal(&status) && status != "done") || !live {
            None
        } else {
            self.x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(view, _)| view)
        };
        // A task that is closing keeps the state it had until the close is settled.
        // Keep the legacy aliases in status. A question needs evidence from the exact turn.
        let basis = if matches!(status.as_str(), "closed" | "parent_closed")
            || matches!(shown.as_str(), "closing" | "blocked")
        {
            &status
        } else {
            &shown
        };
        let basis = Self::task_state_basis(basis, &ext, unreported, live_view.as_ref());
        let now = live_view.as_ref().map(|v| {
            json!({"state": v["lifecycle_state"], "source": v["lifecycle_source"], "activity": v["activity"]})
        });
        let changes = ext.cwd.as_deref().and_then(|d| {
            self.task_changes_with_budget(
                d,
                ext.directory_identity,
                ext.folder.as_deref(),
                ext.folder_identity,
                ext.verify_source.as_deref(),
                budget,
            )
        });
        let blocked = (status == "blocked").then(|| {
            let prompt = self
                .x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(v, _)| v["blocked_prompt"].clone());
            json!({"prompt": prompt,
                "note": "the person decides; an orchestrator cannot answer a child's prompt"})
        });
        let mut row = json!({
            "task": id, "status": shown,
            "from": parent, "to": child, "run": child,
            "run_id": ext.run_id,
            "retried_as": ext.retried_as.as_deref().filter(|id| !id.is_empty()),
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
        add_task_state_fields(
            &mut row,
            basis,
            ext.orphaned_at_restart,
            ext.status_before_uncertain.as_deref(),
        );
        self.borrowed_row(id, &mut row);
        Some(row)
    }

    fn task_changes_with_budget(
        &self,
        directory: &str,
        directory_identity: Option<(u64, u64)>,
        folder: Option<&str>,
        folder_identity: Option<(u64, u64)>,
        expected_stamp: Option<&str>,
        budget: &mut AwaitChangesBudget,
    ) -> Option<Value> {
        if Instant::now() >= budget.deadline {
            return None;
        }
        let legacy_stamp = expected_stamp.is_some();
        let legacy_identity =
            directory_identity.is_none() || (folder.is_some() && folder_identity.is_none());
        let identities_match = || {
            admitted_paths_match(
                directory,
                directory_identity,
                folder,
                folder_identity,
                legacy_stamp,
            )
        };
        if !identities_match() {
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
            directory_identity.or(Some((metadata.dev(), metadata.ino()))),
            folder.map(PathBuf::from),
            folder_identity,
            expected.clone(),
        );
        if let Some(cached) = budget.cache.get(&key) {
            if !identities_match() {
                return None;
            }
            if legacy_identity
                && let Some(expected) = expected.as_deref()
                && self
                    .verification_source_for_await(directory, budget.deadline)?
                    .stamp
                    != expected
            {
                return None;
            }
            return identities_match().then(|| cached.clone()).flatten();
        }
        let changes = (|| {
            if !identities_match() {
                return None;
            }
            if let Some(expected) = expected.as_deref()
                && self
                    .verification_source_for_await(directory, budget.deadline)?
                    .stamp
                    != expected
            {
                return None;
            }
            let status = bounded_git_status(&authorized, budget.deadline)?;
            if !identities_match() {
                return None;
            }
            if let Some(expected) = expected.as_deref()
                && self
                    .verification_source_for_await(directory, budget.deadline)?
                    .stamp
                    != expected
            {
                return None;
            }
            identities_match().then_some(status)
        })();
        if identities_match() {
            budget.cache.insert(key, changes.clone());
        }
        changes
    }
}

#[cfg(test)]
mod await_changes_budget_tests {
    use super::{AwaitChangesBudget, admitted_paths_match, bounded_git_status};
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
        budget.cache.insert(
            (first.clone(), Some(identity), None, None, None),
            changes.clone(),
        );
        budget.cache.insert(
            (
                first.clone(),
                Some(identity),
                None,
                None,
                Some("verified-a".into()),
            ),
            Some(json!({"files": 4})),
        );
        budget.cache.insert(
            (sibling.clone(), Some((8, 12)), None, None, None),
            Some(json!({"files": 8})),
        );

        assert_eq!(
            budget
                .cache
                .get(&(first.clone(), Some(identity), None, None, None)),
            Some(&changes)
        );
        assert_eq!(
            budget.cache.get(&(
                first.clone(),
                Some(identity),
                None,
                None,
                Some("verified-a".into())
            )),
            Some(&Some(json!({"files": 4})))
        );
        assert!(!budget.cache.contains_key(&(
            first.clone(),
            Some(identity),
            None,
            None,
            Some("verified-b".into())
        )));
        assert!(
            !budget
                .cache
                .contains_key(&(first, Some((99, 100)), None, None, None))
        );
        assert!(
            budget
                .cache
                .contains_key(&(sibling, Some((8, 12)), None, None, None))
        );
    }

    #[test]
    fn exhausted_await_git_budget_falls_back_to_no_changes() {
        assert!(bounded_git_status(PathBuf::from("/").as_path(), Instant::now()).is_none());
    }

    #[test]
    fn admitted_directory_and_folder_identity_reject_same_path_replacement() {
        let parent = crate::test_support::unique_dir("await-identity");
        let folder = parent.join("approved");
        let directory = folder.join("work");
        std::fs::create_dir_all(&directory).unwrap();
        let folder = folder.canonicalize().unwrap();
        let directory = directory.canonicalize().unwrap();
        let folder_text = folder.to_string_lossy().into_owned();
        let directory_text = directory.to_string_lossy().into_owned();
        let folder_id = super::super::task_scope::physical_identity(&folder_text).unwrap();
        let directory_id = super::super::task_scope::physical_identity(&directory_text).unwrap();
        assert!(admitted_paths_match(
            &directory_text,
            Some(directory_id),
            Some(&folder_text),
            Some(folder_id),
            false
        ));

        let moved = parent.join("approved-old");
        std::fs::rename(&folder, &moved).unwrap();
        std::fs::create_dir_all(folder.join("work")).unwrap();
        assert!(!admitted_paths_match(
            &directory_text,
            Some(directory_id),
            Some(&folder_text),
            Some(folder_id),
            false
        ));
    }

    #[test]
    fn legacy_paths_need_an_exact_stamp_and_real_canonical_directories() {
        let root = crate::test_support::unique_dir("await-legacy-identity");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.canonicalize().unwrap().to_string_lossy().into_owned();
        assert!(!admitted_paths_match(&path, None, None, None, false));
        assert!(admitted_paths_match(&path, None, None, None, true));
        assert!(!admitted_paths_match(
            "/missing/await-legacy",
            None,
            None,
            None,
            true
        ));
    }
}
