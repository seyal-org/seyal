//! `work.*`, `receipt.*`, `artifact.*`, `attachment.*`, `task.*`, `verify.*` and `inbox.*`
//! actions over `work::Store`. Mutations persist and publish an event after the store lock is
//! released; verification runs through the existing job runner.

use std::{path::Path, sync::Arc};

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    platform::now_ms,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
    work::{self, Item, Outcome, Stage, Store, Verification, VerifyConfig, WorkErr},
};

pub(crate) fn handles(m: &str) -> bool {
    [
        "work.",
        "receipt.",
        "artifact.",
        "attachment.",
        "task.",
        "verify.",
        "inbox.",
    ]
    .iter()
    .any(|p| m.starts_with(p))
        // `review.comment/list/send` belong to the agent review-comment family.
        || matches!(m, "review.decide" | "review.link" | "review.summary")
}

pub(crate) fn we(e: WorkErr) -> ErrorBody {
    err(e.code, e.msg)
}

const DEFAULT_VERIFY_TIMEOUT_MS: u64 = 5 * 60 * 1000;
const MAX_VERIFY_TIMEOUT_MS: u64 = 60 * 60 * 1000;
const OUTPUT_TAIL: usize = 4096;
const PREVIEW_BYTES: usize = 4096;
/// Raw bytes of an attachment one `attachment.get` download returns (1.4 MiB as base64).
const DOWNLOAD_CHUNK: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Id {
    id: String,
}
#[derive(Deserialize)]
struct Key {
    key: String,
}
#[derive(Deserialize)]
struct WorkCreate {
    objective: String,
    owner: String,
}
#[derive(Deserialize)]
struct WorkLink {
    id: String,
    kind: String,
    #[serde(rename = "ref")]
    target: String,
}
#[derive(Deserialize)]
struct WorkClose {
    id: String,
    outcome: Option<String>,
}
/// `offset?` / `limit?` and nothing else.
#[derive(Deserialize, Default)]
struct PageOnly {
    #[serde(flatten)]
    page: crate::paging::Page,
}
#[derive(Deserialize)]
struct List {
    status: Option<String>,
    work: Option<String>,
    stage: Option<String>,
    #[serde(flatten)]
    page: crate::paging::Page,
}
#[derive(Deserialize)]
pub(crate) struct HostRef {
    pub(crate) host_id: String,
    pub(crate) forward_id: Option<String>,
}
#[derive(Deserialize)]
struct RStart {
    actor: String,
    target: String,
    #[serde(default)]
    inputs: Value,
    work: Option<String>,
    #[serde(default)]
    queued: bool,
    host: Option<String>,
    #[serde(default)]
    mutation: bool,
    retry_of: Option<String>,
}
#[derive(Deserialize)]
struct WorkDecide {
    id: String,
    actor: String,
    decision: String,
    rationale: Option<String>,
}
#[derive(Deserialize)]
struct RList {
    work: Option<String>,
    host: Option<String>,
    #[serde(flatten)]
    page: crate::paging::Page,
}
#[derive(Deserialize)]
struct Retain {
    id: String,
    retain_ms: Option<u64>,
}
#[derive(Deserialize)]
struct RDecide {
    task: String,
    decision: String,
    actor: String,
    note: Option<String>,
}
#[derive(Deserialize)]
struct RLinkP {
    task: String,
    kind: String,
    #[serde(rename = "ref")]
    target: String,
    note: Option<String>,
}
#[derive(Deserialize)]
struct PolicyP {
    require_review: Option<bool>,
    locked_stages: Option<Vec<String>>,
}
#[derive(Deserialize)]
struct RFinish {
    id: String,
    outcome: Outcome,
    exit: Option<i32>,
    evidence: Option<String>,
    note: Option<String>,
}
#[derive(Deserialize)]
struct ARegister {
    path: String,
    work: Option<String>,
    media_type: Option<String>,
    host: Option<String>,
    /// Keep the registration this long; omit to keep it until removed.
    retain_ms: Option<u64>,
}
#[derive(Deserialize)]
struct APut {
    name: String,
    media_type: String,
    /// Base64 bytes that fit one request; larger content names a finished `bulk.transfer`.
    data: Option<String>,
    bulk: Option<String>,
    task: Option<String>,
    actor: Option<String>,
}
#[derive(Deserialize)]
struct ALink {
    task: String,
    sha256: String,
    actor: Option<String>,
}
#[derive(Deserialize)]
struct Hash {
    sha256: String,
    #[serde(default)]
    download: bool,
    /// Bytes to skip and bytes wanted of a download (at most `DOWNLOAD_CHUNK`).
    offset: Option<usize>,
    length: Option<usize>,
}
#[derive(Deserialize)]
struct TCreate {
    title: String,
    #[serde(default)]
    prompt: String,
    repo: Option<String>,
    host: Option<String>,
    worktree: Option<String>,
    work: Option<String>,
    actor: Option<String>,
    /// A draft this card was written from: removed once the task exists.
    draft: Option<String>,
}
#[derive(Deserialize)]
struct TUpdate {
    id: String,
    title: Option<String>,
    prompt: Option<String>,
    worktree: Option<String>,
    actor: Option<String>,
}
#[derive(Deserialize)]
struct TClaim {
    id: String,
    holder: String,
    ttl_ms: Option<u64>,
}
#[derive(Deserialize)]
struct THolder {
    id: String,
    holder: String,
}
#[derive(Deserialize)]
struct TStage {
    id: String,
    stage: String,
    actor: String,
}
#[derive(Deserialize)]
struct TBlock {
    id: String,
    reason: Option<String>,
    actor: String,
}
#[derive(Deserialize)]
struct TNext {
    holder: Option<String>,
}
#[derive(Deserialize)]
struct VConfig {
    argv: Vec<String>,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
pub(crate) struct Search {
    pub(crate) q: String,
    pub(crate) limit: Option<usize>,
    /// work, tasks, receipts, artifacts (default) plus sessions, outputs, agents on request.
    pub(crate) scopes: Option<Vec<String>>,
}
#[derive(Deserialize)]
pub(crate) struct IList {
    pub(crate) group: Option<String>,
    #[serde(default)]
    pub(crate) include_hidden: bool,
    /// Only items of this host (`local` or a host id).
    host: Option<String>,
    /// Other hosts to merge in, each read through its own daemon (host.api).
    #[serde(default)]
    hosts: Vec<HostRef>,
    #[serde(flatten)]
    page: crate::paging::Page,
}
#[derive(Deserialize)]
struct IHide {
    key: String,
    /// Snooze for this many milliseconds; omit for `ui.attention_snooze_minutes`. Ignored by dismiss.
    snooze_ms: Option<u64>,
    /// The item lives on that host's inbox: forward the change there.
    host_id: Option<String>,
    forward_id: Option<String>,
}
#[derive(Deserialize)]
struct IKey {
    key: String,
    host_id: Option<String>,
    forward_id: Option<String>,
}

pub(crate) fn task_view(t: &work::Task, now: u64) -> Value {
    json!({"review": t.review, "review_links": t.review_links,"id": t.id, "title": t.title, "prompt": t.prompt, "repo": t.repo, "host": t.host, "worktree": t.worktree,
        "work": t.work, "stage": t.stage.name(), "blocked": t.blocked, "attachments": t.attachments, "rev": t.rev,
        "claim": t.claim.as_ref().map(|c| json!({"holder": c.holder, "expires_ms": c.expires_ms, "live": c.live(now)})),
        "verification": t.verification, "verifying": t.verifying,
        "created_ms": t.created_ms, "updated_ms": t.updated_ms, "journal": t.journal})
}

fn receipt_view(r: &work::Receipt) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or_default();
    v["outcome"] = json!(r.outcome.name());
    v["uncertain"] = json!(r.outcome.uncertain());
    // A mutation with an unknown outcome has to be checked on its host first.
    v["next"] = json!(if r.mutation && r.outcome.uncertain() {
        "resolve with evidence (receipt.resolve); do not retry blind"
    } else {
        ""
    });
    // A mutation whose outcome is unknown must be checked, never blindly retried.
    v["retry_safe"] =
        json!(!r.outcome.uncertain() && !matches!(r.outcome, Outcome::Queued | Outcome::Running));
    v
}

