//! Immutable candidate verification and dependency evidence gates for orchestration tasks.

use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::{Value, json};

use super::{now_ms, task::bounded};
use crate::runtime::{CallResult, Runtime};

static VERIFY_WORKTREE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn materialization_safe(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else { return false };
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { return false };
        if meta.file_type().is_symlink() {
            let Ok(target) = std::fs::read_link(&path) else { return false };
            if target.is_absolute()
                || path.parent().is_none_or(|parent| !lexically_within(root, &parent.join(&target)))
            {
                return false;
            }
        } else if meta.is_dir() {
            if !materialization_safe(&path) { return false; }
        } else if !meta.is_file() {
            return false;
        }
    }
    true
}

fn lexically_within(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => parts.clear(),
            Component::CurDir => {}
            Component::ParentDir => { if parts.pop().is_none() { return false; } }
            Component::Normal(part) => parts.push(part.to_os_string()),
        }
    }
    let mut normalized = PathBuf::new();
    if path.is_absolute() { normalized.push(std::path::MAIN_SEPARATOR.to_string()); }
    for part in parts { normalized.push(part); }
    normalized.starts_with(root)
}

/// Directory identities survive edits inside a checkout but not replacement of its
/// working folder, worktree, Git metadata or linked-worktree common directory.
pub(super) struct VerificationSource {
    cwd: PathBuf,
    root: PathBuf,
    pub(super) stamp: String,
}

impl Runtime {
    pub(super) fn verification_source(&self, path: &str) -> Option<VerificationSource> {
        let cwd = Path::new(path).canonicalize().ok()?;
        self.authorize_repo(&cwd).ok()?;
        let root = crate::vcs::root_of(&cwd).ok()?;
        self.authorize_repo(&root).ok()?;
        if !cwd.starts_with(&root) {
            return None;
        }
        let git_path = |arg: &str| {
            let dir =
                crate::vcs::git(&root, &["rev-parse", "--path-format=absolute", arg], None).ok()?;
            PathBuf::from(dir).canonicalize().ok()
        };
        let git = git_path("--absolute-git-dir")?;
        let common = git_path("--git-common-dir")?;
        let mut hash = Sha256::new();
        for item in [&cwd, &root, &git, &common] {
            let meta = item.symlink_metadata().ok()?;
            if !meta.is_dir() {
                return None;
            }
            hash.update(item.as_os_str().as_encoded_bytes());
            hash.update([0]);
            hash.update(meta.dev().to_be_bytes());
            hash.update(meta.ino().to_be_bytes());
        }
        Some(VerificationSource {
            cwd,
            root,
            stamp: format!("{:x}", hash.finalize()),
        })
    }

    fn check_verification_source(
        &self,
        id: &str,
        dir: &str,
        command: &str,
        caller: &crate::access::Caller,
    ) -> Option<VerificationSource> {
        let (expected, grant) = self.x_team(|i| {
            let e = i.tasks.get(id)?.ext.as_ref()?;
            Some((e.verify_source.clone()?, e.verify_grant.clone()))
        })?;
        if grant.is_some_and(|token| !self.grant_alive(&token)) || self.task_stopped(id) {
            return None;
        }
        crate::access::with_caller(Some(caller.clone()), || {
            self.gate(
                caller,
                "job.start",
                &json!({"argv":["/bin/sh","-c",command],"cwd":dir}),
            )
            .ok()?;
            self.verification_source(dir)
                .filter(|s| s.stamp == expected)
        })
    }

