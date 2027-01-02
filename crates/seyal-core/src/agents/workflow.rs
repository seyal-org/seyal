//! Agent mail, queued replies and fan-out attempts
//! (AGT-041, AGT-042, AGT-043, AGT-044, AGT-045, AGT-046).
//!
//! Mail bodies and queued text are untrusted data: they are returned as data, never executed,
//! and a wake never pastes a sender-controlled body into a pane.

use crate::sync::LockExt;
use std::{
    collections::BTreeSet,
    os::unix::fs::MetadataExt,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

#[path = "workflow_mail.rs"]
mod mail;

#[cfg(test)]
use super::team::{Mail, MailWake};
use super::{
    now_ms, req_str, sanitize,
    team::{Attempt, Fan, Queued, TeamSlot, TeamState},
};
use crate::{
    agent::valid_name,
    agents_api::SubmissionText,
    runtime::{CallResult, Runtime, err},
    vcs,
};

/// One attempt as read for a status view: index, agent, kind, worktree, branch, baseline,
/// status, error, last verification, preset options.
type AttemptRow = (
    usize,
    String,
    String,
    std::path::PathBuf,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Value>,
    Vec<Value>,
);

struct FanAdvanceGuard {
    rt: Arc<Runtime>,
    id: String,
}

impl FanAdvanceGuard {
    fn acquire(rt: &Arc<Runtime>, id: &str) -> Option<Self> {
        let claimed = rt.x_team(|i| {
            let fan = i.fans.get_mut(id)?;
            if fan.advancing {
                return None;
            }
            fan.advancing = true;
            Some(())
        });
        claimed.map(|()| Self {
            rt: rt.clone(),
            id: id.into(),
        })
    }
}

impl Drop for FanAdvanceGuard {
    fn drop(&mut self) {
        self.rt.x_team(|i| {
            if let Some(fan) = i.fans.get_mut(&self.id) {
                fan.advancing = false;
            }
        });
    }
}

struct FanStartGuard {
    rt: Arc<Runtime>,
    id: String,
    active: bool,
}

impl Drop for FanStartGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.rt.x_team(|i| {
            i.fan_starts.remove(&self.id);
        });
    }
}

impl FanStartGuard {
    fn publish(&mut self, fan: Fan) {
        self.rt.x_team(|i| {
            i.fan_starts.remove(&self.id);
            i.fans.insert(self.id.clone(), fan);
        });
        self.active = false;
    }

    fn publish_failed(
        &mut self,
        created_ms: u64,
        prompt: String,
        caller: crate::access::Caller,
        max_parallel: usize,
        mut attempts: Vec<Attempt>,
        error: String,
    ) {
        for attempt in &mut attempts {
            attempt.status = "failed".into();
            attempt.error = Some(error.clone());
        }
        for attempt in &attempts {
            if let Ok(path) = std::fs::canonicalize(&attempt.worktree) {
                self.rt
                    .leases()
                    .locked()
                    .insert(path.display().to_string(), attempt.agent.clone());
            }
        }
        self.publish(Fan {
            created_ms,
            prompt,
            caller,
            max_parallel,
            attempts,
            selected: None,
            advancing: false,
            #[cfg(test)]
            advance_gate: None,
            #[cfg(test)]
            prompt_gate: None,
        });
    }
}

pub(crate) struct Outgoing<'a> {
    pub to: &'a str,
    pub expected_session: Option<&'a str>,
    pub from: &'a str,
    pub verified: bool,
    pub kind: &'a str,
    pub thread: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
}

pub(super) const QUEUE_CAP: usize = 16;
const MAX_ATTEMPTS: usize = 8;
const MAX_FANS: usize = 32;

/// Makes room: when the table is full, forgets the oldest fans with no pending attempt and no
/// started attempt whose exact session is not known to have ended.
fn evict_finished_fans(i: &mut TeamState) {
    if i.fans.len() + i.fan_starts.len() < MAX_FANS {
        return;
    }
    let mut ended: Vec<(u64, String)> = i
        .fans
        .iter()
        .filter(|(_, f)| {
            !f.advancing
                && !f
                    .attempts
                    .iter()
                    .any(|a| a.status == "pending" || (a.status == "started" && !a.ended))
        })
        .map(|(k, f)| (f.created_ms, k.clone()))
        .collect();
    ended.sort();
    let to_remove = i.fans.len() + i.fan_starts.len() - MAX_FANS * 3 / 4;
    for (_, k) in ended.into_iter().take(to_remove) {
        i.fans.remove(&k);
    }
}

fn claim_fan_start(i: &mut TeamState, id: &str) -> bool {
    evict_finished_fans(i);
    if i.fans.contains_key(id)
        || i.fan_starts.contains(id)
        || i.fans.len() + i.fan_starts.len() >= MAX_FANS
    {
        return false;
    }
    i.fan_starts.insert(id.to_string());
    true
}

