//! Review line comments and shipping (AGT-047, AGT-050, AGT-051).
//!
//! Comments are anchored to one checkpoint revision and the hash of the line they were written
//! on; when the file changes under them they report `outdated`. Shipping is three separately
//! confirmed steps (commit, push, PR), each bound to the exact digest or commit shown in the
//! preview. No force, no merge, no hook bypass.

use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Instant,
};

use serde_json::{Value, json};

use super::{git_out, now_ms, req_str, sanitize, sha_hex};
use crate::runtime::{CallResult, Runtime, err};
use crate::vcs::git_bytes;

#[derive(Clone)]
pub(crate) struct Comment {
    pub id: u64,
    pub rev: String,
    pub file: String,
    pub line: usize,
    pub line_hash: String,
    /// Hash of the line and up to three lines either side: the hunk the comment sits in.
    pub ctx_hash: String,
    pub hunk: Option<String>,
    pub text: String,
    pub author: String,
    pub agent: Option<String>,
    pub at_ms: u64,
}

#[derive(Clone)]
pub(crate) struct Plan {
    pub path: PathBuf,
    pub branch: String,
    pub head: String,
    pub remote: Option<String>,
    push_urls: Vec<String>,
    push_destination_error: Option<crate::proto::ErrorBody>,
    pub digest: String,
    pub committed: Option<String>,
    pub pushed: Option<String>,
    pub run_id: Option<String>,
}

/// The review comments and shipping plans in progress: the Review pack's, in memory only, behind
/// one leaf lock ([`Runtime::x_drafts`]).
#[derive(Default)]
pub(crate) struct Drafts {
    pub comments: HashMap<(String, String), Vec<Comment>>,
    pub next_comment: u64,
    pub plans: HashMap<String, Plan>,
    pub next_plan: u64,
}

/// What the Review pack keeps about one agent (see `packs::slots`).
#[derive(Default)]
pub(crate) struct CheckpointSlot {
    /// Directory to checkpoint when the agent is observed to finish a turn (opt-in).
    pub dir: Option<PathBuf>,
}

const MAX_COMMENTS: usize = 256;
const PROTECTED: &[&str] = &["main", "master", "trunk"];

fn cp_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn file_ok(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 512
        && !f.starts_with('/')
        && !f.starts_with('-')
        && !f.split('/').any(|c| c == ".." || c.is_empty())
        && !f.chars().any(|c| c.is_control())
}

fn word_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

const CONTEXT: usize = 3;

/// Hash of line `i` with up to `CONTEXT` lines on each side: the hunk a comment belongs to.
fn ctx_hash(lines: &[&str], i: usize) -> String {
    let (a, b) = (
        i.saturating_sub(CONTEXT),
        (i + CONTEXT + 1).min(lines.len()),
    );
    sha_hex(&[&lines[a..b].join("\n"), &(i - a).to_string()])
}

/// Plans kept by `ship.preview` (the oldest are dropped).
const MAX_PLANS: usize = 64;

fn ge(e: String) -> crate::proto::ErrorBody {
    err("git_failed", crate::redact::strip_url_userinfo(&e))
}

/// How much file content one plan digest reads; a file that does not fit what is left is bound by
/// its size, times and inode instead.
const CONTENT_BUDGET: u64 = 256 << 20;

