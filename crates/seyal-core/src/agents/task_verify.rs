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

fn materialization_file_count(root: &Path, candidate: &Path, nodes: &mut usize) -> Option<usize> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return None;
    };
    let mut count = 0usize;
    for entry in entries {
        let Ok(entry) = entry else { return None };
        let path = entry.path();
        if root == candidate && path.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        *nodes = nodes.checked_add(1)?;
        if *nodes > 8192 {
            return None;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return None;
        };
        if meta.file_type().is_symlink() {
            return None;
        }
        if meta.is_dir() {
            count = count.checked_add(materialization_file_count(&path, candidate, nodes)?)?;
        } else if !meta.is_file() {
            return None;
        } else {
            count += 1;
            if count > 4096 {
                return None;
            }
        }
    }
    Some(count)
}

fn raw_tree_matches(repo: &Path, candidate: &Path, tree: &str) -> bool {
    const MAX_FILES: usize = 4096;
    const MAX_TOTAL_BYTES: u64 = 256 << 20;
    const MAX_ARGS_BYTES: usize = 1 << 20;
    let Ok(listing) = crate::vcs::git(repo, &["ls-tree", "-r", "-l", "-z", tree], None) else {
        return false;
    };
    let mut expected = Vec::new();
    let mut total = 0u64;
    let mut args_bytes = 0usize;
    for entry in listing.split('\0').filter(|e| !e.is_empty()) {
        if expected.len() >= MAX_FILES {
            return false;
        }
        let Some((meta, raw_path)) = entry.split_once('\t') else {
            return false;
        };
        let mut fields = meta.split_whitespace();
        let (Some(mode), Some(kind), Some(oid), Some(size)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        if kind != "blob" || !matches!(mode, "100644" | "100755") {
            return false;
        }
        let Ok(size) = size.parse::<u64>() else {
            return false;
        };
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return false;
        }
        let path = Path::new(raw_path);
        if path.is_absolute()
            || path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return false;
        }
        let Ok(meta) = std::fs::symlink_metadata(candidate.join(path)) else {
            return false;
        };
        use std::os::unix::fs::PermissionsExt;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || (meta.permissions().mode() & 0o111 != 0) != (mode == "100755")
        {
            return false;
        }
        let Some(path_arg) = path.to_str() else {
            return false;
        };
        args_bytes = args_bytes.saturating_add(path_arg.len() + 1);
        if args_bytes > MAX_ARGS_BYTES {
            return false;
        }
        expected.push((oid.to_owned(), path_arg.to_owned()));
    }
    let mut git_args = vec!["hash-object", "--no-filters", "--"];
    git_args.extend(expected.iter().map(|(_, path)| path.as_str()));
    let Ok(hashes) = crate::vcs::git(candidate, &git_args, None) else {
        return false;
    };
    let actual = hashes.lines().collect::<Vec<_>>();
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(&expected)
            .all(|(hash, (oid, _))| *hash == oid)
        && materialization_file_count(candidate, candidate, &mut 0) == Some(expected.len())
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
        if root.canonicalize().ok().as_deref() != Some(root.as_path()) || !cwd.starts_with(&root) {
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
        let deadline = std::time::Instant::now() + Duration::from_secs(secs);
        let serial = VERIFY_WORKTREE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let parent = std::env::temp_dir().join(format!(
            "seyal-verify-{}-{id}-{}-{serial}",
            std::process::id(),
            now_ms()
        ));
        if std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&parent)
            .is_err()
        {
            return json!({"passed":null,"ran":false,"reason":"could not create private verification directory",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        }
        let scratch = parent.join("scratch");
        let scratch_ready = std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&scratch)
            .is_ok();
        let scratch_text = scratch
            .canonicalize()
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        let Some((sandbox, profile)) = scratch_text
            .as_deref()
            .and_then(crate::security::secure::verification_sandbox)
            .filter(|_| scratch_ready)
        else {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,
                "reason":"write-fenced verification is unsupported on this host",
                "isolation":{"mechanism":"unsupported","enforced":false,"scope":"unrestricted check not run"}});
        };
        let scratch_text = scratch_text.unwrap_or_default();
        let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) else {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed": null, "ran": false,
                "reason": "the child's working directory is not known, so nothing was checked",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        };
        let Some(source) = self.check_verification_source(id, dir, command, caller) else {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,
                "reason":"the original checkout cannot be confirmed or the verification authority changed",
                "isolation":{"mechanism":"none","enforced":false,"scope":"check not run"}});
        };
        let VerificationSource {
            cwd: path,
            root,
            stamp,
        } = source;
        if std::time::Instant::now() >= deadline {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,
                "reason":"verification preparation exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
        }
        let candidate_tree = match crate::vcs::snapshot_tree(&root) {
            Ok(tree) => tree,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&parent);
                return json!({"passed": null, "ran": false, "reason": format!("could not snapshot candidate: {e}")});
            }
        };
        if std::time::Instant::now() >= deadline {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                "reason":"verification preparation exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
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
        if std::time::Instant::now() >= deadline {
            let _ = super::git_out(&root, &["worktree", "remove", "--force", &candidate_text]);
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                "reason":"verification materialization exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
        }
        let outcome = if let Err(e) = added {
            json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                "reason": format!("could not materialize immutable candidate: {e}")})
        } else {
            let actual = super::git_out(&candidate, &["rev-parse", "HEAD^{tree}"]);
            if actual.as_deref() != Ok(candidate_tree.as_str())
                || !raw_tree_matches(&root, &candidate, &candidate_tree)
            {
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
                let end = deadline;
                if end <= std::time::Instant::now() {
                    let _ =
                        super::git_out(&root, &["worktree", "remove", "--force", &candidate_text]);
                    let _ = std::fs::remove_dir_all(&parent);
                    return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                        "reason":"verification preparation exceeded its time budget",
                        "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
                }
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

#[cfg(test)]
mod materialization_tests {
    use super::*;

    #[test]
    fn raw_materialization_checks_bytes_mode_and_file_bound() {
        let root = crate::test_support::unique_dir("verify-materialized-root");
        let candidate = crate::test_support::unique_dir("verify-materialized-candidate");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&candidate).unwrap();
        crate::vcs::git(&root, &["init", "-q"], None).unwrap();
        std::fs::write(root.join("file.txt"), b"raw bytes\n").unwrap();
        crate::vcs::git(&root, &["add", "file.txt"], None).unwrap();
        let tree = crate::vcs::git(&root, &["write-tree"], None).unwrap();
        std::fs::write(candidate.join("file.txt"), b"raw bytes\n").unwrap();
        let git_dir = crate::vcs::git(&root, &["rev-parse", "--absolute-git-dir"], None).unwrap();
        let mut init = crate::childenv::command("git");
        init.args(["init", "-q"]).current_dir(&candidate);
        assert!(
            crate::childenv::run_output(init, Duration::from_secs(5), 4096)
                .unwrap()
                .success()
        );
        // Give the candidate the source object store so batched hash-object can use the same
        // object format without materializing a mutable worktree admin file.
        std::fs::write(
            candidate.join(".git/objects/info/alternates"),
            format!("{git_dir}/objects\n"),
        )
        .unwrap();
        assert!(raw_tree_matches(&root, &candidate, &tree));
        std::fs::write(candidate.join("file.txt"), b"different\n").unwrap();
        assert!(!raw_tree_matches(&root, &candidate, &tree));
        std::fs::write(candidate.join("file.txt"), b"raw bytes\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            candidate.join("file.txt"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert!(!raw_tree_matches(&root, &candidate, &tree));
        std::fs::set_permissions(
            candidate.join("file.txt"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        for n in 0..4096 {
            std::fs::write(candidate.join(format!("extra-{n}")), b"").unwrap();
        }
        assert!(!raw_tree_matches(&root, &candidate, &tree));
    }
}