fn item_view(i: &Item, hidden: &Option<work::Hidden>) -> Value {
    json!({"key": i.key, "group": i.group, "kind": i.kind, "id": i.id, "title": i.title, "at_ms": i.at_ms,
        "dismissible": i.dismissible, "host": i.host,
        "hidden": hidden.as_ref().map(|h| if h.until_ms.is_some() { "snoozed" } else { "dismissed" }),
        "snoozed_until_ms": hidden.as_ref().and_then(|h| h.until_ms)})
}

pub(crate) fn git(dir: &str, args: &[&str]) -> Result<String, ErrorBody> {
    let mut c = crate::gitsafe::command(Path::new(dir), crate::gitsafe::Profile::Read);
    c.args(crate::gitsafe::read_args(args));
    let o = crate::childenv::run_output(
        c,
        crate::childenv::LOCAL_TIMEOUT,
        crate::childenv::OUTPUT_CAP,
    )
    .map_err(|e| err("git_failed", format!("git: {e}")))?;
    if o.timed_out {
        return Err(crate::childenv::timeout_error(
            "git",
            crate::childenv::LOCAL_TIMEOUT,
        ));
    }
    if !o.complete {
        return Err(err(
            "git_failed",
            "git output was incomplete; refusing to use it",
        ));
    }
    if o.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(err(
            "git_failed",
            crate::redact::sanitize_text(String::from_utf8_lossy(&o.stderr).trim(), 2000, true),
        ))
    }
}