/// Adds what `git add -A` would take from `path` to `h`.
fn hash_entry(
    h: &mut sha2::Sha256,
    path: &std::path::Path,
    budget: &mut u64,
) -> std::io::Result<()> {
    use sha2::Digest;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            h.update(b"gone\0");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    h.update(meta.mode().to_le_bytes());
    h.update(meta.len().to_le_bytes());
    if meta.is_symlink() {
        h.update(std::fs::read_link(path)?.as_os_str().as_bytes());
    } else if meta.is_dir() {
        // A submodule or nested repository is added as its commit.
        h.update(git_bytes(path, &["rev-parse", "HEAD"].map(OsStr::new), None).unwrap_or_default());
    } else if !meta.is_file() {
        return Err(std::io::ErrorKind::Unsupported.into());
    } else if meta.len() > *budget {
        // The change time moves on every write and cannot be set back by a program.
        for n in [meta.dev(), meta.ino()] {
            h.update(n.to_le_bytes());
        }
        for n in [
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
        ] {
            h.update(n.to_le_bytes());
        }
    } else {
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let version = |m: &std::fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.mode(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        let expected = version(&meta);
        if version(&file.metadata()?) != expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
        hash_content(h, &mut file, meta.len(), budget)?;
        if version(&file.metadata()?) != expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}

/// Reads at most the bytes agreed before opening the file, including if the file grows.
fn hash_content(
    h: &mut sha2::Sha256,
    input: impl io::Read,
    expected: u64,
    budget: &mut u64,
) -> io::Result<()> {
    use io::Read;
    use sha2::Digest;
    if expected > *budget {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut input = input.take(expected);
    let mut buf = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        *budget -= n as u64;
        h.update(&buf[..n]);
    }
    if input.limit() != 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

fn git_path(out: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(out.strip_suffix(b"\n").unwrap_or(out)))
}

fn repo_top(repo: &Path) -> Result<PathBuf, crate::proto::ErrorBody> {
    let out = git_bytes(
        repo,
        &["rev-parse", "--show-toplevel"].map(OsStr::new),
        None,
    )
    .map_err(|message| err("git_failed", message))?;
    Ok(git_path(&out).into())
}

/// (plan digest, HEAD, porcelain status). The digest covers HEAD, what shows as changed, and the
/// content of every changed or untracked path, so an edit after the preview is caught even where
/// `status` reads the same. It is read in pieces, so a large file never refuses a preview.
fn digest(path: &std::path::Path) -> Result<(String, String, String), String> {
    use sha2::{Digest, Sha256};
    let head = git_out(path, &["rev-parse", "HEAD"])?;
    let por = git_out(path, &["status", "--porcelain"])?;
    let top = repo_top(path).map_err(|e| e.message)?;
    let listed = git_bytes(
        path,
        &["status", "--porcelain", "-z", "--untracked-files=all"].map(OsStr::new),
        None,
    )?;
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    h.update(&listed);
    let mut budget = CONTENT_BUDGET;
    let mut fields = listed.split(|b| *b == 0);
    while let Some(entry) = fields.next() {
        let Some((state, name)) = entry.split_at_checked(3) else {
            continue;
        };
        // A rename or copy is followed by the name it came from.
        if state[..2].iter().any(|c| matches!(c, b'R' | b'C')) {
            fields.next();
        }
        let file = top.join(OsStr::from_bytes(name));
        h.update((name.len() as u64).to_le_bytes());
        hash_entry(&mut h, &file, &mut budget).map_err(|e| {
            format!(
                "{} cannot be read ({}), so the tree cannot be bound to a preview",
                sanitize(&String::from_utf8_lossy(name), 200, false),
                e.kind()
            )
        })?;
    }
    let dg = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((dg, head, por))
}

impl Runtime {
    pub(crate) fn ship_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "review.comment" => self.x_review_comment(p),
            "review.list" => self.x_review_list(p),
            "review.send" => self.x_review_send(p),
            "ship.preview" => self.x_ship_preview(p),
            "ship.commit" => self.x_ship_commit(p),
            "ship.push" => self.x_ship_push(p),
            "ship.pr" => self.x_ship_pr(p),
            "ship.merge_check" => self.x_merge_check(p),
            "ship.merge" => self.x_merge(p),
            _ => return None,
        })
    }

    // ---------------------------------------------------------------- review

    fn cp_rev(path: &std::path::Path, cp: &str) -> Result<String, crate::proto::ErrorBody> {
        if !cp_ok(cp) {
            return Err(err("invalid_params", "bad checkpoint id"));
        }
        git_out(
            path,
            &[
                "rev-parse",
                "--verify",
                &crate::vcs::private_ref(format_args!("cp/{cp}^{{commit}}")),
            ],
        )
        .map_err(|_| err("not_found", format!("no checkpoint {cp}")))
    }

    fn x_review_comment(self: &Arc<Self>, p: &Value) -> CallResult {
        let path = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        let cp = req_str(p, "checkpoint")?;
        let file = req_str(p, "file")?;
        let line = p["line"]
            .as_u64()
            .filter(|l| *l >= 1)
            .ok_or_else(|| err("invalid_params", "line must be >= 1"))? as usize;
        let text = sanitize(req_str(p, "text")?, 2000, true);
        if !file_ok(file) || text.is_empty() {
            return Err(err("invalid_params", "bad file or empty text"));
        }
        let rev = Self::cp_rev(&path, cp)?;
        let blob = git_out(&path, &["show", &format!("{rev}:{file}")])
            .map_err(|_| err("not_found", format!("{file} is not in checkpoint {cp}")))?;
        let anchor = blob.lines().nth(line - 1).ok_or_else(|| {
            err(
                "invalid_params",
                format!(
                    "{file} has {} lines in this checkpoint",
                    blob.lines().count()
                ),
            )
        })?;
        let c = Comment {
            id: 0,
            rev: rev.clone(),
            file: file.into(),
            line,
            line_hash: sha_hex(&[anchor]),
            ctx_hash: ctx_hash(&blob.lines().collect::<Vec<_>>(), line - 1),
            hunk: p["hunk"].as_str().map(|h| sanitize(h, 200, false)),
            text,
            author: sanitize(p["author"].as_str().unwrap_or("client"), 48, false),
            agent: p["agent"].as_str().map(String::from),
            at_ms: now_ms(),
        };
        let key = (path.display().to_string(), cp.to_string());
        let id = self.x_drafts(|i| {
            if i.comments.values().map(|v| v.len()).sum::<usize>() >= MAX_COMMENTS {
                return Err(err("limit", "too many review comments"));
            }
            i.next_comment += 1;
            let id = i.next_comment;
            i.comments.entry(key).or_default().push(Comment { id, ..c });
            Ok(id)
        })?;
        Ok(json!({"id": id, "checkpoint": cp, "revision": rev, "file": file, "line": line}))
    }

    fn comments_view(
        &self,
        path: &std::path::Path,
        cp: &str,
    ) -> Result<Vec<Value>, crate::proto::ErrorBody> {
        let key = (path.display().to_string(), cp.to_string());
        let list: Vec<Comment> =
            self.x_drafts(|i| i.comments.get(&key).cloned().unwrap_or_default());
        Ok(list
            .into_iter()
            .map(|c| {
                let Comment { id, rev, file, line, line_hash: hash, ctx_hash: ctx, hunk, text, author, agent, at_ms: at } = c;
                let body = crate::private::read_regular(&path.join(&file), 8 << 20)
                    .and_then(|b| String::from_utf8(b).ok());
                let lines: Vec<&str> = body.as_deref().map(|b| b.lines().collect()).unwrap_or_default();
                // The line still in place: current (and say whether its hunk changed around it).
                // The line with its hunk found once elsewhere: it moved, follow it. Else outdated.
                let (now_line, anchor, outdated, hunk_changed) = if body.is_none() {
                    (line, "file gone since the checkpoint", true, true)
                } else if lines.get(line - 1).is_some_and(|l| sha_hex(&[l]) == hash) {
                    let same = ctx_hash(&lines, line - 1) == ctx;
                    (line, "current", false, !same)
                } else {
                    let found: Vec<usize> = (0..lines.len())
                        .filter(|i| sha_hex(&[lines[*i]]) == hash && ctx_hash(&lines, *i) == ctx)
                        .collect();
                    match found.as_slice() {
                        [i] => (*i + 1, "moved: the same hunk now sits at a different line", false, false),
                        _ => (line, "line changed or gone since the checkpoint", true, true),
                    }
                };
                json!({"id": id, "revision": rev, "file": file, "line": now_line, "original_line": line, "hunk": hunk, "text": text,
                    "author": author, "agent": agent, "at_ms": at, "outdated": outdated, "hunk_changed": hunk_changed, "anchor": anchor})
            })
            .collect())
    }

    fn x_review_list(self: &Arc<Self>, p: &Value) -> CallResult {
        let path = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        let cp = req_str(p, "checkpoint")?;
        Self::cp_rev(&path, cp)?;
        Ok(json!({"checkpoint": cp, "comments": self.comments_view(&path, cp)?}))
    }

    fn x_review_send(self: &Arc<Self>, p: &Value) -> CallResult {
        let path = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        let cp = req_str(p, "checkpoint")?;
        let agent = req_str(p, "agent")?;
        Self::cp_rev(&path, cp)?;
        let ids: Option<Vec<u64>> = p["ids"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_u64()).collect());
        let all = self.comments_view(&path, cp)?;
        let (mut send, mut stale) = (vec![], vec![]);
        for c in all.iter().filter(|c| {
            ids.as_ref()
                .is_none_or(|i| i.contains(&c["id"].as_u64().unwrap_or(0)))
        }) {
            if c["outdated"] == true {
                stale.push(c["id"].clone());
            } else {
                send.push(format!(
                    "{}:{}: {}",
                    c["file"].as_str().unwrap_or(""),
                    c["line"],
                    c["text"].as_str().unwrap_or("")
                ));
            }
        }
        if send.is_empty() {
            return Err(err(
                "nothing_to_send",
                format!("no current comments selected; outdated: {stale:?}"),
            ));
        }
        let text = sanitize(
            &format!("Review feedback on checkpoint {cp}: {}", send.join(" | ")),
            4000,
            false,
        );
        let r = self.ext_call(
            "agent.prompt",
            json!({"agent": agent, "text": text, "holder": p["holder"]}),
        )?;
        Ok(json!({"sent": send.len(), "skipped_outdated": stale, "agent": agent, "prompt": r}))
    }

    // ------------------------------------------------------------------ ship

    fn plan_get(&self, id: &str) -> Result<Plan, crate::proto::ErrorBody> {
        self.x_drafts(|i| i.plans.get(id).cloned())
            .ok_or_else(|| err("not_found", format!("no plan {id}")))
    }

    fn optional_run_id(p: &Value) -> Result<Option<String>, crate::proto::ErrorBody> {
        match p.get("run_id") {
            None => Ok(None),
            Some(Value::String(id)) if crate::agents::runs::valid_id(id) => Ok(Some(id.clone())),
            Some(Value::String(_)) => Err(err("invalid_params", "run_id must be a Core run id")),
            Some(_) => Err(err("invalid_params", "run_id must be a string")),
        }
    }

    fn x_ship_preview(self: &Arc<Self>, p: &Value) -> CallResult {
        let run_id = Self::optional_run_id(p)?;
        let path = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        let (dg, head, por) = digest(&path).map_err(ge)?;
        let branch = git_out(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(ge)?;
        let remote_name = p["remote"].as_str().unwrap_or("origin");
        if !word_ok(remote_name) {
            return Err(err("invalid_params", "bad remote name"));
        }
        // The effective *push* destination (`pushurl`/`url.*.pushInsteadOf`), which is where
        // ship.push actually sends: binding or showing the fetch URL would mislead when they differ.
        // A remote may have several push destinations: every one is shown.
        let (push_urls, push_destination_error) =
            match super::dispatch::push_urls(&path, remote_name) {
                Ok(urls) => (urls, None),
                Err(e) if e.code == "not_found" => (Vec::new(), None),
                Err(e) => (Vec::new(), Some(e)),
            };
        let url = super::dispatch::shown_push_urls(&push_urls);
        let mut remote_view = json!({"name": remote_name, "url": url});
        if let Some(e) = &push_destination_error {
            remote_view["error"] = json!(e);
        }
        let numstat = git_out(&path, &["diff", "--numstat", "HEAD"]).unwrap_or_default();
        // Looked at, never run: reads switch the repository's hooks off, so the real list comes from
        // the repository's own files (see gitsafe::inspect).
        let found = crate::gitsafe::inspect(&path);
        let hooks_cfg = crate::gitsafe::local_value(&path, "core.hooksPath");
        let hooks: Vec<&str> = ["pre-commit", "commit-msg", "pre-push"]
            .into_iter()
            .filter(|h| found.hooks.iter().any(|f| f == h))
            .collect();
        let trust = crate::security::gittrust::state_of(self, &path);
        let detached = branch == "HEAD";
        let protected = PROTECTED.contains(&branch.as_str());
        let blocked = if detached {
            Some("detached HEAD: create a branch first")
        } else if protected {
            Some("protected branch: commit locally if needed, but push and PR are refused")
        } else {
            None
        };
        let id = self.x_drafts(|i| {
            i.next_plan += 1;
            let id = format!("p{}", i.next_plan);
            i.plans.insert(
                id.clone(),
                Plan {
                    path: path.clone(),
                    branch: branch.clone(),
                    head: head.clone(),
                    remote: url.as_ref().map(|_| remote_name.to_string()),
                    push_urls,
                    push_destination_error,
                    digest: dg.clone(),
                    committed: None,
                    pushed: None,
                    run_id: run_id.clone(),
                },
            );
            // Bounded: the oldest plans go (a plan is a few strings; ids rise with time).
            while i.plans.len() > MAX_PLANS {
                let oldest = i
                    .plans
                    .keys()
                    .min_by_key(|k| k.trim_start_matches('p').parse::<u64>().unwrap_or(0))
                    .cloned();
                match oldest {
                    Some(k) => i.plans.remove(&k),
                    None => break,
                };
            }
            id
        });
        Ok(
            json!({"plan": id, "source": "observed", "branch": branch, "head": head,
            "remote": remote_view,
            "changes": {"status": por.lines().take(200).collect::<Vec<_>>(), "numstat_tracked": numstat.lines().take(200).collect::<Vec<_>>()},
            "hooks": {"will_run": hooks, "hooks_path": hooks_cfg, "defined": found.hooks, "program_config": found.config,
                "trust": trust, "note": "repo hooks run on commit and push; they are never skipped, so a repository that defines code must be trusted first (git.trust)"},
            "blocked": blocked,
            "steps": {"commit": {"confirm": dg, "action": "git add -A; git commit"}, "push": {"confirm": "<commit sha after the commit step>", "action": format!("git push {remote_name} HEAD:refs/heads/{branch} (no force)")},
                "pr": {"confirm": "<pushed commit sha>", "action": "gh pr create (no auto-merge)"}}}),
        )
    }

    fn x_ship_commit(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "plan")?;
        let confirm = req_str(p, "confirm")?;
        let msg = sanitize(req_str(p, "message")?, 2000, true);
        if msg.trim().is_empty() {
            return Err(err("invalid_params", "empty message"));
        }
        let Plan {
            path,
            digest: dg,
            run_id,
            ..
        } = self.plan_get(id)?;
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        if confirm != dg {
            return Err(err(
                "confirmation_mismatch",
                "confirm must equal the digest shown by ship.preview",
            ));
        }
        let (now, prev, por) = digest(&path).map_err(ge)?;
        if now != dg {
            return Err(err(
                "stale_plan",
                "the tree or HEAD changed since the preview; preview again",
            ));
        }
        if por.trim().is_empty() {
            return Err(err("nothing_to_commit", "no changes"));
        }
        // Hooks and filters of this repository run here, so it must be one the user trusts.
        crate::security::gittrust::require_publishable(self, &path)?;
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        super::git_out_publish(&path, &["add", "-A"]).map_err(ge)?;
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        let committed = super::git_out_publish(&path, &["commit", "-q", "-m", &msg]);
        // From here the commit may exist, and then nothing is reported as a failure: a step that
        // runs after it (a slow hook, reading the tree again) must not read as "not committed".
        let head = git_out(&path, &["rev-parse", "HEAD"]).ok();
        if let Err(e) = committed {
            let made = head.as_ref().is_some_and(|h| *h != prev)
                && git_out(&path, &["rev-parse", "HEAD^"]).is_ok_and(|p| p == prev);
            if !made {
                return Err(err("commit_failed", sanitize(&e, 2000, true)));
            }
        }
        let Some(head) = head else {
            return Ok(
                json!({"plan": id, "commit": null, "previous": prev, "source": "observed",
                "next": "committed, but the new commit could not be read: check git log and preview again"}),
            );
        };
        // Without a new digest the plan cannot commit again; it can still push this commit.
        let ndg = digest(&path).map_or_else(|_| "unknown".to_string(), |d| d.0);
        self.x_drafts(|i| {
            if let Some(pl) = i.plans.get_mut(id) {
                pl.head = head.clone();
                pl.digest = ndg;
                pl.committed = Some(head.clone());
            }
        });
        self.emit("ship.committed", json!({"plan": id, "commit": head}));
        if let Some(run_id) = &run_id {
            self.record_run_artifact(
                run_id,
                &path,
                "ship_commit",
                json!({"plan":id,"commit":head}),
            );
        }
        Ok(
            json!({"plan": id, "commit": head, "previous": prev, "source": "observed", "next": "ship.push with confirm = this commit"}),
        )
    }

    fn x_ship_push(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "plan")?;
        let confirm = req_str(p, "confirm")?;
        let Plan {
            path,
            run_id,
            branch,
            head,
            remote,
            push_urls,
            push_destination_error,
            ..
        } = self.plan_get(id)?;
        if let Some(error) = push_destination_error {
            return Err(error);
        }
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        let remote = remote.ok_or_else(|| err("no_remote", "the plan has no remote"))?;
        if branch == "HEAD" || PROTECTED.contains(&branch.as_str()) {
            return Err(err(
                "protected",
                "push is refused for detached HEAD and protected branches",
            ));
        }
        let cur = git_out(&path, &["rev-parse", "HEAD"]).map_err(ge)?;
        if cur != head || confirm != head {
            return Err(err(
                "stale_plan",
                "confirm must equal the exact commit to push, and HEAD must still be it",
            ));
        }
        crate::security::gittrust::require_publishable(self, &path)?;
        // A required-checks gate (gate.require) must hold for this exact revision and diff.
        if let Some(g) = crate::agents::attrib::status(self, &path.display().to_string())?
            && g["ready"] != true
        {
            return Err(err(
                "gate_not_satisfied",
                "required checks are not satisfied for this exact state (gate.status)",
            ));
        }
        if let Some(runs) = crate::gitsafe::local_remote_runs_code(&path, &remote) {
            return Err(err(
                "untrusted_repository",
                format!(
                    "a push to this local destination is refused (it defines code a push would run there, or git cannot resolve it to a plain repository): {runs:?}"
                ),
            ));
        }
        if let Some(run_id) = &run_id {
            self.validate_run_checkout(run_id, &path)?;
        }
        if !super::dispatch::push_urls(&path, &remote).is_ok_and(|urls| urls == push_urls) {
            return Err(err(
                "stale_plan",
                "the remote's push destinations changed since the preview; preview again",
            ));
        }
        let timeout = crate::childenv::NETWORK_TIMEOUT;
        let deadline = Instant::now() + timeout;
        let out = crate::childenv::run_output(
            push_command(&path, &remote, &branch, &head),
            timeout,
            1 << 20,
        )
        .map_err(|e| err("git_failed", e.to_string()))?;
        let multi = push_urls.len() > 1;
        let readback_deadline = if multi || out.success() {
            deadline
        } else {
            Instant::now()
        };
        let observed = super::dispatch::observed_push(
            &path.to_string_lossy(),
            &push_urls,
            &branch,
            &head,
            readback_deadline,
        );
        if out.timed_out {
            let mut e = crate::childenv::timeout_error("git push", timeout);
            if multi {
                e.message = format!("{}. {}", e.message, observed.recovery(&branch));
            }
            return Err(e);
        }
        if !out.success() {
            let mut message = sanitize(&String::from_utf8_lossy(&out.stderr), 2000, true);
            if multi {
                message = format!("{message}. {}", observed.recovery(&branch));
            }
            return Err(err("push_failed", message));
        }
        let remote_sha = observed.first_head();
        let ok = observed.verified();
        if !out.complete && !ok {
            return Err(err(
                "outcome_uncertain",
                format!(
                    "git push output was incomplete. {}",
                    observed.recovery(&branch)
                ),
            ));
        }
        if ok {
            self.x_drafts(|i| {
                if let Some(pl) = i.plans.get_mut(id) {
                    pl.pushed = Some(head.clone());
                }
            });
            if let Some(run_id) = &run_id {
                self.record_run_artifact(
                    run_id,
                    &path,
                    "ship_push",
                    json!({"plan":id,"commit":head,"verified":true}),
                );
            }
        }
        self.emit(
            "ship.pushed",
            json!({"plan": id, "commit": head, "verified": ok}),
        );
        let mut reply = json!({"plan": id, "pushed": head, "remote": remote, "branch": branch,
            "remote_sha": remote_sha, "verified": ok, "source": "observed",
            "remote_observed": observed.view("git ls-remote after the push")});
        if !ok {
            reply["recovery"] = json!(observed.recovery(&branch));
        }
        Ok(reply)
    }

    fn x_ship_pr(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "plan")?;
        let confirm = req_str(p, "confirm")?;
        let title = sanitize(req_str(p, "title")?, 200, false);
        let body = sanitize(p["body"].as_str().unwrap_or(""), 8000, true);
        let Plan {
            path,
            branch,
            head,
            pushed,
            ..
        } = self.plan_get(id)?;
        if pushed.as_deref() != Some(head.as_str()) {
            return Err(err(
                "not_pushed",
                "push this exact commit first (ship.push)",
            ));
        }
        if confirm != head {
            return Err(err(
                "confirmation_mismatch",
                "confirm must equal the pushed commit",
            ));
        }
        let cur = git_out(&path, &["rev-parse", "HEAD"]).map_err(ge)?;
        if cur != head {
            return Err(err("stale_plan", "HEAD moved since the push"));
        }
        // A required-checks gate (gate.require) must hold for this exact revision and diff.
        if let Some(g) = crate::agents::attrib::status(self, &path.display().to_string())?
            && g["ready"] != true
        {
            return Err(err(
                "gate_not_satisfied",
                "required checks are not satisfied for this exact state (gate.status)",
            ));
        }
        let cmd = json!([
            "gh", "pr", "create", "--head", branch, "--title", title, "--body", "<body>"
        ]);
        if p["dry_run"].as_bool().unwrap_or(false) {
            return Ok(json!({"plan": id, "dry_run": true, "command": cmd}));
        }
        // The same trust check as the push: the repository's config decides which host `gh`
        // talks to (HNC-04).
        crate::security::gittrust::require_publishable(self, &path)?;
        let Some(gh_path) = crate::platform::find_on_path("gh") else {
            return Err(err(
                "gh_unavailable",
                "gh is not on PATH; open the PR manually",
            ));
        };
        // An absolute program, resolved once, and no Seyal credential in its environment.
        let mut gh = crate::childenv::command(gh_path);
        crate::childenv::clean(&mut gh);
        gh.current_dir(&path).args([
            "pr", "create", "--head", &branch, "--title", &title, "--body", &body,
        ]);
        let out = crate::childenv::run_output(gh, crate::childenv::NETWORK_TIMEOUT, 1 << 20)
            .map_err(|e| err("pr_failed", e.to_string()))?;
        if out.timed_out {
            return Err(crate::childenv::timeout_error(
                "gh pr create",
                crate::childenv::NETWORK_TIMEOUT,
            ));
        }
        if out.success() && !out.complete {
            return Err(err(
                "outcome_uncertain",
                "gh pr create exited successfully but its output was incomplete; check for the PR before retrying",
            ));
        }
        if !out.success() {
            return Err(err(
                "pr_failed",
                sanitize(&String::from_utf8_lossy(&out.stderr), 2000, true),
            ));
        }
        Ok(
            json!({"plan": id, "pr": String::from_utf8_lossy(&out.stdout).trim(), "merged": false, "note": "a merge is a separate authorization and is never automatic"}),
        )
    }

    /// Observes whether `branch` could merge into the checkout at `repo`; changes nothing.
    fn merge_facts(
        repo: &std::path::Path,
        branch: &str,
        base: Option<&str>,
    ) -> Result<MergeFacts, crate::proto::ErrorBody> {
        if !word_ok(branch) {
            return Err(err("invalid_params", "bad branch"));
        }
        let por = git_out(repo, &["status", "--porcelain"]).map_err(ge)?;
        if !por.trim().is_empty() {
            return Err(err(
                "dirty_base",
                "the base checkout has uncommitted changes; refusing",
            ));
        }
        let cur = git_out(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(ge)?;
        if let Some(b) = base
            && b != cur
        {
            return Err(err(
                "base_mismatch",
                format!("base checkout is on {cur}, expected {b}"),
            ));
        }
        let branch_head = git_out(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{branch}^{{commit}}"),
            ],
        )
        .map_err(|_| err("not_found", format!("no branch {branch}")))?;
        let base_head = git_out(repo, &["rev-parse", "HEAD"]).map_err(ge)?;
        let local = |args: &[&str]| {
            let mut c = crate::gitsafe::command(repo, crate::gitsafe::Profile::Read);
            c.args(args);
            crate::childenv::run_output(
                c,
                crate::childenv::LOCAL_TIMEOUT,
                crate::childenv::OUTPUT_CAP,
            )
        };
        let ff_result = local(&["merge-base", "--is-ancestor", "HEAD", &branch_head])
            .map_err(|e| err("git_failed", e.to_string()))?;
        if !ff_result.complete {
            return Err(err(
                "git_failed",
                "git merge-base output was incomplete; refusing to infer ancestry",
            ));
        }
        let ff = match ff_result.code {
            Some(0) => true,
            Some(1) => false,
            _ => return Err(err("git_failed", "git merge-base failed")),
        };
        let o = local(&[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "HEAD",
            &branch_head,
        ])
        .map_err(|e| err("git_failed", e.to_string()))?;
        if o.timed_out {
            return Err(crate::childenv::timeout_error(
                "git merge-tree",
                crate::childenv::LOCAL_TIMEOUT,
            ));
        }
        if !o.complete {
            return Err(err(
                "git_failed",
                "git merge-tree output was incomplete; refusing to infer conflicts",
            ));
        }
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        let clean = o.success();
        if !clean && o.code != Some(1) {
            return Err(err(
                "git_failed",
                sanitize(&String::from_utf8_lossy(&o.stderr), 1000, true),
            ));
        }
        let conflicts = text
            .lines()
            .skip(1)
            .take_while(|l| !l.is_empty())
            .map(String::from)
            .collect();
        Ok(MergeFacts {
            merged: text.lines().next().unwrap_or_default().to_string(),
            cur,
            base_head,
            branch_head,
            ff,
            clean,
            conflicts,
        })
    }

    /// Report only: nothing is merged, checked out or modified.
    fn x_merge_check(self: &Arc<Self>, p: &Value) -> CallResult {
        let repo = self.authorize_repo(&PathBuf::from(req_str(p, "repo")?))?;
        let branch = req_str(p, "branch")?;
        let f = Self::merge_facts(&repo, branch, p["base"].as_str())?;
        let recovery = if f.clean {
            vec!["no conflicts: a merge would apply cleanly".to_string()]
        } else {
            vec![
                format!("conflicting files: {}", f.conflicts.join(", ")),
                format!(
                    "resolve in the branch's own worktree: git rebase {} (or merge it into {branch}), fix conflicts, then re-run this check",
                    f.cur
                ),
                "if a merge was started by hand: git merge --abort restores the base checkout"
                    .to_string(),
            ]
        };
        Ok(
            json!({"base": f.cur, "branch": branch, "clean": f.clean, "fast_forward": f.ff, "conflicts": f.conflicts,
            "confirm": f.confirm(), "base_head": f.base_head, "branch_head": f.branch_head,
            "recovery": recovery, "modified_anything": false, "source": "observed",
            "note": "report only; ship.merge applies it with its own approval and the confirm digest from here"}),
        )
    }

    /// Merges a branch into the base checkout. A separate, approval-scoped action: it needs the
    /// digest of the exact two commits `ship.merge_check` showed, never pushes, never skips hooks,
    /// and leaves the base exactly as it was when anything goes wrong.
    fn x_merge(self: &Arc<Self>, p: &Value) -> CallResult {
        let repo = self.authorize_repo(&PathBuf::from(req_str(p, "repo")?))?;
        let branch = req_str(p, "branch")?;
        let strategy = p["strategy"].as_str().unwrap_or("ff");
        if !matches!(strategy, "ff" | "squash" | "merge") {
            return Err(err("invalid_params", "strategy is ff, squash or merge"));
        }
        let message = sanitize(p["message"].as_str().unwrap_or(""), 2000, true);
        if strategy != "ff" && message.trim().is_empty() {
            return Err(err("invalid_params", "squash and merge need a message"));
        }
        let f = Self::merge_facts(&repo, branch, p["base"].as_str())?;
        if req_str(p, "confirm")? != f.confirm() {
            return Err(err(
                "stale_plan",
                "confirm must equal the digest from ship.merge_check for these exact commits",
            ));
        }
        if let Some(g) = crate::agents::attrib::status(self, &repo.display().to_string())?
            && g["ready"] != true
        {
            return Err(err(
                "gate_not_satisfied",
                "required checks are not satisfied for this exact state (gate.status)",
            ));
        }
        if !f.clean {
            return Err(err(
                "conflicts",
                format!(
                    "conflicts in {}; nothing was changed",
                    f.conflicts.join(", ")
                ),
            ));
        }
        if strategy == "ff" && !f.ff {
            return Err(err(
                "not_fast_forward",
                "the base has commits the branch lacks; nothing was changed",
            ));
        }
        let sha = f.branch_head.clone();
        // The repository's own hooks run here as they do for ship.commit and ship.push, so a
        // repository that defines any must be trusted first. Recovery makes no commit.
        crate::security::gittrust::require_publishable(self, &repo)?;
        let run = |args: &[&str]| super::git_out_publish(&repo, args);
        let result = match strategy {
            "ff" => run(&["merge", "--ff-only", "--end-of-options", &sha]),
            "merge" => run(&["merge", "--no-ff", "-m", &message, "--end-of-options", &sha]),
            _ => run(&["merge", "--squash", "--end-of-options", &sha])
                .and_then(|_| run(&["commit", "-q", "-m", &message])),
        };
        if let Err(e) = result {
            // Restore the pre-merge state without touching anything else in the checkout. A
            // started ff/no-ff merge has a MERGE_HEAD and is aborted, which keeps working-tree
            // edits not involved in the merge. A squash stages its result into the index AND
            // working tree with no MERGE_HEAD to abort: only what it wrote there is taken back.
            let left = if strategy != "squash"
                && super::git_out_publish(&repo, &[&UNDO[..], &["merge", "--abort"]].concat())
                    .is_ok()
            {
                Ok(vec![])
            } else {
                undo_merge(&repo, &f.base_head, &f.merged, &sha)
            };
            let tail = match left {
                Ok(l) if l.is_empty() => format!("base restored to {}", f.base_head),
                Ok(l) => format!(
                    "base is still {}, but these paths differ from it and were left as they are: {} -- check `git status` in the base checkout",
                    f.base_head,
                    sanitize(&l.join(", "), 500, true)
                ),
                Err(why) => format!(
                    "base is still {}, but automatic cleanup failed ({}) -- check `git status` in the base checkout",
                    f.base_head,
                    sanitize(&why, 300, true)
                ),
            };
            return Err(err(
                "merge_failed",
                format!("{}; {tail}", sanitize(&e, 1000, true)),
            ));
        }
        let head = git_out(&repo, &["rev-parse", "HEAD"]).map_err(ge)?;
        self.emit(
            "ship.merged",
            json!({"branch": branch, "head": head, "strategy": strategy}),
        );
        Ok(
            json!({"merged": true, "strategy": strategy, "branch": branch, "previous": f.base_head, "head": head,
            "pushed": false, "branch_kept": true, "source": "observed",
            "note": "nothing was pushed and the branch was not deleted"}),
        )
    }
}

