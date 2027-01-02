//! Immutable candidate verification and dependency evidence gates for orchestration tasks.

use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::sync::LockExt;
use serde_json::{Value, json};

use super::{
    now_ms,
    task::{bounded, is_terminal},
};
use crate::runtime::{CallResult, Runtime};

static VERIFY_WORKTREE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const VERIFY_PREPARATION_BUDGET: Duration = Duration::from_secs(30);
const VERIFY_MAX_FILES: usize = 4096;
const VERIFY_MAX_NODES: usize = 8192;
const VERIFY_MAX_BYTES: u64 = 256 << 20;
const VERIFY_MAX_PATH_BYTES: usize = 1 << 20;
const VERIFY_GIT_OUTPUT: usize = 4 << 20;

#[derive(Debug)]
enum VerificationError {
    Candidate(&'static str),
    Git(String),
}

impl std::fmt::Display for VerificationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Candidate(message) => f.write_str(message),
            Self::Git(message) => f.write_str(message),
        }
    }
}

impl From<&'static str> for VerificationError {
    fn from(message: &'static str) -> Self {
        Self::Candidate(message)
    }
}

impl From<String> for VerificationError {
    fn from(message: String) -> Self {
        Self::Git(message)
    }
}

fn verify_git(
    root: &Path,
    args: &[&str],
    index: Option<&Path>,
    deadline: Instant,
    cap: usize,
) -> Result<String, VerificationError> {
    run_verify_git(
        root,
        args,
        index,
        VerifyGitBudget {
            deadline,
            cap,
            exhausted: "verification preparation time budget exhausted",
            timeout: "git exceeded the bounded verification phase",
        },
    )
}

struct VerifyGitBudget {
    deadline: Instant,
    cap: usize,
    exhausted: &'static str,
    timeout: &'static str,
}

fn run_verify_git(
    root: &Path,
    args: &[&str],
    index: Option<&Path>,
    budget: VerifyGitBudget,
) -> Result<String, VerificationError> {
    let mut command = crate::gitsafe::read_command_until(root, budget.deadline)
        .ok_or(VerificationError::Git(budget.exhausted.to_owned()))?;
    command.args(["-c", "core.attributesFile=/dev/null"]);
    command.args(crate::gitsafe::read_args(args));
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    command
        .env("LC_ALL", "C")
        .env("GIT_AUTHOR_NAME", "seyal")
        .env("GIT_AUTHOR_EMAIL", "seyal@localhost")
        .env("GIT_COMMITTER_NAME", "seyal")
        .env("GIT_COMMITTER_EMAIL", "seyal@localhost");
    let remaining = budget.deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(budget.exhausted.into());
    }
    let output = crate::childenv::run_output(command, remaining, budget.cap)
        .map_err(|e| format!("git: {e}"))?;
    if output.timed_out || !output.complete {
        return Err(budget.timeout.into());
    }
    if output.success() {
        Ok(output.stdout_text().trim_end().to_owned())
    } else {
        Err(VerificationError::Git(crate::redact::sanitize_text(
            output.stderr_text().trim(),
            1200,
            true,
        )))
    }
}

fn verify_git_budgeted(
    root: &Path,
    args: &[&str],
    deadline: Instant,
    cap: usize,
) -> Result<String, VerificationError> {
    run_verify_git(
        root,
        args,
        None,
        VerifyGitBudget {
            deadline,
            cap,
            exhausted: "verification read budget exhausted",
            timeout: "git exceeded the await changes budget",
        },
    )
}

fn checked_candidate_path(root: &Path, raw: &str) -> Result<PathBuf, VerificationError> {
    let path = Path::new(raw);
    if raw.is_empty()
        || raw.len() > VERIFY_MAX_PATH_BYTES
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err("candidate contains an unsupported path".into());
    }
    Ok(root.join(path))
}

fn count_candidate_nodes(
    raw: &str,
    nodes: &mut std::collections::HashSet<String>,
) -> Result<(), VerificationError> {
    let parts = raw.split('/').collect::<Vec<_>>();
    for end in 1..parts.len() {
        nodes.insert(format!("{}/", parts[..end].join("/")));
    }
    nodes.insert(raw.to_owned());
    if nodes.len() > VERIFY_MAX_NODES {
        return Err("candidate exceeds the directory and file count budget".into());
    }
    Ok(())
}

