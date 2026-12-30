//! Job output matching, background summary, scheduling and event subscriptions
//! (STATE-013/016/017, SCRIPT-010).
//!
//! Schedules are bounded, persisted, and run actions through the registry. An action whose scope
//! is above `read` runs only while a stored approval (made by a client holding `approve`) matches
//! the exact action and params; a changed schedule needs approving again. Params that look like
//! secrets are refused, and the run log never records params or output.

use crate::sync::LockExt;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::redact::scrub;
use crate::runtime::families::digest;
use crate::runtime::str_arg;
use crate::{
    access::{self, Caller},
    runtime::{ActionSpec, CallResult, Runtime, err},
};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "job.match",
        description: "Wait for literal or regex text in a job's bounded output tail. Output already present counts (matched_in:existing); a match shows the text appeared, not what caused it",
        scope: "read",
        params: "{job, pattern, regex?, timeout_ms?, tail_bytes?}",
    },
    ActionSpec {
        name: "background.summary",
        description: "Running, waiting, failed and finished jobs and agents with elapsed time and source, failures first. Filter by class, kind, min_elapsed_ms or finished_within_ms. No percentages or estimates",
        scope: "read",
        params: "{limit?, class?:running|waiting|failed|finished, kind?:job|agent, min_elapsed_ms?, finished_within_ms?}",
    },
    ActionSpec {
        name: "background.detail",
        description: "The exact log behind one background item: a job's bounded output tail or an agent's visible screen, scrubbed of likely credentials",
        scope: "read",
        params: "{kind:job|agent, id, tail_bytes?}",
    },
    ActionSpec {
        name: "schedule.add",
        description: "Add a timer: every_ms or at_ms, an action, params. catchup skip|run_once, overlap skip|allow. Non-read actions run only after schedule.approve",
        scope: "task",
        params: "{name, action, params?, every_ms?, at_ms?, catchup?, overlap?, max_runs?, max_failures?}",
    },
    ActionSpec {
        name: "schedule.list",
        description: "Schedules with next run, run counts and the last outcome (never params or output)",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "schedule.remove",
        description: "Remove a schedule",
        scope: "task",
        params: "{id}",
    },
    ActionSpec {
        name: "schedule.approve",
        description: "Approve the exact action and params of a schedule so it may run unattended",
        scope: "approve",
        params: "{id, via_request?}",
    },
    ActionSpec {
        name: "schedule.tick",
        description: "Run what is due now (the daemon does this on its own about twice a second). The embedding application, in process, may also pass now_ms (a clock); any other caller that passes it is refused",
        scope: "control",
        params: "{now_ms?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const MAX_SCHEDULES: usize = 64;
const MIN_EVERY_MS: u64 = 1000;
const MAX_LOG: usize = 16;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Sched {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub action: String,
    pub params: Value,
    pub every_ms: Option<u64>,
    pub next_ms: u64,
    pub catchup: String,
    pub overlap: String,
    pub max_runs: Option<u64>,
    pub max_failures: u64,
    pub runs: u64,
    pub failures: u64,
    pub missed: u64,
    pub approved_hash: Option<String>,
    /// The connection that created it: every firing runs as, and within, this caller.
    #[serde(default)]
    pub creator: Option<Caller>,
    /// The approval request opened for it (non-read actions only).
    #[serde(default)]
    pub request: Option<String>,
    pub expires_ms: Option<u64>,
    pub stopped: Option<String>,
    pub last_job: Option<String>,
    pub log: Vec<Value>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Sub {
    pub id: String,
    pub owner: String,
    pub kinds: Vec<String>,
    pub action: String,
    pub params: Value,
    pub max_fires: u64,
    pub fires: u64,
    pub expires_ms: u64,
    pub after_seq: u64,
    pub failures: u64,
    #[serde(default)]
    pub approved_hash: Option<String>,
    #[serde(default)]
    pub creator: Option<Caller>,
    #[serde(default)]
    pub request: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub schedules: Vec<Sched>,
    pub subs: Vec<Sub>,
    pub next: u64,
}

fn secret_key(k: &str) -> bool {
    let k = k.to_lowercase();
    [
        "token",
        "secret",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "authorization",
    ]
    .iter()
    .any(|w| k.contains(w))
}

fn has_secret(v: &Value) -> bool {
    match v {
        // `secrets` holds names of stored references (secret.job), not values.
        Value::Object(m) => m
            .iter()
            .any(|(k, x)| (k != "secrets" && secret_key(k)) || has_secret(x)),
        Value::Array(a) => a.iter().any(has_secret),
        Value::String(s) => scrub(s, &[]) != *s,
        _ => false,
    }
}

/// Checks that an action may be scheduled at all; returns its scope.
pub fn check_action(
    rt: &Runtime,
    action: &str,
    params: &Value,
) -> Result<&'static str, crate::proto::ErrorBody> {
    let spec = crate::runtime::ACTIONS
        .iter()
        .find(|a| a.name == action)
        .ok_or_else(|| err("unknown_method", format!("no action {action}")))?;
    if !crate::policy::of(spec).is_some_and(|p| p.schedulable) {
        return Err(err("denied", format!("{action} cannot be scheduled")));
    }
    if has_secret(params) {
        return Err(err(
            "invalid_params",
            "params look like they contain a secret; use secret.job with a stored secret name instead",
        ));
    }
    // A person approves exactly what they can read, and the approval binds the stored parameters.
    // The review scrubs with the configured redactions, so parameters those would change (a
    // configured literal, or a marker that hides what follows it) are refused rather than shown
    // differently from what is bound. Read actions need no approval, so they are not reviewed.
    if spec.scope != "read" {
        let shown = params.to_string();
        if scrub(&shown, &rt.redactions()) != shown {
            return Err(err(
                "invalid_params",
                "params contain text the approval review would hide; use secret.job with a stored secret name instead",
            ));
        }
        if shown.chars().count() > crate::approval_review::MAX_PARAMS_CHARS {
            return Err(err(
                "invalid_params",
                format!(
                    "params: an unattended action's parameters must fit {} characters to be reviewed in full",
                    crate::approval_review::MAX_PARAMS_CHARS
                ),
            ));
        }
    }
    // The creator must be able to run it now: scopes and targets of the creating connection.
    rt.gate(&access::current(), action, params)?;
    Ok(spec.scope)
}

/// Whether `action` with `params` is covered by a stored approval (read actions need none).
pub fn approved(action: &str, params: &Value, hash: &Option<String>) -> bool {
    crate::runtime::ACTIONS
        .iter()
        .any(|a| a.name == action && a.scope == "read")
        || hash.as_deref() == Some(&digest(action, params))
}

/// Opens an approval request naming the exact action; best effort. The decision itself is
/// `schedule.approve` on `id`, bound to the digest: the request's `review.approve_via` tells a
/// client to answer through that action, so approving in any window sets the same binding.
pub fn open_request(
    rt: &Arc<Runtime>,
    what: &str,
    id: &str,
    action: &str,
    params: &Value,
    unattended: Value,
) -> Option<String> {
    let mut review = rt.approval_review(
        action,
        params,
        Some(json!({"action": "schedule.approve", "params": {"id": id}})),
    );
    let mut unattended = unattended;
    if let Some(name) = unattended.as_object_mut().and_then(|o| o.remove("name")) {
        review["claimed"]["name"] = name;
    }
    review["unattended"] = unattended;
    let r = access::as_embedding(|| {
        rt.request_create_reviewed(
            json!({"kind": "approve", "title": format!("Approve unattended {what}: {action}"),
                "detail": format!("digest {}", digest(action, params)), "timeout_ms": 86_400_000}),
            review,
        )
    })
    .ok()?;
    r["id"].as_str().map(String::from)
}

/// Cancels the approval request of something that was never stored, so nothing is left asking a
/// person to approve what does not exist.
pub(crate) fn withdraw_request(rt: &Arc<Runtime>, request: Option<&str>) {
    if let Some(id) = request {
        let _ = access::as_embedding(|| {
            rt.call("request.cancel", json!({"id": id, "reason": "not created"}))
        });
    }
}

/// Records a person's approval of schedule or subscription `id`, bound to its exact action and
/// parameters digest. The one place the binding is made: `schedule.approve` and an approving
/// `request.answer` on the schedule's own request both come here. `only_request` restricts it to
/// the schedule that opened that request. Returns the digest, the request id and the action.
fn bind_approval(
    rt: &Arc<Runtime>,
    id: &str,
    only_request: Option<&str>,
) -> Result<(String, Option<String>, String), crate::proto::ErrorBody> {
    let mut g = rt.automation_file().edit()?;
    let d = &mut g.sched;
    let found = if let Some(s) = d.schedules.iter_mut().find(|s| s.id == id) {
        let h = digest(&s.action, &s.params);
        (only_request.is_none() || s.request.as_deref() == only_request).then(|| {
            s.approved_hash = Some(h.clone());
            (h, s.request.clone(), s.action.clone())
        })
    } else if let Some(s) = d.subs.iter_mut().find(|s| s.id == id) {
        let h = digest(&s.action, &s.params);
        (only_request.is_none() || s.request.as_deref() == only_request).then(|| {
            s.approved_hash = Some(h.clone());
            (h, s.request.clone(), s.action.clone())
        })
    } else {
        None
    };
    drop(g);
    let found = found.ok_or_else(|| {
        err(
            "not_found",
            format!("no schedule or subscription {id} for this request"),
        )
    })?;
    rt.automation_file().commit()?;
    Ok(found)
}

/// Whether the token a stored creator authenticated with (if any) is still valid.
pub fn creator_live(rt: &Runtime, creator: &Option<Caller>) -> bool {
    creator
        .as_ref()
        .and_then(|c| c.grant())
        .is_none_or(|t| rt.grant_alive(t))
}

/// Why a stored creator's token no longer counts, including an ambiguous legacy pane row.
pub fn creator_dead_reason(rt: &Runtime, creator: &Option<Caller>) -> &'static str {
    let token_id = creator.as_ref().and_then(|c| c.grant());
    let reason: Option<&'static str> = token_id.and_then(|id| {
        let tokens = rt.tokens();
        tokens
            .items
            .iter()
            .find(|grant| grant.id == id)
            .and_then(|grant| grant.unusable_reason(crate::security::token::now()))
    });
    if creator
        .as_ref()
        .and_then(|c| c.grant())
        .is_some_and(crate::profiles::is_opt_in)
    {
        "mcp.grant was turned off"
    } else if reason == Some("ambiguous_legacy_pane") {
        "ambiguous legacy pane credential; restart its pane, or issue a replacement user grant and update its client"
    } else if reason == Some("policy_revision") {
        "token predates the current policy revision; reissue it"
    } else if matches!(reason, Some("expired" | "revoked")) {
        "token revoked or expired"
    } else {
        "token record is missing; reissue it if this stored work should continue"
    }
}