fn physical_dir_identity(path: &std::path::Path) -> std::io::Result<(u64, u64)> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(std::io::Error::other("path is not a directory"));
    }
    Ok((metadata.dev(), metadata.ino()))
}

impl Runtime {
    /// `x_per` with the profiles held by the same lock.
    pub(super) fn x_per_with_manifest<T>(
        &self,
        name: &str,
        session: &str,
        f: impl FnOnce(&mut super::Per, &super::manifest::Store) -> T,
    ) -> T {
        crate::lockrank::before_unranked("ext.inner", crate::lockrank::rank::PACK_LEAF);
        let mut g = self.ext.inner.locked();
        let super::Inner { per, manifest, .. } = &mut *g;
        let p = per
            .entry(name.to_string())
            .or_insert_with(|| super::Per::new(session));
        if p.session != session {
            let old = std::mem::take(&mut p.team().queue);
            let old_session = p.session.clone();
            *p = super::Per::new(session);
            if old
                .iter()
                .any(|q| matches!(q.status, "queued" | "sending" | "dropped"))
            {
                self.packs
                    .teamwork()
                    .retired
                    .locked()
                    .push(super::waiting_store::Retired {
                        agent: name.to_string(),
                        session: old_session,
                        rows: old,
                    });
            }
        }
        f(p, manifest)
    }