/// Bound the exact tracked and non-ignored paths before Git snapshots or checks out any files.
/// Returns the index records used to seed the private candidate index and the paths to stage.
fn preflight_candidate(
    root: &Path,
    deadline: Instant,
) -> Result<(String, Vec<String>), VerificationError> {
    let index = verify_git(
        root,
        &["ls-files", "--stage", "-z"],
        None,
        deadline,
        VERIFY_GIT_OUTPUT,
    )?;
    let untracked = verify_git(
        root,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        None,
        deadline,
        VERIFY_GIT_OUTPUT,
    )?;
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut nodes = std::collections::HashSet::new();
    let mut bytes = 0u64;
    let mut path_bytes = 0usize;
    for entry in index.split('\0').filter(|e| !e.is_empty()) {
        let Some((metadata, raw_path)) = entry.split_once('\t') else {
            return Err("Git returned an incomplete index path".into());
        };
        let mut fields = metadata.split_whitespace();
        let (Some(mode), Some(_oid), Some(stage)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("Git returned an invalid index record".into());
        };
        if stage != "0" || !matches!(mode, "100644" | "100755") {
            return Err("candidate has an unmerged entry, symlink or Git submodule".into());
        }
        let file = checked_candidate_path(root, raw_path)?;
        count_candidate_nodes(raw_path, &mut nodes)?;
        let metadata = match std::fs::symlink_metadata(&file) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_file() {
                    return Err("candidate contains a symlink or special file".into());
                }
                bytes = bytes
                    .checked_add(metadata.len())
                    .ok_or("candidate byte count overflow")?;
                Some(metadata)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("candidate file metadata is unavailable".into()),
        };
        let _ = metadata;
        path_bytes = path_bytes
            .checked_add(raw_path.len() + 1)
            .ok_or("candidate path count overflow")?;
        if path_bytes > VERIFY_MAX_PATH_BYTES || paths.len() >= VERIFY_MAX_FILES {
            return Err("candidate exceeds the file or path budget".into());
        }
        if seen.insert(raw_path.to_owned()) {
            paths.push(raw_path.to_owned());
        }
    }
    for raw_path in untracked.split('\0').filter(|p| !p.is_empty()) {
        let file = checked_candidate_path(root, raw_path)?;
        count_candidate_nodes(raw_path, &mut nodes)?;
        let metadata = std::fs::symlink_metadata(file)
            .map_err(|_| "candidate file metadata is unavailable")?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err("candidate contains an untracked symlink or special file".into());
        }
        bytes = bytes
            .checked_add(metadata.len())
            .ok_or("candidate byte count overflow")?;
        path_bytes = path_bytes
            .checked_add(raw_path.len() + 1)
            .ok_or("candidate path count overflow")?;
        if path_bytes > VERIFY_MAX_PATH_BYTES || seen.len() >= VERIFY_MAX_FILES {
            return Err("candidate exceeds the file or path budget".into());
        }
        if seen.insert(raw_path.to_owned()) {
            paths.push(raw_path.to_owned());
        }
    }
    if bytes > VERIFY_MAX_BYTES {
        return Err("candidate exceeds the 256 MiB verification byte budget".into());
    }
    // Reject filters selected by repository attributes. The neutral Git profile disables global
    // attributes and external programs; checking this value keeps the candidate tree byte-based.
    if !paths.is_empty() {
        let mut args = vec!["check-attr", "-z", "filter", "--"];
        args.extend(paths.iter().map(String::as_str));
        let attrs = verify_git(root, &args, None, deadline, VERIFY_GIT_OUTPUT)?;
        let values = attrs.split_terminator('\0').collect::<Vec<_>>();
        let (attributes, remainder) = values.as_chunks::<3>();
        if !remainder.is_empty()
            || attributes
                .iter()
                .any(|item| item[2] != "unspecified" && item[2] != "unset")
        {
            return Err("candidate selects a Git content filter".into());
        }
    }
    Ok((index, paths))
}