/// Runs a stored action as its creator (a legacy record with none is read-only).
pub fn run_as(
    rt: &Arc<Runtime>,
    creator: &Option<Caller>,
    action: &str,
    params: Value,
) -> CallResult {
    let caller = creator.clone().unwrap_or_else(|| Caller {
        scopes: vec!["read".into()],
        ..Caller::full()
    });
    // A stored caller is only as alive as the grant it was made under (F09): a revoked or
    // expired token stops its schedules and subscriptions, before anything runs.
    if !creator_live(rt, creator) {
        return Err(err(
            "auth_failed",
            format!("stored work stopped: {}", creator_dead_reason(rt, creator)),
        ));
    }
    access::with_caller(Some(caller.clone()), || {
        rt.gate(&caller, action, &params)?;
        rt.call(action, params)
    })
}

pub struct New {
    pub name: String,
    pub owner: String,
    pub action: String,
    pub params: Value,
    pub every_ms: Option<u64>,
    pub at_ms: Option<u64>,
    pub max_runs: Option<u64>,
    pub max_failures: Option<u64>,
    pub expires_ms: Option<u64>,
    pub catchup: Option<String>,
    pub overlap: Option<String>,
}

/// How long past its time a one-shot still waiting for approval may wait. Later than this it is
/// stopped rather than run at a time nobody chose.
const APPROVAL_WAIT_MS: u64 = 3_600_000;
const NEEDS_APPROVAL: &str = "needs approval";

