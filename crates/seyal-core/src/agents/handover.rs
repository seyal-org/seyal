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
    HUMAN_GRACE,
    manifest::redact,
    now_ms,
    orch::{MAX_DEPTH, MAX_FANOUT},
    req_str, sanitize,
    task::add_task_state_fields,
};
use crate::runtime::{CallResult, Runtime, err};

mod delivery_receipt;

use delivery_receipt::mark_handover_uncertain;

fn compact_handover_text(row: &mut Value, text_budget: usize) -> bool {
    let mut budget = text_budget;
    let mut clipped = false;
    if let Some(text) = row.get_mut("summary")
        && super::task_await::clip_task_text(text, &mut budget)
    {
        clipped = true;
    }
    for key in ["result", "inferred"] {
        if let Some(text) = row.get_mut(key).and_then(|v| v.get_mut("text"))
            && super::task_await::clip_task_text(text, &mut budget)
        {
            row[key]["truncated"] = json!(true);
            clipped = true;
        }
    }
    if let Some(reason) = row
        .get_mut("needs_attention")
        .and_then(|v| v.get_mut("reason"))
        && super::task_await::clip_task_text(reason, &mut budget)
    {
        clipped = true;
    }
    clipped
}

fn handover_core_row(row: &Value) -> Value {
    let result = &row["result"];
    let inferred = &row["inferred"];
    let mut core = json!({
        "task": row["task"], "from": row["from"], "to": row["to"],
        "status": row["status"], "delivery": row["delivery"], "truncated": true,
        "state_id": row["state_id"], "state_word": row["state_word"], "state_priority": row["state_priority"]
    });
    let Some(fields) = core.as_object_mut() else {
        return Value::Null;
    };
    for key in [
        "summary",
        "timed_out",
        "result_pending_settlement",
        "outcome_age_ms",
    ] {
        if !row[key].is_null() && row[key] != false && row[key] != "" {
            fields.insert(key.to_owned(), row[key].clone());
        }
    }
    if !row["needs_attention"].is_null() {
        fields.insert(
            "needs_attention".into(),
            json!({"kind": row["needs_attention"]["kind"],
                "reason": row["needs_attention"]["reason"], "since_ms": row["needs_attention"]["since_ms"]}),
        );
    }
    if !result.is_null() {
        fields.insert(
            "result".into(),
            json!({"text": result["text"], "at_ms": result["at_ms"], "source": result["source"],
                "untrusted": result["untrusted"], "truncated": true}),
        );
    }
    if !inferred.is_null() {
        fields.insert(
            "inferred".into(),
            json!({"text": inferred["text"], "inferred": inferred["inferred"],
                "source": inferred["source"], "untrusted": inferred["untrusted"],
                "at_ms": inferred["at_ms"], "truncated": true}),
        );
    }
    core
}

fn handover_minimal_row(row: &Value) -> Value {
    let mut core = json!({
        "task": row["task"], "from": row["from"], "to": row["to"],
        "status": row["status"], "delivery": row["delivery"], "truncated": true,
        "state_id": row["state_id"], "state_word": row["state_word"], "state_priority": row["state_priority"]
    });
    if row["result_pending_settlement"] == true
        && let Some(fields) = core.as_object_mut()
    {
        fields.insert("result_pending_settlement".into(), json!(true));
    }
    core
}

fn bounded_handovers(mut rows: Vec<Value>) -> Option<Value> {
    let mut result = Value::Array(rows.clone());
    if super::task_await::task_response_fits(&result) {
        return Some(result);
    }
    let per_row = 8192 / rows.len().max(1);
    for row in &mut rows {
        if compact_handover_text(row, per_row) {
            row["truncated"] = json!(true);
        }
    }
    result = Value::Array(rows.clone());
    if super::task_await::task_response_fits(&result) {
        return Some(result);
    }
    result = Value::Array(rows.iter().map(handover_core_row).collect());
    if super::task_await::task_response_fits(&result) {
        return Some(result);
    }
    result = Value::Array(rows.iter().map(handover_minimal_row).collect());
    if super::task_await::task_response_fits(&result) {
        return Some(result);
    }
    // Keep the existing bounded summary available in an exceptionally large page.
    // Prefer the word when there is only room for part of the additive state.
    for key in ["state_priority", "state_id", "state_word"] {
        for row in result.as_array_mut().into_iter().flatten() {
            if let Some(fields) = row.as_object_mut() {
                fields.remove(key);
            }
        }
        if super::task_await::task_response_fits(&result) {
            return Some(result);
        }
    }
    None
}