fn snapshot_candidate(
    root: &Path,
    index_records: &str,
    paths: &[String],
    deadline: Instant,
) -> Result<String, VerificationError> {
    use std::os::unix::fs::DirBuilderExt;
    static INDEX_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = INDEX_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("seyal-verify-index-{}-{id}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    let index = dir.join("index");
    let input = dir.join("tracked");
    let result = (|| {
        crate::private::write(&input, index_records.as_bytes()).map_err(|e| e.to_string())?;
        let mut seed = crate::gitsafe::read_command_until(root, deadline)
            .ok_or("verification preparation time budget exhausted")?;
        seed.env("GIT_INDEX_FILE", &index)
            .args(["update-index", "-z", "--index-info"]);
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("verification preparation time budget exhausted".into());
        }
        let seeded = crate::childenv::run_output_from(
            seed,
            std::fs::File::open(&input)
                .map_err(|e| e.to_string())?
                .into(),
            remaining,
            8192,
        )
        .map_err(|e| e.to_string())?;
        if !seeded.success() || !seeded.complete {
            return Err("could not seed the private candidate index".into());
        }
        if !paths.is_empty() {
            let mut args = vec!["add", "-A", "--"];
            args.extend(paths.iter().map(String::as_str));
            verify_git(root, &args, Some(&index), deadline, 8192)?;
        }
        verify_git(root, &["write-tree"], Some(&index), deadline, 8192)
    })();
    let _ = std::fs::remove_dir_all(dir);
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompletionGate {
    Commit,
    Deadline,
    AlreadyStopped,
}

fn completion_gate(status: &str, deadline_ms: Option<u64>, now: u64) -> CompletionGate {
    if is_terminal(status) || status == "cancel_requested" {
        CompletionGate::AlreadyStopped
    } else if deadline_ms.is_some_and(|deadline| now >= deadline) {
        CompletionGate::Deadline
    } else {
        CompletionGate::Commit
    }
}

fn settle_completion(
    task: &mut super::team::Task,
    status: &str,
    verified: Option<Value>,
    now: u64,
) -> bool {
    let deadline = task.ext.as_ref().and_then(|ext| ext.deadline_ms);
    match completion_gate(&task.status, deadline, now) {
        CompletionGate::AlreadyStopped => false,
        CompletionGate::Deadline => {
            task.status = "deadline".into();
            let ext = task.ext.get_or_insert_with(Default::default);
            ext.verified = verified.map(|mut result| {
                result["passed"] = Value::Null;
                result["reason"] = json!("task deadline elapsed before verification could settle");
                result
            });
            if ext.cancel.is_none() {
                ext.cancel = Some(json!({"why":"deadline","order":[],"left_alone":[]}));
            }
            true
        }
        CompletionGate::Commit => {
            task.ext.get_or_insert_with(Default::default).verified = verified;
            task.status = status.into();
            true
        }
    }
}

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
        if *nodes > VERIFY_MAX_NODES {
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
            if count > VERIFY_MAX_FILES {
                return None;
            }
        }
    }
    Some(count)
}