    pub(crate) fn workflow_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        if let Some(done) = self.queue_manage_call(m, p) {
            return Some(done);
        }
        Some(match m {
            "agent.mail_send" => self.x_mail_send(p),
            "agent.mail_read" => self.x_mail_read(p),
            "agent.mail_ack" => self.x_mail_ack(p),
            "agent.mail_policy" => self.x_mail_policy(p),
            "agent.mail_grant" => self.x_mail_grant(p),
            "agent.queue_reply" => self.x_queue_reply(p),
            "agent.queue_list" => self.x_queue_list(p),
            "fan.start" => self.x_fan_start(p),
            "fan.status" => self.x_fan_status(p, false),
            "fan.compare" => self.x_fan_status(p, true),
            "fan.select" => self.x_fan_select(p),
            "fan.verify" => self.x_fan_verify(p),
            _ => return None,
        })
    }

    // ----------------------------------------------------------------- queue

    fn x_queue_reply(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let text = sanitize(req_str(p, "text")?, 4096, false);
        if text.is_empty() {
            return Err(err("invalid_params", "empty text"));
        }
        let (v, sid) = self.x_guard(name, p["holder"].as_str())?;
        let kind = v["kind"].as_str().unwrap_or("");
        let supported = self.x_inner(|i| i.manifest.active.kind(kind).is_some_and(|k| k.queue));
        if !supported {
            return Err(err(
                "unsupported",
                format!(
                    "no supported adapter for queued replies on kind {kind}; send when idle instead"
                ),
            ));
        }
        if crate::agents::ended(&v) {
            return Err(err("conflict", "agent has exited"));
        }
        if self.waiting_rows() >= super::waiting_store::MAX_ROWS {
            return Err(err(
                "limit",
                "too many messages are saved; send or remove some first",
            ));
        }
        let grant = Self::grant_token();
        let r = self.x_per(name, &sid, |per| {
            let team = per.team();
            if team.waiting() >= QUEUE_CAP {
                return Err(err("limit", format!("at most {QUEUE_CAP} queued replies")));
            }
            team.next_queue += 1;
            let id = team.next_queue;
            team.queue.push_back(Queued {
                id,
                grant,
                text,
                queued_ms: now_ms(),
                delivered_ms: None,
                status: "queued",
            });
            // Only history makes room: a reply still waiting goes when it is typed or dropped.
            while team.queue.len() > QUEUE_CAP * 2
                && let Some(i) = team
                    .queue
                    .iter()
                    .position(|q| !matches!(q.status, "queued" | "sending"))
            {
                team.queue.remove(i);
            }
            Ok(id)
        })?;
        let saved = self.persist_waiting();
        self.x_start_pump();
        self.emit("agent.queue_changed", json!({"agent": name}));
        Ok(
            json!({"agent": name, "id": r, "status": "queued", "kept_across_restart": saved,
            "policy": "delivered only when the agent is observed idle, nobody holds it and no person is typing"}),
        )
    }

    fn x_queue_list(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        self.x_per(name, &sid, |per| {
            Ok(json!({"agent": name, "items": per.team().queue.iter().map(|q| json!({"id": q.id, "status": q.status,
                "queued_ms": q.queued_ms, "delivered_ms": q.delivered_ms,
                "delivery": if q.delivered_ms.is_some() { "written_to_terminal" } else { "pending" }})).collect::<Vec<_>>(),
                "note": "delivered means written to the terminal; it says nothing about the agent acting on it"}))
        })
    }

    /// Lazily starts one background pump for queued replies; it stops when nothing is queued
    /// or the runtime is gone.
    pub(crate) fn x_start_pump(self: &Arc<Self>) {
        use std::sync::atomic::Ordering::SeqCst;
        if self.packs.teamwork().pump.swap(true, SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        self.life.spawn("seyal-pump", move |life| {
            loop {
                if !life.sleep(Duration::from_millis(150)) {
                    return;
                }
                let Some(rt) = weak.upgrade() else { return };
                let pending = rt.pump_queues();
                if !pending {
                    rt.packs.teamwork().pump.store(false, SeqCst);
                    // A reply queued between the check and the store must not be stranded.
                    if rt.pump_queues() && !rt.packs.teamwork().pump.swap(true, SeqCst) {
                        continue;
                    }
                    return;
                }
            }
        });
    }

    /// Delivers at most one queued reply per agent per pass. Returns whether any remain queued.
    pub(crate) fn pump_queues(self: &Arc<Self>) -> bool {
        let sessions: Vec<_> = self.x_inner(|i| {
            i.per
                .iter()
                .filter(|(_, p)| p.slots.get::<TeamSlot>().is_some_and(|t| t.waiting() > 0))
                .map(|(name, per)| (name.clone(), per.session.clone()))
                .collect()
        });
        let mut remaining = false;
        for (n, sid) in sessions {
            let evidence = match self.x_state_with_evidence(&n, Some(&sid)) {
                Ok((view, _, evidence)) if !crate::agents::ended(&view) => {
                    crate::agents::ready(&view).then_some(evidence)
                }
                Err(ref e) if super::transient_state_error(e) => None,
                _ => {
                    self.drop_queued(&n, &sid, |_| true);
                    continue;
                }
            };
            remaining = true;
            // Replies whose grant has ended are dropped as soon as that is seen, ready or not.
            // `deliver_next` decides again for the one it types.
            let grants = self.x_per_of(&n, &sid, |p| {
                p.team()
                    .queue
                    .iter()
                    .filter(|q| q.status == "queued")
                    .filter_map(|q| q.grant.clone())
                    .collect::<Vec<_>>()
            });
            let ended: Vec<String> = grants
                .into_iter()
                .flatten()
                .filter(|g| !self.grant_alive(g))
                .collect();
            if !ended.is_empty() {
                self.drop_queued(&n, &sid, |q| {
                    q.grant.as_ref().is_some_and(|g| ended.contains(g))
                });
            }
            if let Some(evidence) = evidence {
                self.deliver_next(&n, &sid, evidence);
            }
        }
        remaining
    }

    /// Drops the waiting replies `which` picks, if `n` is still the agent in `sid`.
    pub(crate) fn drop_queued(&self, n: &str, sid: &str, which: impl Fn(&Queued) -> bool) {
        let dropped = self.x_per_of(n, sid, |p| {
            let mut dropped = 0;
            for q in p.team().queue.iter_mut() {
                if q.status == "queued" && which(q) {
                    q.status = "dropped";
                    dropped += 1;
                }
            }
            dropped
        });
        // A window that shows them must read them again (the grant that queued them ended, or
        // the agent did).
        if dropped.is_some_and(|d| d > 0) {
            self.persist_waiting();
            self.emit("agent.queue_changed", json!({"agent": n}));
        }
    }

    /// Types the oldest waiting reply of agent `n` if the screen is still the one `evidence` read
    /// and the grant of that very reply stands when it is handed to the terminal. The reply is
    /// chosen, checked, sent and marked under the record's lock, so two pumps never type it twice.
    pub(crate) fn deliver_next(
        self: &Arc<Self>,
        n: &str,
        sid: &str,
        evidence: crate::agents_api::StateEvidence,
    ) {
        let Ok(s) = self.get(sid) else { return };
        // The text this pass types, so the submission can tell its echo from work.
        let next = self.x_per_of(n, sid, |p| {
            if p.team()
                .last_refused
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            {
                return None;
            }
            let q = p.team().queue.iter().find(|q| q.status == "queued")?;
            Some((q.id, q.text.clone()))
        });
        let Some((next, typed)) = next.flatten() else {
            return;
        };
        // Written to disk as "sending" before it is typed: a stop between typing and recording
        // comes back as "may have been sent" and is never typed again by itself.
        let claimed = self.x_per_of(n, sid, |p| {
            // A held agent takes nothing: no claim, so nothing is written for it.
            if p.holder.is_some() {
                return false;
            }
            let team = p.team();
            match team
                .queue
                .iter_mut()
                .find(|q| q.id == next && q.status == "queued")
            {
                // An erased message is never typed: a bare Return would go to the agent.
                Some(q) if q.text.is_empty() => {
                    q.status = "removed";
                    false
                }
                Some(q) => {
                    q.status = "sending";
                    true
                }
                None => false,
            }
        });
        if claimed != Some(true) {
            return;
        }
        let claim = super::waiting_store::SendClaim::new(self, sid, next);
        // Not written means not typed: the message waits, and is tried again in a moment.
        if !self.persist_waiting() && self.waiting_on_disk() {
            drop(claim);
            self.x_per_of(n, sid, |p| p.team().last_refused = Some(Instant::now()));
            return;
        }
        let text = Some(SubmissionText::Internal(&typed));
        let sent = self.submit_agent_input(n, sid, evidence, text, false, |kind| {
            self.x_per_with_manifest(n, sid, |p, profile| {
                let held = p.holder.is_some();
                let q = p
                    .team()
                    .queue
                    .iter_mut()
                    .find(|q| q.id == next && q.status == "sending")
                    .filter(|_| !held)
                    .ok_or_else(|| err("not_ready", "queued prompt is no longer eligible"))?;
                let sent = self.while_granted(q.grant.as_deref(), || {
                    s.try_submit_raw_checked(
                        format!("{}\r", q.text).into_bytes(),
                        evidence.screen_check(profile, kind),
                        self.human_grace(),
                    )
                });
                let Some(sent) = sent else {
                    q.status = "dropped";
                    return Err(err("denied", "the grant of this reply has ended"));
                };
                sent?;
                q.status = "delivered";
                q.delivered_ms = Some(now_ms());
                Ok(())
            })
        });
        if sent.is_err() {
            // Not typed: it waits again (unless it was dropped because its grant ended). Found by
            // session and number: a rename while it was sent moves the record.
            self.restore_waiting_claim(sid, next);
            self.x_per_of(n, sid, |p| p.team().last_refused = Some(Instant::now()));
        } else {
            self.finish_waiting_claim(sid, next, Some(now_ms()));
        }
        claim.finish();
        self.persist_waiting();
        if sent.is_ok() {
            self.emit(
                "agent.reply_delivered",
                json!({"agent": n, "id": next, "delivery": "written_to_terminal"}),
            );
        }
    }

    // ---------------------------------------------------------------- fan-out

    fn attempt_json(self: &Arc<Self>, a: &AttemptRow) -> (Value, BTreeSet<String>) {
        let (idx, agent, kind, wt, branch, baseline, status, session, error, verify, options) = a;
        // A verification belongs to the exact tree it ran against; any later change makes it stale.
        let verification = verify.as_ref().map(|v| {
            let now = super::tree_mark(wt);
            let mut v = v.clone();
            v["stale"] = json!(now.as_deref() != v["tree"].as_str());
            v
        });
        let state = session.as_deref().and_then(|expected| {
            self.x_state(agent)
                .ok()
                .and_then(|(view, actual)| (actual == expected).then_some(view))
        });
        let (observed, files) = match vcs::changes(wt, Some(baseline)) {
            Ok(c) => {
                let (mut add, mut del) = (0, 0);
                for l in c.diff.lines() {
                    if l.starts_with('+') && !l.starts_with("+++") {
                        add += 1;
                    } else if l.starts_with('-') && !l.starts_with("---") {
                        del += 1;
                    }
                }
                let files: BTreeSet<String> = c.files.iter().map(|(f, _)| f.clone()).collect();
                (
                    json!({"files": c.files.len(), "insertions": add, "deletions": del, "truncated": c.truncated, "source": "observed"}),
                    files,
                )
            }
            Err(e) => (json!({"error": e, "source": "observed"}), BTreeSet::new()),
        };
        let claimed = state
            .as_ref()
            .and_then(|v| v["reported_message"].as_str().map(String::from));
        (
            json!({"attempt": idx, "agent": agent, "kind": kind, "status": status, "error": error,
            "state": state.as_ref().map(|v| json!({"value": v["state"], "source": v["source"]})),
            "baseline": baseline, "branch": branch, "worktree": wt,
            "options": options, "model": options.iter().find_map(|o| o["model"].as_str()),
            "observed_changes": observed, "verification": verification, "claimed_summary": claimed.map(|c| json!({"text": c, "source": "claimed"}))}),
            files,
        )
    }

    fn x_fan_start(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "id")?;
        let repo = self.authorize_repo(std::path::Path::new(req_str(p, "repo")?))?;
        let admitted_caller = crate::access::current();
        let prompt = sanitize(req_str(p, "prompt")?, 8192, true);
        if !valid_name(id) || id.len() > 20 {
            return Err(err("invalid_params", "id must match [a-z][a-z0-9_-]{0,19}"));
        }
        let specs = p["attempts"]
            .as_array()
            .ok_or_else(|| err("invalid_params", "attempts must be a list"))?;
        if specs.is_empty() || specs.len() > MAX_ATTEMPTS {
            return Err(err(
                "invalid_params",
                format!("1..={MAX_ATTEMPTS} attempts"),
            ));
        }
        let max_parallel = (p["max_parallel"].as_u64().unwrap_or(2) as usize).clamp(1, 4);
        let base = p["base"].as_str();
        // Only fans that still run count against the cap: finished ones are forgotten oldest
        // first (CNC-02).
        let snapshots = self.x_team(|i| {
            i.fans
                .iter()
                .flat_map(|(fan, f)| {
                    f.attempts
                        .iter()
                        .filter(|a| a.status == "started" && !a.ended)
                        .map(|a| (fan.clone(), a.idx, a.agent.clone(), a.session.clone()))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        });
        let mut ended = std::collections::HashSet::new();
        for (fan, idx, agent, session) in snapshots {
            let Some(expected) = session.as_deref() else {
                continue;
            };
            let state = self.x_state(&agent);
            let durable_end = match state {
                Ok((view, actual)) if actual == expected => view["process"]["exited"] == true,
                Ok(_) => true,
                Err(_) => !self.agents.locked().contains_key(&agent),
            };
            if durable_end {
                ended.insert((fan, idx, agent, session));
            }
        }
        let admitted = self.x_team(|i| {
            for (fan, idx, agent, session) in &ended {
                if let Some(a) = i
                    .fans
                    .get_mut(fan)
                    .and_then(|f| f.attempts.iter_mut().find(|a| a.idx == *idx))
                    && a.status == "started"
                    && a.agent == *agent
                    && a.session == *session
                {
                    a.ended = true;
                }
            }
            claim_fan_start(i, id)
        });
        if !admitted {
            return Err(err("conflict", "fan id exists or too many fans"));
        }
        let mut start_guard = FanStartGuard {
            rt: self.clone(),
            id: id.into(),
            active: true,
        };
        let created_ms = now_ms();
        let mut attempts = vec![];
        for (i, s) in specs.iter().enumerate() {
            let active_profile = self.x_inner(|inner| inner.manifest.active.clone());
            let command_path = self.setting_str("agents.command_path");
            let kind = s["kind"]
                .as_str()
                .ok_or_else(|| err("invalid_params", "attempt kind required"))?;
            let explicit = super::launch::explicit_argv(&s["argv"])?;
            // A model, effort or permission mode is validated against the manifest now, so a
            // bad option fails the whole fan before any worktree exists.
            let mut options = vec![];
            let mut resolved = if ["model", "effort", "permission"]
                .iter()
                .any(|k| s[k].is_string())
            {
                if explicit.is_some() {
                    return Err(err(
                        "invalid_params",
                        format!("attempt {i}: give argv or preset options, not both"),
                    ));
                }
                let (a, o) = self.preset_argv_from(&active_profile, kind, s)?;
                options = o;
                super::launch::Resolved {
                    argv: a,
                    origin: super::launch::Origin::Kind,
                }
            } else {
                active_profile
                    .resolve_launch(kind, explicit.as_deref(), None)
                    .map_err(|e| err(&e.code, format!("attempt {i}: {}", e.message)))?
            };
            // Resolve now so a missing program or unknown kind fails before any worktree exists.
            resolved.argv[0] = self
                .resolve_program(&resolved.argv[0], resolved.origin)
                .map_err(|e| err(&e.code, format!("attempt {i}: {}", e.message)))?;
            self.add_private_server_flag(active_profile.kind(kind), &mut resolved);
            let profile_sha = (resolved.origin != super::launch::Origin::Explicit)
                .then(|| active_profile.sha256.clone());
            attempts.push((
                i,
                kind.to_string(),
                resolved,
                profile_sha,
                command_path,
                options,
            ));
        }
        let mut made = vec![];
        for (i, kind, launch, profile_sha, command_path, options) in attempts {
            let nm = format!("{id}-{i}");
            match vcs::worktree_create(&repo, &nm, base) {
                Ok(w) => {
                    let worktree = match std::fs::canonicalize(&w.path) {
                        Ok(path) => path,
                        Err(error) => {
                            let message = format!(
                                "attempt {i}: created worktree {} could not be verified: {error}",
                                w.path.display()
                            );
                            made.push(Attempt {
                                idx: i,
                                agent: nm,
                                kind,
                                launch: Some(launch),
                                launch_profile_sha256: profile_sha,
                                command_path,
                                worktree: w.path,
                                worktree_identity: (0, 0),
                                branch: w.branch,
                                baseline: w.baseline,
                                status: "failed".into(),
                                session: None,
                                ended: false,
                                error: Some(message.clone()),
                                verify: None,
                                options,
                            });
                            start_guard.publish_failed(
                                created_ms,
                                prompt,
                                admitted_caller,
                                max_parallel,
                                made,
                                message.clone(),
                            );
                            return Err(err("stale", message));
                        }
                    };
                    let worktree_identity = match physical_dir_identity(&worktree) {
                        Ok(identity) => identity,
                        Err(error) => {
                            let message = format!(
                                "attempt {i}: created worktree {} identity could not be verified: {error}",
                                worktree.display()
                            );
                            made.push(Attempt {
                                idx: i,
                                agent: nm,
                                kind,
                                launch: Some(launch),
                                launch_profile_sha256: profile_sha,
                                command_path,
                                worktree,
                                worktree_identity: (0, 0),
                                branch: w.branch,
                                baseline: w.baseline,
                                status: "failed".into(),
                                session: None,
                                ended: false,
                                error: Some(message.clone()),
                                verify: None,
                                options,
                            });
                            start_guard.publish_failed(
                                created_ms,
                                prompt,
                                admitted_caller,
                                max_parallel,
                                made,
                                message.clone(),
                            );
                            return Err(err("stale", message));
                        }
                    };
                    made.push(Attempt {
                        idx: i,
                        agent: nm,
                        kind,
                        launch: Some(launch),
                        launch_profile_sha256: profile_sha,
                        command_path,
                        worktree,
                        worktree_identity,
                        branch: w.branch,
                        baseline: w.baseline,
                        status: "pending".into(),
                        session: None,
                        ended: false,
                        error: None,
                        verify: None,
                        options,
                    })
                }
                Err(e) => {
                    let message = format!(
                        "attempt {i}: {e}; {} earlier worktree(s) are retained in fan {id}",
                        made.len()
                    );
                    start_guard.publish_failed(
                        created_ms,
                        prompt,
                        admitted_caller,
                        max_parallel,
                        made,
                        message.clone(),
                    );
                    return Err(err("git_failed", message));
                }
            }
        }
        for a in &made {
            if let Ok(c) = std::fs::canonicalize(&a.worktree) {
                self.leases()
                    .locked()
                    .insert(c.display().to_string(), a.agent.clone());
            }
        }
        start_guard.publish(Fan {
            created_ms,
            prompt,
            caller: admitted_caller,
            max_parallel,
            attempts: made,
            selected: None,
            advancing: false,
            #[cfg(test)]
            advance_gate: None,
            #[cfg(test)]
            prompt_gate: None,
        });
        self.x_fan_status(&json!({"id": id}), false)
    }

    fn x_fan_status(self: &Arc<Self>, p: &Value, compare: bool) -> CallResult {
        let id = req_str(p, "id")?;
        // A per-fan claim serializes snapshots and launches. A concurrent observer can still
        // return a status view immediately while the owner is outside the Teamwork lock.
        let advance = crate::access::current()
            .has("control")
            .then(|| FanAdvanceGuard::acquire(self, id))
            .flatten();
        #[cfg(test)]
        if advance.is_some() {
            let gate = self.x_team(|i| i.fans.get(id).and_then(|f| f.advance_gate.clone()));
            if let Some(gate) = gate {
                gate.pause();
            }
        }
        if advance.is_some() {
            loop {
                let snap = self.x_team(|i| {
                    i.fans.get(id).map(|f| {
                        (
                            f.max_parallel,
                            f.prompt.clone(),
                            f.attempts
                                .iter()
                                .map(|a| {
                                    (a.idx, a.agent.clone(), a.session.clone(), a.status.clone())
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                });
                let (max, prompt, list) =
                    snap.ok_or_else(|| err("not_found", format!("no fan {id}")))?;
                let mut sample = std::collections::HashMap::new();
                for (idx, agent, session, status) in &list {
                    if status != "started" {
                        continue;
                    }
                    let Some(expected) = session.as_deref() else {
                        continue;
                    };
                    let state = self.x_state(agent);
                    let (live, durable_end) = match state {
                        Ok((view, actual)) if actual == expected => (
                            !Self::lifecycle_settled(&view),
                            view["process"]["exited"] == true,
                        ),
                        Ok((_, _)) => (false, true),
                        Err(_) => {
                            let absent = !self.agents.locked().contains_key(agent);
                            (!absent, absent)
                        }
                    };
                    sample.insert(*idx, (agent.clone(), session.clone(), live, durable_end));
                }
                let next = self.x_team(|i| {
                    let f = i.fans.get_mut(id)?;
                    if f.max_parallel != max || f.prompt != prompt {
                        return None;
                    }
                    for a in &mut f.attempts {
                        if a.status == "started"
                            && let Some((sampled_agent, sampled_session, _, durable_end)) =
                                sample.get(&a.idx)
                            && &a.agent == sampled_agent
                            && &a.session == sampled_session
                            && *durable_end
                        {
                            a.ended = true;
                        }
                    }
                    let occupied = f
                        .attempts
                        .iter()
                        .filter(|a| {
                            if a.status != "started" || a.ended {
                                return false;
                            }
                            match sample.get(&a.idx) {
                                Some((sampled_agent, sampled_session, live, _))
                                    if &a.agent == sampled_agent
                                        && &a.session == sampled_session =>
                                {
                                    *live
                                }
                                _ => true,
                            }
                        })
                        .count();
                    if occupied >= f.max_parallel {
                        return None;
                    }
                    f.attempts
                        .iter()
                        .find(|a| a.status == "pending")
                        .map(|a| a.idx)
                });
                let Some(idx) = next else { break };
                let r = self.launch_attempt(id, idx, &prompt);
                self.x_team(|i| {
                    if let Some(a) = i
                        .fans
                        .get_mut(id)
                        .and_then(|f| f.attempts.iter_mut().find(|a| a.idx == idx))
                    {
                        match r {
                            Ok(session) => {
                                a.status = "started".into();
                                a.session = Some(session);
                            }
                            Err((error, Some(session))) => {
                                a.status = "started".into();
                                a.session = (!session.is_empty()).then_some(session);
                                a.error = Some(error);
                            }
                            Err((error, None)) => {
                                a.status = "failed".into();
                                a.error = Some(error);
                            }
                        }
                    }
                });
            }
        }
        let Some((rows, selected, max)) = self.x_team(|i| {
            let f = i.fans.get(id)?;
            Some((
                f.attempts
                    .iter()
                    .map(|a| {
                        (
                            a.idx,
                            a.agent.clone(),
                            a.kind.clone(),
                            a.worktree.clone(),
                            a.branch.clone(),
                            a.baseline.clone(),
                            a.status.clone(),
                            a.session.clone(),
                            a.error.clone(),
                            a.verify.clone(),
                            a.options.clone(),
                        )
                    })
                    .collect::<Vec<_>>(),
                f.selected.clone(),
                f.max_parallel,
            ))
        }) else {
            return Err(err("not_found", format!("no fan {id}")));
        };
        let mut items = vec![];
        let mut file_sets = vec![];
        for r in &rows {
            let (j, files) = self.attempt_json(r);
            items.push(j);
            file_sets.push(files);
        }
        let mut out = json!({"id": id, "max_parallel": max, "attempts": items,
            "selected": selected.map(|(a, by, at)| json!({"attempt": a, "by": by, "at_ms": at}))});
        if compare {
            let mut overlap = BTreeSet::new();
            for (i, a) in file_sets.iter().enumerate() {
                for b in file_sets.iter().skip(i + 1) {
                    overlap.extend(a.intersection(b).cloned());
                }
            }
            out["overlapping_files"] = json!(overlap);
            out["note"] = json!(
                "stats are observed from each worktree against its own baseline; claimed summaries are not evidence; nothing is merged or deleted by comparing"
            );
        }
        Ok(out)
    }

    fn launch_attempt(
        self: &Arc<Self>,
        fan: &str,
        idx: usize,
        prompt: &str,
    ) -> Result<String, (String, Option<String>)> {
        let (name, kind, launch, profile_sha, command_path, caller, wt, expected_identity) = self
            .x_team(|i| {
                i.fans.get(fan).and_then(|f| {
                    f.attempts.iter().find(|a| a.idx == idx).and_then(|a| {
                        a.launch.clone().map(|launch| {
                            (
                                a.agent.clone(),
                                a.kind.clone(),
                                launch,
                                a.launch_profile_sha256.clone(),
                                a.command_path.clone(),
                                f.caller.clone(),
                                a.worktree.clone(),
                                a.worktree_identity,
                            )
                        })
                    })
                })
            })
            .ok_or_else(|| ("no attempt".into(), None))?;
        if caller.grant().is_some_and(|grant| !self.grant_alive(grant)) {
            return Err(("the fan's original grant has ended".into(), None));
        }
        if let Some(expected) = &profile_sha
            && (self.x_inner(|inner| inner.manifest.active.sha256.clone()) != expected.as_str()
                || self.setting_str("agents.command_path") != command_path)
        {
            return Err((
                "the launch profile or command path changed after fan admission".into(),
                None,
            ));
        }
        let authorized =
            crate::access::with_caller(Some(caller.clone()), || self.authorize_repo(&wt))
                .map_err(|e| (format!("{}: {}", e.code, e.message), None))?;
        let current = std::fs::canonicalize(&wt)
            .map_err(|e| (format!("stale: fan worktree changed: {e}"), None))?;
        let current_identity = physical_dir_identity(&current).map_err(|e| {
            (
                format!("stale: fan worktree identity unavailable: {e}"),
                None,
            )
        })?;
        if current != wt
            || current_identity != expected_identity
            || std::fs::canonicalize(&authorized).ok().as_ref() != Some(&wt)
        {
            return Err((
                "the fan worktree identity changed after admission".into(),
                None,
            ));
        }
        if launch.origin != super::launch::Origin::Explicit
            && self
                .resolve_program(&launch.argv[0], launch.origin)
                .ok()
                .as_deref()
                != Some(launch.argv[0].as_str())
        {
            return Err((
                "the resolved launch program changed after admission".into(),
                None,
            ));
        }
        // The PTY opens in this exact worktree. Keep the launch provenance and original caller
        // through the effect so neither a status poller nor argv reserialization can widen it.
        let mut start = json!({"name": name, "kind": kind, "cwd":wt});
        if launch.origin == super::launch::Origin::Explicit {
            start["argv"] = json!(launch.argv.clone());
        }
        let explicit_argv =
            (launch.origin == super::launch::Origin::Explicit).then(|| launch.argv.clone());
        let started = crate::access::with_caller(Some(caller.clone()), || {
            super::launch::with_resolved(
                self,
                Some(&name),
                &kind,
                explicit_argv.as_deref(),
                profile_sha.clone(),
                launch,
                || self.call_implied("agent.start", start),
            )
        })
        .map_err(|e| {
            let possibly_started = !matches!(
                e.code.as_str(),
                "conflict" | "invalid_params" | "not_installed" | "denied" | "auth_failed"
            );
            (
                format!("{}: {}", e.code, e.message),
                possibly_started.then(String::new),
            )
        })?;
        let Some(session) = started["session"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            return Err((
                "agent.start returned no session; launch state is uncertain".into(),
                Some(String::new()),
            ));
        };
        #[cfg(test)]
        {
            let gate = self.x_team(|i| i.fans.get(fan).and_then(|f| f.prompt_gate.clone()));
            if let Some(gate) = gate {
                gate.pause();
            }
        }
        let prompt_grant = caller.grant().map(str::to_owned);
        let prompt_result = crate::access::with_caller(Some(caller), || {
            self.ext_prompt(
                json!({"agent": name, "text": prompt, "force": true}),
                Some(&session),
                false,
                prompt_grant.as_deref(),
            )
        });
        if let Err(e) = prompt_result {
            return Err((format!("prompt: {}: {}", e.code, e.message), Some(session)));
        }
        Ok(session)
    }

    fn x_fan_select(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "id")?;
        let attempt = p["attempt"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "attempt required"))?
            as usize;
        let by = sanitize(req_str(p, "by")?, 48, false);
        let kept = self.x_team(|i| {
            let f = i
                .fans
                .get_mut(id)
                .ok_or_else(|| err("not_found", format!("no fan {id}")))?;
            if !f.attempts.iter().any(|a| a.idx == attempt) {
                return Err(err("not_found", "no such attempt"));
            }
            f.selected = Some((attempt, by.clone(), now_ms()));
            Ok(f.attempts
                .iter()
                .map(|a| json!({"attempt": a.idx, "worktree": a.worktree, "branch": a.branch}))
                .collect::<Vec<_>>())
        })?;
        self.emit(
            "fan.selected",
            json!({"id": id, "attempt": attempt, "by": by}),
        );
        Ok(
            json!({"id": id, "selected": attempt, "by": by, "retained": kept,
            "note": "selection is a record only; nothing was merged and no other attempt or worktree was removed"}),
        )
    }

    /// Runs one command in each attempt's own worktree (as a bounded job, no shell) and records
    /// the observed result against that worktree's exact tree. Attempts are independent: one
    /// failing or timing out says nothing about another.
    fn x_fan_verify(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "id")?;
        let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
            .map_err(|_| err("invalid_params", "argv:[string]"))?;
        if argv.is_empty() || argv.len() > 32 || argv.iter().any(|a| a.len() > 512) {
            return Err(err("invalid_params", "argv: 1-32 strings"));
        }
        let timeout = p["timeout_ms"].as_u64().unwrap_or(60_000).min(600_000);
        let only: Option<Vec<u64>> = p["attempts"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_u64()).collect());
        let targets: Vec<(usize, std::path::PathBuf)> = self
            .x_team(|i| {
                i.fans.get(id).map(|f| {
                    f.attempts
                        .iter()
                        .filter(|a| a.status != "pending" && a.status != "failed")
                        .filter(|a| only.as_ref().is_none_or(|o| o.contains(&(a.idx as u64))))
                        .map(|a| (a.idx, a.worktree.clone()))
                        .collect()
                })
            })
            .ok_or_else(|| err("not_found", format!("no fan {id}")))?;
        if targets.is_empty() {
            return Err(err("nothing_to_verify", "no started attempts match"));
        }
        let mut results = vec![];
        for (idx, wt) in targets {
            let before = super::tree_mark(&wt);
            let started = self.call("job.start", json!({"argv": argv, "cwd": wt}))?;
            let job = started["job"].as_str().unwrap_or("").to_string();
            self.call("job.wait", json!({"job": job, "timeout_ms": timeout}))?;
            let j = self.call("job.get", json!({"job": job}))?;
            let after = super::tree_mark(&wt);
            let timed_out = j["state"] == "running";
            if timed_out {
                let _ = self.call("job.cancel", json!({"job": job}));
            }
            let v = json!({"argv": argv, "passed": j["state"] == "succeeded", "exit": j["exit"],
                "job": job, "timed_out": timed_out, "source": "observed", "at_ms": now_ms(),
                "tree": before,
                "void": (before != after).then_some("the worktree changed while the command ran")});
            self.x_team(|i| {
                if let Some(a) = i
                    .fans
                    .get_mut(id)
                    .and_then(|f| f.attempts.iter_mut().find(|a| a.idx == idx))
                {
                    a.verify = Some(v.clone());
                }
            });
            results.push(json!({"attempt": idx, "verification": v}));
        }
        Ok(json!({"id": id, "results": results,
            "note": "each result is bound to that attempt's own tree; selecting an attempt never depends on it automatically"}))
    }
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