    /// A verification gate accepts only a successful check bound to this exact predecessor
    /// task, worker occupancy, and submission generation, while the source tree still matches.
    pub(super) fn dependency_evidence(&self, id: &str) -> Result<(), crate::proto::ErrorBody> {
        let stale = |why: &str| crate::runtime::err("dependency_failed", format!("{id} {why}"));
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
            return Err(stale("is gone"));
        };
        if !required {
            return Ok(());
        }
        let Some(verified) = verified else {
            return Err(stale("has no verification result"));
        };
        if verified["passed"] != true {
            return Err(stale("verification did not pass"));
        }
        if verified["isolation"]["enforced"] != true {
            return Err(stale("verification did not use enforced write isolation"));
        }
        let Some(tree) = verified["candidate_tree"].as_str() else {
            return Err(stale("verification has no immutable candidate identity"));
        };
        if verified["task"] != id
            || verified["run_id"].as_str() != run_id.as_deref()
            || verified["session"].as_str() != Some(session.as_str())
            || verified["submission_generation"].as_u64() != submission
        {
            return Err(stale("verification belongs to a different run or turn"));
        }
        let Some(cwd) = cwd else {
            return Err(stale("candidate directory is unknown"));
        };
        let source = self
            .verification_source(&cwd)
            .filter(|s| verified["checkout_id"].as_str() == Some(s.stamp.as_str()))
            .ok_or_else(|| stale("verified checkout changed or is no longer authorized"))?;
        let current = crate::vcs::snapshot_tree(&source.root)
            .map_err(|e| stale(&format!("current candidate cannot be inspected: {e}")))?;
        if current != tree {
            return Err(stale("candidate changed after verification"));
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
                "reason": "the child's working directory is not known, so nothing was checked",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        };
        let Some(source) = self.check_verification_source(id, dir, command, caller) else {
            return json!({"passed":null,"ran":false,
                "reason":"the original checkout cannot be confirmed or the verification authority changed",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        };
        let VerificationSource {
            cwd: path,
            root,
            stamp,
        } = source;
        let candidate_tree = match crate::vcs::snapshot_tree(&root) {
            Ok(tree) => tree,
            Err(e) => {
                return json!({"passed": null, "ran": false, "reason": format!("could not snapshot candidate: {e}")});
            }
        };
        let listing = match crate::vcs::git(&root, &["ls-tree", "-r", candidate_tree.as_str()], None) {
            Ok(listing) => listing,
            Err(e) => return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                "reason":format!("could not validate candidate tree entries: {e}"),
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}}),
        };
        if listing.lines().any(|line| line.starts_with("160000 commit ")) {
            return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                "reason":"candidate contains a Git submodule link that cannot be verified as materialized",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        }
        let serial = VERIFY_WORKTREE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let parent = std::env::temp_dir().join(format!(
            "seyal-verify-{}-{id}-{}-{serial}",
            std::process::id(),
            now_ms()
        ));
        if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&parent) {
            return json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                "reason": format!("could not create private candidate directory: {e}")});
        }
        let candidate = parent.join("candidate");
        let candidate_text = candidate.to_string_lossy().into_owned();
        let repo = root.to_string_lossy().into_owned();
        // A linked worktree checks out a commit, so pin the captured tree in an unreferenced
        // commit object. This does not move HEAD or any branch/ref.
        let pin = {
            let parent_commit = super::git_out(&root, &["rev-parse", "HEAD"]).ok();
            let mut args = vec!["commit-tree", candidate_tree.as_str()];
            if let Some(parent_commit) = parent_commit.as_deref() {
                args.extend(["-p", parent_commit]);
            }
            args.extend(["-m", "seyal immutable task verification candidate"]);
            // Internal checkpoint only. The private Git helper supplies the same neutral
            // identity used by snapshots, independent of the person's Git configuration.
            crate::vcs::git(&root, &args, None)
        };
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
            let content = crate::vcs::snapshot_tree(&candidate).ok();
            if actual.as_deref() != Ok(candidate_tree.as_str())
                || content.as_deref() != Some(candidate_tree.as_str())
                || !materialization_safe(&candidate)
            {
                json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                    "reason": "materialized worktree did not match the recorded candidate tree"})
            } else {
                let scratch = parent.join("scratch");
                let scratch_ready = std::fs::DirBuilder::new().mode(0o700).create(&scratch).is_ok();
                let scratch_text = scratch.canonicalize().ok().map(|p| p.to_string_lossy().into_owned());
                let Some((sandbox, profile)) = scratch_text.as_deref()
                    .and_then(crate::security::secure::verification_sandbox)
                    .filter(|_| scratch_ready)
                else {
                    let _ = super::git_out(&root, &["worktree", "remove", "--force", &candidate_text]);
                    let _ = std::fs::remove_dir_all(&parent);
                    return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                        "reason":"write-fenced verification is unsupported on this host",
                        "isolation":{"mechanism":"unsupported","enforced":false,"scope":"unrestricted check not run"}});
                };
                let scratch_text = scratch_text.unwrap_or_default();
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
                    if self
                        .check_verification_source(id, dir, command, caller)
                        .is_none()
                    {
                        return Err(crate::runtime::err(
                            "checkout_changed",
                            "the verification checkout or authority changed before the check",
                        ));
                    }
                    let started = self.call(
                        "job.start",
                        json!({"argv": [sandbox, "-p", profile, "/bin/sh", "-c", command],
                            "cwd": cwd_text,
                            "env":{"TMPDIR":scratch_text,"TMP":scratch_text,"TEMP":scratch_text,
                                "PATH":"/usr/bin:/bin:/usr/sbin:/sbin"}}),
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
                        let tail =
                            j["task_output_tail"].as_str().map(|t| {
                                let lines: Vec<&str> = t.lines().collect();
                                bounded(&self.scrub_text(
                                    &lines[lines.len().saturating_sub(40)..].join("\n"),
                                ))
                            });
                        json!({"passed": (j["state"] == "succeeded" && !changed).then_some(true)
                                .or_else(|| (j["state"] != "running" && !changed).then_some(false)),
                            "exit": j["exit"], "ran": true, "command": bounded(&self.scrub_text(command)), "checkout_id":stamp,
                            "timed_out": j["state"] == "running" && !interrupted,
                            "interrupted": interrupted.then_some("the task was cancelled or reached its deadline while the command ran"),
                            "output_tail": tail, "candidate_tree": candidate_tree,
                            "candidate_changed_by_check": changed, "candidate_scope": "tracked and non-ignored untracked files",
                            "scope_limits": ["ignored files", "external dependencies", "host environment", "network inputs"],
                            "repo": repo, "source": "observed",
                            "isolation":{"mechanism":"sandbox-exec","enforced":true,
                                "scope":"writes limited to private scratch; network denied; candidate and Git metadata outside write scope"}})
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