fn push_command(repo: &Path, remote: &str, branch: &str, approved: &str) -> Command {
    let mut push = crate::gitsafe::command(repo, crate::gitsafe::Profile::Publish);
    push.args([
        "push",
        "--recurse-submodules=no",
        remote,
        &format!("{approved}:refs/heads/{branch}"),
    ]);
    push
}

/// For the steps that undo a merge, in a repository that may publish: its filters apply, as they
/// did when the merge wrote the files, but none of its hooks run.
const UNDO: [&str; 3] = ["-c", "core.hooksPath=/dev/null", "--literal-pathspecs"];

/// Takes back what a failed merge of `sha` wrote into the checkout at `repo`: every path the
/// merge result `merged` changes whose index entry and file are still exactly what the merge
/// wrote goes back to `base`. Returns the other paths of the merge that differ from `base` (edited
/// before the merge could write them, or since), which stay as they are.
fn undo_merge(
    repo: &std::path::Path,
    base: &str,
    merged: &str,
    sha: &str,
) -> Result<Vec<String>, String> {
    let top = repo_top(repo).map_err(|e| e.message)?;
    let run_raw = |args: &[&OsStr]| {
        super::git_out_publish_bytes(&top, &[&UNDO.map(OsStr::new)[..], args].concat())
            .map_err(|e| e.message)
    };
    let run = |args: &[&str]| run_raw(&args.iter().map(OsStr::new).collect::<Vec<_>>());
    if run(&["rev-parse", "HEAD"])?.strip_suffix(b"\n") != Some(base.as_bytes()) {
        return Err("HEAD moved while the merge ran; nothing was changed".into());
    }
    let names = |args: &[&str]| -> Result<BTreeSet<PathBuf>, String> {
        let out = run(args)?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect())
    };
    let diff = |args: &[&str]| {
        let flags = [
            "-z",
            "--name-only",
            "--no-renames",
            "--ignore-submodules=dirty",
        ];
        names(&[&args[..1], &flags[..], &args[1..]].concat())
    };
    run(&["update-index", "-q", "--refresh"])?;
    let touched = diff(&["diff-tree", "-r", base, merged])?;
    let staged = diff(&["diff-index", "--cached", base])?;
    let unlike = diff(&["diff-index", "--cached", merged])?;
    let edited = diff(&["diff-files"])?;
    let added = diff(&["diff-tree", "-r", "--diff-filter=A", base, merged])?;
    let deleted = diff(&["diff-tree", "-r", "--diff-filter=D", base, merged])?;
    let there = |p: &Path| top.join(p).symlink_metadata().ok();
    let (mut unstage, mut remove, mut restore, mut left) = (vec![], vec![], vec![], vec![]);
    for p in &touched {
        let p = p.as_path();
        if !staged.contains(p) {
            // Never written by the merge, or already back.
            if edited.contains(p) {
                left.push(p.to_string_lossy().into_owned());
            }
        } else if unlike.contains(p) {
            left.push(p.to_string_lossy().into_owned());
        } else {
            unstage.push(p);
            if edited.contains(p) || (deleted.contains(p) && there(p).is_some()) {
                left.push(p.to_string_lossy().into_owned());
            } else if added.contains(p) {
                remove.push(p);
            } else {
                restore.push(p);
            }
        }
    }
    let apply_paths = |prefix: [&str; 4], paths: &[&Path]| -> Result<(), String> {
        for chunk in paths.chunks(500) {
            let mut args = prefix.map(OsStr::new).to_vec();
            args.extend(chunk.iter().map(|path| path.as_os_str()));
            run_raw(&args)?;
        }
        Ok(())
    };
    apply_paths(["reset", "-q", base, "--"], &unstage)?;
    // Removals first: a folder the merge added may stand where `base` has a file.
    for p in remove {
        let path = top.join(p);
        std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", p.display()))?;
        for dir in path.ancestors().skip(1).take_while(|d| *d != top) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    // A folder now where the file goes, or a file or link where its folder goes, holds something
    // the merge did not write.
    let (clear, blocked): (Vec<&Path>, Vec<&Path>) = restore.into_iter().partition(|p| {
        !there(p).is_some_and(|m| m.is_dir())
            && p.ancestors()
                .skip(1)
                .filter(|a| !a.as_os_str().is_empty())
                .all(|a| top.join(a).symlink_metadata().map_or(true, |m| m.is_dir()))
    });
    left.extend(
        blocked
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned()),
    );
    apply_paths(["checkout", "-q", base, "--"], &clear)?;
    // The merge's own leftover state, so that nothing later picks up its message.
    if run(&["rev-parse", "-q", "--verify", "MERGE_HEAD"])
        .is_ok_and(|m| m.strip_suffix(b"\n") == Some(sha.as_bytes()))
    {
        run(&["merge", "--quit"])?;
    }
    for name in ["SQUASH_MSG", "MERGE_MSG"] {
        let file = top.join(git_path(&run(&["rev-parse", "--git-path", name])?));
        let _ = std::fs::remove_file(file);
    }
    Ok(left)
}