struct BareDelivery(std::sync::Weak<Runtime>);

impl Drop for BareDelivery {
    fn drop(&mut self) {
        if let Some(rt) = self.0.upgrade() {
            rt.x_team(|state| state.bare_deliveries -= 1);
        }
    }
}

impl Runtime {
    pub(crate) fn handover_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.handover.preview" => self.handover_preview_call(p),
            "agent.handover" => {
                let run = |params: &Value| {
                    let from = p["from"]
                        .as_str()
                        .map(String::from)
                        .or_else(|| self.caller_agent().map(|c| c.name))
                        .unwrap_or_else(|| "client".into());
                    self.with_task_budget("agent.handover", &from, params, || {
                        self.x_handover(params)
                    })
                };
                if p.get("preview_id").is_some() {
                    if p["preview_id"].as_str().is_none_or(str::is_empty) {
                        return Some(Err(crate::runtime::err(
                            "invalid_params",
                            "preview_id must be a non-empty string",
                        )));
                    }
                    self.consume_handover_preview(p).and_then(|receipt| {
                        let mut bound = p.clone();
                        bound["expected_target_identity"] = json!([
                            receipt.destination_identity.0,
                            receipt.destination_identity.1
                        ]);
                        bound["expected_source_identity"] = receipt.source_identity;
                        run(&bound)
                    })
                } else {
                    run(p)
                }
            }
            "agent.handovers" => self.x_handovers(p),
            "agent.result" => self.x_result(p),
            _ => return None,
        })
    }

    pub(super) fn git_state(&self, dir: &str) -> Result<String, crate::proto::ErrorBody> {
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

    /// `agent.handover` is an `agent.task` with a handover's wording and limits: it builds the
    /// task request and starts it through the one path that starts work (`start_task`).
    fn x_handover(self: &Arc<Self>, p: &Value) -> CallResult {
        let task_text = sanitize(req_str(p, "task")?, 8 * 1024, true);
        if task_text.trim().is_empty() {
            return Err(err("invalid_params", "task must not be empty"));
        }
        let from = match p["from"].as_str() {
            Some(f) => f.to_string(),
            None => self.caller_agent().map(|c| c.name).ok_or_else(|| {
                err(
                    "invalid_params",
                    "from is required (or call from an agent pane)",
                )
            })?,
        };
        self.check_sender(&from)?;
        let depth = self.depth_of(&from) + 1;
        if depth > MAX_DEPTH {
            return Err(err(
                "limit_depth",
                format!("delegation depth is limited to {MAX_DEPTH}"),
            ));
        }
        let mut req = json!({"task": p["task"], "from": from, "context": p["context"],
            "holder": p["holder"], "delivery_timeout_secs": p["delivery_timeout_secs"],
            "access": p["access"], "share": p["share"], "worktree": p["worktree"],
            "expected_target_identity": p["expected_target_identity"],
            "expected_source_identity": p["expected_source_identity"]});
        match (p["to"].as_str(), p["new"].is_object()) {
            (Some(to), false) => {
                if to == from {
                    return Err(err("invalid_params", "cannot hand over to the same agent"));
                }
                req["to"] = json!(to);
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
                req["new"] = p["new"].clone();
            }
            _ => {
                return Err(err(
                    "invalid_params",
                    "name the target with `to` (an agent) or `new` ({kind|argv, name?, placement?})",
                ));
            }
        }
        let r = self.start_task(&req, super::task_shape::Shape::Handover)?;
        let (to, created) = (r["to"].clone(), r["created"].clone());
        let pack = &r["_pack"];
        self.emit(
            "agent.handover",
            json!({"task": r["task"], "from": from, "to": to, "created": created}),
        );
        let mut response = json!({"task":r["task"],"from":from,"to":to,"created":created,"depth":r["depth"],
            "delivery":"queued","included":pack["included"],"excluded":pack["excluded"],"redacted":pack["redacted"],
            "next":"agent.handovers {task} shows delivery; agent.wait {agents:[to]} and agent.read {agent:to} follow the work; the result arrives as mail to the sender"});
        if r["warning"].is_string() {
            response["warning"] = r["warning"].clone();
        }
        if r["mixed_changes"] == true {
            response["mixed_changes"] = json!(true);
        }
        Ok(response)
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
        self.deliver_when_ready_inner(agent, session, text, task, secs, None);
    }

    pub(crate) fn deliver_initial_prompt_when_ready(
        self: &Arc<Self>,
        agent: &str,
        session: &str,
        run_id: &str,
        text: &str,
        secs: u64,
    ) {
        self.seed_initial_prompt_receipt(agent, session, run_id, "waiting", "awaiting_readiness");
        self.deliver_when_ready_inner(agent, session, text, None, secs, Some(run_id.to_string()));
    }

    fn seed_initial_prompt_receipt(
        &self,
        agent: &str,
        session: &str,
        run_id: &str,
        status: &str,
        reason: &str,
    ) {
        let agents = self.agents.locked();
        let Some(current) = agents.get(agent) else {
            return;
        };
        if current.session != session || current.run.id != run_id {
            return;
        }
        let mut inner = self.ext.inner.locked();
        let per = inner
            .per
            .entry(agent.to_string())
            .or_insert_with(|| super::Per::new(session));
        if per.session != session {
            return;
        }
        *per.slots.get_mut::<super::view::InitialPromptReceipt>() =
            super::view::InitialPromptReceipt {
                run_id: run_id.to_string(),
                status: status.to_string(),
                reason: reason.to_string(),
            };
    }

    fn update_initial_prompt_receipt(
        &self,
        agent: &str,
        session: &str,
        run_id: &str,
        status: &str,
        reason: &str,
    ) {
        let agents = self.agents.locked();
        let Some(current) = agents.get(agent) else {
            return;
        };
        if current.session != session || current.run.id != run_id {
            return;
        }
        let mut inner = self.ext.inner.locked();
        let Some(per) = inner
            .per
            .get_mut(agent)
            .filter(|per| per.session == session)
        else {
            return;
        };
        *per.slots.get_mut::<super::view::InitialPromptReceipt>() =
            super::view::InitialPromptReceipt {
                run_id: run_id.to_string(),
                status: status.to_string(),
                reason: reason.to_string(),
            };
    }

    fn deliver_when_ready_inner(
        self: &Arc<Self>,
        agent: &str,
        session: &str,
        text: &str,
        task: Option<String>,
        secs: u64,
        initial_prompt_run: Option<String>,
    ) {
        let weak = Arc::downgrade(self);
        let bare_delivery = task.is_none().then(|| {
            self.x_team(|state| state.bare_deliveries += 1);
            BareDelivery(weak.clone())
        });
        let grant = Self::grant_token();
        let teamwork_epoch = self.teamwork_epoch();
        let (agent, session, text) = (agent.to_string(), session.to_string(), text.to_string());
        self.life.spawn("seyal-handover", move |life| {
            let _bare_delivery = bare_delivery;
            let end = std::time::Instant::now() + Duration::from_secs(secs);
            let initial_update = |rt: &Arc<Runtime>, status: &str, reason: &str| {
                if let Some(run_id) = &initial_prompt_run {
                    rt.update_initial_prompt_receipt(&agent, &session, run_id, status, reason);
                }
            };
            // A task that is cancelled, past its deadline or otherwise ended is never delivered:
            // the status is read and claimed under one lock, right before the text is written.
            let mark = |rt: &Arc<Runtime>, status: &str, delivery: &str| {
                if let Some(t) = &task {
                    rt.x_team(|i| {
                        let Some(x) = i.tasks.get_mut(t) else { return };
                        if x.ext
                            .as_ref()
                            .is_some_and(|ext| ext.close_pending.is_some())
                        {
                            return;
                        }
                        if super::task::is_terminal(&x.status) {
                            return;
                        }
                        if x.status == "queued"
                            || (x.status == "running" && x.delivery == "delivering")
                        {
                            // Worker lifetime is independent of the assignment. A deadline
                            // or refused prompt remains terminal even for a live delegate.
                            x.status = status.into();
                            if status == "undelivered"
                                && let Some(ext) = x.ext.as_mut()
                            {
                                // Every call to this branch is before `ext_prompt`; these
                                // outcomes prove that no prompt was sent.
                                ext.writer_held = Some(false);
                            }
                        }
                        x.delivery = delivery.into();
                    });
                }
            };
            let still_wanted = |rt: &Arc<Runtime>| match &task {
                None => true,
                Some(t) => rt.x_team(|i| {
                    i.tasks.get(t).is_some_and(|x| {
                        matches!(x.status.as_str(), "queued" | "running")
                            && (x.status != "running" || x.delivery == "delivering")
                            && !x
                                .ext
                                .as_ref()
                                .is_some_and(|ext| ext.close_pending.is_some())
                            && !x
                                .ext
                                .as_ref()
                                .and_then(|e| e.deadline_ms)
                                .is_some_and(|deadline| super::now_ms() >= deadline)
                    })
                }),
            };
            let deadline_elapsed = |rt: &Arc<Runtime>| {
                task.as_ref().is_some_and(|t| {
                    rt.x_team(|i| {
                        i.tasks
                            .get(t)
                            .and_then(|x| x.ext.as_ref())
                            .and_then(|e| e.deadline_ms)
                            .is_some_and(|deadline| super::now_ms() >= deadline)
                    })
                })
            };
            let scope_matches = |rt: &Arc<Runtime>| match &task {
                None => true,
                Some(t) => {
                    let expected = rt.x_team(|i| {
                        i.tasks
                            .get(t)
                            .and_then(|x| x.ext.as_ref())
                            .and_then(|e| e.directory_identity)
                    });
                    let actual = super::task_scope::target_cwd(rt, &agent, &session)
                        .and_then(|cwd| super::task_scope::physical_identity(&cwd));
                    expected.is_some() && expected == actual
                }
            };
            let claim = |rt: &Arc<Runtime>| match &task {
                None => true,
                Some(t) => rt.x_team(|i| match i.tasks.get_mut(t) {
                    Some(x)
                        if x.status == "queued"
                            && !x
                                .ext
                                .as_ref()
                                .and_then(|e| e.deadline_ms)
                                .is_some_and(|deadline| super::now_ms() >= deadline) =>
                    {
                        x.status = "running".into();
                        x.delivery = "delivering".into();
                        true
                    }
                    Some(x) if x.status == "queued" => {
                        x.status = "deadline".into();
                        x.delivery = "not_sent".into();
                        false
                    }
                    _ => false,
                }),
            };
            let unclaim = |rt: &Arc<Runtime>| {
                if let Some(t) = &task {
                    rt.x_team(|i| {
                        if let Some(x) = i.tasks.get_mut(t)
                            && x.status == "running"
                            && x.delivery == "delivering"
                            && !x
                                .ext
                                .as_ref()
                                .is_some_and(|ext| ext.close_pending.is_some())
                        {
                            x.status = "queued".into();
                            x.delivery = "queued".into();
                        }
                    });
                }
            };
            // A person's unsent draft holds delivery (nothing is typed); after `draft_wait` the
            // task shows `waiting_for_person` until the draft is sent or cleared.
            let mut last_state = String::from("unknown");
            let mut draft_since: Option<std::time::Instant> = None;
            let mut waiting = false;
            let same_run = |rt: &Runtime| match &task {
                None => true,
                Some(t) => {
                    let expected = rt.x_team(|i| {
                        i.tasks.get(t).map(|x| {
                            (
                                x.child_session.clone(),
                                x.ext.as_ref().and_then(|e| e.run_id.clone()),
                            )
                        })
                    });
                    let current = rt
                        .agents
                        .locked()
                        .get(&agent)
                        .map(|a| (a.session.clone(), a.run.id.clone()));
                    expected.as_ref().is_some_and(|(expected_session, run)| {
                        current.as_ref().is_some_and(|(now_session, now_run)| {
                            expected_session == now_session
                                && *expected_session == session
                                && run.as_ref().is_none_or(|id| id == now_run)
                        })
                    })
                }
            };
            loop {
                let Some(rt) = weak.upgrade() else { return };
                let Ok(admission) = life.admit() else {
                    initial_update(&rt, "uncertain", "delivery_worker_stopped");
                    drop(rt);
                    if !life.sleep(Duration::from_millis(250)) {
                        return;
                    }
                    continue;
                };
                let scope = admission.enter();
                if !still_wanted(&rt) {
                    return;
                }
                if task.is_some()
                    && (rt.pack_state("teamwork") == crate::packs::PackState::Off
                        || rt.teamwork_epoch() != teamwork_epoch)
                {
                    if let Some(t) = &task {
                        rt.suspend_task(t);
                    }
                    return;
                }
                if !same_run(&rt) {
                    if task.is_some() {
                        mark(&rt, "undelivered", "agent_gone");
                    }
                    initial_update(&rt, "undelivered", "agent_gone");
                    return;
                }
                if !scope_matches(&rt) {
                    mark(&rt, "undelivered", "target_scope_changed");
                    return;
                }
                if grant.as_ref().is_some_and(|g| !rt.grant_alive(g)) {
                    mark(&rt, "undelivered", "refused");
                    initial_update(&rt, "undelivered", "refused");
                    return;
                }
                let draft = rt.draft_present(&agent, &session, true).unwrap_or(false);
                if draft {
                    let since = *draft_since.get_or_insert_with(std::time::Instant::now);
                    // Shown before the deadline, so a short deadline still reports the wait.
                    let limit = Duration::from_secs(
                        (rt.setting_int("agent.draft_wait_secs").max(1) as u64)
                            .min((secs / 2).max(1)),
                    );
                    if !waiting && since.elapsed() >= limit {
                        waiting = true;
                        mark(&rt, "queued", "waiting_for_person");
                        initial_update(&rt, "waiting", "person_draft");
                        rt.emit(
                            "agent.waiting_for_person",
                            json!({"task": task, "agent": agent, "reason": "person_draft"}),
                        );
                    }
                } else {
                    draft_since = None;
                    if waiting {
                        waiting = false;
                        mark(&rt, "queued", "queued");
                        initial_update(&rt, "waiting", "awaiting_readiness");
                    }
                }
                let mut evidence = None;
                let idle = match rt.x_state_in_session(&agent, Some(&session)) {
                    Ok((view, _)) => {
                        if let Some(task) = task.as_deref() {
                            rt.track_queued_attention(task, &view);
                        }
                        evidence = rt.readiness_evidence(&view);
                        last_state = view["lifecycle_state"]
                            .as_str()
                            .unwrap_or("unknown")
                            .to_string();
                        evidence.is_some()
                    }
                    Err(ref e) if super::transient_state_error(e) => false,
                    Err(_) => {
                        mark(&rt, "undelivered", "agent_gone");
                        initial_update(&rt, "undelivered", "agent_gone");
                        return;
                    }
                };
                let human_busy = rt
                    .get(&session)
                    .ok()
                    .and_then(|s| s.human_idle())
                    .is_some_and(|d| d < HUMAN_GRACE);
                // A draft is checked before the claim, so the task never shows `delivering`
                // while a person's text is in the way.
                if idle && !human_busy && !draft {
                    if !claim(&rt) {
                        return;
                    }
                    if task.is_some()
                        && (rt.pack_state("teamwork") == crate::packs::PackState::Off
                            || rt.teamwork_epoch() != teamwork_epoch)
                    {
                        if let Some(t) = &task {
                            rt.suspend_task_not_sent(t);
                        }
                        return;
                    }
                    if !same_run(&rt) {
                        unclaim(&rt);
                        if task.is_some() {
                            mark(&rt, "undelivered", "agent_gone");
                        }
                        return;
                    }
                    if let Some(t) = &task {
                        let dependencies = rt.x_team(|i| {
                            i.tasks
                                .get(t)
                                .and_then(|x| x.ext.as_ref())
                                .map(|e| e.after.clone())
                                .unwrap_or_default()
                        });
                        let moved = dependencies
                            .iter()
                            .find_map(|dependency| rt.dependency_evidence(dependency).err());
                        if let Some(why) = moved {
                            // The claim must remain ours until the terminal refusal is recorded.
                            // Releasing it first would strand the task in the queue.
                            let changed = rt.x_team(|i| {
                                if let Some(x) = i.tasks.get_mut(t)
                                    && x.status == "running"
                                    && x.delivery == "delivering"
                                {
                                    x.status = "dependency_failed".into();
                                    x.delivery = "not_sent".into();
                                    if let Some(ext) = x.ext.as_mut() {
                                        ext.delivery_note = Some("dependency_failed".into());
                                        ext.close_note = Some(json!({"why": why.message}));
                                    }
                                    true
                                } else {
                                    false
                                }
                            });
                            if changed {
                                rt.persist_task(t);
                            }
                            return;
                        }
                    }
                    if let Some(t) = &task
                        && rt.persist_task_checked(t).is_err()
                    {
                        rt.x_team(|i| {
                            if let Some(x) = i.tasks.get_mut(t)
                                && x.status == "running"
                                && x.delivery == "delivering"
                            {
                                x.status = "undelivered".into();
                                x.delivery = "persistence_unavailable".into();
                                if let Some(ext) = x.ext.as_mut() {
                                    ext.delivery_note = Some("persistence_unavailable".into());
                                }
                            }
                        });
                        rt.persist_task(t);
                        return;
                    }
                    if deadline_elapsed(&rt) {
                        mark(&rt, "deadline", "not_sent");
                        return;
                    }
                    if !scope_matches(&rt) {
                        mark(&rt, "undelivered", "target_scope_changed");
                        return;
                    }
                    if !still_wanted(&rt) {
                        if deadline_elapsed(&rt) {
                            mark(&rt, "deadline", "not_sent");
                        }
                        return;
                    }
                    let correlate_task = task.as_ref().filter(|t| {
                        rt.x_team(|i| {
                            i.tasks
                                .get(*t)
                                .and_then(|x| x.ext.as_ref())
                                .is_some_and(|e| e.correlate_reply)
                        })
                    });
                    let prompt = json!({"agent": agent, "text": text});
                    if task.is_some()
                        && (rt.pack_state("teamwork") == crate::packs::PackState::Off
                            || rt.teamwork_epoch() != teamwork_epoch)
                    {
                        if let Some(t) = &task {
                            rt.suspend_task_not_sent(t);
                        }
                        return;
                    }
                    let sent = if let Some(task_id) = correlate_task {
                        rt.ext_task_prompt(prompt, Some(&session), true, grant.as_deref(), task_id)
                    } else {
                        rt.ext_prompt(prompt, Some(&session), true, grant.as_deref())
                    };
                    match sent {
                        Ok(sent) => {
                            if let Some(t) = &task {
                                let generation = sent["submission"]["generation"].as_u64();
                                rt.x_team(|i| {
                                    if let Some(x) = i.tasks.get_mut(t).and_then(|x| x.ext.as_mut())
                                    {
                                        x.submission = generation;
                                        x.ready_evidence = evidence.clone();
                                    }
                                });
                                if rt.persist_task_checked(t).is_err() {
                                    rt.x_team(|i| {
                                        if let Some(x) = i.tasks.get_mut(t) {
                                            mark_handover_uncertain(
                                                x,
                                                "delivery receipt could not be synced",
                                                false,
                                            );
                                        }
                                    });
                                    rt.persist_task(t);
                                    return;
                                }
                                let _ = rt.reconcile_pending_provider_stop(t);
                            }
                            mark(&rt, "running", "delivered");
                            initial_update(&rt, "delivered", "prompt_written");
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
                                    "human_active" | "person_draft" | "blocked" | "not_ready"
                                ) =>
                        {
                            unclaim(&rt);
                            let reason = match e.code.as_str() {
                                "human_active" | "person_draft" => "person_active",
                                "blocked" => "blocked",
                                _ => "awaiting_readiness",
                            };
                            initial_update(&rt, "waiting", reason);
                            if waiting {
                                mark(&rt, "queued", "waiting_for_person");
                            }
                        }
                        Err(e) if matches!(e.code.as_str(), "agent_replaced" | "not_found") => {
                            mark(&rt, "undelivered", "agent_gone");
                            initial_update(&rt, "undelivered", "agent_gone");
                            return;
                        }
                        Err(e) => {
                            if let Some(t) = &task {
                                rt.x_team(|i| {
                                    if let Some(x) = i.tasks.get_mut(t) {
                                        mark_handover_uncertain(x, &e.code, true);
                                    }
                                });
                                rt.persist_task(t);
                            }
                            initial_update(&rt, "uncertain", &e.code);
                            rt.emit(
                                "agent.handover_uncertain",
                                json!({"task": task, "agent": agent, "code": e.code}),
                            );
                            return;
                        }
                    }
                }
                if std::time::Instant::now() >= end {
                    // The text was never typed. A person's draft is the reason when one was in
                    // the way, so the orchestrator and the person are told the true cause.
                    let why = if draft { "person_draft" } else { "timed_out" };
                    if let Some(t) = &task {
                        // The wait ended at its deadline: say what the agent last showed.
                        let note = format!("deadline: the agent last read {last_state}");
                        rt.x_team(|i| {
                            if let Some(x) = i.tasks.get_mut(t).and_then(|x| x.ext.as_mut()) {
                                x.ready_evidence = Some(note);
                            }
                        });
                    }
                    mark(&rt, "undelivered", why);
                    initial_update(&rt, "undelivered", why);
                    rt.emit(
                        "agent.handover_undelivered",
                        json!({"task": task, "agent": agent, "reason": why}),
                    );
                    return;
                }
                drop(scope);
                drop(admission);
                drop(rt);
                if !life.sleep(Duration::from_millis(250)) {
                    return;
                }
            }
        });
    }

    fn x_handovers(self: &Arc<Self>, p: &Value) -> CallResult {
        let want = p["task"].as_str();
        let mut rows: Vec<_> = self.x_team(|i| {
            i.tasks
                .iter()
                .filter(|(id, t)| t.kind == "handover" && want.is_none_or(|w| w == id.as_str()))
                .map(|(id, t)| {
                    let ext = t.ext.as_deref();
                    let result = t.result.as_ref().map(|(text, at)| (Some(text), *at))
                        .or_else(|| ext?.restored_result_at_ms.map(|at| (None, at)));
                    let unreported = super::task_borrowed::settled_handover_reply(t);
                    let status = if unreported.is_some() {
                        super::task_borrowed::HANDOVER_UNREPORTED
                    } else if result.is_some() && matches!(t.status.as_str(), "running" | "done") {
                        "result_ready"
                    } else {
                        &t.status
                    };
                    let mut row =
                        json!({"task": id, "from": t.parent, "to": t.child, "summary": t.summary,
                            "status": status,
                            "outcome_age_ms": unreported.map(|reply| now_ms().saturating_sub(reply.at_ms)),
                            "result_pending_settlement":result.is_some() && t.status != "done",
                            "delivery": t.delivery, "depth": t.depth,
                            "timed_out": t.delivery == "timed_out",
                            "needs_attention": t.ext.as_ref().and_then(|e| e.attention.as_ref()).map(|a| json!({"kind": a.kind, "reason": a.reason, "since_ms": a.since_ms})),
                            "inferred": t.ext.as_ref().and_then(|e| e.inferred.as_ref()).filter(|_| result.is_none())
                                .map(|x| json!({"text": super::task::bounded(&x.text), "inferred": true, "source": x.source, "untrusted": true, "at_ms": x.at_ms})),
                            "delivered": super::task_receipt::delivered_report(&t.delivery, t.ext.as_ref().and_then(|e| e.delivery_note.as_deref()), t.ext.as_ref().and_then(|e| e.ready_evidence.as_deref())),
                            "age_ms": now_ms().saturating_sub(t.created_ms),
                            "result": result.map(|(r, at)| json!({"text": r, "at_ms": at, "source": "claimed", "untrusted": true}))});
                    // The legacy handover list uses the same result_ready alias for a
                    // provisional reply and a settled result. Only the latter is Done.
                    let basis = if status == "result_ready" && t.status == "done" {
                        "done"
                    } else {
                        status
                    };
                    add_task_state_fields(
                        &mut row,
                        basis,
                        ext.is_some_and(|ext| ext.orphaned_at_restart),
                        ext.and_then(|ext| ext.status_before_uncertain.as_deref()),
                    );
                    let evidence = ext.map(|ext| {
                        (basis.to_owned(), ext.clone(), t.child.clone(), t.child_session.clone())
                    });
                    (t.created_ms, row, evidence)
                })
                .collect()
        });
        for (_, row, evidence) in &mut rows {
            if let Some((basis, ext, child, session)) = evidence {
                let live = self.task_projection_agent(basis, ext, child, session);
                let basis = Self::task_state_basis(basis, ext, false, live.as_ref());
                add_task_state_fields(
                    row,
                    basis,
                    ext.orphaned_at_restart,
                    ext.status_before_uncertain.as_deref(),
                );
            }
            if let Some(summary) = row["summary"].as_str() {
                row["summary"] = json!(self.scrub_text(summary));
            }
            for field in ["result", "inferred"] {
                if let Some(text) = row[field]["text"].as_str() {
                    row[field]["text"] = json!(super::task::bounded(&self.scrub_text(text)));
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        if let Some(w) = want {
            return rows
                .into_iter()
                .next()
                .map(|r| r.1)
                .ok_or_else(|| err("not_found", format!("no handover {w}")));
        }
        bounded_handovers(rows.into_iter().map(|row| row.1).collect())
            .ok_or_else(|| err("too_large", "handover identities exceed the control frame"))
    }

    /// `agent.result`: the receiver of a task reports back. Same as `agent.delegation_result`,
    /// but the caller's own pane identity stands in for the token.
    fn x_result(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let text = req_str(p, "result")?;
        let (child, child_session) = self
            .x_team(|i| {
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

#[cfg(test)]
mod handover_size_tests {
    use super::{add_task_state_fields, bounded_handovers};
    use serde_json::{Value, json};
    use seyal_protocol::{Frame, Response, encode_frame, limits::CONTROL_FRAME_BYTES};

    fn row(id: usize, text: &str) -> Value {
        json!({
            "task": format!("task-{id:03}-{}", "a".repeat(48)),
            "from": format!("lead-{id}"), "to": format!("worker-{id}"),
            "status": if id.is_multiple_of(2) { "running" } else { "done" },
            "delivery": if id.is_multiple_of(2) { "delivered" } else { "settled" },
            "summary": text,
            "result": {"text": text, "at_ms": id as u64, "source": "claimed", "untrusted": true},
            "inferred": null,
            "result_pending_settlement": false,
            "needs_attention": null,
            "timed_out": false,
            "age_ms": 100
        })
    }

    fn encoded_len(value: Value) -> usize {
        serde_json::to_vec(&Response::success(u64::MAX, value))
            .unwrap()
            .len()
            + 4
    }

    #[test]
    fn aggregate_quote_heavy_handovers_keep_all_rows_and_claim_provenance() {
        let text = "\u{0001}\"\\🧪".repeat(1_200);
        let original = (1..=16).map(|id| row(id, &text)).collect::<Vec<_>>();
        let before = original.clone();
        assert!(encoded_len(Value::Array(original.clone())) > CONTROL_FRAME_BYTES + 4);
        let Value::Array(rows) = bounded_handovers(original).unwrap() else {
            panic!("aggregate stays an array")
        };
        assert_eq!(rows.len(), 16);
        assert_eq!(rows[0]["task"], before[0]["task"]);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row["task"], before[index]["task"]);
            assert_eq!(row["from"], before[index]["from"]);
            assert_eq!(row["to"], before[index]["to"]);
            assert_eq!(row["status"], before[index]["status"]);
            assert_eq!(row["delivery"], before[index]["delivery"]);
            assert_eq!(row["result"]["source"], "claimed");
            assert_eq!(row["result"]["untrusted"], true);
            assert_eq!(row["result"]["truncated"], true);
            assert_eq!(row["truncated"], true);
        }
        assert!(
            encode_frame(
                &Frame::Response(Response::success(u64::MAX, Value::Array(rows))),
                CONTROL_FRAME_BYTES
            )
            .is_ok()
        );
        assert_eq!(before[0]["summary"], text);
    }

    #[test]
    fn empty_body_page_of_maximum_task_count_uses_recoverable_core_rows() {
        let original = (0..256)
            .map(|id| {
                let mut row = row(id, "short summary");
                row["task"] = json!(format!("t{id}"));
                row["from"] = json!("f".repeat(32));
                row["to"] = json!("w".repeat(32));
                row["status"] = json!("result_ready");
                add_task_state_fields(&mut row, "result_ready", false, None);
                row["result_pending_settlement"] = json!(true);
                row["result"] = json!({"text":"", "at_ms": 1_700_000_000_000u64,
                    "source":"claimed", "untrusted":true});
                row
            })
            .collect::<Vec<_>>();
        let before = original.clone();
        let Value::Array(rows) = bounded_handovers(original).unwrap() else {
            panic!("aggregate stays an array")
        };
        assert_eq!(rows.len(), 256);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row["task"], before[index]["task"]);
            assert_eq!(row["from"], before[index]["from"]);
            assert_eq!(row["to"], before[index]["to"]);
            assert_eq!(row["status"], before[index]["status"]);
            assert_eq!(row["delivery"], before[index]["delivery"]);
            assert_eq!(row["result_pending_settlement"], true);
            assert_eq!(row["state_word"], "Working");
            assert_eq!(row["truncated"], true);
        }
        assert!(encoded_len(Value::Array(rows)) <= CONTROL_FRAME_BYTES + 4);
    }
}
