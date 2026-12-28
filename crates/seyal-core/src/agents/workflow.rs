//! Agent mail, queued replies and fan-out attempts
//! (AGT-041, AGT-042, AGT-043, AGT-044, AGT-045, AGT-046).
//!
//! Mail bodies and queued text are untrusted data: they are returned as data, never executed,
//! and a wake never pastes a sender-controlled body into a pane.

use crate::sync::LockExt;
use std::{collections::BTreeSet, sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{
    HUMAN_GRACE, now_ms, req_str, sanitize,
    team::{Attempt, Fan, Mail, Queued, TeamSlot, TeamState},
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

const MAILBOX_CAP: usize = 64;
const MAIL_BODY: usize = 8192;
const QUEUE_CAP: usize = 16;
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
const WAKE_GAP: Duration = Duration::from_secs(5);

impl Runtime {
    pub(crate) fn workflow_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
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

    // ------------------------------------------------------------------ mail

    fn x_mail_send(self: &Arc<Self>, p: &Value) -> CallResult {
        let to = req_str(p, "to")?;
        let body = req_str(p, "body")?;
        let kind = p["kind"].as_str().unwrap_or("message");
        if !matches!(kind, "message" | "notice") {
            return Err(err("invalid_params", "kind is message or notice"));
        }
        let (from, verified) = match p["from"].as_str() {
            Some(f) => {
                let sid = self.x_session(f)?;
                let token = p["token"].as_str().unwrap_or("");
                if !self.x_per(f, &sid, |per| super::token_matches(&per.token, token)) {
                    return Err(err("bad_token", "sender token does not match"));
                }
                (f.to_string(), true)
            }
            None => ("client".to_string(), false),
        };
        let thread = p["thread"].as_str().unwrap_or("");
        self.mail_deliver(Outgoing {
            to,
            expected_session: None,
            from: &from,
            verified,
            kind,
            thread,
            subject: p["subject"].as_str().unwrap_or(""),
            body,
        })
    }

    /// Stores a message after checking the write grant; applies the recipient's wake policy.
    pub(crate) fn mail_deliver(self: &Arc<Self>, m: Outgoing<'_>) -> CallResult {
        let Outgoing {
            to,
            expected_session,
            from,
            verified,
            kind,
            thread,
            subject,
            body,
        } = m;
        let sid = match expected_session {
            Some(sid) => sid.into(),
            None => self.x_session(to)?,
        };
        if verified {
            let related = {
                let a = self.agents.locked();
                a.get(to).is_some_and(|x| x.parent.as_deref() == Some(from))
                    || a.get(from).is_some_and(|x| x.parent.as_deref() == Some(to))
            };
            let granted = self.x_per(to, &sid, |per| {
                let grants = &per.team().grants;
                grants.contains(from) || grants.contains("*")
            });
            if !related && !granted {
                return Err(err(
                    "no_grant",
                    format!("{to} has not granted {from} write access; use agent.mail_grant"),
                ));
            }
        }
        let thread = sanitize(thread, 48, false);
        let subject = sanitize(subject, 120, false);
        let body = sanitize(body, MAIL_BODY, true);
        if body.is_empty() {
            return Err(err("invalid_params", "empty body"));
        }
        let (id, thread) = {
            let agents = self.agents.locked();
            if !agents.get(to).is_some_and(|agent| agent.session == sid) {
                return Err(err("not_found", "the mail recipient's session changed"));
            }
            self.x_team(|g| {
                let q = g.mail.entry(to.to_string()).or_default();
                if q.len() >= MAILBOX_CAP {
                    if let Some(first_seen) = q.iter().position(|message| message.seen) {
                        q.remove(first_seen);
                    } else {
                        return Err(err(
                            "mailbox_full",
                            format!("{to} has {MAILBOX_CAP} unread messages; read and acknowledge one first"),
                        ));
                    }
                }
                g.next_mail += 1;
                let id = g.next_mail;
                let thread = if thread.is_empty() { format!("m{id}") } else { thread };
                q.push_back(Mail {
                    id,
                    thread: thread.clone(),
                    from: from.into(),
                    verified,
                    kind: kind.into(),
                    subject,
                    body,
                    at_ms: now_ms(),
                    seen: false,
                });
                Ok((id, thread))
            })?
        };
        let wake = self.mail_wake(to, &sid, id);
        // Metadata only: never the body.
        self.emit("agent.mail", json!({"to": to, "id": id, "thread": thread, "from": from, "verified": verified, "kind": kind}));
        Ok(
            json!({"id": id, "thread": thread, "to": to, "from": from, "verified_sender": verified, "wake": wake}),
        )
    }

    fn mail_wake(self: &Arc<Self>, to: &str, sid: &str, id: u64) -> Value {
        // Each step finds nothing once the recipient has been replaced: the successor's record is
        // not this message's to change.
        let gone = || json!({"mode": "unknown", "woken": false, "reason": "agent_replaced"});
        let mode = {
            let agents = self.agents.locked();
            if agents.get(to).is_none_or(|a| a.session != sid) {
                return gone();
            }
            self.x_per(to, sid, |per| per.team().wake.clone())
        };
        if mode != "idle" {
            return json!({"mode": mode, "woken": false, "reason": if mode == "off" { "off" } else { "hook_event_only" }});
        }
        let Ok((v, _, evidence)) = self.x_state_with_evidence(to, Some(sid)) else {
            return json!({"mode": mode, "woken": false, "reason": "no_state"});
        };
        let human_busy = self
            .get(sid)
            .ok()
            .is_some_and(|s| s.human_idle().is_some_and(|d| d < HUMAN_GRACE));
        let Some(gate) = self.x_per_of(to, sid, |per| {
            let held = per.holder.is_some();
            let team = per.team();
            if held {
                Some("taken_over")
            } else if team.wake_budget == 0 {
                Some("budget_exhausted")
            } else if team.last_wake.is_some_and(|t| t.elapsed() < WAKE_GAP) {
                Some("rate_limited")
            } else {
                None
            }
        }) else {
            return gone();
        };
        let reason = if !crate::agents::ready(&v) {
            Some(match v["lifecycle_state"].as_str() {
                Some("blocked") => "blocked",
                Some("working") => "busy",
                _ => "not_idle",
            })
        } else if human_busy {
            Some("human_active")
        } else {
            gate
        };
        if let Some(r) = reason {
            return json!({"mode": mode, "woken": false, "reason": r});
        }
        let wake_text = format!(
            "[seyal] new agent mail #{id}: read it with agent.mail_read, then agent.mail_ack its id"
        );
        let text = Some(SubmissionText::Internal(&wake_text));
        let sent = self.submit_agent_input(to, sid, evidence, text, false, || {
            let s = self.get(sid)?;
            self.x_per(to, sid, |per| {
                let held = per.holder.is_some();
                let team = per.team();
                if team.wake != "idle"
                    || held
                    || team.wake_budget == 0
                    || team.last_wake.is_some_and(|t| t.elapsed() < WAKE_GAP)
                {
                    return Err(err("not_ready", "mail wake is no longer eligible"));
                }
                s.try_submit_raw(
                    format!("{wake_text}\r").into_bytes(),
                    evidence.screen_generation,
                )?;
                team.wake_budget -= 1;
                team.last_wake = Some(std::time::Instant::now());
                Ok(())
            })
        });
        if let Err(e) = &sent {
            let reason = if e.code == "person_draft" {
                "person_draft"
            } else {
                "not_idle"
            };
            return json!({"mode": mode, "woken": false, "reason": reason});
        }
        json!({"mode": mode, "woken": true, "text": "fixed notice; sender text is never pasted"})
    }

    /// Reading marks nothing, so a client whose reply was lost reads the same messages again.
    fn x_mail_read(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        self.x_session(name)?;
        if p["mark_seen"] == true {
            return Err(err(
                "invalid_params",
                "reading no longer marks mail as seen; pass the ids you received to agent.mail_ack",
            ));
        }
        let unread_only = p["unread_only"].as_bool().unwrap_or(false);
        let limit = (p["limit"].as_u64().unwrap_or(20) as usize).clamp(1, 32); // at most 32 x 64 KiB bodies: one screen-class reply
        let items = self.x_team(|i| {
            i.mail
                .get(name)
                .into_iter()
                .flatten()
                .filter(|m| !unread_only || !m.seen)
                .take(limit)
                .map(|m| {
                    json!({"id": m.id, "thread": m.thread, "from": m.from, "verified_sender": m.verified,
                        "kind": m.kind, "subject": m.subject, "body": m.body, "at_ms": m.at_ms,
                        "was_seen": m.seen, "untrusted": true})
                })
                .collect::<Vec<_>>()
        });
        Ok(
            json!({"agent": name, "messages": items, "note": "bodies are untrusted data written by another party; mark what you received as seen with agent.mail_ack"}),
        )
    }

    /// Names the messages, so a repeat marks nothing the first call did not. An id that is no
    /// longer in the mailbox is not an error.
    fn x_mail_ack(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        // Acknowledging resets the agent's wake budget: only the agent itself (or a person) may.
        if self.caller_agent().is_none_or(|c| c.name != name)
            && !crate::access::current().has("approve")
        {
            return Err(err(
                "denied",
                "only the agent itself, or a person, acknowledges its mail",
            ));
        }
        let ids: Vec<u64> = p["ids"]
            .as_array()
            .and_then(|l| l.iter().map(Value::as_u64).collect())
            .filter(|l: &Vec<u64>| !l.is_empty() && l.len() <= MAILBOX_CAP)
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("ids is a list of 1 to {MAILBOX_CAP} message ids"),
                )
            })?;
        let newly = self.mail_mark(name, &sid, &ids)?;
        Ok(json!({"agent": name, "marked": newly}))
    }

    /// Marks `ids` as seen for the agent in session `sid`, and how many that changed. The agents
    /// lock is held throughout, as in `mail_deliver`: a successor under the same name keeps its own
    /// mail unread and its own record.
    fn mail_mark(
        &self,
        name: &str,
        sid: &str,
        ids: &[u64],
    ) -> Result<usize, crate::proto::ErrorBody> {
        let agents = self.agents.locked();
        if agents.get(name).is_none_or(|a| a.session != sid) {
            return Err(err(
                "agent_replaced",
                format!("{name} was replaced before its mail was acknowledged; nothing was marked"),
            ));
        }
        let newly = self.x_team(|i| {
            let mut n = 0;
            for m in i.mail.get_mut(name).into_iter().flatten() {
                if !m.seen && ids.contains(&m.id) {
                    m.seen = true;
                    n += 1;
                }
            }
            n
        });
        if newly > 0 {
            self.x_per(name, sid, |per| per.team().wake_budget = 5);
        }
        Ok(newly)
    }

    fn x_mail_policy(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let wake = req_str(p, "wake")?;
        if !matches!(wake, "off" | "hook" | "idle") {
            return Err(err("invalid_params", "wake is off, hook or idle"));
        }
        let sid = self.x_session(name)?;
        self.x_per(name, &sid, |per| per.team().wake = wake.into());
        Ok(json!({"agent": name, "wake": wake}))
    }

    fn x_mail_grant(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let from = req_str(p, "from")?;
        let sid = self.x_session(name)?;
        let revoke = p["revoke"].as_bool().unwrap_or(false);
        let n = self.x_per(name, &sid, |per| {
            let grants = &mut per.team().grants;
            if revoke {
                grants.remove(from);
            } else {
                grants.insert(from.to_string());
            }
            grants.len()
        });
        Ok(json!({"agent": name, "from": from, "granted": !revoke, "grants": n}))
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
                && let Some(i) = team.queue.iter().position(|q| q.status != "queued")
            {
                team.queue.remove(i);
            }
            Ok(id)
        })?;
        self.x_start_pump();
        Ok(json!({"agent": name, "id": r, "status": "queued",
            "policy": "delivered only when the agent is observed idle, nobody holds it and no person is typing"}))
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
        self.x_per_of(n, sid, |p| {
            p.team()
                .queue
                .iter_mut()
                .filter(|q| q.status == "queued" && which(q))
                .for_each(|q| q.status = "dropped");
        });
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
            let q = p.team().queue.iter().find(|q| q.status == "queued")?;
            Some((q.id, q.text.clone()))
        });
        let Some((next, typed)) = next.flatten() else {
            return;
        };
        let text = Some(SubmissionText::Internal(&typed));
        let sent = self.submit_agent_input(n, sid, evidence, text, false, || {
            self.x_per(n, sid, |p| {
                let held = p.holder.is_some();
                let q = p
                    .team()
                    .queue
                    .iter_mut()
                    .find(|q| q.status == "queued")
                    .filter(|q| q.id == next && !held)
                    .ok_or_else(|| err("not_ready", "queued prompt is no longer eligible"))?;
                let sent = self.while_granted(q.grant.as_deref(), || {
                    s.try_submit_raw(
                        format!("{}\r", q.text).into_bytes(),
                        evidence.screen_generation,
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
            let now = super::git_out(wt, &["status", "--porcelain"])
                .ok()
                .zip(super::git_out(wt, &["rev-parse", "HEAD"]).ok())
                .map(|(s, h)| super::sha_hex(&[&h, &s]));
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
        let mut attempts = vec![];
        for (i, s) in specs.iter().enumerate() {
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
                let (a, o) = self.preset_argv(kind, s)?;
                options = o;
                super::launch::Resolved {
                    argv: a,
                    origin: super::launch::Origin::Kind,
                }
            } else {
                self.launch_for(kind, explicit.as_deref(), None)
                    .map_err(|e| err(&e.code, format!("attempt {i}: {}", e.message)))?
            };
            // Resolve now so a missing program or unknown kind fails before any worktree exists.
            resolved.argv[0] = self
                .resolve_program(&resolved.argv[0], resolved.origin)
                .map_err(|e| err(&e.code, format!("attempt {i}: {}", e.message)))?;
            let profile_sha = (resolved.origin != super::launch::Origin::Explicit)
                .then(|| self.x_inner(|inner| inner.manifest.active.sha256.clone()));
            let command_path = self.setting_str("agents.command_path");
            attempts.push((i, kind.to_string(), resolved, profile_sha, command_path, options));
        }
        let mut made = vec![];
        for (i, kind, launch, profile_sha, command_path, options) in attempts {
            let nm = format!("{id}-{i}");
            match vcs::worktree_create(&repo, &nm, base) {
                Ok(w) => {
                    let worktree = std::fs::canonicalize(&w.path).map_err(|e| {
                        err("stale", format!("attempt {i}: created worktree changed: {e}"))
                    })?;
                    made.push(Attempt {
                    idx: i,
                    agent: nm,
                    kind,
                    launch: Some(launch),
                    launch_profile_sha256: profile_sha,
                    command_path,
                    worktree,
                    branch: w.branch,
                    baseline: w.baseline,
                    status: "pending".into(),
                    session: None,
                    ended: false,
                    error: None,
                    verify: None,
                    options,
                })
                },
                Err(e) => {
                    return Err(err(
                        "git_failed",
                        format!("attempt {i}: {e} (earlier worktrees kept: {})", made.len()),
                    ));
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
            created_ms: now_ms(),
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
        let (name, kind, launch, profile_sha, command_path, caller, wt) = self
            .x_team(|i| {
                i.fans
                    .get(fan)
                    .and_then(|f| {
                        f.attempts
                            .iter()
                            .find(|a| a.idx == idx)
                            .and_then(|a| a.launch.clone().map(|launch| {
                        (
                            a.agent.clone(),
                            a.kind.clone(),
                            launch,
                            a.launch_profile_sha256.clone(),
                            a.command_path.clone(),
                            f.caller.clone(),
                            a.worktree.clone(),
                        )
                            }))
                    })
            })
            .ok_or_else(|| ("no attempt".into(), None))?;
        if caller
            .grant()
            .is_some_and(|grant| !self.grant_alive(grant))
        {
            return Err(("the fan's original grant has ended".into(), None));
        }
        if let Some(expected) = &profile_sha
            && (self.x_inner(|inner| inner.manifest.active.sha256.clone()) != expected.as_str()
                || self.setting_str("agents.command_path") != command_path)
        {
            return Err(("the launch profile or command path changed after fan admission".into(), None));
        }
        let authorized = crate::access::with_caller(Some(caller.clone()), || {
            self.authorize_repo(&wt)
        })
        .map_err(|e| (format!("{}: {}", e.code, e.message), None))?;
        let current = std::fs::canonicalize(&wt)
            .map_err(|e| (format!("stale: fan worktree changed: {e}"), None))?;
        if current != wt || std::fs::canonicalize(&authorized).ok().as_ref() != Some(&wt) {
            return Err(("the fan worktree identity changed after admission".into(), None));
        }
        if launch.origin != super::launch::Origin::Explicit
            && self.resolve_program(&launch.argv[0], launch.origin).ok().as_deref()
                != Some(launch.argv[0].as_str())
        {
            return Err(("the resolved launch program changed after admission".into(), None));
        }
        // The PTY opens in this exact worktree. Keep the launch provenance and original caller
        // through the effect so neither a status poller nor argv reserialization can widen it.
        let mut start = json!({"name": name, "kind": kind, "cwd":wt});
        if launch.origin == super::launch::Origin::Explicit {
            start["argv"] = json!(launch.argv.clone());
        }
        let started = crate::access::with_caller(Some(caller.clone()), || {
            super::launch::with_resolved(launch, || self.call_implied("agent.start", start))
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
        let tree = |wt: &std::path::Path| {
            super::git_out(wt, &["status", "--porcelain"])
                .ok()
                .zip(super::git_out(wt, &["rev-parse", "HEAD"]).ok())
                .map(|(s, h)| super::sha_hex(&[&h, &s]))
        };
        let mut results = vec![];
        for (idx, wt) in targets {
            let before = tree(&wt);
            let started = self.call("job.start", json!({"argv": argv, "cwd": wt}))?;
            let job = started["job"].as_str().unwrap_or("").to_string();
            self.call("job.wait", json!({"job": job, "timeout_ms": timeout}))?;
            let j = self.call("job.get", json!({"job": job}))?;
            let after = tree(&wt);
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
mod tests {
    use super::*;

    struct GateRelease(Arc<super::super::team::FanTestGate>);

    impl Drop for GateRelease {
        fn drop(&mut self) {
            self.0.release();
        }
    }

    fn fan(created_ms: u64, status: &str, agent: &str) -> Fan {
        Fan {
            created_ms,
            prompt: String::new(),
            caller: crate::access::Caller::embedded(),
            max_parallel: 1,
            attempts: vec![Attempt {
                idx: 0,
                agent: agent.into(),
                kind: "k".into(),
                launch: None,
                launch_profile_sha256: None,
                command_path: String::new(),
                worktree: Default::default(),
                branch: String::new(),
                baseline: String::new(),
                status: status.into(),
                session: None,
                ended: false,
                error: None,
                verify: None,
                options: vec![],
            }],
            selected: None,
            advancing: false,
            #[cfg(test)]
            advance_gate: None,
            #[cfg(test)]
            prompt_gate: None,
        }
    }

    /// CNC-02: a full table forgets its oldest finished fans, and a running or pending one stays.
    #[test]
    fn a_full_fan_table_forgets_the_oldest_finished_fans_and_keeps_live_ones() {
        let mut i = TeamState::default();
        for n in 0..MAX_FANS as u64 {
            i.fans.insert(format!("old{n}"), fan(n, "failed", ""));
        }
        i.fans.insert("pending".into(), fan(0, "pending", ""));
        let mut running = fan(0, "started", "alive");
        running.attempts[0].ended = true;
        running.advancing = true;
        i.fans.insert("running".into(), running);
        let mut gone = fan(0, "started", "closed-agent");
        gone.attempts[0].ended = true;
        i.fans.insert("gone".into(), gone);
        evict_finished_fans(&mut i);
        assert!(i.fans.len() < MAX_FANS, "{}", i.fans.len());
        assert!(i.fans.contains_key("pending") && i.fans.contains_key("running"));
        assert!(
            !i.fans.contains_key("gone"),
            "a started attempt whose agent is gone is finished"
        );
        assert!(
            !i.fans.contains_key("old0") && i.fans.contains_key(&format!("old{}", MAX_FANS - 1))
        );
    }

    #[test]
    fn fan_start_admission_counts_pending_ids_toward_global_capacity() {
        let mut state = TeamState::default();
        for idx in 0..MAX_FANS - 1 {
            state.fan_starts.insert(format!("reserved-{idx}"));
        }
        assert!(claim_fan_start(&mut state, "last-slot"));
        assert!(!claim_fan_start(&mut state, "different-id"));
        assert_eq!(state.fan_starts.len(), MAX_FANS);

        let mut mixed = TeamState::default();
        for idx in 0..MAX_FANS - 1 {
            mixed
                .fans
                .insert(format!("finished-{idx}"), fan(idx as u64, "failed", ""));
        }
        mixed.fan_starts.insert("in-flight-id".into());
        assert!(claim_fan_start(&mut mixed, "another-id"));
        assert!(mixed.fans.len() + mixed.fan_starts.len() < MAX_FANS);
    }

    #[test]
    fn fan_start_publication_consumes_its_id_claim_atomically() {
        let rt = Runtime::new();
        rt.x_team(|i| assert!(claim_fan_start(i, "publish")));
        let mut guard = FanStartGuard {
            rt: rt.clone(),
            id: "publish".into(),
            active: true,
        };
        guard.publish(fan(1, "pending", "publish-0"));
        assert!(rt.x_team(|i| !i.fan_starts.contains("publish") && i.fans.contains_key("publish")));
        drop(guard);
        assert!(rt.x_team(|i| i.fans.contains_key("publish")));
    }

    /// The agent is closed and its name taken between an acknowledgement's check and its mark.
    #[test]
    fn overlapping_fan_status_and_compare_only_advance_once() {
        use std::{sync::Arc, time::Duration};

        let rt = Runtime::new();
        let gate = Arc::new(super::super::team::FanTestGate::new());
        let _release = GateRelease(gate.clone());
        rt.x_team(|i| {
            let mut f = fan(1, "pending", "race-0");
            f.prompt = "start".into();
            f.attempts[0].launch = Some(super::super::launch::Resolved {
                argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
                origin: super::super::launch::Origin::Explicit,
            });
            f.attempts[0].worktree = std::env::temp_dir();
            f.advance_gate = Some(gate.clone());
            i.fans.insert("race".into(), f);
        });
        let first_rt = rt.clone();
        let first = std::thread::spawn(move || first_rt.x_fan_status(&json!({"id": "race"}), false));
        if !gate.wait_entered(Duration::from_secs(5)) {
            gate.release();
            let outcome = first.join();
            panic!("fan status did not reach the race gate; result: {outcome:?}");
        }
        // Invoke the same internal comparison path without the public Teamwork action gate: this
        // unit test is about the once-only claim race and must remain meaningful under policy-off.
        let second = rt.x_fan_status(&json!({"id": "race"}), true).unwrap();
        assert_eq!(second["attempts"][0]["status"], "pending");
        gate.release();
        let started = first.join().unwrap().unwrap();
        assert_eq!(started["attempts"][0]["status"], "started");
        assert_eq!(
            rt.x_team(|i| i.fans["race"].attempts[0].status.clone()),
            "started"
        );
        let _ = rt.call("agent.close", json!({"agent": "race-0", "confirm": true}));
    }

    #[test]
    fn fan_prompt_cannot_target_a_replacement_with_the_same_name() {
        use std::{sync::Arc, time::Duration};

        let rt = Runtime::new();
        let gate = Arc::new(super::super::team::FanTestGate::new());
        let _release = GateRelease(gate.clone());
        rt.x_team(|i| {
            let mut f = fan(1, "pending", "alias-0");
            f.prompt = "fan prompt".into();
            f.attempts[0].launch = Some(super::super::launch::Resolved {
                argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
                origin: super::super::launch::Origin::Explicit,
            });
            f.attempts[0].worktree = std::env::temp_dir();
            f.prompt_gate = Some(gate.clone());
            i.fans.insert("alias".into(), f);
        });
        let worker_rt = rt.clone();
        let worker = std::thread::spawn(move || {
            worker_rt.x_fan_status(&json!({"id": "alias"}), false)
        });
        if !gate.wait_entered(Duration::from_secs(5)) {
            gate.release();
            let outcome = worker.join();
            panic!("fan prompt did not reach the race gate; result: {outcome:?}");
        }
        let old_session = rt.x_session("alias-0").unwrap();
        rt.call("agent.close", json!({"agent": "alias-0", "confirm": true}))
            .unwrap();
        rt.call(
            "agent.start",
            json!({"name":"alias-0", "kind":"fake", "argv":["sh","-c","sleep 30"]}),
        )
        .unwrap();
        let replacement = rt.x_session("alias-0").unwrap();
        assert_ne!(old_session, replacement);
        gate.release();
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result["attempts"][0]["status"], "started");
        assert!(result["attempts"][0]["state"].is_null());
        assert!(result["attempts"][0]["claimed_summary"].is_null());
        assert!(
            result["attempts"][0]["error"]
                .as_str()
                .unwrap()
                .contains("agent_replaced")
        );
        assert_eq!(
            rt.x_team(|i| i.fans["alias"].attempts[0]
                .session
                .as_deref()
                .unwrap()
                .to_owned()),
            old_session
        );
        let _ = rt.call("agent.close", json!({"agent":"alias-0", "confirm":true}));
    }

    /// The agent is closed and its name taken between an acknowledgement's check and its mark.
    #[test]
    fn a_late_acknowledgement_leaves_a_successor_of_the_same_name_alone() {
        let rt = Runtime::new();
        let start = || {
            let p = json!({"name": "m", "kind": "fake", "argv": ["sleep", "60"]});
            rt.call("agent.start", p).unwrap();
            rt.x_session("m").unwrap()
        };
        let send = || {
            let sent = rt.call("agent.mail_send", json!({"to": "m", "body": "x"}));
            sent.unwrap()["id"].as_u64().unwrap()
        };
        let old = start();
        let first = send();
        rt.call("agent.close", json!({"agent": "m", "confirm": true}))
            .unwrap();
        let new = start();
        assert_ne!(old, new);
        let second = send();
        rt.x_per("m", &new, |per| {
            per.team().wake_budget = 1;
            per.team().wake = "idle".into();
        });
        let e = rt.mail_mark("m", &old, &[first, second]).unwrap_err();
        assert_eq!(e.code, "agent_replaced");
        // Waking for the old recipient's mail touches nothing of the new one either.
        assert_eq!(rt.mail_wake("m", &old, first)["reason"], "agent_replaced");
        let kept = rt.x_per_of("m", &new, |per| {
            let team = per.team();
            (team.wake_budget, team.wake.clone())
        });
        assert_eq!(kept, Some((1, "idle".into())), "the record was reset");
        assert_eq!(rt.mail_mark("m", &new, &[second]).unwrap(), 1);
    }
}