struct MergeFacts {
    /// The tree a clean merge of the two commits produces.
    merged: String,
    cur: String,
    base_head: String,
    branch_head: String,
    ff: bool,
    clean: bool,
    conflicts: Vec<String>,
}

impl MergeFacts {
    fn confirm(&self) -> String {
        sha_hex(&["merge", &self.base_head, &self.branch_head])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn push_command_uses_the_approved_commit_even_after_head_moves() {
        let root = crate::test_support::unique_dir("ship-pin");
        let repo = root.join("checkout");
        let remote = root.join("bare");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&remote).unwrap();
        let git = |args: &[&str]| crate::vcs::git(&repo, args, None).unwrap();
        git(&["init", "-q", "--template=", "-b", "main"]);
        git(&["commit", "-qm", "approved", "--allow-empty"]);
        let approved = git(&["rev-parse", "HEAD"]);
        crate::vcs::git(&remote, &["init", "-q", "--template=", "--bare"], None).unwrap();
        let command = push_command(&repo, remote.to_str().unwrap(), "feature", &approved);

        git(&["commit", "-qm", "later", "--allow-empty"]);
        assert_ne!(git(&["rev-parse", "HEAD"]), approved);
        let output =
            crate::childenv::run_output(command, std::time::Duration::from_secs(10), 8192).unwrap();
        assert!(
            output.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let pushed = crate::vcs::git(&remote, &["rev-parse", "refs/heads/feature"], None).unwrap();
        assert_eq!(pushed, approved);
        let _ = crate::test_support::remove_own(&root);
    }

    #[test]
    fn hashing_does_not_read_past_the_measured_size() {
        use sha2::Digest;
        let mut input = io::Cursor::new(b"expected then new bytes");
        let mut digest = sha2::Sha256::new();
        let mut budget = 9;
        hash_content(&mut digest, &mut input, 8, &mut budget).unwrap();
        assert_eq!(input.position(), 8);
        assert_eq!(budget, 1);
        assert_eq!(digest.finalize(), sha2::Sha256::digest(b"expected"));
    }

    /// Undoing a failed squash takes back what the merge wrote and nothing else: work done in the
    /// base checkout while it ran stays.
    #[test]
    fn undoing_a_merge_keeps_what_else_changed_in_the_checkout() {
        // A checkout name can end with whitespace, as can a file added by the merge.
        let parent = crate::test_support::unique_dir("undo-merge");
        let d = parent.join("checkout ");
        fs::create_dir_all(&d).unwrap();
        #[cfg(target_os = "linux")]
        let non_utf8 = d.join(OsStr::from_bytes(b"raw-\xff.txt"));
        let git = |args: &[&str]| {
            crate::vcs::git(&d, args, None).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
        };
        git(&["init", "-q", "--template=", "-b", "main"]);
        for (f, text) in [
            ("f", "base"),
            ("shared", "base"),
            ("gone", "gone"),
            ("other", "o"),
        ] {
            fs::write(d.join(f), text).unwrap();
        }
        #[cfg(target_os = "linux")]
        fs::write(&non_utf8, "base raw").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        git(&["checkout", "-q", "-b", "feature"]);
        fs::write(d.join("f"), "more").unwrap();
        fs::write(d.join("shared"), "from the branch").unwrap();
        fs::remove_file(d.join("gone")).unwrap();
        fs::create_dir(d.join("new")).unwrap();
        fs::write(d.join("new/g "), "g").unwrap();
        #[cfg(target_os = "linux")]
        fs::write(&non_utf8, "changed raw").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "feature"]);
        let sha = git(&["rev-parse", "HEAD"]);
        let merged = git(&["rev-parse", "HEAD^{tree}"]);
        git(&["checkout", "-q", "main"]);
        git(&["merge", "-q", "--squash", &sha]);
        for (f, text) in [("other", "edited"), ("mine", "kept"), ("shared", "on top")] {
            fs::write(d.join(f), text).unwrap();
        }
        let left = undo_merge(&d, &base, &merged, &sha).unwrap();
        assert_eq!(left, ["shared"]);
        let read = |f: &str| fs::read_to_string(d.join(f)).ok();
        for (f, text) in [
            ("other", "edited"),
            ("mine", "kept"),
            ("shared", "on top"),
            ("f", "base"),
            ("gone", "gone"),
        ] {
            assert_eq!(read(f).as_deref(), Some(text), "{f}");
        }
        assert!(!d.join("new").exists());
        #[cfg(target_os = "linux")]
        assert_eq!(fs::read_to_string(&non_utf8).unwrap(), "base raw");
        assert_eq!(git(&["diff", "--cached", "--name-only"]), "");
        let _ = crate::test_support::remove_own(&parent);
    }
}