fn raw_tree_matches(repo: &Path, candidate: &Path, tree: &str, deadline: Instant) -> bool {
    let Ok(listing) = verify_git(
        repo,
        &["ls-tree", "-r", "-l", "-z", tree],
        None,
        deadline,
        VERIFY_GIT_OUTPUT,
    ) else {
        return false;
    };
    let mut expected = Vec::new();
    let mut total = 0u64;
    let mut args_bytes = 0usize;
    for entry in listing.split('\0').filter(|e| !e.is_empty()) {
        if expected.len() >= VERIFY_MAX_FILES {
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
        let Some(next_total) = total.checked_add(size) else {
            return false;
        };
        total = next_total;
        if total > VERIFY_MAX_BYTES {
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
        let Some(next_args) = args_bytes.checked_add(path_arg.len() + 1) else {
            return false;
        };
        args_bytes = next_args;
        if args_bytes > VERIFY_MAX_PATH_BYTES {
            return false;
        }
        expected.push((oid.to_owned(), path_arg.to_owned()));
    }
    let mut git_args = vec!["hash-object", "--no-filters", "--"];
    git_args.extend(expected.iter().map(|(_, path)| path.as_str()));
    let Ok(hashes) = verify_git(candidate, &git_args, None, deadline, VERIFY_GIT_OUTPUT) else {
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
    pub(super) fn verification_source(
        &self,
        path: &str,
        deadline: Instant,
    ) -> Option<VerificationSource> {
        self.verification_source_with_budget(path, deadline, false)
    }

    pub(super) fn verification_source_for_await(
        &self,
        path: &str,
        deadline: Instant,
    ) -> Option<VerificationSource> {
        self.verification_source_with_budget(path, deadline, true)
    }

    fn verification_source_with_budget(
        &self,
        path: &str,
        deadline: Instant,
        bounded: bool,
    ) -> Option<VerificationSource> {
        let cwd = Path::new(path).canonicalize().ok()?;
        self.authorize_repo(&cwd).ok()?;
        let root_text = if bounded {
            verify_git_budgeted(&cwd, &["rev-parse", "--show-toplevel"], deadline, 8192)
        } else {
            verify_git(
                &cwd,
                &["rev-parse", "--show-toplevel"],
                None,
                deadline,
                8192,
            )
        }
        .ok()?;
        let root = PathBuf::from(root_text).canonicalize().ok()?;
        self.authorize_repo(&root).ok()?;
        if root.canonicalize().ok().as_deref() != Some(root.as_path()) || !cwd.starts_with(&root) {
            return None;
        }
        let git_path = |arg: &str| {
            let args = ["rev-parse", "--path-format=absolute", arg];
            let dir = if bounded {
                verify_git_budgeted(&root, &args, deadline, 8192)
            } else {
                verify_git(&root, &args, None, deadline, 8192)
            }
            .ok()?;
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
        deadline: Instant,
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
            self.verification_source(dir, deadline)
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
        let preparation_deadline = Instant::now() + VERIFY_PREPARATION_BUDGET;
        let source = self
            .verification_source(&cwd, preparation_deadline)
            .filter(|s| verified["checkout_id"].as_str() == Some(s.stamp.as_str()))
            .ok_or_else(|| stale("verified checkout changed or is no longer authorized"))?;
        let (index_records, paths) = preflight_candidate(&source.root, preparation_deadline)
            .map_err(|e| stale(&format!("current candidate cannot be inspected: {e}")))?;
        let current =
            snapshot_candidate(&source.root, &index_records, &paths, preparation_deadline)
                .map_err(|e| stale(&format!("current candidate cannot be inspected: {e}")))?;
        if current != tree {
            return Err(stale("candidate changed after verification"));
        }
        Ok(())
    }

    /// Run verification and settle only if cancellation or deadline did not win the race.
    pub(super) fn complete_task(self: &Arc<Self>, id: &str, status: &str, source: &str) {
        let Some((verify, cwd, grant, caller, run_id, submission, child, child_session)) = self
            .x_team(|i| {
                i.tasks.get_mut(id).and_then(|t| {
                    let e = t.ext.get_or_insert_with(Default::default);
                    if e.close_pending.is_some() || e.has_failed_turn() {
                        return None;
                    }
                    e.source = source.into();
                    Some((
                        e.verify.clone(),
                        e.cwd.clone(),
                        e.verify_grant.clone(),
                        e.verify_caller.clone(),
                        e.run_id.clone(),
                        e.submission,
                        t.child.clone(),
                        t.child_session.clone(),
                    ))
                })
            })
        else {
            return;
        };
        let verified = verify.map(|(cmd, secs)| {
            if self.task_stopped(id) {
                return json!({"passed":null,"ran":false,
                    "reason":"the task was cancelled or its deadline elapsed before verification"});
            }
            if grant.as_deref().is_some_and(|g| !self.grant_alive(g)) {
                return json!({"passed":null,"ran":false,"cancelled":true,"revoked":true,
                    "reason":"revoked: the grant that created this task no longer stands, so the verify command did not run"});
            }
            let current = self.agents.locked().get(&child).is_some_and(|a| {
                a.session == child_session
                    && run_id.as_ref().is_none_or(|run| &a.run.id == run)
                    && submission.is_some_and(|generation| a.submission_generation == generation)
            });
            if !current {
                return json!({"passed":null,"ran":false,
                    "reason":"the task's worker run or turn changed before verification"});
            }
            match caller.as_ref() {
                Some(caller) => self.run_verify(id, &cmd, secs, cwd.as_deref(), caller),
                None => json!({"passed":null,"ran":false,
                    "reason":"the caller authority for verification is no longer available"}),
            }
        });
        let verified = verified.map(|mut result| {
            if let Some(object) = result.as_object_mut() {
                object.insert("task".into(), json!(id));
                object.insert("run_id".into(), json!(run_id));
                object.insert("session".into(), json!(child_session));
                object.insert("submission_generation".into(), json!(submission));
            }
            result
        });
        self.x_team(|i| {
            if let Some(t) = i.tasks.get_mut(id)
                && !t
                    .ext
                    .as_ref()
                    .is_some_and(|ext| ext.close_pending.is_some() || ext.has_failed_turn())
            {
                let _ = settle_completion(t, status, verified, now_ms());
                if let Some(ext) = t.ext.as_mut() {
                    ext.inference_claimed = false;
                }
            }
        });
        self.persist_task(id);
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
        let preparation_deadline = Instant::now() + VERIFY_PREPARATION_BUDGET;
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
        let Some(source) =
            self.check_verification_source(id, dir, command, caller, preparation_deadline)
        else {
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
        if Instant::now() >= preparation_deadline {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,
                "reason":"verification preparation exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
        }
        let (index_records, paths) = match preflight_candidate(&root, preparation_deadline) {
            Ok(preflight) => preflight,
            Err(reason) => {
                let _ = std::fs::remove_dir_all(&parent);
                return json!({"passed":null,"ran":false,"reason":reason.to_string(),
                    "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"candidate rejected before materialization"}});
            }
        };
        if Instant::now() >= preparation_deadline {
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,
                "reason":"verification preparation exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
        }
        let candidate_tree = match snapshot_candidate(
            &root,
            &index_records,
            &paths,
            preparation_deadline,
        ) {
            Ok(tree) => tree,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&parent);
                return json!({"passed": null, "ran": false, "reason": format!("could not snapshot candidate: {e}"),
                    "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
            }
        };
        if Instant::now() >= preparation_deadline {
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
            let parent_commit = verify_git(
                &root,
                &["rev-parse", "HEAD"],
                None,
                preparation_deadline,
                8192,
            )
            .ok();
            let mut args = vec!["commit-tree", candidate_tree.as_str()];
            if let Some(parent_commit) = parent_commit.as_deref() {
                args.extend(["-p", parent_commit]);
            }
            args.extend(["-m", "seyal immutable task verification candidate"]);
            // Internal checkpoint only. The private Git helper supplies the same neutral
            // identity used by snapshots, independent of the person's Git configuration.
            verify_git(&root, &args, None, preparation_deadline, 8192)
        };
        let added = match pin {
            Ok(commit) => verify_git(
                &root,
                &["worktree", "add", "--detach", &candidate_text, &commit],
                None,
                preparation_deadline,
                8192,
            ),
            Err(e) => Err(e),
        };
        if Instant::now() >= preparation_deadline {
            let _ = verify_git(
                &root,
                &["worktree", "remove", "--force", &candidate_text],
                None,
                Instant::now() + Duration::from_secs(2),
                8192,
            );
            let _ = std::fs::remove_dir_all(&parent);
            return json!({"passed":null,"ran":false,"candidate_tree":candidate_tree,
                "reason":"verification materialization exceeded its time budget",
                "isolation":{"mechanism":"sandbox-exec","enforced":true,"scope":"check not run"}});
        }
        let outcome = if let Err(e) = added {
            json!({"passed": null, "ran": false, "candidate_tree": candidate_tree,
                "reason": format!("could not materialize immutable candidate: {e}")})
        } else {
            let actual = verify_git(
                &candidate,
                &["rev-parse", "HEAD^{tree}"],
                None,
                preparation_deadline,
                8192,
            );
            if !actual
                .as_deref()
                .is_ok_and(|tree| tree == candidate_tree.as_str())
                || !raw_tree_matches(&root, &candidate, &candidate_tree, preparation_deadline)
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
                let mut interrupted = false;
                let mut verification_timed_out = false;
                let run = crate::access::with_caller(Some(caller.clone()), || -> CallResult {
                    if self
                        .check_verification_source(id, dir, command, caller, preparation_deadline)
                        .is_none()
                    {
                        return Err(crate::runtime::err(
                            "checkout_changed",
                            "the verification checkout or authority changed before the check",
                        ));
                    }
                    if self.task_stopped(id) {
                        return Err(crate::runtime::err(
                            "task_stopped",
                            "the task was cancelled or reached its deadline before verification",
                        ));
                    }
                    let end = Instant::now() + Duration::from_secs(secs);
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
                        let task_stopped = self.task_stopped(id);
                        let deadline_elapsed = Instant::now() >= end;
                        if task_stopped || deadline_elapsed {
                            interrupted |= task_stopped;
                            verification_timed_out |= deadline_elapsed && !task_stopped;
                            let _ = self.call("job.cancel", json!({"job": job}));
                            j = self.call("job.get", json!({"job": job}))?;
                        }
                        if j["state"] != "running" {
                            j["task_output_tail"] = self
                                .call("job.output", json!({"job": job, "tail_bytes": 8192}))
                                .unwrap_or(Value::Null)["text"]
                                .clone();
                            return Ok(j);
                        }
                        if deadline_elapsed || task_stopped {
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
                        let after_deadline = Instant::now() + VERIFY_PREPARATION_BUDGET;
                        let after = preflight_candidate(&candidate, after_deadline)
                            .ok()
                            .and_then(|(records, paths)| {
                                snapshot_candidate(&candidate, &records, &paths, after_deadline)
                                    .ok()
                            });
                        let changed = after.as_deref() != Some(candidate_tree.as_str());
                        let tail =
                            j["task_output_tail"].as_str().map(|t| {
                                let lines: Vec<&str> = t.lines().collect();
                                bounded(&self.scrub_text(
                                    &lines[lines.len().saturating_sub(40)..].join("\n"),
                                ))
                            });
                        json!({"passed": if interrupted { None } else { (j["state"] == "succeeded" && !changed).then_some(true)
                                .or_else(|| (j["state"] != "running" && !changed || verification_timed_out).then_some(false)) },
                            "exit": j["exit"], "ran": true, "command": bounded(&self.scrub_text(command)), "checkout_id":stamp,
                            "timed_out": verification_timed_out,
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
        let _ = verify_git(
            &root,
            &["worktree", "remove", "--force", &candidate_text],
            None,
            Instant::now() + Duration::from_secs(2),
            8192,
        );
        let _ = std::fs::remove_dir_all(parent);
        outcome
    }
}

#[cfg(test)]
mod materialization_tests {
    use super::*;

    #[test]
    fn verification_git_uses_a_five_second_remaining_deadline() {
        let root = crate::test_support::unique_dir("verify-git-short-deadline");
        let initialized = std::process::Command::new("git")
            .args(["init", "-q", "--template="])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(initialized.status.success());
        let top = verify_git(
            &root,
            &["rev-parse", "--show-toplevel"],
            None,
            Instant::now() + Duration::from_secs(5),
            8192,
        )
        .expect("ordinary Git should use the time remaining after preflight");
        assert_eq!(PathBuf::from(top), std::fs::canonicalize(root).unwrap());
    }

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
        assert!(raw_tree_matches(
            &root,
            &candidate,
            &tree,
            Instant::now() + Duration::from_secs(60)
        ));
        std::fs::write(candidate.join("file.txt"), b"different\n").unwrap();
        assert!(!raw_tree_matches(
            &root,
            &candidate,
            &tree,
            Instant::now() + Duration::from_secs(60)
        ));
        std::fs::write(candidate.join("file.txt"), b"raw bytes\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            candidate.join("file.txt"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert!(!raw_tree_matches(
            &root,
            &candidate,
            &tree,
            Instant::now() + Duration::from_secs(60)
        ));
        std::fs::set_permissions(
            candidate.join("file.txt"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        for n in 0..4096 {
            std::fs::write(candidate.join(format!("extra-{n}")), b"").unwrap();
        }
        assert!(!raw_tree_matches(
            &root,
            &candidate,
            &tree,
            Instant::now() + Duration::from_secs(60)
        ));
    }

    #[test]
    fn oversized_index_is_rejected_before_materialization() {
        let root = crate::test_support::unique_dir("verify-oversized-preflight");
        std::fs::create_dir_all(&root).unwrap();
        crate::vcs::git(&root, &["init", "-q"], None).unwrap();
        for n in 0..=VERIFY_MAX_FILES {
            std::fs::write(root.join(format!("file-{n:04}.txt")), b"x").unwrap();
        }
        crate::vcs::git(&root, &["add", "-A"], None).unwrap();
        let checked = preflight_candidate(&root, Instant::now() + VERIFY_PREPARATION_BUDGET);
        assert!(
            checked
                .unwrap_err()
                .to_string()
                .contains("file or path budget")
        );
        assert!(
            !root.join(".git/worktrees").exists(),
            "preflight must reject before adding a worktree"
        );
    }

    #[test]
    fn preflight_rejects_untracked_symlinks_and_content_filters() {
        let linked = crate::test_support::unique_dir("verify-preflight-symlink");
        std::fs::create_dir_all(&linked).unwrap();
        crate::vcs::git(&linked, &["init", "-q"], None).unwrap();
        std::fs::write(linked.join("target"), b"target").unwrap();
        std::os::unix::fs::symlink("target", linked.join("link")).unwrap();
        assert!(
            preflight_candidate(&linked, Instant::now() + VERIFY_PREPARATION_BUDGET)
                .unwrap_err()
                .to_string()
                .contains("symlink")
        );

        let filtered = crate::test_support::unique_dir("verify-preflight-filter");
        std::fs::create_dir_all(&filtered).unwrap();
        crate::vcs::git(&filtered, &["init", "-q"], None).unwrap();
        std::fs::write(
            filtered.join(".gitattributes"),
            "file.txt filter=external\n",
        )
        .unwrap();
        std::fs::write(filtered.join("file.txt"), b"data").unwrap();
        crate::vcs::git(&filtered, &["add", "-A"], None).unwrap();
        let refusal = preflight_candidate(&filtered, Instant::now() + VERIFY_PREPARATION_BUDGET)
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("content filter"), "{refusal}");
    }

    #[test]
    fn cancellation_and_deadline_win_the_completion_race() {
        let task = || super::super::team::Task {
            parent: "parent".into(),
            child: "child".into(),
            parent_session: "p".into(),
            child_session: "c".into(),
            depth: 1,
            status: "running".into(),
            result: None,
            created_ms: 1,
            summary: "task".into(),
            delivery: "delivered".into(),
            kind: "task",
            ext: Some(Box::default()),
        };
        let pass = Some(json!({"passed":true,"candidate_tree":"tree"}));
        let mut cancelled = task();
        cancelled.status = "cancel_requested".into();
        assert!(!settle_completion(&mut cancelled, "done", pass.clone(), 99));
        assert_eq!(cancelled.status, "cancel_requested");
        assert!(cancelled.ext.as_ref().unwrap().verified.is_none());

        let mut late = task();
        late.ext.as_mut().unwrap().deadline_ms = Some(100);
        assert!(settle_completion(&mut late, "done", pass.clone(), 100));
        assert_eq!(late.status, "deadline");
        assert_eq!(
            late.ext.as_ref().unwrap().verified.as_ref().unwrap()["passed"],
            Value::Null
        );

        let mut on_time = task();
        on_time.ext.as_mut().unwrap().deadline_ms = Some(100);
        assert!(settle_completion(&mut on_time, "done", pass, 99));
        assert_eq!(on_time.status, "done");
        assert_eq!(
            on_time.ext.as_ref().unwrap().verified.as_ref().unwrap()["passed"],
            true
        );
    }

    #[test]
    fn verification_limits_are_bounded_and_documentable_defaults() {
        assert_eq!(VERIFY_PREPARATION_BUDGET, Duration::from_secs(30));
        assert_eq!(VERIFY_MAX_FILES, 4096);
        assert_eq!(VERIFY_MAX_NODES, 8192);
        assert_eq!(VERIFY_MAX_BYTES, 256 << 20);
        assert_eq!(VERIFY_MAX_PATH_BYTES, 1 << 20);
    }
}
