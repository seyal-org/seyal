//! Immutable candidate verification and dependency evidence gates for orchestration tasks.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{now_ms, task::bounded};
use crate::runtime::{CallResult, Runtime};

static VERIFY_WORKTREE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Runtime {
    /// A verification gate accepts only a successful check bound to this exact predecessor
    /// task, worker occupancy, and submission generation, while the source tree still matches.
    pub(super) fn dependency_evidence(&self, id: &str) -> Result<(), String> {
        let Some((required, verified, cwd, run_id, session, submission)) = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                let e = t.ext.as_ref();
                (
                    e.is_some_and(|e| e.verify_required || e.verify.is_some()),
                    e.and_then(|e| e.verified.clone()),
                    e.and_then(|e| e.cwd.clone()),
                    e.and_then(|e| e.run_id.clone()),
                    t.child_session.clone(),
                    e.and_then(|e| e.submission),
                )
            })
        }) else {
            return Err(format!("{id} is gone"));
        };
        if !required {
            return Ok(());
        }
        let Some(verified) = verified else {
            return Err(format!("{id} has no verification result"));
        };
        if verified["passed"] != true {
            return Err(format!("{id} verification did not pass"));
        }
        let Some(tree) = verified["candidate_tree"].as_str() else {
            return Err(format!(
                "{id} verification has no immutable candidate identity"
            ));
        };
        if verified["task"] != id
            || verified["run_id"].as_str() != run_id.as_deref()
            || verified["session"].as_str() != Some(session.as_str())
            || verified["submission_generation"].as_u64() != submission
        {
            return Err(format!(
                "{id} verification belongs to a different run or turn"
            ));
        }
        let Some(cwd) = cwd else {
            return Err(format!("{id} candidate directory is unknown"));
        };
        let root = crate::vcs::root_of(std::path::Path::new(&cwd))
            .map_err(|e| format!("{id} candidate root is unavailable: {e}"))?;
        let current = crate::vcs::snapshot_tree(&root)
            .map_err(|e| format!("{id} current candidate cannot be inspected: {e}"))?;
        if current != tree {
            return Err(format!("{id} candidate changed after verification"));
        }
        Ok(())
    }

    /// Snapshot the child's tracked and non-ignored untracked files, then run the check in a
    /// detached worktree of that exact tree. The source worktree is never the check's write
    /// target. Ignored files, host state, environment and network inputs remain outside the
    /// candidate identity and are reported as scope limits.
    pub(super) fn run_verify(
        self: &Arc<Self>,
        id: &str,
        command: &str,
        secs: u64,
        cwd: Option<&str>,
        caller: &crate::access::Caller,
    ) -> Value {
        let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) else {
            return json!({"passed": null, "ran": false,
                "reason": "the child's working directory is not known, so nothing was checked"});
        };
        let path = std::path::Path::new(dir);
        let root = match crate::vcs::root_of(path) {
            Ok(root) => root,
            Err(e) => {
                return json!({"passed": null, "ran": false, "reason": format!("repository root is unknown: {e}")});
            }
        };
        let candidate_tree = match crate::vcs::snapshot_tree(&root) {
            Ok(tree) => tree,
            Err(e) => {
                return json!({"passed": null, "ran": false, "reason": format!("could not snapshot candidate: {e}")});
            }
        };
        let serial = VERIFY_WORKTREE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let parent = std::env::temp_dir().join(format!(
            "seyal-verify-{}-{id}-{}-{serial}",
            std::process::id(),
            now_ms()
        ));
        if let Err(e) = std::fs::create_dir(&parent) {
            return json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                "reason": format!("could not create private candidate directory: {e}")});
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700));
        }
        let candidate = parent.join("candidate");
        let candidate_text = candidate.to_string_lossy().into_owned();
        let repo = root.to_string_lossy().into_owned();
        // A linked worktree checks out a commit, so pin the captured tree in an unreferenced
        // commit object. This does not move HEAD or any branch/ref.
        let pin = (|| -> Result<String, String> {
            let parent_commit = super::git_out(&root, &["rev-parse", "HEAD"]).ok();
            let mut args = vec!["commit-tree", candidate_tree.as_str()];
            if let Some(parent_commit) = parent_commit.as_deref() {
                args.extend(["-p", parent_commit]);
            }
            args.extend(["-m", "seyal immutable task verification candidate"]);
            super::git_out(&root, &args)
        })();
        let added = match pin {
            Ok(commit) => super::git_out(
                &root,
                &["worktree", "add", "--detach", &candidate_text, &commit],
            ),
            Err(e) => Err(e),
        };
        let outcome = if let Err(e) = added {
            json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                "reason": format!("could not materialize immutable candidate: {e}")})
        } else {
            let actual = super::git_out(&candidate, &["rev-parse", "HEAD^{tree}"]);
            if actual.as_deref() != Ok(candidate_tree.as_str()) {
                json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                    "reason": "materialized worktree did not match the recorded candidate tree"})
            } else {
                let relative = path.strip_prefix(&root).unwrap_or(std::path::Path::new(""));
                let cwd = if relative.as_os_str().is_empty() {
                    candidate.clone()
                } else {
                    candidate.join(relative)
                };
                let cwd_text = cwd.to_string_lossy().into_owned();
                let end = std::time::Instant::now() + Duration::from_secs(secs);
                let mut interrupted = false;
                let run = crate::access::with_caller(Some(caller.clone()), || -> CallResult {
                    let started = self.call(
                        "job.start",
                        json!({"argv": ["/bin/sh", "-c", command], "cwd": cwd_text}),
                    )?;
                    let job = started["job"].as_str().unwrap_or("").to_string();
                    loop {
                        let _ = self.call("job.wait", json!({"job": job, "timeout_ms": 500}));
                        let mut j = self.call("job.get", json!({"job": job}))?;
                        if j["state"] != "running" {
                            j["task_output_tail"] = self
                                .call("job.output", json!({"job": job, "tail_bytes": 8192}))
                                .unwrap_or(Value::Null)["text"]
                                .clone();
                            return Ok(j);
                        }
                        if std::time::Instant::now() >= end || self.task_stopped(id) {
                            interrupted = self.task_stopped(id);
                            let _ = self.call("job.cancel", json!({"job": job}));
                            j["task_output_tail"] = self
                                .call("job.output", json!({"job": job, "tail_bytes": 8192}))
                                .unwrap_or(Value::Null)["text"]
                                .clone();
                            return Ok(j);
                        }
                    }
                });
                match run {
                    Ok(j) => {
                        let after = crate::vcs::snapshot_tree(&candidate).ok();
                        let changed = after.as_deref() != Some(candidate_tree.as_str());
                        let tail = j["task_output_tail"].as_str().map(|t| {
                            let lines: Vec<&str> = t.lines().collect();
                            bounded(&lines[lines.len().saturating_sub(40)..].join("\n"))
                        });
                        json!({"passed": (j["state"] == "succeeded" && !changed).then_some(true)
                                .or_else(|| (j["state"] != "running" && !changed).then_some(false)),
                            "exit": j["exit"], "ran": true, "command": bounded(command),
                            "timed_out": j["state"] == "running" && !interrupted,
                            "interrupted": interrupted.then_some("the task was cancelled or reached its deadline while the command ran"),
                            "output_tail": tail, "candidate_tree": candidate_tree,
                            "candidate_changed_by_check": changed, "candidate_scope": "tracked and non-ignored untracked files",
                            "scope_limits": ["ignored files", "external dependencies", "host environment", "network inputs"],
                            "repo": repo, "source": "observed"})
                    }
                    Err(e) => {
                        json!({"passed": null, "ran": false, "candidate_tree": candidate_tree, "reason": e.message})
                    }
                }
            }
        };
        // This directory was created uniquely above and contains only the detached candidate.
        let _ = super::git_out(&root, &["worktree", "remove", "--force", &candidate_text]);
        let _ = std::fs::remove_dir_all(parent);
        outcome
    }
}