/// Makes room under `MAX_SCHEDULES` by dropping finished one-shots, the longest finished first
/// and only as many as needed. A periodic schedule is kept even when stopped, so its history
/// stays visible.
fn evict_finished_oneshots(d: &mut Data) {
    while d.schedules.len() >= MAX_SCHEDULES {
        let oldest = d
            .schedules
            .iter()
            .enumerate()
            .filter(|(_, s)| s.every_ms.is_none() && s.stopped.is_some())
            .min_by_key(|(_, s)| s.log.last().and_then(|e| e["at_ms"].as_u64()))
            .map(|(i, _)| i);
        let Some(i) = oldest else { return };
        d.schedules.remove(i);
    }
}

/// Whether a due schedule is a one-shot that has been waiting for approval too long, or was
/// refused. The first time it is found waiting is put on its log.
fn lapsed_one_shot(rt: &Arc<Runtime>, s: &Sched, now: u64) -> Option<&'static str> {
    if s.every_ms.is_some() {
        return None;
    }
    let waiting = !approved(&s.action, &s.params, &s.approved_hash);
    let waited = waiting || s.log.iter().any(|e| e["skipped"] == NEEDS_APPROVAL);
    if waited && now.saturating_sub(s.next_ms) > APPROVAL_WAIT_MS {
        return Some("not approved in time");
    }
    let refused = waiting
        && s.request.as_ref().is_some_and(|r| {
            // Request ids restart with the process: it must still be this schedule's request.
            rt.requests.locked().items.get(r).is_some_and(|r| {
                r.answer == Some(json!(false))
                    && r.review
                        .as_ref()
                        .is_some_and(|v| v["approve_via"]["params"]["id"] == s.id.as_str())
            })
        });
    refused.then_some("refused")
}

pub fn add(rt: &Arc<Runtime>, n: New) -> CallResult {
    let scope = check_action(rt, &n.action, &n.params)?;
    let now = now_ms();
    let next = match (n.every_ms, n.at_ms) {
        (Some(e), None) if e >= MIN_EVERY_MS => now + e,
        (None, Some(a)) if a >= now => a,
        (None, Some(_)) => return Err(err("invalid_params", "at_ms is in the past")),
        _ => {
            return Err(err(
                "invalid_params",
                "give either every_ms (at least 1000) or at_ms",
            ));
        }
    };
    let catchup = n.catchup.unwrap_or_else(|| "skip".into());
    let overlap = n.overlap.unwrap_or_else(|| "skip".into());
    if !matches!(catchup.as_str(), "skip" | "run_once")
        || !matches!(overlap.as_str(), "skip" | "allow")
    {
        return Err(err(
            "invalid_params",
            "catchup is skip|run_once; overlap is skip|allow",
        ));
    }
    let mut g = rt.automation_file().edit()?;
    evict_finished_oneshots(&mut g.sched);
    if g.sched.schedules.len() >= MAX_SCHEDULES {
        return Err(err("limit", "too many schedules"));
    }
    g.sched.next += 1;
    let id = format!("t{}", g.sched.next);
    drop(g);
    let request = (scope != "read")
        .then(|| {
            open_request(
                rt,
                &format!("schedule {}", clip(&n.name, 40)),
                &id,
                &n.action,
                &n.params,
                json!({"kind": "schedule", "name": crate::approval_review::plain(&n.name), "id": id,
                    "every_ms": n.every_ms, "at_ms": n.at_ms, "remove_action": "schedule.remove"}),
            )
        })
        .flatten();
    let mut g = rt
        .automation_file()
        .edit()
        .inspect_err(|_| withdraw_request(rt, request.as_deref()))?;
    evict_finished_oneshots(&mut g.sched);
    if g.sched.schedules.len() >= MAX_SCHEDULES {
        drop(g);
        withdraw_request(rt, request.as_deref());
        return Err(err("limit", "too many schedules"));
    }
    let s = Sched {
        id,
        creator: Some(access::current()),
        request,
        name: clip(&n.name, 64),
        owner: n.owner,
        action: n.action,
        params: n.params,
        every_ms: n.every_ms,
        next_ms: next,
        catchup,
        overlap,
        max_runs: n.max_runs.or(n.at_ms.map(|_| 1)),
        max_failures: n.max_failures.unwrap_or(5).clamp(1, 100),
        expires_ms: n.expires_ms,
        ..Default::default()
    };
    let v = json!({"schedule": s.id, "next_ms": s.next_ms, "needs_approval": scope != "read", "approved": false, "persisted": rt.more.dir.is_some()});
    g.sched.schedules.push(s);
    drop(g);
    rt.automation_file().commit()?;
    Ok(v)
}

