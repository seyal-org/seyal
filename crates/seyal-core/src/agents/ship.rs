//! Review line comments and shipping (AGT-047, AGT-050, AGT-051).
//!
//! Comments are anchored to one checkpoint revision and the hash of the line they were written
//! on; when the file changes under them they report `outdated`. Shipping is three separately
//! confirmed steps (commit, push, PR), each bound to the exact digest or commit shown in the
//! preview. No force, no merge, no hook bypass.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use serde_json::{Value, json};

use super::{git_out, now_ms, req_str, sanitize, sha_hex};
use crate::runtime::{CallResult, Runtime, err};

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
    pub digest: String,
    pub committed: Option<String>,
    pub pushed: Option<String>,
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

fn digest(path: &std::path::Path) -> Result<(String, String, String), String> {
    let por = git_out(path, &["status", "--porcelain"])?;
    // The plan digest covers file *contents*, not only which paths show as changed: an edit to an
    // already-modified file after the preview leaves `status --porcelain` identical, so a digest of
    // only HEAD and the porcelain would commit it unseen. `gitsafe::tree_state` fingerprints HEAD
    // plus the working-tree and untracked content, the way `publish.commit` binds its confirmation.
    let (head, dg) =
        crate::gitsafe::tree_state(&path.display().to_string()).map_err(|e| e.message)?;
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
                &format!("refs/seyal/cp/{cp}^{{commit}}"),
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

    fn x_ship_preview(self: &Arc<Self>, p: &Value) -> CallResult {
        let path = self.authorize_repo(&PathBuf::from(req_str(p, "path")?))?;
        let (dg, head, por) = digest(&path).map_err(ge)?;
        let branch = git_out(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(ge)?;
        let remote_name = p["remote"].as_str().unwrap_or("origin");
        if !word_ok(remote_name) {
            return Err(err("invalid_params", "bad remote name"));
        }
        // The effective *push* destination (`pushurl`/`url.*.pushInsteadOf`), which is where
        // ship.push actually sends: binding or showing the fetch URL would mislead when they differ.
        let url = git_out(&path, &["remote", "get-url", "--push", remote_name])
            .ok()
            .map(|u| crate::redact::strip_url_userinfo(&u));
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
                    digest: dg.clone(),
                    committed: None,
                    pushed: None,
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
            "remote": {"name": remote_name, "url": url},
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
            path, digest: dg, ..
        } = self.plan_get(id)?;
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
        super::git_out_publish(&path, &["add", "-A"]).map_err(ge)?;
        super::git_out_publish(&path, &["commit", "-q", "-m", &msg])
            .map_err(|e| err("commit_failed", sanitize(&e, 2000, true)))?;
        let (ndg, head, _) = digest(&path).map_err(ge)?;
        self.x_drafts(|i| {
            if let Some(pl) = i.plans.get_mut(id) {
                pl.head = head.clone();
                pl.digest = ndg;
                pl.committed = Some(head.clone());
            }
        });
        self.emit("ship.committed", json!({"plan": id, "commit": head}));
        Ok(
            json!({"plan": id, "commit": head, "previous": prev, "source": "observed", "next": "ship.push with confirm = this commit"}),
        )
    }

    fn remote_sha(path: &std::path::Path, remote: &str, branch: &str) -> Option<String> {
        git_out(
            path,
            &["ls-remote", remote, &format!("refs/heads/{branch}")],
        )
        .ok()
        .and_then(|o| o.split_whitespace().next().map(String::from))
    }

    fn x_ship_push(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "plan")?;
        let confirm = req_str(p, "confirm")?;
        let Plan {
            path,
            branch,
            head,
            remote,
            ..
        } = self.plan_get(id)?;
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
        let mut push = crate::gitsafe::command(&path, crate::gitsafe::Profile::Publish);
        push.args([
            "push",
            "--recurse-submodules=no",
            &remote,
            &format!("HEAD:refs/heads/{branch}"),
        ]);
        let out = crate::childenv::run_output(push, crate::childenv::NETWORK_TIMEOUT, 1 << 20)
            .map_err(|e| err("git_failed", e.to_string()))?;
        if out.timed_out {
            return Err(crate::childenv::timeout_error(
                "git push",
                crate::childenv::NETWORK_TIMEOUT,
            ));
        }
        if !out.success() {
            return Err(err(
                "push_failed",
                sanitize(&String::from_utf8_lossy(&out.stderr), 2000, true),
            ));
        }
        let remote_sha = Self::remote_sha(&path, &remote, &branch);
        let ok = remote_sha.as_deref() == Some(head.as_str());
        if !out.complete && !ok {
            return Err(err(
                "outcome_uncertain",
                "git push exited successfully but its output and remote verification were incomplete; check the remote before retrying",
            ));
        }
        if ok {
            self.x_drafts(|i| {
                if let Some(pl) = i.plans.get_mut(id) {
                    pl.pushed = Some(head.clone());
                }
            });
        }
        self.emit(
            "ship.pushed",
            json!({"plan": id, "commit": head, "verified": ok}),
        );
        Ok(
            json!({"plan": id, "pushed": head, "remote": remote, "branch": branch, "remote_sha": remote_sha, "verified": ok, "source": "observed"}),
        )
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
        // The merge runs the repository's own hooks (pre-merge-commit, commit-msg): the contract
        // says they are never skipped, so it uses the publish profile and the repository must be
        // trusted first, exactly as ship.commit and ship.push do. Recovery steps run with the read
        // profile (they type no commit, so no hook).
        crate::security::gittrust::require_publishable(self, &repo)?;
        let publish = |args: &[&str]| super::git_out_publish(&repo, args);
        let recover = |args: &[&str]| git_out(&repo, args);
        let result = match strategy {
            "ff" => publish(&["merge", "--ff-only", "--end-of-options", &sha]),
            "merge" => publish(&["merge", "--no-ff", "-m", &message, "--end-of-options", &sha]),
            _ => publish(&["merge", "--squash", "--end-of-options", &sha])
                .and_then(|_| publish(&["commit", "-q", "-m", &message])),
        };
        if let Err(e) = result {
            // Restore the pre-merge state. A started ff/no-ff merge has a MERGE_HEAD and is
            // aborted, which keeps working-tree edits not involved in the merge. A squash stages
            // its result into the index AND working tree with no MERGE_HEAD to abort; that content
            // was never committed, so a mixed reset would leave it behind dirty for a later
            // ship.preview/commit to pick up -- restore index and working tree to base_head.
            let restored = if recover(&["merge", "--abort"]).is_ok() {
                true
            } else {
                recover(&["reset", "--hard", "-q", &f.base_head]).is_ok()
            };
            let tail = if restored {
                "and the base checkout was restored to it"
            } else {
                "but automatic cleanup failed -- check `git status` in the base checkout"
            };
            return Err(err(
                "merge_failed",
                format!(
                    "{}; the base checkout's HEAD is unchanged at {} {tail}",
                    sanitize(&e, 1000, true),
                    f.base_head
                ),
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

struct MergeFacts {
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