/// (HEAD, fingerprint of HEAD plus every uncommitted change). Verification is only valid for
/// the exact state it ran on.
pub(crate) fn tree_state(dir: &str) -> Result<(String, String), ErrorBody> {
    if !Path::new(dir).is_dir() {
        return Err(err(
            "not_found",
            format!("worktree {dir} is not a directory"),
        ));
    }
    let head = git(dir, &["rev-parse", "HEAD"])?.trim().to_string();
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    h.update(git(dir, &["status", "--porcelain", "--untracked-files=all"])?.as_bytes());
    h.update(git(dir, &["diff", "HEAD"])?.as_bytes());
    // The contents of untracked files count too; `diff HEAD` does not show them (HNB-01).
    let listed = git(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    crate::untracked::hash_untracked(&mut h, Path::new(dir), &listed)?;
    Ok((head.clone(), work::sha256_hex(&h.finalize())))
}

impl Runtime {
    /// Run `f` on the store; persist on success (the reply follows the write).
    pub(crate) fn with_work<T>(
        &self,
        f: impl FnOnce(&mut Store, u64) -> Result<T, WorkErr>,
    ) -> Result<T, ErrorBody> {
        let (r, seq) = {
            let mut s = self.work().locked();
            if self.work().is_poisoned() {
                // A panic may have left the store half-changed: it serves from memory but is never
                // written again (see `runtime::POISONED`).
                s.store
                    .frozen
                    .get_or_insert_with(|| crate::runtime::POISONED.into());
            }
            crate::runtime::refuse_if_handed_off(&s.store.frozen)?;
            let r = f(&mut s, now_ms()).map_err(we)?;
            (r, s.save())
        };
        // The file is written with the store's lock released, and the reply waits for a write
        // that covers this change (group commit, see `store_writer`).
        self.acknowledge(
            seq,
            |upto| self.flush_work(upto),
            || self.work_w().covered(),
            || self.work_w().upto_now(),
            || self.work().locked().store.frozen.is_some(),
        )?;
        Ok(r)
    }

    fn task_event(&self, kind: &str, t: &work::Task, extra: Value) {
        let mut d = json!({"task": t.id, "rev": t.rev, "stage": t.stage.name()});
        if let (Some(d), Some(e)) = (d.as_object_mut(), extra.as_object()) {
            d.extend(e.clone());
        }
        self.emit(kind, d);
    }

    /// Is the verification gate satisfied for this task right now?
    pub(crate) fn verification_ok(&self, id: &str) -> Result<bool, ErrorBody> {
        let (cfg, task) = {
            let s = self.work().locked();
            (s.verify.clone(), s.task(id).map_err(we)?.clone())
        };
        if cfg.is_none() {
            return Ok(true);
        }
        let (Some(v), Some(w)) = (&task.verification, &task.worktree) else {
            return Ok(false);
        };
        Ok(v.passed && tree_state(w).is_ok_and(|(_, fp)| fp == v.fingerprint))
    }

    /// Items Core derives from present state. `quiet` adds keyed outcomes a person never needs to
    /// see listed (a shell command that succeeded), so a client holding such a key can still clear
    /// it.
    fn inbox_extras(self: &Arc<Self>, quiet: bool) -> Vec<Item> {
        let mut v = vec![];
        let att = self.call("attention.list", json!({})).unwrap_or_default();
        for a in att.as_array().cloned().unwrap_or_default() {
            let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
            match a["type"].as_str() {
                Some("request") => v.push(Item {
                    key: format!("request:{}", s("id")),
                    group: "blocked",
                    kind: "approval",
                    id: s("id"),
                    title: s("title"),
                    at_ms: 0,
                    dismissible: false,
                    host: "local".into(),
                }),
                Some("agent_blocked") => v.push(Item {
                    key: format!("agent:{}:blocked", s("agent")),
                    group: "blocked",
                    kind: "agent",
                    id: s("agent"),
                    title: format!("agent {} is blocked", s("agent")),
                    at_ms: 0,
                    dismissible: false,
                    host: "local".into(),
                }),
                _ => {}
            }
        }
        // A pane's outcome (failed, exited, success) with stated evidence: keyed by its
        // occurrence (see `panel.state`), so new evidence is a new item. An idle shell after a
        // command that worked is listed only when `quiet`. Panes that need a person
        // already arrive above as approvals or blocked agents.
        let panes = self
            .call("panel.state", json!({"processes": false}))
            .unwrap_or_default();
        for r in panes["rows"].as_array().into_iter().flatten() {
            let a = &r["attention"];
            let Some(key) = a["key"].as_str() else {
                continue;
            };
            if !quiet && a["class"] == "success" && a["source"] == "shell_integration" {
                continue;
            }
            let label = r["title"]
                .as_str()
                .filter(|t| !t.trim().is_empty())
                .or(r["pane"].as_str())
                .unwrap_or("pane");
            let text = a["text"].as_str().unwrap_or("");
            let title = match a["code"].as_i64() {
                Some(code) if a["class"] != "success" => format!("{label}: {text} (exit {code})"),
                _ => format!("{label}: {text}"),
            };
            v.push(Item {
                key: key.to_string(),
                group: if a["class"] == "failed" {
                    "failed"
                } else {
                    "done"
                },
                kind: "pane",
                id: r["pane"].as_str().unwrap_or("").to_string(),
                title,
                at_ms: 0,
                dismissible: true,
                host: "local".into(),
            });
        }
        // Unread mail is information, not a request: its own kind, always dismissible, keyed by
        // the newest unread message so new mail is unread again. Bodies are never copied here.
        for (agent, n, last, at_ms) in self.mail_unread() {
            v.push(Item {
                key: format!("mail:{agent}:{last}"),
                group: "unknown",
                kind: "mail",
                id: agent.clone(),
                title: format!("{n} unread message(s) for agent {agent}"),
                at_ms,
                dismissible: true,
                host: "local".into(),
            });
        }
        v
    }

    fn agent_is_blocked(self: &Arc<Self>, name: &str) -> bool {
        self.call("agent.list", json!({}))
            .ok()
            .and_then(|a| a.as_array().cloned())
            .is_some_and(|a| {
                a.iter()
                    .any(|x| x["agent"] == name && x["state"] == "blocked")
            })
    }

    fn verify_task(self: &Arc<Self>, id: &str) -> CallResult {
        let cfg = self.work().locked().verify.clone().ok_or_else(|| {
            err(
                "not_configured",
                "no verification command is configured (verify.configure)",
            )
        })?;
        let dir = self.work().locked().verify_begin(id).map_err(we)?;
        let run = || -> Result<Verification, ErrorBody> {
            let (revision, fingerprint) = tree_state(&dir)?;
            // The command is the one a person stored with `verify.configure`, not one the caller chose.
            let job = self.call_implied("job.start", json!({"argv": cfg.argv, "cwd": dir}))?["job"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let mut res = self.call(
                "job.wait",
                json!({"job": job, "timeout_ms": cfg.timeout_ms}),
            )?;
            let timed_out = res["state"] == "running";
            if timed_out {
                let _ = self.call("job.cancel", json!({"job": job}));
                res = self.call("job.wait", json!({"job": job, "timeout_ms": 10_000}))?;
            }
            let tail = self.call("job.output", json!({"job": job, "tail_bytes": OUTPUT_TAIL}))?;
            Ok(Verification {
                passed: !timed_out && res["state"] == "succeeded",
                exit: res["exit"].as_i64().map(|x| x as i32),
                timed_out,
                revision,
                fingerprint,
                job: Some(job),
                output_tail: tail["text"].as_str().unwrap_or("").to_string(),
                at_ms: now_ms(),
            })
        };
        match run() {
            Ok(v) => {
                let t = self.with_work(|s, now| s.verify_finish(id, v, now))?;
                self.task_event(
                    "task.verified",
                    &t,
                    json!({"passed": t.verification.as_ref().is_some_and(|v| v.passed)}),
                );
                Ok(task_view(&t, now_ms()))
            }
            Err(e) => {
                self.work().locked().verify_abort(id);
                Err(e)
            }
        }
    }

    pub(crate) fn work_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            // ---- work records
            "work.create" => {
                let a: WorkCreate = params(p)?;
                let r = self.with_work(|s, now| s.work_create(&a.objective, &a.owner, now))?;
                self.emit("work.created", json!({"work": r.id}));
                Ok(json!(r))
            }
            "work.list" => {
                let a: List = params(p)?;
                let s = self.work().locked();
                crate::paging::listing(
                    s.records
                        .iter()
                        .filter(|r| a.status.as_ref().is_none_or(|x| *x == r.status))
                        .map(|r| json!(r))
                        .collect(),
                    a.page,
                )
            }
            "work.get" => {
                let a: Id = params(p)?;
                Ok(json!(self.work().locked().work_get(&a.id).map_err(we)?))
            }
            "work.link" => {
                let a: WorkLink = params(p)?;
                let (r, new) =
                    self.with_work(|s, now| s.work_link(&a.id, &a.kind, &a.target, now))?;
                if new {
                    self.emit(
                        "work.linked",
                        json!({"work": r.id, "kind": a.kind, "ref": a.target}),
                    );
                }
                Ok(json!(r))
            }
            "work.close" => {
                let a: WorkClose = params(p)?;
                let r = self.with_work(|s, now| s.work_close(&a.id, a.outcome, now))?;
                self.emit("work.closed", json!({"work": r.id}));
                Ok(json!(r))
            }
            "work.archive" => {
                let a: Id = params(p)?;
                let r = self.with_work(|s, now| s.work_archive(&a.id, now))?;
                self.emit("work.archived", json!({"work": r.id}));
                Ok(json!(r))
            }
            "work.decide" => {
                let a: WorkDecide = params(p)?;
                let r = self.with_work(|s, now| {
                    s.work_decide(&a.id, &a.actor, &a.decision, a.rationale.as_deref(), now)
                })?;
                self.emit("work.decided", json!({"work": r.id, "actor": a.actor}));
                Ok(json!(r))
            }
            "work.search" => self.work_search(params(p)?),
            // ---- receipts
            "receipt.start" => {
                let mut a: RStart = params(p)?;
                a.target = self.scrub_text(&a.target);
                let r = self.with_work(|s, now| {
                    s.receipt_open(
                        work::ROpen {
                            actor: &a.actor,
                            target: &a.target,
                            inputs: &a.inputs,
                            work: a.work,
                            queued: a.queued,
                            host: a.host,
                            mutation: a.mutation,
                            retry_of: a.retry_of,
                        },
                        now,
                    )
                })?;
                self.emit("receipt.started", json!({"receipt": r.id}));
                Ok(receipt_view(&r))
            }
            "receipt.finish" => {
                let mut a: RFinish = params(p)?;
                a.evidence = a.evidence.map(|x| self.scrub_text(&x));
                a.note = a.note.map(|x| self.scrub_text(&x));
                let r = self.with_work(|s, now| {
                    s.receipt_finish(&a.id, a.outcome, a.exit, a.evidence, a.note, now)
                })?;
                self.emit(
                    "receipt.finished",
                    json!({"receipt": r.id, "outcome": r.outcome.name()}),
                );
                Ok(receipt_view(&r))
            }
            "receipt.resolve" => {
                let mut a: RFinish = params(p)?;
                a.evidence = a.evidence.map(|x| self.scrub_text(&x));
                a.note = a.note.map(|x| self.scrub_text(&x));
                let r = self.with_work(|s, now| {
                    s.receipt_resolve(&a.id, a.outcome, a.evidence, a.note, now)
                })?;
                self.emit(
                    "receipt.resolved",
                    json!({"receipt": r.id, "outcome": r.outcome.name()}),
                );
                Ok(receipt_view(&r))
            }
            "receipt.get" => {
                let a: Id = params(p)?;
                Ok(receipt_view(
                    self.work().locked().receipt_get(&a.id).map_err(we)?,
                ))
            }
            "receipt.list" => {
                let a: RList = params(p)?;
                let s = self.work().locked();
                crate::paging::listing(
                    s.receipts
                        .iter()
                        .filter(|r| a.work.is_none() || r.work == a.work)
                        .filter(|r| a.host.as_ref().is_none_or(|h| *h == r.host))
                        .map(receipt_view)
                        .collect(),
                    a.page,
                )
            }
            // ---- artifacts
            "artifact.register" => {
                let a: ARegister = params(p)?;
                // Hash outside the lock: files can be large.
                let digest = work::hash_open(self.open_read(&a.path)?).map_err(we)?;
                let art = self.with_work(|s, now| {
                    s.artifact_add(
                        a.host,
                        &a.path,
                        a.work,
                        a.media_type,
                        digest,
                        a.retain_ms,
                        now,
                    )
                })?;
                self.emit("artifact.registered", json!({"artifact": art.id}));
                Ok(artifact_view(&art))
            }
            "artifact.list" => {
                let a: List = params(p)?;
                let s = self.work().locked();
                crate::paging::listing(
                    s.artifact_live(now_ms())
                        .filter(|x| a.work.is_none() || x.work == a.work)
                        .map(artifact_view)
                        .collect(),
                    a.page,
                )
            }
            "artifact.get" => {
                let a: Id = params(p)?;
                let s = self.work().locked();
                let art = s
                    .artifacts
                    .iter()
                    .find(|x| x.id == a.id)
                    .ok_or_else(|| err("not_found", format!("no artifact {}", a.id)))?;
                Ok(artifact_view(art))
            }
            "artifact.retain" => {
                let a: Retain = params(p)?;
                self.with_work(|s, now| s.artifact_retain(&a.id, a.retain_ms, now))?;
                Ok(Value::Null)
            }
            "artifact.prune" => {
                let n = self.with_work(|s, now| Ok(s.artifact_prune(now)))?;
                Ok(json!({"removed": n, "note": "registrations only; files are untouched"}))
            }
            "artifact.verify" => {
                // Read access is re-checked now: a path that left the authorized roots, a file
                // that vanished and a file whose content changed are each reported, not assumed.
                let a: Id = params(p)?;
                let art = {
                    let s = self.work().locked();
                    s.artifacts
                        .iter()
                        .find(|x| x.id == a.id)
                        .cloned()
                        .ok_or_else(|| err("not_found", format!("no artifact {}", a.id)))?
                };
                if art.host != "local" {
                    return Ok(
                        json!({"artifact": art.id, "state": "not_checked", "reason": "the file is on another host; verify it there"}),
                    );
                }
                let state = match self.open_read(&art.path) {
                    Err(e) if e.code == "not_found" => "missing",
                    Err(_) => "denied",
                    Ok(safe) => match work::hash_open(safe) {
                        Ok((h, n)) if h == art.sha256 && n == art.size => "unchanged",
                        Ok(_) => "changed",
                        Err(_) => "missing",
                    },
                };
                Ok(json!({"artifact": art.id, "state": state, "checked_ms": now_ms()}))
            }
            "artifact.remove" => {
                let a: Id = params(p)?;
                self.with_work(|s, _| s.artifact_remove(&a.id))?;
                Ok(Value::Null)
            }
            // ---- attachments
            "attachment.put" => {
                let a: APut = params(p)?;
                let data = match (&a.data, &a.bulk) {
                    (Some(d), None) => work::b64_decode(d)
                        .ok_or_else(|| err("invalid_params", "data must be base64"))?,
                    (None, Some(b)) => crate::bulk::take(self, b, "attachment")?,
                    _ => return Err(err("invalid_params", "give data or bulk, one of them")),
                };
                let actor = a.actor.unwrap_or_else(|| "client".into());
                let (att, task) = self.with_work(|s, now| {
                    let (att, _) = s.attachment_put(&a.name, &a.media_type, &data, now)?;
                    let t = match &a.task {
                        Some(t) => Some(s.task_attach(t, &att.sha256, &actor, now)?.0),
                        None => None,
                    };
                    Ok((att, t))
                })?;
                if let Some(t) = task {
                    self.task_event("task.attachment", &t, json!({"sha256": att.sha256}));
                }
                Ok(json!(att))
            }
            "attachment.link" => {
                let a: ALink = params(p)?;
                let (t, new) = self.with_work(|s, now| {
                    s.task_attach(
                        &a.task,
                        &a.sha256,
                        a.actor.as_deref().unwrap_or("client"),
                        now,
                    )
                })?;
                if new {
                    self.task_event("task.attachment", &t, json!({"sha256": a.sha256}));
                }
                Ok(task_view(&t, now_ms()))
            }
            "attachment.list" => {
                let a: PageOnly = params(p)?;
                crate::paging::listing(
                    self.work()
                        .locked()
                        .attachments
                        .iter()
                        .map(|x| json!(x))
                        .collect(),
                    a.page,
                )
            }
            "attachment.get" => {
                let a: Hash = params(p)?;
                let s = self.work().locked();
                let m = s.attachment_meta(&a.sha256).map_err(we)?.clone();
                let bytes = s.attachment_bytes(&a.sha256).map_err(we)?;
                let mut v = json!(m);
                // Content is never interpreted: only plain text types get a (lossy, bounded) preview.
                if matches!(
                    m.media_type.as_str(),
                    "text/plain" | "application/json" | "text/x-diff" | "text/markdown"
                ) {
                    let n = bytes.len().min(PREVIEW_BYTES);
                    v["preview"] = json!(String::from_utf8_lossy(&bytes[..n]));
                    v["preview_truncated"] = json!(bytes.len() > n);
                }
                if a.download {
                    // One reply carries at most DOWNLOAD_CHUNK bytes; `more` says to ask again
                    // with `offset` advanced by what came back.
                    if a.length == Some(0) {
                        return Err(err("invalid_params", "length must be at least 1"));
                    }
                    let off = a.offset.unwrap_or(0).min(bytes.len());
                    let end = off
                        + a.length
                            .unwrap_or(DOWNLOAD_CHUNK)
                            .min(DOWNLOAD_CHUNK)
                            .min(bytes.len() - off);
                    v["data"] = json!(work::b64_encode(&bytes[off..end]));
                    v["offset"] = json!(off);
                    v["total"] = json!(bytes.len());
                    v["more"] = json!(end < bytes.len());
                }
                Ok(v)
            }
            "attachment.gc" => {
                let (n, bytes) = self.with_work(|s, _| Ok(s.attachment_gc()))?;
                Ok(json!({"removed": n, "bytes": bytes}))
            }
            // ---- tasks
            "task.create" => {
                let a: TCreate = params(p)?;
                let actor = a.actor.unwrap_or_else(|| "client".into());
                let t = self.with_work(|s, now| {
                    s.task_create(
                        &a.title, &a.prompt, a.repo, a.host, a.worktree, a.work, &actor, now,
                    )
                })?;
                if let Some(k) = &a.draft {
                    // The card exists now; the draft has done its job.
                    let _ = self.with_work(|s, _| Ok(s.drafts.remove(k)));
                }
                self.task_event("task.created", &t, json!({}));
                Ok(task_view(&t, now_ms()))
            }
            "task.update" => {
                let a: TUpdate = params(p)?;
                let actor = a.actor.unwrap_or_else(|| "client".into());
                let t = self.with_work(|s, now| {
                    s.task_update(&a.id, a.title, a.prompt, a.worktree, &actor, now)
                })?;
                self.task_event("task.updated", &t, json!({}));
                Ok(task_view(&t, now_ms()))
            }
            "task.board" => {
                #[derive(Deserialize)]
                struct B {
                    work: Option<String>,
                }
                let a: B = params(p)?;
                Ok(self.work().locked().board(a.work.as_deref(), now_ms()))
            }
            "task.draft_save" => {
                #[derive(Deserialize)]
                struct D {
                    key: String,
                    #[serde(default)]
                    title: String,
                    #[serde(default)]
                    prompt: String,
                    repo: Option<String>,
                    host: Option<String>,
                    #[serde(default)]
                    attachments: Vec<String>,
                }
                let a: D = params(p)?;
                let d = self.with_work(|s, now| {
                    s.draft_save(
                        &a.key,
                        &a.title,
                        &a.prompt,
                        a.repo,
                        a.host,
                        a.attachments,
                        now,
                    )
                })?;
                Ok(json!({"key": a.key, "draft": d}))
            }
            "task.draft_get" => {
                let a: Key = params(p)?;
                let s = self.work().locked();
                let d = s
                    .drafts
                    .get(&a.key)
                    .ok_or_else(|| err("not_found", format!("no draft {}", a.key)))?;
                Ok(json!({"key": a.key, "draft": d}))
            }
            "task.draft_list" => {
                let s = self.work().locked();
                Ok(json!(s.drafts.iter().map(|(k, d)| json!({"key": k, "title": d.title, "updated_ms": d.updated_ms, "bytes": d.prompt.len()})).collect::<Vec<_>>()))
            }
            "task.draft_discard" => {
                let a: Key = params(p)?;
                let gone = self.with_work(|s, _| Ok(s.drafts.remove(&a.key).is_some()))?;
                Ok(json!({"discarded": gone}))
            }
            "task.get" => {
                let a: Id = params(p)?;
                Ok(task_view(
                    self.work().locked().task(&a.id).map_err(we)?,
                    now_ms(),
                ))
            }
            "task.list" => {
                let a: List = params(p)?;
                let now = now_ms();
                let stage = match &a.stage {
                    Some(s) => Some(
                        Stage::parse(s).ok_or_else(|| err("invalid_params", "unknown stage"))?,
                    ),
                    None => None,
                };
                let s = self.work().locked();
                crate::paging::listing(
                    s.tasks
                        .iter()
                        .filter(|t| {
                            stage.is_none_or(|x| x == t.stage)
                                && (a.work.is_none() || t.work == a.work)
                        })
                        .map(|t| task_view(t, now))
                        .collect(),
                    a.page,
                )
            }
            "task.claim" => {
                let a: TClaim = params(p)?;
                let o = self.with_work(|s, now| s.task_claim(&a.id, &a.holder, a.ttl_ms, now))?;
                let t = self.work().locked().task(&a.id).map_err(we)?.clone();
                if let Some(old) = &o.released_stale {
                    self.task_event(
                        "task.released",
                        &t,
                        json!({"holder": old.holder, "stale": true, "expired_ms": old.expires_ms}),
                    );
                }
                if !o.repeated {
                    self.task_event(
                        "task.claimed",
                        &t,
                        json!({"holder": a.holder, "expires_ms": o.claim.expires_ms}),
                    );
                }
                Ok(
                    json!({"claimed": true, "repeated": o.repeated, "holder": o.claim.holder, "expires_ms": o.claim.expires_ms,
                    "released_stale": o.released_stale.map(|c| c.holder), "task": task_view(&t, now_ms())}),
                )
            }
            "task.release" => {
                let a: THolder = params(p)?;
                let released = self.with_work(|s, now| s.task_release(&a.id, &a.holder, now))?;
                if released {
                    let t = self.work().locked().task(&a.id).map_err(we)?.clone();
                    self.task_event("task.released", &t, json!({"holder": a.holder}));
                }
                Ok(json!({"released": released}))
            }
            "task.reap" => {
                let reaped = self.with_work(|s, now| Ok(s.task_reap(now)))?;
                for (id, c) in &reaped {
                    if let Ok(t) = self.work().locked().task(id).cloned() {
                        self.task_event(
                            "task.released",
                            &t,
                            json!({"holder": c.holder, "stale": true, "expired_ms": c.expires_ms}),
                        );
                    }
                }
                Ok(json!(reaped.iter().map(|(id, c)| json!({"task": id, "holder": c.holder, "expired_ms": c.expires_ms})).collect::<Vec<_>>()))
            }
            "task.stage" => {
                let a: TStage = params(p)?;
                let to =
                    Stage::parse(&a.stage).ok_or_else(|| err("invalid_params", "unknown stage"))?;
                let verified = if matches!(to, Stage::Review | Stage::Shipped) {
                    self.verification_ok(&a.id)?
                } else {
                    true
                };
                if to == Stage::Shipped {
                    self.review_gate(&a.id)?;
                }
                let (t, changed) =
                    self.with_work(|s, now| s.task_stage(&a.id, to, &a.actor, verified, now))?;
                if changed {
                    self.task_event("task.stage", &t, json!({"actor": a.actor}));
                }
                Ok(task_view(&t, now_ms()))
            }
            "task.finish" => {
                let a: THolder = params(p)?;
                let verified = self.verification_ok(&a.id)?;
                self.review_gate(&a.id)?;
                let t = self.with_work(|s, now| s.task_finish(&a.id, &a.holder, verified, now))?;
                self.task_event("task.finished", &t, json!({"holder": a.holder}));
                Ok(task_view(&t, now_ms()))
            }
            "task.block" => {
                let a: TBlock = params(p)?;
                let reason = a
                    .reason
                    .ok_or_else(|| err("invalid_params", "reason is required"))?;
                let reason = self.scrub_text(&reason);
                let t = self.with_work(|s, now| s.task_block(&a.id, &reason, &a.actor, now))?;
                self.task_event("task.blocked", &t, json!({"reason": reason}));
                Ok(task_view(&t, now_ms()))
            }
            "task.unblock" => {
                let a: TBlock = params(p)?;
                let t = self.with_work(|s, now| s.task_unblock(&a.id, &a.actor, now))?;
                self.task_event("task.unblocked", &t, json!({}));
                Ok(task_view(&t, now_ms()))
            }
            "task.next" => {
                // Offer only; the caller still has to claim. Nothing is dispatched.
                let a: TNext = params(p)?;
                if a.holder
                    .as_deref()
                    .is_some_and(|h| self.agent_is_blocked(h))
                {
                    return Ok(json!({"task": null, "reason": "agent is blocked"}));
                }
                let s = self.work().locked();
                Ok(json!({"task": s.task_next(now_ms()).map(|t| task_view(t, now_ms()))}))
            }
            "task.verify" => {
                let a: Id = params(p)?;
                self.verify_task(&a.id)
            }
            "task.policy" => {
                let a: PolicyP = params(p)?;
                if a.require_review.is_some() || a.locked_stages.is_some() {
                    let changed =
                        self.with_work(|s, _| s.policy_set(a.require_review, a.locked_stages))?;
                    if changed {
                        self.emit("task.policy", json!({}));
                    }
                }
                Ok(json!(self.work().locked().policy))
            }
            // ---- review (a person's decision on an exact tree; never a merge)
            "review.decide" => {
                let a: RDecide = params(p)?;
                let dir = self.task_worktree(&a.task)?;
                let (rev, fp) = tree_state(&dir)?;
                let t = self.with_work(|s, now| {
                    s.review_decide(&a.task, &a.decision, &a.actor, a.note, rev, fp, now)
                })?;
                self.task_event(
                    "task.reviewed",
                    &t,
                    json!({"decision": a.decision, "actor": a.actor}),
                );
                Ok(task_view(&t, now_ms()))
            }
            "review.link" => {
                let a: RLinkP = params(p)?;
                if a.kind == "test" {
                    // A test link must name a job this daemon knows.
                    self.call("job.get", json!({"job": a.target}))
                        .map_err(|_| err("not_found", format!("no job {}", a.target)))?;
                }
                let (t, new) = self
                    .with_work(|s, now| s.review_link(&a.task, &a.kind, &a.target, a.note, now))?;
                if new {
                    self.task_event("task.review_link", &t, json!({"kind": a.kind}));
                }
                Ok(task_view(&t, now_ms()))
            }
            "review.summary" => {
                let a: Id = params(p)?;
                self.review_summary(&a.id)
            }
            // ---- verification command (human configured)
            "verify.configure" => {
                let a: VConfig = params(p)?;
                if a.argv.is_empty() || a.argv[0].trim().is_empty() {
                    return Err(err("invalid_params", "argv must not be empty"));
                }
                let timeout = a
                    .timeout_ms
                    .unwrap_or(DEFAULT_VERIFY_TIMEOUT_MS)
                    .clamp(1, MAX_VERIFY_TIMEOUT_MS);
                let changed = self.with_work(|s, _| {
                    let new = Some(VerifyConfig {
                        argv: a.argv,
                        timeout_ms: timeout,
                    });
                    let changed = s.verify != new;
                    s.verify = new;
                    Ok(changed)
                })?;
                if changed {
                    self.emit("verify.configured", json!({}));
                }
                Ok(json!(self.work().locked().verify))
            }
            "verify.get" => Ok(json!(self.work().locked().verify)),
            // ---- inbox
            "inbox.list" => {
                let a: IList = params(p)?;
                if let Some(g) = &a.group
                    && !work::GROUPS.contains(&g.as_str())
                {
                    return Err(err(
                        "invalid_params",
                        "group must be blocked, failed, working, done or unknown",
                    ));
                }
                let extras = self.inbox_extras(false);
                let items = self.work().locked().inbox(
                    extras,
                    now_ms(),
                    a.group.as_deref(),
                    a.include_hidden,
                );
                let mut views: Vec<Value> = items
                    .iter()
                    .filter(|(i, _)| a.host.as_ref().is_none_or(|h| *h == i.host))
                    .map(|(i, h)| item_view(i, h))
                    .collect();
                let mut hosts = vec![json!({"host": "local", "status": "ok"})];
                for h in &a.hosts {
                    self.merge_remote_inbox(h, &a, &mut views, &mut hosts);
                }
                let mut counts = json!({});
                for g in work::GROUPS {
                    counts[g] = json!(views.iter().filter(|i| i["group"] == g).count());
                }
                if a.page.wanted() {
                    let (items, total, offset, more) = crate::paging::slice(views, a.page)?;
                    return Ok(json!({"counts": counts, "items": items, "hosts": hosts,
                        "total": total, "offset": offset, "more": more, "next": offset + items.len()}));
                }
                Ok(json!({"counts": counts, "items": views, "hosts": hosts}))
            }
            "inbox.dismiss" | "inbox.snooze" => {
                let a: IHide = params(p)?;
                let now = now_ms();
                // Without a length a snooze lasts `ui.attention_snooze_minutes`.
                let until = (method == "inbox.snooze").then(|| {
                    now + a.snooze_ms.unwrap_or_else(|| {
                        let minutes = self
                            .settings
                            .locked()
                            .int("ui.attention_snooze_minutes")
                            .unwrap_or(1);
                        minutes as u64 * 60_000
                    })
                });
                if let Some(h) = &a.host_id {
                    // The resolved length goes with it: the caller's setting applies, and a
                    // remote that still requires snooze_ms accepts it.
                    return self.forward_inbox(
                        h,
                        a.forward_id.as_deref(),
                        method,
                        &json!({"key": a.key, "snooze_ms": until.map(|u| u - now)}),
                    );
                }
                let extras = self.inbox_extras(true);
                self.with_work(|s, now| {
                    let items: Vec<Item> = s
                        .inbox(extras, now, None, true)
                        .into_iter()
                        .map(|x| x.0)
                        .collect();
                    s.inbox_hide(&items, &a.key, until, now)
                })?;
                Ok(Value::Null)
            }
            "inbox.restore" => {
                let a: IKey = params(p)?;
                if let Some(h) = &a.host_id {
                    return self.forward_inbox(
                        h,
                        a.forward_id.as_deref(),
                        method,
                        &json!({"key": a.key}),
                    );
                }
                self.with_work(|s, now| s.inbox_restore(&a.key, now))?;
                Ok(Value::Null)
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

fn artifact_view(a: &work::Artifact) -> Value {
    let mut v = json!(a);
    // Only local files are reachable from this daemon; never imply a remote path is.
    v["local"] = json!(a.host == "local");
    v
}