fn view(s: &Sched, now: u64) -> Value {
    let approved = approved(&s.action, &s.params, &s.approved_hash);
    json!({"schedule": s.id, "request": s.request, "name": s.name, "owner": s.owner, "action": s.action, "every_ms": s.every_ms,
        "next_ms": s.next_ms, "due_in_ms": s.next_ms as i64 - now as i64, "runs": s.runs, "failures": s.failures,
        "missed": s.missed, "catchup": s.catchup, "overlap": s.overlap, "approved": approved, "stopped": s.stopped,
        "log": s.log})
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "job.match" => job_match(rt, &p),
        "background.summary" => summary(rt, &p),
        "background.detail" => detail(rt, &p),
        "schedule.add" => add(
            rt,
            New {
                name: str_arg(&p, "name")?.into(),
                owner: "user".into(),
                action: str_arg(&p, "action")?.into(),
                params: if p["params"].is_null() {
                    json!({})
                } else {
                    p["params"].clone()
                },
                every_ms: p["every_ms"].as_u64(),
                at_ms: p["at_ms"].as_u64(),
                max_runs: p["max_runs"].as_u64(),
                max_failures: p["max_failures"].as_u64(),
                expires_ms: None,
                catchup: p["catchup"].as_str().map(String::from),
                overlap: p["overlap"].as_str().map(String::from),
            },
        ),
        "schedule.list" => {
            let now = now_ms();
            let g = rt.automation_file().d.locked();
            Ok(json!(
                g.sched
                    .schedules
                    .iter()
                    .map(|s| view(s, now))
                    .collect::<Vec<_>>()
            ))
        }
        "schedule.remove" => {
            let id = str_arg(&p, "id")?;
            let mut g = rt.automation_file().edit()?;
            let n = g.sched.schedules.len();
            g.sched.schedules.retain(|s| s.id != id);
            if g.sched.schedules.len() == n {
                return Err(err("not_found", format!("no schedule {id}")));
            }
            drop(g);
            rt.automation_file().commit()?;
            Ok(json!({"removed": id}))
        }
        "schedule.approve" => {
            let id = str_arg(&p, "id")?;
            // `via_request`: an approving `request.answer` is already answering that request.
            let via = p["via_request"].as_str();
            let (hash, request, action) = bind_approval(rt, id, via)?;
            if let Some(r) = request.filter(|_| via.is_none()) {
                // Only answer the stored request if the live request with that id still asks to
                // approve THIS schedule. Request ids are process-local and restart at r1, so after
                // a daemon restart the schedule's stored id may now name an unrelated new request;
                // answering it blindly would approve something the person never saw.
                if rt.schedule_to_bind(&r).as_deref() == Some(id) {
                    let _ = access::as_embedding(|| {
                        rt.call("request.answer", json!({"id": r, "approve": true}))
                    });
                }
            }
            Ok(
                json!({"schedule": id, "approved": true, "bound_to": {"action": action, "digest": hash}}),
            )
        }
        "schedule.tick" => {
            drop(rt.automation_file().edit()?);
            rt.sweep_grant_work();
            let now = crate::access::tick_clock(&p)?;
            Ok(tick(rt, now, true))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

fn job_match(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let (job, pat) = (str_arg(p, "job")?, str_arg(p, "pattern")?);
    if pat.len() > 512 {
        return Err(err("invalid_params", "pattern is limited to 512 bytes"));
    }
    let re = if p["regex"] == true {
        Some(
            regex::RegexBuilder::new(pat)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| {
                    err(
                        "invalid_params",
                        format!("bad regex: {}", clip(&e.to_string(), 200)),
                    )
                })?,
        )
    } else {
        None
    };
    let asked = p["tail_bytes"].as_u64().unwrap_or(256 * 1024);
    let tail = asked.min(512 * 1024);
    // What was really scanned: a caller that asked for more is told, not left to assume.
    let scanned = json!({"tail_bytes": tail, "tail_truncated": asked > tail});
    let end = Instant::now()
        + Duration::from_millis(p["timeout_ms"].as_u64().unwrap_or(5000).min(30_000));
    let mut first = true;
    loop {
        // The state is read before the output: a job that is finished here has already written
        // everything, so the output below is complete. (The other order can miss text written
        // between the two reads and wrongly report no match for a job that has just ended.)
        let info = rt.call("job.get", json!({"job": job}))?;
        let finished = info["state"] != "running";
        let out = rt.call("job.output", json!({"job": job, "tail_bytes": tail}))?;
        let text = out["text"].as_str().unwrap_or("");
        let hit = match &re {
            Some(r) => r.find(text).map(|m| (m.start(), m.end())),
            None => text.find(pat).map(|i| (i, i + pat.len())),
        };
        if let Some((a, b)) = hit {
            let mut lo = a.saturating_sub(40);
            let mut hi = (b + 40).min(text.len());
            while !text.is_char_boundary(lo) {
                lo -= 1;
            }
            while !text.is_char_boundary(hi) {
                hi += 1;
            }
            return Ok(
                json!({"matched": true, "matched_in": if first { "existing" } else { "new" }, "snippet": scrub(&text[lo..hi], &[]),
                "output_dropped": out["dropped"], "job_state": info["state"], "scanned": scanned,
                "note": "the text is in the bounded output tail; this does not show what produced it"}),
            );
        }
        if finished || Instant::now() >= end {
            return Ok(
                json!({"matched": false, "timed_out": !finished, "job_state": info["state"], "output_dropped": out["dropped"], "scanned_bytes": text.len(), "scanned": scanned}),
            );
        }
        first = false;
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn summary(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let limit = p["limit"].as_u64().unwrap_or(50).min(200) as usize;
    let class_f = p["class"].as_str();
    let kind_f = p["kind"].as_str();
    if class_f.is_some_and(|c| !["running", "waiting", "failed", "finished"].contains(&c)) {
        return Err(err(
            "invalid_params",
            "class is running, waiting, failed or finished",
        ));
    }
    if kind_f.is_some_and(|k| !["job", "agent"].contains(&k)) {
        return Err(err("invalid_params", "kind is job or agent"));
    }
    let min_elapsed = p["min_elapsed_ms"].as_u64().unwrap_or(0);
    let now = now_ms();
    let within = p["finished_within_ms"].as_u64();
    let mut items = vec![];
    for j in rt
        .call("job.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
    {
        let class = match j["state"].as_str().unwrap_or("") {
            "running" => "running",
            "failed" => "failed",
            _ => "finished",
        };
        items.push(json!({"kind": "job", "id": j["job"], "class": class, "state": j["state"], "elapsed_ms": j["elapsed_ms"],
            "finished_at_ms": j["finished_at_ms"], "exit": j["exit"], "source": "observed",
            "command": clip(j["command"].as_str().unwrap_or(""), 80),
            "detail": {"action": "background.detail", "params": {"kind": "job", "id": j["job"]}}}));
    }
    for a in rt
        .call("agent.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
    {
        let class = match a["state"].as_str().unwrap_or("") {
            "working" => "running",
            "blocked" => "waiting",
            "done" => "finished",
            "failed" => "failed",
            _ => continue,
        };
        items.push(json!({"kind": "agent", "id": a["agent"], "class": class, "state": a["state"], "elapsed_ms": a["state_secs"].as_u64().unwrap_or(0) * 1000, "source": a["source"],
            "detail": {"action": "background.detail", "params": {"kind": "agent", "id": a["agent"]}}}));
    }
    let count = |c: &str| items.iter().filter(|i| i["class"] == c).count();
    let (r, w, f, d) = (
        count("running"),
        count("waiting"),
        count("failed"),
        count("finished"),
    );
    items.retain(|i| {
        class_f.is_none_or(|c| i["class"] == c)
            && kind_f.is_none_or(|k| i["kind"] == k)
            && i["elapsed_ms"].as_u64().unwrap_or(0) >= min_elapsed
            && within.is_none_or(|win| {
                // Only finished jobs have a finish time; agents and running jobs are kept.
                i["finished_at_ms"]
                    .as_u64()
                    .is_none_or(|t| now.saturating_sub(t) <= win)
            })
    });
    // Attention order: failures, waiting, running, then finished; newest finish first.
    let rank = |c: &str| match c {
        "failed" => 0,
        "waiting" => 1,
        "running" => 2,
        _ => 3,
    };
    items.sort_by(|a, b| {
        rank(a["class"].as_str().unwrap_or(""))
            .cmp(&rank(b["class"].as_str().unwrap_or("")))
            .then(
                b["finished_at_ms"]
                    .as_u64()
                    .cmp(&a["finished_at_ms"].as_u64()),
            )
    });
    let shown = items.len();
    items.truncate(limit);
    let line = format!("{r} running, {w} waiting, {f} failed, {d} finished");
    Ok(
        json!({"line": line, "running": r, "waiting": w, "failed": f, "finished": d, "items": items, "matching": shown,
        "note": "counts cover everything; items are filtered. Elapsed is time in the shown state; no progress or ETA is estimated"}),
    )
}

fn detail(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let id = str_arg(p, "id")?;
    let tail = p["tail_bytes"]
        .as_u64()
        .unwrap_or(8 * 1024)
        .clamp(1, 64 * 1024);
    let mut kept_more = false;
    let (text, dropped, state) = match str_arg(p, "kind")? {
        "job" => {
            let o = rt.call("job.output", json!({"job": id, "tail_bytes": tail}))?;
            let g = rt.call("job.get", json!({"job": id}))?;
            let text = o["text"].as_str().unwrap_or("").to_string();
            // More output was kept than this tail shows, or older output was dropped.
            kept_more = g["output_bytes"].as_u64().unwrap_or(0) > text.len() as u64
                || o["dropped"].as_u64().unwrap_or(0) > 0;
            (text, o["dropped"].clone(), g["state"].clone())
        }
        "agent" => {
            let o = rt.call("agent.read", json!({"agent": id, "redact": true}))?;
            let g = rt.call("agent.get", json!({"agent": id}))?;
            (
                o["text"].as_str().unwrap_or("").to_string(),
                Value::Null,
                g["state"].clone(),
            )
        }
        _ => return Err(err("invalid_params", "kind is job or agent")),
    };
    let literals = rt.redactions();
    let text = crate::redact::scrub(&text, &literals);
    let keep = text.len().saturating_sub(tail as usize);
    let mut start = keep;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    Ok(
        json!({"id": id, "state": state, "text": &text[start..], "truncated": start > 0 || kept_more, "dropped": dropped,
        "source": if p["kind"] == "job" { "bounded job output tail" } else { "visible screen" }}),
    )
}

/// Records one firing's outcome on its schedule and schedules the next.
fn finish(
    rt: &Arc<Runtime>,
    s: &Sched,
    outcome: &Value,
    job: Option<String>,
    now: u64,
    missed: u64,
) {
    let every = s.every_ms.unwrap_or(0);
    let ran_it = outcome.get("ok").is_some();
    let failed = outcome["ok"] == false;
    let mut g = rt.automation_file().d.locked();
    if let Some(x) = g.sched.schedules.iter_mut().find(|x| x.id == s.id) {
        x.missed += missed;
        if ran_it {
            x.runs += 1;
            x.failures = if failed { x.failures + 1 } else { 0 };
            x.last_job = job;
        }
        let mut entry = outcome.clone();
        entry["at_ms"] = json!(now);
        x.log.push(entry);
        if x.log.len() > MAX_LOG {
            x.log.remove(0);
        }
        x.next_ms = if every > 0 { now + every } else { u64::MAX };
        if x.max_runs.is_some_and(|m| x.runs >= m) || every == 0 {
            x.stopped = Some("finished".into());
        } else if x.failures >= x.max_failures {
            x.stopped = Some(format!("stopped after {} consecutive failures", x.failures));
        }
    }
    drop(g);
    rt.automation_file().save();
}

/// Puts on a one-shot's log, once, that its time came before its approval.
fn note_waiting(rt: &Arc<Runtime>, s: &Sched, now: u64) {
    if s.log.iter().any(|e| e["skipped"] == NEEDS_APPROVAL) {
        return;
    }
    if let Some(x) = rt
        .automation_file()
        .d
        .locked()
        .sched
        .schedules
        .iter_mut()
        .find(|x| x.id == s.id)
    {
        x.log.push(json!({"skipped": NEEDS_APPROVAL, "at_ms": now}));
    }
    rt.automation_file().save();
}

/// One firing on a pool worker: runs the action as its creator and records the outcome. The
/// worker holds an admission and its task is committed, so the action is not refused at the door
/// and the pool work it hands on (`script.invoke`) is kept and run even after shutdown began.
/// Whatever the action returns, success or any error, is recorded as the firing's outcome. The
/// record is written only after the action returned: a graceful shutdown that lets the firing
/// finish within the bound runs it at most once; a crash, or a firing that outlives the bound,
/// can run it again after a restart (at least once).
fn fire(rt: &Arc<Runtime>, s: &Sched, now: u64, missed: u64) -> Value {
    let r = crate::runtime::state::contain(rt, "schedule", || {
        run_as(rt, &s.creator, &s.action, s.params.clone())
    });
    let (outcome, job): (Value, Option<String>) = match r {
        Some(Ok(v)) => (json!({"ok": true}), v["job"].as_str().map(String::from)),
        Some(Err(e)) => (json!({"ok": false, "code": e.code}), None),
        None => (json!({"ok": false, "code": "panic"}), None),
    };
    finish(rt, s, &outcome, job, now, missed);
    rt.packs.automation().clear_inflight(&s.id);
    outcome
}

/// Runs everything due at `now`. Each firing runs on the bounded worker pool, never on this
/// thread, and a schedule never has two firings in flight. With `wait` (the explicit
/// `schedule.tick`) the call returns each firing's outcome; the background driver does not wait.
pub fn tick(rt: &Arc<Runtime>, now: u64, wait: bool) -> Value {
    // A firing could not be recorded, and the successor would run it again: what is due stays due.
    if rt.automation_file().handed_off() {
        return json!({"ran": [], "subscriptions": []});
    }
    let due: Vec<Sched> = {
        let mut g = rt.automation_file().d.locked();
        g.sched.schedules.iter_mut().for_each(|s| {
            if s.stopped.is_none() && s.expires_ms.is_some_and(|e| e <= now) {
                s.stopped = Some("expired".into());
            }
        });
        g.sched
            .schedules
            .iter()
            .filter(|s| s.stopped.is_none() && s.next_ms <= now)
            .cloned()
            .collect()
    };
    let mut ran = vec![];
    let mut pending = vec![];
    for s in due {
        if !creator_live(rt, &s.creator) {
            let why = creator_dead_reason(rt, &s.creator);
            if let Some(x) = rt
                .automation_file()
                .d
                .locked()
                .sched
                .schedules
                .iter_mut()
                .find(|x| x.id == s.id)
            {
                x.stopped = Some(why.into());
            }
            rt.automation_file().save();
            ran.push(json!({"schedule": s.id, "outcome": {"stopped": why}}));
            continue;
        }
        if let Some(why) = lapsed_one_shot(rt, &s, now) {
            if let Some(x) = rt
                .automation_file()
                .d
                .locked()
                .sched
                .schedules
                .iter_mut()
                .find(|x| x.id == s.id)
            {
                x.stopped = Some(why.into());
                x.log.push(json!({"skipped": why, "at_ms": now}));
            }
            rt.automation_file().save();
            ran.push(json!({"schedule": s.id, "outcome": {"stopped": why}}));
            continue;
        }
        let every = s.every_ms.unwrap_or(0);
        let late = now.saturating_sub(s.next_ms);
        let missed = late.checked_div(every).unwrap_or(0);
        // Catch-up: a daemon that was away runs one catch-up call or none, never a burst.
        let skip_catchup = missed > 0 && s.catchup == "skip";
        let job_running = s.overlap == "skip"
            && s.last_job.as_ref().is_some_and(|j| {
                rt.call("job.get", json!({"job": j}))
                    .is_ok_and(|v| v["state"] == "running")
            });
        let early: Option<Value> = if skip_catchup {
            Some(json!({"skipped": "catch-up skipped", "missed": missed}))
        } else if job_running {
            Some(json!({"skipped": "previous run still running"}))
        } else if !approved(&s.action, &s.params, &s.approved_hash) {
            Some(json!({"skipped": NEEDS_APPROVAL}))
        } else {
            None
        };
        if let Some(o) = early {
            // A one-shot that is due but not yet approved must not be consumed: `finish` would
            // mark it finished (every_ms is None) and it would never run. It stays pending, for
            // at most `APPROVAL_WAIT_MS`; periodic schedules and other skips record and go on.
            if o["skipped"] == NEEDS_APPROVAL && s.every_ms.is_none() {
                note_waiting(rt, &s, now);
            } else {
                finish(rt, &s, &o, None, now, missed);
            }
            ran.push(json!({"schedule": s.id, "outcome": o}));
            continue;
        }
        // One firing per schedule at a time; the one in flight keeps its place (nothing recorded).
        if !rt.packs.automation().mark_inflight(&s.id) {
            ran.push(json!({"schedule": s.id, "outcome": {"skipped": "previous firing still in flight"}}));
            continue;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, s2) = (rt.clone(), s.clone());
        let submitted = crate::pool::submit_in(crate::pool::Class::Schedule, move || {
            let outcome = fire(&rt2, &s2, now, missed);
            let _ = tx.send(outcome);
        });
        match submitted {
            Ok(_) => pending.push((s.id.clone(), rx)),
            Err(e) => {
                // Not run: the schedule is left exactly as it was (a one-shot is not "finished",
                // a periodic one keeps its due time), so the next tick tries again.
                rt.packs.automation().clear_inflight(&s.id);
                let o = json!({"skipped": "worker pool busy", "code": e.code});
                ran.push(json!({"schedule": s.id, "outcome": o}));
            }
        }
    }
    if wait {
        for (id, rx) in pending {
            let outcome = rx
                .recv_timeout(Duration::from_millis(crate::pool::MAX_WAIT_MS))
                .unwrap_or_else(|_| json!({"skipped": "still running"}));
            ran.push(json!({"schedule": id, "outcome": outcome}));
        }
    }
    let fired = crate::events::script::fire_subs(rt, now, wait);
    json!({"ran": ran, "subscriptions": fired})
}

/// One pass of the scheduler driver, run about every 500 ms by the Automation pack's tick while
/// the pack is on (there is no thread of its own). It does work only when a schedule or a
/// subscription exists.
pub(crate) fn drive(rt: &Arc<Runtime>) {
    // Work this pass hands to the pool is admitted under the runtime.
    let Ok(admission) = rt.life.admit() else {
        return;
    };
    let _scope = admission.enter();
    let busy = {
        let g = rt.automation_file().d.locked();
        !g.sched.schedules.is_empty() || !g.sched.subs.is_empty()
    };
    if busy {
        tick(rt, now_ms(), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_withdrawn_request_is_cancelled_and_cannot_be_approved() {
        let rt = Runtime::with_state(None);
        let id = open_request(
            &rt,
            "schedule x",
            "t1",
            "session.close",
            &json!({"session": "s1"}),
            json!({"kind": "schedule", "id": "t1"}),
        )
        .expect("request");
        withdraw_request(&rt, Some(&id));
        let pending = rt
            .call("request.list", json!({"status": "pending"}))
            .unwrap();
        assert!(
            pending
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["id"] != id.as_str()),
            "{pending}"
        );
        let answered = rt.call("request.answer", json!({"id": id, "approve": true}));
        assert_eq!(answered.unwrap_err().code, "conflict");
        // Withdrawing nothing is fine.
        withdraw_request(&rt, None);
    }

    /// Expiry is wall-clock, so the test ages the stored grant in place rather than waiting.
    #[test]
    fn an_expired_token_stops_what_it_stored() {
        let rt = Runtime::new();
        let t = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "scopes": ["read"], "ttl_secs": 60}),
            )
            .unwrap();
        let mut caller = Caller::full();
        caller.scopes = vec!["read".into()];
        caller.token = t["token_id"].as_str().map(String::from);
        let creator = Some(caller);
        assert!(creator_live(&rt, &creator));
        assert!(run_as(&rt, &creator, "session.list", json!({})).is_ok());
        for g in rt.st.tokens.locked().items.iter_mut() {
            g.expires = crate::security::token::now();
        }
        assert!(!creator_live(&rt, &creator));
        // A token from another policy revision is as dead as an expired one for stored work.
        for g in rt.st.tokens.locked().items.iter_mut() {
            g.expires = crate::security::token::now() + 600;
        }
        assert!(creator_live(&rt, &creator));
        for g in rt.st.tokens.locked().items.iter_mut() {
            g.policy_revision = Some(crate::policy::POLICY_REVISION + 1);
        }
        assert!(!creator_live(&rt, &creator));
        assert_eq!(
            creator_dead_reason(&rt, &creator),
            "token predates the current policy revision; reissue it"
        );
        assert_eq!(
            run_as(&rt, &creator, "session.list", json!({}))
                .unwrap_err()
                .code,
            "auth_failed"
        );
        // A caller that never held a token (the embedder, a legacy record) is unaffected.
        assert!(creator_live(&rt, &None));
    }

    use crate::pool::{self, Class};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn one_shot(rt: &Arc<Runtime>, at: u64) -> String {
        rt.call(
            "schedule.add",
            json!({"name": "once", "action": "session.list", "params": {}, "at_ms": at}),
        )
        .unwrap()["schedule"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn state(rt: &Arc<Runtime>, id: &str) -> (Option<String>, u64, u64) {
        let g = rt.automation_file().d.locked();
        let s = g.sched.schedules.iter().find(|s| s.id == id).unwrap();
        (s.stopped.clone(), s.next_ms, s.runs)
    }

    /// A full Schedule lane rejects the firing; the one-shot schedule is not marked finished and
    /// runs on a later tick once there is room (before, a busy pool lost it).
    #[test]
    fn a_busy_lane_does_not_consume_a_one_shot_schedule() {
        let _turn = crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let rt = Runtime::new();
        let at = now_ms() + 60_000;
        let id = one_shot(&rt, at);
        let before = state(&rt, &id);
        let release = Arc::new(AtomicBool::new(false));
        let hold = |r: Arc<AtomicBool>| {
            move || {
                while !r.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        };
        for _ in 0..Class::Schedule.max_running() {
            pool::submit_in(Class::Schedule, hold(release.clone())).unwrap();
        }
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while pool::lanes()
            .0
            .iter()
            .any(|(c, r, _)| *c == Class::Schedule && *r < Class::Schedule.max_running())
        {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..Class::Schedule.max_queued() {
            pool::submit_in(Class::Schedule, hold(release.clone())).unwrap();
        }
        let out = tick(&rt, at + 1, false);
        assert_eq!(
            out["ran"][0]["outcome"]["skipped"], "worker pool busy",
            "{out}"
        );
        assert_eq!(state(&rt, &id), before, "left exactly as it was");
        release.store(true, Ordering::SeqCst);
        let idle_by = std::time::Instant::now() + Duration::from_secs(60);
        while pool::load() != (0, 0) {
            assert!(
                std::time::Instant::now() < idle_by,
                "the pool never drained"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let out = tick(&rt, at + 2, true);
        assert_eq!(out["ran"][0]["outcome"]["ok"], true, "{out}");
        let after = state(&rt, &id);
        assert_eq!(after.0.as_deref(), Some("finished"));
        assert_eq!(after.2, 1);
    }

    /// A one-shot whose action needs approval and is not approved by its due time must stay
    /// pending (not be marked finished), so it still fires once approved rather than never.
    #[test]
    fn an_unapproved_one_shot_is_not_finished_at_its_due_time() {
        let rt = Runtime::with_state(None);
        let at = now_ms() + 1000;
        let id = rt
            .call(
                "schedule.add",
                json!({"name": "once", "action": "session.close", "params": {"session": "s1"}, "at_ms": at}),
            )
            .unwrap()["schedule"]
            .as_str()
            .unwrap()
            .to_string();
        // Due, but never approved: ticking past the due time must not consume it.
        let out = tick(&rt, at + 1_000, true);
        assert_eq!(
            out["ran"][0]["outcome"]["skipped"], "needs approval",
            "{out}"
        );
        let (stopped, next, runs) = state(&rt, &id);
        assert_eq!(stopped, None, "an unapproved one-shot was marked finished");
        assert_eq!(runs, 0);
        assert_eq!(next, at, "its due time moved, so it will never fire");
    }

    fn gated_one_shot(rt: &Arc<Runtime>, at: u64) -> String {
        rt.call(
            "schedule.add",
            json!({"name": "once", "action": "session.close", "params": {"session": "s1"}, "at_ms": at}),
        )
        .unwrap()["schedule"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn an_overdue_one_shot_waits_only_so_long_for_its_approval() {
        let _turn = crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for approve in [true, false] {
            let rt = Runtime::with_state(None);
            let at = now_ms() + 60_000;
            let id = gated_one_shot(&rt, at);
            tick(&rt, at, true);
            if approve {
                rt.call("schedule.approve", json!({"id": id})).unwrap();
            }
            let out = tick(&rt, at + APPROVAL_WAIT_MS + 1, true);
            assert_eq!(
                out["ran"][0]["outcome"]["stopped"], "not approved in time",
                "{approve}: {out}"
            );
            assert_eq!(state(&rt, &id).2, 0, "it ran at a time nobody chose");
        }
    }

    /// Approved within the wait it runs; approved before its time it runs however late the
    /// daemon is, as before.
    #[test]
    fn a_one_shot_approved_in_time_still_runs() {
        let _turn = crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for (before_due, late) in [(false, 60_000), (true, APPROVAL_WAIT_MS * 30)] {
            let rt = Runtime::with_state(None);
            let at = now_ms() + 60_000;
            let id = gated_one_shot(&rt, at);
            if !before_due {
                tick(&rt, at, true);
            }
            rt.call("schedule.approve", json!({"id": id})).unwrap();
            tick(&rt, at + late, true);
            assert_eq!(state(&rt, &id).2, 1, "{before_due}");
        }
    }

    #[test]
    fn a_refused_one_shot_is_stopped_when_it_comes_due() {
        let rt = Runtime::with_state(None);
        let at = now_ms() + 60_000;
        let id = gated_one_shot(&rt, at);
        let request = rt.call("schedule.list", json!({})).unwrap()[0]["request"].clone();
        rt.call("request.answer", json!({"id": request, "approve": false}))
            .unwrap();
        tick(&rt, at, true);
        assert_eq!(state(&rt, &id).0.as_deref(), Some("refused"));
    }

    /// Finished one-shot schedules never run again; they are reclaimed when the cap is reached, so
    /// a table full of fired one-shots no longer blocks every new schedule.
    #[test]
    fn finished_one_shots_are_evicted_so_the_cap_bounds_live_schedules() {
        let rt = Runtime::with_state(None);
        {
            let mut g = rt.automation_file().d.locked();
            for i in 0..MAX_SCHEDULES {
                g.sched.schedules.push(Sched {
                    id: format!("old{i}"),
                    every_ms: None,
                    stopped: Some("finished".into()),
                    log: vec![json!({"at_ms": if i == 7 { 1 } else { 2 + i }})],
                    ..Default::default()
                });
            }
        }
        let at = now_ms() + 1000;
        let r = rt.call(
            "schedule.add",
            json!({"name": "new", "action": "session.list", "params": {}, "at_ms": at}),
        );
        assert!(
            r.is_ok(),
            "a full table of fired one-shots blocked a new schedule: {r:?}"
        );
        let g = rt.automation_file().d.locked();
        assert_eq!(g.sched.schedules.len(), MAX_SCHEDULES);
        assert!(
            !g.sched.schedules.iter().any(|s| s.id == "old7"),
            "the longest finished goes first"
        );
        assert!(g.sched.schedules.iter().any(|s| s.id == "old0"));
    }

    /// A firing whose pool task started before shutdown holds an admission, so its action is not
    /// refused at the door: it completes and its outcome is recorded (a one-shot is finished and
    /// is recorded as run: a graceful shutdown that lets the firing complete runs it at most once).
    #[test]
    fn a_firing_that_started_before_shutdown_finishes_and_is_recorded() {
        let rt = Runtime::new();
        let at = now_ms() + 60_000;
        let id = one_shot(&rt, at);
        let s = rt.automation_file().d.locked().sched.schedules[0].clone();
        assert!(rt.packs.automation().mark_inflight(&id));
        // What the pool worker holds while it runs the task.
        let admission = rt.life.admit().unwrap();
        let stopper = {
            let rt = rt.clone();
            std::thread::spawn(move || rt.shutdown(Duration::from_secs(5)))
        };
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !rt.life.stopping() {
            assert!(std::time::Instant::now() < end, "shutdown never began");
            std::thread::yield_now();
        }
        let scope = admission.enter();
        let outcome = fire(&rt, &s, at + 1, 0);
        drop(scope);
        drop(admission);
        assert_eq!(outcome["ok"], true, "{outcome}");
        let after = state(&rt, &id);
        assert_eq!(after.0.as_deref(), Some("finished"));
        assert_eq!(after.2, 1);
        let report = stopper.join().unwrap();
        assert_eq!(report.abandoned_ops, 0, "{report:?}");
    }
}
