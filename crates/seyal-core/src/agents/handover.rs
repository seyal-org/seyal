//! `agent.handover`: one agent hands a task to another, with the context it needs.
//!
//! A handover is a delegation (so the result mails back to the sender) plus a prompt built from a
//! scrubbed context pack: notes, explicit file paths, optionally git state, optionally a recap of
//! the sender's screen. No credentials and no history go along. The prompt is written to the
//! target only when it is idle and nobody is typing there; until then the handover is `queued`
//! and visible (`agent.handovers`), and it ends `undelivered` rather than writing at a bad time.

use crate::sync::LockExt;
use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{
    HUMAN_GRACE, Task,
    manifest::redact,
    now_ms,
    orch::{MAX_DEPTH, MAX_FANOUT, MAX_TASKS},
    req_str, sanitize,
};
use crate::runtime::{CallResult, Runtime, err};

/// Per-result text in an `agent.await` reply: 16 tasks of this size fit one control frame. The
/// full claimed text is `agent.handovers {task}`.
const AWAIT_RESULT_BYTES: usize = 2048;

/// How long a queued prompt waits for the target to become idle.
const DEFAULT_DELIVERY_SECS: u64 = 600;

impl Runtime {
    pub(crate) fn handover_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.handover" => self.x_handover(p),
            "agent.handovers" => self.x_handovers(p),
            "agent.result" => self.x_result(p),
            "agent.await" => self.x_await(p),
            _ => return None,
        })
    }

    fn git_state(&self, dir: &str) -> Result<String, crate::proto::ErrorBody> {
        let d = std::path::Path::new(dir);
        if !d.is_absolute() || !d.is_dir() {
            return Err(err(
                "invalid_params",
                "context.git is an existing absolute directory",
            ));
        }
        let branch = super::git_out(d, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(|e| {
            err(
                "invalid_params",
                format!("git: {}", sanitize(&e, 200, false)),
            )
        })?;
        let status = super::git_out(d, &["status", "--porcelain"]).unwrap_or_default();
        let log = super::git_out(d, &["log", "-5", "--oneline"]).unwrap_or_default();
        let lines: Vec<&str> = status.lines().take(40).collect();
        let more = status.lines().count().saturating_sub(40);
        let mut s = format!("Git state ({dir}): branch {branch}\n");
        if lines.is_empty() {
            s.push_str("working tree clean\n");
        } else {
            s.push_str(&format!("changes:\n{}\n", lines.join("\n")));
            if more > 0 {
                s.push_str(&format!("... and {more} more\n"));
            }
        }
        if !log.is_empty() {
            s.push_str(&format!("recent commits:\n{log}\n"));
        }
        Ok(redact(&s).0)
    }

    fn x_handover(self: &Arc<Self>, p: &Value) -> CallResult {
        let task_text = sanitize(req_str(p, "task")?, 8 * 1024, true);
        if task_text.trim().is_empty() {
            return Err(err("invalid_params", "task must not be empty"));
        }
        let me = self.caller_agent();
        let from = match p["from"].as_str() {
            Some(f) => f.to_string(),
            None => me.as_ref().map(|c| c.name.clone()).ok_or_else(|| {
                err(
                    "invalid_params",
                    "from is required (or call from an agent pane)",
                )
            })?,
        };
        // The agent in the caller's own pane may have no record yet; it gets one once everything
        // that can refuse the handover has passed.
        let unrecorded = me.filter(|c| c.name == from && !self.agents.locked().contains_key(&from));
        let from_session = match &unrecorded {
            Some(c) => c.session.clone(),
            None => self.x_guard(&from, p["holder"].as_str())?.1,
        };
        let depth = self.depth_of(&from) + 1;
        if depth > MAX_DEPTH {
            return Err(err(
                "limit_depth",
                format!("delegation depth is limited to {MAX_DEPTH}"),
            ));
        }
        if self.x_inner(|i| i.tasks.len()) >= MAX_TASKS {
            return Err(err("busy", "too many delegation tasks"));
        }
        let ctx = &p["context"];
        // The pack below runs as the runtime (the caller's own request implies it), so a grant
        // that does not list `context.pack` must not get files or a recap through this door.
        let packs_more = ctx["recap"] == true
            || ctx["files"].as_array().is_some_and(|f| !f.is_empty())
            || ctx["files"].as_str().is_some_and(|f| !f.is_empty());
        if packs_more && !crate::access::current().allows_action("context.pack") {
            return Err(err(
                "denied",
                "this grant does not allow context.pack, so a handover cannot carry files or a recap",
            ));
        }
        // Everything that can fail is checked before anything starts.
        let git_dir = match &ctx["git"] {
            Value::String(d) => Some(d.clone()),
            Value::Bool(true) => p["new"]["cwd"].as_str().map(String::from),
            _ => None,
        };
        let git = git_dir.as_deref().map(|d| self.git_state(d)).transpose()?;
        let (to, to_session, created) = match (p["to"].as_str(), p["new"].is_object()) {
            (Some(to), false) => {
                if to == from {
                    return Err(err("invalid_params", "cannot hand over to the same agent"));
                }
                (to.to_string(), self.x_session(to)?, false)
            }
            (None, true) => {
                let fan = self
                    .agents
                    .locked()
                    .values()
                    .filter(|a| a.parent.as_deref() == Some(from.as_str()))
                    .count();
                if fan >= MAX_FANOUT {
                    return Err(err(
                        "limit_fanout",
                        format!("an agent may have at most {MAX_FANOUT} children"),
                    ));
                }
                let mut sp = p["new"].clone();
                sp["parent"] = json!(from);
                sp["from"] = json!(from);
                let r = self.ext_call("agent.start", sp)?;
                (
                    req_str(&r, "agent")?.to_string(),
                    req_str(&r, "session")?.to_string(),
                    true,
                )
            }
            _ => {
                return Err(err(
                    "invalid_params",
                    "name the target with `to` (an agent) or `new` ({kind|argv, name?, placement?})",
                ));
            }
        };
        if let Some(c) = &unrecorded {
            self.register_pane_agent(&c.pane, &c.session);
        }
        // The pack is the handover's own payload (notes the caller supplied, paths under the
        // authorized roots), assembled for the handover the caller was authorized to make.
        let packed = crate::access::as_embedding(|| {
            self.call(
                "context.pack",
                json!({"to": to, "from": from, "task": task_text,
                    "notes": ctx["notes"].as_str().filter(|n| !n.is_empty()).unwrap_or("(none)"),
                    "files": ctx["files"].clone(),
                    "include_recap": ctx["recap"] == true}),
            )
        });
        let pack = match packed {
            Ok(v) => v,
            Err(e) => {
                if created {
                    let _ = self.x_close(&json!({"agent": to, "confirm": true}), Some(&to_session));
                }
                return Err(e);
            }
        };
        let id = self.x_inner(|i| {
            i.next_task += 1;
            let id = format!("t{}", i.next_task);
            i.tasks.insert(
                id.clone(),
                Task {
                    parent: from.clone(),
                    child: to.clone(),
                    parent_session: from_session.clone(),
                    child_session: to_session.clone(),
                    depth,
                    status: "queued".into(),
                    result: None,
                    created_ms: now_ms(),
                    summary: sanitize(task_text.lines().next().unwrap_or(""), 120, false),
                    delivery: "queued".into(),
                    kind: "handover",
                },
            );
            id
        });
        // The receiver may mail its result back even when it is not the sender's child.
        {
            let agents = self.agents.locked();
            if agents.get(&from).is_some_and(|a| a.session == from_session) {
                self.x_per(&from, &from_session, |per| {
                    per.grants.insert(to.clone());
                });
            }
        }
        let mut text = format!(
            "Handover from {from} (task {id}).\n\nTask:\n{task_text}\n\n{}",
            pack["notes"]
                .as_str()
                .filter(|n| !n.is_empty() && *n != "(none)")
                .map(|n| format!("Notes:\n{n}\n"))
                .unwrap_or_default()
        );
        if let Some(files) = pack["files"].as_array().filter(|f| !f.is_empty()) {
            let list: Vec<&str> = files.iter().filter_map(|f| f.as_str()).collect();
            text.push_str(&format!("Files: {}\n", list.join(", ")));
        }
        if let Some(r) = pack["recap"]["text"].as_str() {
            text.push_str(&format!("Recap of {from}'s screen (observed): {r}\n"));
        }
        if let Some(g) = &git {
            text.push_str(g);
        }
        text.push_str(&format!(
            "\nWhen finished, report back to {from}: $SEYAL_CLI agent result --task {id} \"<what you did, in a few lines>\"\n"
        ));
        let secs = p["delivery_timeout_secs"]
            .as_u64()
            .unwrap_or(DEFAULT_DELIVERY_SECS)
            .clamp(1, 3600);
        self.deliver_when_ready(&to, &to_session, &text, Some(id.clone()), secs);
        self.emit(
            "agent.handover",
            json!({"task": id, "from": from, "to": to, "created": created}),
        );
        Ok(
            json!({"task": id, "from": from, "to": to, "created": created, "depth": depth,
            "delivery": "queued",
            "included": pack["included"], "excluded": pack["excluded"], "redacted": pack["redacted"],
            "next": "agent.handovers {task} shows delivery; agent.wait {agents:[to]} and agent.read {agent:to} follow the work; the result arrives as mail to the sender"}),
        )
    }

    /// Writes `text` to `agent` once it is idle and no person is typing there. Gives up after
    /// `secs`, or when the grant that asked for it has ended. With a task, the task records what
    /// happened.
    pub(crate) fn deliver_when_ready(
        self: &Arc<Self>,
        agent: &str,
        session: &str,
        text: &str,
        task: Option<String>,
        secs: u64,
    ) {
        let weak = Arc::downgrade(self);
        let grant = Self::grant_token();
        let (agent, session, text) = (agent.to_string(), session.to_string(), text.to_string());
        self.life.spawn("seyal-handover", move |life| {
            let end = std::time::Instant::now() + Duration::from_secs(secs);
            let mark = |rt: &Arc<Runtime>, status: &str, delivery: &str| {
                if let Some(t) = &task {
                    rt.x_inner(|i| {
                        if let Some(x) = i.tasks.get_mut(t)
                            && x.status == "queued"
                        {
                            x.status = status.into();
                            x.delivery = delivery.into();
                        } else if let Some(x) = i.tasks.get_mut(t) {
                            x.delivery = delivery.into();
                        }
                    });
                }
            };
            loop {
                let Some(rt) = weak.upgrade() else { return };
                if grant.as_ref().is_some_and(|g| !rt.grant_alive(g)) {
                    mark(&rt, "undelivered", "refused");
                    return;
                }
                let idle = match rt.x_state_in_session(&agent, Some(&session)) {
                    Ok((view, _)) => crate::agents::ready(&view),
                    Err(ref e) if super::transient_state_error(e) => false,
                    Err(_) => {
                        mark(&rt, "undelivered", "agent_gone");
                        return;
                    }
                };
                let human_busy = rt
                    .get(&session)
                    .ok()
                    .and_then(|s| s.human_idle())
                    .is_some_and(|d| d < HUMAN_GRACE);
                if idle && !human_busy {
                    match rt.ext_prompt(
                        json!({"agent": agent, "text": text}),
                        Some(&session),
                        true,
                        grant.as_deref(),
                    ) {
                        Ok(_) => {
                            mark(&rt, "running", "delivered");
                            rt.emit(
                                "agent.handover_delivered",
                                json!({"task": task, "agent": agent}),
                            );
                            return;
                        }
                        // A person started typing or the agent changed state between the checks.
                        Err(e)
                            if super::transient_state_error(&e)
                                || matches!(
                                    e.code.as_str(),
                                    "human_active" | "blocked" | "not_ready"
                                ) => {}
                        Err(e) if matches!(e.code.as_str(), "agent_replaced" | "not_found") => {
                            mark(&rt, "undelivered", "agent_gone");
                            return;
                        }
                        Err(_) => {
                            mark(&rt, "undelivered", "refused");
                            return;
                        }
                    }
                }
                if std::time::Instant::now() >= end {
                    mark(&rt, "undelivered", "timed_out");
                    rt.emit(
                        "agent.handover_undelivered",
                        json!({"task": task, "agent": agent}),
                    );
                    return;
                }
                drop(rt);
                if !life.sleep(Duration::from_millis(250)) {
                    return;
                }
            }
        });
    }

    fn x_handovers(self: &Arc<Self>, p: &Value) -> CallResult {
        let want = p["task"].as_str();
        let mut rows: Vec<(u64, Value)> = self.x_inner(|i| {
            i.tasks
                .iter()
                .filter(|(id, t)| t.kind == "handover" && want.is_none_or(|w| w == id.as_str()))
                .map(|(id, t)| {
                    (
                        t.created_ms,
                        json!({"task": id, "from": t.parent, "to": t.child, "summary": t.summary,
                            "status": t.status, "delivery": t.delivery, "depth": t.depth,
                            "age_ms": now_ms().saturating_sub(t.created_ms),
                            "result": t.result.as_ref().map(|(r, at)| json!({"text": r, "at_ms": at, "source": "claimed"}))}),
                    )
                })
                .collect()
        });
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        if let Some(w) = want {
            return rows
                .into_iter()
                .next()
                .map(|r| r.1)
                .ok_or_else(|| err("not_found", format!("no handover {w}")));
        }
        Ok(json!(rows.into_iter().map(|r| r.1).collect::<Vec<_>>()))
    }

    /// The state of one task as an orchestrator needs it, correlated to the exact task: `done`
    /// only when the receiver reported a result; an ended receiver without one is `orphaned`, never
    /// done. `child_state` is the receiver's observed agent state, if it still exists.
    fn task_status(
        status: &str,
        delivery: &str,
        has_result: bool,
        child_state: Option<&str>,
    ) -> &'static str {
        match (status, has_result, child_state) {
            (_, true, _) | ("result_ready", ..) => "done",
            ("undelivered", ..) => "undelivered",
            ("closed", ..) => "orphaned",
            (_, _, Some("done" | "failed")) | (_, _, None) => "orphaned",
            (_, _, Some("blocked")) => "blocked",
            ("queued", ..) => "queued",
            _ if delivery == "queued" => "queued",
            _ => "working",
        }
    }

    /// `agent.await {tasks, mode?, timeout_ms?}`: blocks until `any` or `all` of the tasks reach
    /// an outcome, or the timeout passes. Outcomes are `done`, `blocked`, `undelivered` and
    /// `orphaned`; a blocked receiver returns at once, because only a person answers it. Results
    /// are the receiver's own claim: labelled `claimed` and `untrusted`, bounded, never run. At
    /// the timeout the unfinished tasks come back as `pending`, so the caller loops with short
    /// calls.
    fn x_await(self: &Arc<Self>, p: &Value) -> CallResult {
        let ids: Vec<String> = p["tasks"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty()
            || ids.len() > 16
            || ids.len() != p["tasks"].as_array().map_or(0, |a| a.len())
        {
            return Err(err("invalid_params", "tasks: 1 to 16 task ids"));
        }
        let all = match p["mode"].as_str().unwrap_or("all") {
            "all" => true,
            "any" => false,
            _ => return Err(err("invalid_params", "mode is any or all")),
        };
        let timeout =
            Duration::from_millis(p["timeout_ms"].as_u64().unwrap_or(60_000).min(600_000));
        let known = self.x_inner(|i| ids.iter().all(|t| i.tasks.contains_key(t)));
        if !known {
            return Err(err("not_found", "no such task among tasks"));
        }
        let end = std::time::Instant::now() + timeout;
        loop {
            let mut done = vec![];
            let mut pending = vec![];
            for id in &ids {
                let Some((child, status, delivery, result, from)) = self.x_inner(|i| {
                    i.tasks.get(id).map(|t| {
                        (
                            t.child.clone(),
                            t.status.clone(),
                            t.delivery.clone(),
                            t.result.clone(),
                            t.parent.clone(),
                        )
                    })
                }) else {
                    return Err(err("not_found", format!("task {id} is gone")));
                };
                let child_state = self
                    .x_state(&child)
                    .ok()
                    .and_then(|(v, _)| v["state"].as_str().map(String::from));
                let outcome =
                    Self::task_status(&status, &delivery, result.is_some(), child_state.as_deref());
                let row = json!({"task": id, "from": from, "to": child, "status": outcome,
                    "result": result.as_ref().map(|(r, at)| json!({"text": sanitize(r, AWAIT_RESULT_BYTES, true), "truncated": r.len() > AWAIT_RESULT_BYTES, "at_ms": at, "source": "claimed", "untrusted": true})),
                    "now": {"state": child_state},
                    "next": (outcome == "blocked").then(|| format!("a person answers it: agent.blocked {{agent:{child}}}, then agent.answer"))});
                if matches!(outcome, "done" | "blocked" | "undelivered" | "orphaned") {
                    done.push(row);
                } else {
                    pending.push(row);
                }
            }
            let blocked = done.iter().any(|r| r["status"] == "blocked");
            let finished = if all {
                pending.is_empty()
            } else {
                !done.is_empty()
            };
            if finished || blocked || std::time::Instant::now() >= end {
                return Ok(
                    json!({"done": done, "pending": pending, "timed_out": !finished && !blocked,
                    "note": "a result is the receiver's claim, not evidence; done means it reported, not that the work is correct"}),
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// `agent.result`: the receiver of a task reports back. Same as `agent.delegation_result`,
    /// but the caller's own pane identity stands in for the token.
    fn x_result(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let text = req_str(p, "result")?;
        let (child, child_session) = self
            .x_inner(|i| {
                i.tasks
                    .get(id)
                    .map(|t| (t.child.clone(), t.child_session.clone()))
            })
            .ok_or_else(|| err("not_found", format!("no task {id}")))?;
        let me = self.caller_agent().map(|c| c.name);
        let token = match (&me, p["token"].as_str()) {
            (Some(m), _) if *m == child => {
                let sid = self.x_session(&child)?;
                self.check_agent_session(&child, &sid, Some(&child_session))?;
                self.x_inner(|i| {
                    i.per
                        .get(&child)
                        .filter(|per| per.session == sid)
                        .map(|per| per.token.clone())
                        .ok_or_else(|| err("not_found", "task receiver is no longer available"))
                })?
            }
            (_, Some(t)) => t.to_string(),
            _ => {
                return Err(err(
                    "denied",
                    "only the task's receiver can report its result",
                ));
            }
        };
        self.ext_call(
            "agent.delegation_result",
            json!({"task": id, "token": token, "result": text}),
        )
    }
}
