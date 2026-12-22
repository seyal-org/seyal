//! Approval routing for child agents (AGT-069).
//!
//! A child agent (one started below another pane or agent, found by spawn lineage) that shows an
//! approval prompt becomes ONE Core request, decided by the first of:
//! 1. a user policy rule (`agents.approval_rules`),
//! 2. a person's scoped, expiring grant to an ancestor (`agent.grant`),
//! 3. a person, through the request (`request.answer`) or `agent.answer`.
//!
//! Nothing here names an agent: a prompt is whatever the active manifest's rules recognise as
//! `blocked`, with that rule's own approve/deny keys. An automated approval needs a rule the
//! manifest rates `high` and gives approve keys; anything else is attention for a person. The
//! answer is sent only if the same prompt (its fingerprint) is still on that same session, and
//! once per prompt. Orchestrators hold no `approve` scope, so they cannot answer or grant.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{manifest::Rule as ScreenRule, ops::parse_chord};
use crate::{
    agent::State,
    runtime::{CallResult, Runtime, err},
};

const MAX_RULES: usize = 64;
const MAX_GRANTS: usize = 64;
const MAX_RECORDS: usize = 256;
const MAX_GRANT_SECS: u64 = 3600;
const MAX_GRANT_USES: u32 = 100;
const MAX_LIST: usize = 16;
/// Most decisions one listing returns (newest first), so a reply stays a small, fixed shape.
const MAX_SHOWN: usize = 16;
const SHOWN_LINES: usize = 6;
const MAX_WORD: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Approve,
    Deny,
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Choice::Approve => "approve",
            Choice::Deny => "deny",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(Choice::Approve),
            "deny" => Some(Choice::Deny),
            _ => None,
        }
    }
    fn keys(self, rule: &ScreenRule) -> &[String] {
        match self {
            Choice::Approve => &rule.approve_keys,
            Choice::Deny => &rule.deny_keys,
        }
    }
}

/// One entry of the `agents.approval_rules` setting.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolicyRule {
    #[serde(default)]
    pub id: String,
    /// The agent kind, exactly as started (`None`: any kind).
    pub kind: Option<String>,
    /// The id of the manifest screen rule that recognised the prompt.
    pub rule: Option<String>,
    /// Only for children below the agent of this name.
    pub root: Option<String>,
    pub decision: String,
}

/// Parses the setting. An approving rule must name the prompt class (`rule`); a blanket yes is
/// refused. Anything invalid makes the whole list unusable (so a person decides), never partial.
pub(crate) fn parse_rules(text: &str) -> Result<Vec<PolicyRule>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let mut rules: Vec<PolicyRule> =
        serde_json::from_str(text).map_err(|e| format!("agents.approval_rules: {e}"))?;
    if rules.len() > MAX_RULES {
        return Err(format!("agents.approval_rules: at most {MAX_RULES} rules"));
    }
    for (i, r) in rules.iter_mut().enumerate() {
        if r.id.is_empty() {
            r.id = format!("rule{}", i + 1);
        }
        let Some(choice) = Choice::parse(&r.decision) else {
            return Err(format!("{}: decision is approve or deny", r.id));
        };
        if choice == Choice::Approve && r.rule.is_none() {
            return Err(format!(
                "{}: an approving rule must name the prompt rule it covers",
                r.id
            ));
        }
        for w in [&r.id]
            .into_iter()
            .chain(r.kind.iter())
            .chain(r.rule.iter())
            .chain(r.root.iter())
        {
            if w.is_empty() || w.len() > MAX_WORD || w.chars().any(char::is_control) {
                return Err(format!("{}: words are 1..={MAX_WORD} characters", r.id));
            }
        }
    }
    Ok(rules)
}

/// A person's permission to decide for descendants of one run, bound to its session.
#[derive(Clone, Debug)]
pub(crate) struct Grant {
    pub id: String,
    pub holder_session: String,
    pub holder: String,
    pub kinds: Vec<String>,
    pub rules: Vec<String>,
    pub choice: Choice,
    pub expires: Instant,
    pub expires_ms: u64,
    pub uses_left: Option<u32>,
    pub by: String,
    pub created_ms: u64,
    pub revoked: bool,
}

/// What the router knows of one blocked prompt.
pub(crate) struct Prompt<'a> {
    pub kind: &'a str,
    pub rule: &'a ScreenRule,
    /// Spawn ancestors of the child: (session, agent name if it has one).
    pub ancestors: &'a [(String, Option<String>)],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decider {
    Rule(String),
    Grant(String),
}

fn may_decide(choice: Choice, rule: &ScreenRule) -> bool {
    !choice.keys(rule).is_empty() && (choice == Choice::Deny || rule.confidence == "high")
}

/// The first user rule, else the first live grant of an ancestor, that decides this prompt.
pub(crate) fn decide(
    p: &Prompt,
    rules: &[PolicyRule],
    grants: &[Grant],
    now: Instant,
) -> Option<(Choice, Decider)> {
    for r in rules {
        let choice = Choice::parse(&r.decision)?;
        let hit = r.kind.as_deref().is_none_or(|k| k == p.kind)
            && r.rule.as_deref().is_none_or(|x| x == p.rule.id)
            && r.root
                .as_deref()
                .is_none_or(|n| p.ancestors.iter().any(|a| a.1.as_deref() == Some(n)));
        if hit && may_decide(choice, p.rule) {
            return Some((choice, Decider::Rule(r.id.clone())));
        }
    }
    grants.iter().find_map(|g| {
        let hit = !g.revoked
            && g.expires > now
            && g.uses_left != Some(0)
            && p.ancestors.iter().any(|a| a.0 == g.holder_session)
            && (g.kinds.is_empty() || g.kinds.iter().any(|k| k == p.kind))
            && g.rules.iter().any(|x| x == &p.rule.id);
        (hit && may_decide(g.choice, p.rule)).then(|| (g.choice, Decider::Grant(g.id.clone())))
    })
}

/// A prompt being routed: one per child session while it is blocked.
struct Route {
    fingerprint: String,
    request: Option<String>,
    decided: bool,
    first_seen_ms: u64,
}

#[derive(Default)]
pub(crate) struct Routes {
    grants: Vec<Grant>,
    next_grant: u64,
    routes: HashMap<String, Route>,
    records: VecDeque<Value>,
    next_record: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn who() -> String {
    crate::runtime::state::current_ctx()
        .and_then(|c| c["client"].as_str().map(String::from))
        .unwrap_or_else(|| "client".into())
}

fn word_list(p: &Value, key: &str) -> Result<Vec<String>, crate::proto::ErrorBody> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let a = v
        .as_array()
        .filter(|a| a.len() <= MAX_LIST)
        .ok_or_else(|| err("invalid_params", format!("{key} is a list of up to {MAX_LIST}")))?;
    a.iter()
        .map(|x| {
            x.as_str()
                .filter(|s| !s.is_empty() && s.len() <= MAX_WORD && !s.chars().any(char::is_control))
                .map(String::from)
                .ok_or_else(|| err("invalid_params", format!("{key}: words of 1..={MAX_WORD}")))
        })
        .collect()
}

impl Runtime {
    pub(crate) fn route_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.grant" => self.x_grant(p),
            "agent.approvals" => Ok(self.x_approvals(p)),
            _ => return None,
        })
    }

    fn rules_setting(&self) -> Result<Vec<PolicyRule>, String> {
        parse_rules(&self.setting_str("agents.approval_rules"))
    }

    fn x_grant(self: &Arc<Self>, p: &Value) -> CallResult {
        if let Some(id) = p["revoke"].as_str() {
            let hit = self.x_inner(|i| {
                i.approvals
                    .grants
                    .iter_mut()
                    .find(|g| g.id == id)
                    .map(|g| g.revoked = true)
                    .is_some()
            });
            if !hit {
                return Err(err("not_found", format!("no grant {id}")));
            }
            self.emit("agent.grant_revoked", json!({"grant": id, "by": who()}));
            return Ok(json!({"grant": id, "revoked": true}));
        }
        if p["scope"].as_str().is_some_and(|s| s != "subtree") {
            return Err(err("invalid_params", "scope is subtree"));
        }
        let (holder, holder_session) = match (p["agent"].as_str(), p["session"].as_str()) {
            (Some(a), None) => (a.to_string(), self.x_session(a)?),
            (None, Some(s)) => {
                self.get(s)?;
                (self.agent_of_session(s).unwrap_or_default(), s.to_string())
            }
            _ => return Err(err("invalid_params", "name the run: agent or session")),
        };
        let rules = word_list(p, "rules")?;
        if rules.is_empty() {
            return Err(err(
                "invalid_params",
                "rules: name the prompt rules this grant covers (agent.blocked shows a prompt's rule)",
            ));
        }
        let kinds = word_list(p, "kinds")?;
        let choice = match p["decision"].as_str() {
            None => Choice::Approve,
            Some(s) => Choice::parse(s)
                .ok_or_else(|| err("invalid_params", "decision is approve or deny"))?,
        };
        let secs = p["expires_secs"]
            .as_u64()
            .filter(|s| (1..=MAX_GRANT_SECS).contains(s))
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("expires_secs is required, 1..={MAX_GRANT_SECS}"),
                )
            })?;
        let uses = match p.get("max_uses").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|n| (1..=MAX_GRANT_USES as u64).contains(n))
                    .ok_or_else(|| {
                        err("invalid_params", format!("max_uses is 1..={MAX_GRANT_USES}"))
                    })? as u32,
            ),
        };
        let now_ms = now_ms();
        let grant = self.x_inner(|i| {
            let now = Instant::now();
            i.approvals
                .grants
                .retain(|g| !g.revoked && g.expires > now && g.uses_left != Some(0));
            if i.approvals.grants.len() >= MAX_GRANTS {
                return Err(err("limit", format!("at most {MAX_GRANTS} live grants")));
            }
            i.approvals.next_grant += 1;
            let g = Grant {
                id: format!("grant{}", i.approvals.next_grant),
                holder_session,
                holder,
                kinds,
                rules,
                choice,
                expires: now + Duration::from_secs(secs),
                expires_ms: now_ms + secs * 1000,
                uses_left: uses,
                by: who(),
                created_ms: now_ms,
                revoked: false,
            };
            i.approvals.grants.push(g.clone());
            Ok(g)
        })?;
        self.emit("agent.granted", grant_view(&grant));
        Ok(grant_view(&grant))
    }

    fn x_approvals(self: &Arc<Self>, p: &Value) -> Value {
        let limit = p["limit"].as_u64().map_or(8, |n| n.clamp(1, MAX_SHOWN as u64)) as usize;
        let now = Instant::now();
        let (grants, records, pending) = self.x_inner(|i| {
            let grants: Vec<Value> = i
                .approvals
                .grants
                .iter()
                .filter(|g| !g.revoked && g.expires > now)
                .map(grant_view)
                .collect();
            let pending: Vec<Value> = i
                .approvals
                .routes
                .iter()
                .filter(|(_, r)| !r.decided)
                .take(MAX_SHOWN)
                .map(|(s, r)| {
                    json!({"session": s, "fingerprint": r.fingerprint, "request": r.request,
                        "since_ms": r.first_seen_ms})
                })
                .collect();
            (
                grants,
                i.approvals.records.iter().rev().take(limit).cloned().collect::<Vec<_>>(),
                pending,
            )
        });
        let rules = match self.rules_setting() {
            Ok(r) => json!(r.iter().map(|r| json!({"id": r.id, "kind": r.kind, "rule": r.rule,
                "root": r.root, "decision": r.decision})).collect::<Vec<_>>()),
            Err(e) => json!({"error": e}),
        };
        json!({"rules": rules, "grants": grants, "pending": pending, "decisions": records,
            "orchestrators_can_answer": false})
    }

    /// The supervisor tick: route every blocked child's prompt.
    pub(crate) fn route_child_blocks(self: &Arc<Self>) {
        let blocked: Vec<(String, String, String)> = self
            .agents
            .locked()
            .values()
            .filter(|a| a.last_display_state == State::Blocked)
            .map(|a| (a.name.clone(), a.session.clone(), a.kind.clone()))
            .collect();
        let live: std::collections::HashSet<String> =
            blocked.iter().map(|b| b.1.clone()).collect();
        // A route whose agent is no longer blocked is over: the prompt went away.
        let gone: Vec<(String, Option<String>, bool)> = self.x_inner(|i| {
            let gone: Vec<String> = i
                .approvals
                .routes
                .keys()
                .filter(|s| !live.contains(*s))
                .cloned()
                .collect();
            gone.into_iter()
                .filter_map(|s| {
                    i.approvals
                        .routes
                        .remove(&s)
                        .map(|r| (s, r.request, r.decided))
                })
                .collect()
        });
        for (_, request, decided) in gone {
            if let (Some(id), false) = (request, decided) {
                self.withdraw_request(&id, "prompt_gone");
            }
        }
        for (name, session, kind) in blocked {
            let ancestors = self.spawn_ancestors(&session);
            if ancestors.is_empty() {
                continue;
            }
            let _ = self.route_one(&name, &session, &kind, &ancestors);
        }
    }

    /// Spawn ancestors of a session, nearest first, with the agent name of each if it has one.
    fn spawn_ancestors(&self, session: &str) -> Vec<(String, Option<String>)> {
        let sessions = self.pane_tree.locked().ancestors_of(session);
        sessions
            .into_iter()
            .map(|s| {
                let name = self.agent_of_session(&s);
                (s, name)
            })
            .collect()
    }

    fn route_one(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        kind: &str,
        ancestors: &[(String, Option<String>)],
    ) -> Result<(), crate::proto::ErrorBody> {
        let (view, sid, det) = self.blocked_info(name)?;
        if sid != session || view["state"] != "blocked" || det.state != "blocked" {
            return Ok(());
        }
        let fp = det.fingerprint.clone();
        let Some(rule) = det.rule.clone() else {
            return Ok(());
        };
        enum Step {
            Skip,
            Poll(String),
            New,
        }
        let step = self.x_inner(|i| match i.approvals.routes.get(session) {
            Some(r) if r.fingerprint == fp && r.decided => Step::Skip,
            Some(r) if r.fingerprint == fp => match &r.request {
                Some(id) => Step::Poll(id.clone()),
                None => Step::Skip,
            },
            _ => Step::New,
        });
        match step {
            Step::Skip => Ok(()),
            Step::Poll(id) => self.poll_request(name, session, &fp, &rule, &id),
            Step::New => {
                // A different prompt replaced the one that was open: its request is stale.
                let old = self.x_inner(|i| i.approvals.routes.remove(session));
                if let Some(Route {
                    request: Some(id),
                    decided: false,
                    ..
                }) = old
                {
                    self.withdraw_request(&id, "prompt_changed");
                }
                let rules = self.rules_setting().unwrap_or_default();
                let grants = self.x_inner(|i| i.approvals.grants.clone());
                let prompt = Prompt {
                    kind,
                    rule: &rule,
                    ancestors,
                };
                let first = now_ms();
                if let Some((choice, decider)) = decide(&prompt, &rules, &grants, Instant::now()) {
                    self.x_inner(|i| {
                        i.approvals.routes.insert(
                            session.to_string(),
                            Route {
                                fingerprint: fp.clone(),
                                request: None,
                                decided: false,
                                first_seen_ms: first,
                            },
                        )
                    });
                    return self.apply(name, session, &fp, &rule, choice, decider_json(&decider), None);
                }
                let can_answer = !rule.approve_keys.is_empty() || !rule.deny_keys.is_empty();
                let request = if can_answer {
                    Some(self.open_request(name, session, kind, &fp, &rule, &view, ancestors)?)
                } else {
                    // No keys to type: the person answers in the agent's own pane (attention).
                    None
                };
                self.x_inner(|i| {
                    i.approvals.routes.insert(
                        session.to_string(),
                        Route {
                            fingerprint: fp.clone(),
                            request,
                            decided: false,
                            first_seen_ms: first,
                        },
                    )
                });
                Ok(())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_request(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        kind: &str,
        fp: &str,
        rule: &ScreenRule,
        view: &Value,
        ancestors: &[(String, Option<String>)],
    ) -> Result<String, crate::proto::ErrorBody> {
        let prompt = super::blocked_prompt(view["text"].as_str().unwrap_or(""), Some(&rule.id));
        let lines = prompt["lines"].as_array().cloned().unwrap_or_default();
        let detail = lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let pane = self.agents.locked().get(name).and_then(|a| a.pane.clone());
        let review = json!({
            "kind": "agent_prompt",
            "agent": name, "agent_kind": kind, "session": session, "fingerprint": fp,
            "rule": rule.id, "confidence": rule.confidence,
            "can_approve": !rule.approve_keys.is_empty(), "can_deny": !rule.deny_keys.is_empty(),
            "below": ancestors.iter().filter_map(|a| a.1.clone()).collect::<Vec<_>>(),
            "prompt": lines,
            "effect": "Types the manifest's approve or deny keys into that agent's terminal, once, only while this exact prompt is still showing.",
        });
        let made = self.request_create_reviewed(
            json!({"kind": "approve", "title": format!("{name} is asking for permission"),
                "detail": detail, "agent": name, "pane": pane}),
            review,
        )?;
        Ok(made["id"].as_str().unwrap_or_default().to_string())
    }

    /// A person's answer to the request becomes keys, once; an expired or cancelled one only ends.
    fn poll_request(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        fp: &str,
        rule: &ScreenRule,
        id: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        let (status, answer, by) = {
            let mut rq = self.requests.locked();
            let _ = rq.expire();
            match rq.items.get(id) {
                Some(r) => (
                    r.status.clone(),
                    r.answer.clone(),
                    r.resolved_by.clone().unwrap_or_else(|| "client".into()),
                ),
                None => (crate::requests::Status::Cancelled, None, String::new()),
            }
        };
        use crate::requests::Status;
        match status {
            Status::Pending => Ok(()),
            Status::Answered => {
                let choice = match answer.as_ref().and_then(Value::as_bool) {
                    Some(true) => Choice::Approve,
                    Some(false) => Choice::Deny,
                    None => return self.close_route(session, "malformed_answer"),
                };
                let decider = json!({"type": "person", "by": by});
                self.apply(name, session, fp, rule, choice, decider, Some(id))
            }
            Status::Expired | Status::Cancelled => {
                self.record(name, session, fp, rule, None, json!({"type": "none"}), Some(id), "request_ended");
                self.close_route(session, "request_ended")
            }
        }
    }

    fn close_route(&self, session: &str, _why: &str) -> Result<(), crate::proto::ErrorBody> {
        self.x_inner(|i| {
            if let Some(r) = i.approvals.routes.get_mut(session) {
                r.decided = true;
            }
        });
        Ok(())
    }

    /// Sends the choice's keys if, and only if, the prompt the decision was made for is still the
    /// one on that session. A person typing right now defers it to the next tick.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        fp: &str,
        rule: &ScreenRule,
        choice: Choice,
        decider: Value,
        request: Option<&str>,
    ) -> Result<(), crate::proto::ErrorBody> {
        let (view, sid, det) = self.blocked_info(name)?;
        if sid != session
            || view["state"] != "blocked"
            || det.state != "blocked"
            || det.fingerprint != fp
        {
            self.record(name, session, fp, rule, None, decider, request, "stale_prompt");
            if let Some(id) = request {
                self.withdraw_request(id, "prompt_changed");
            }
            return self.close_route(session, "stale");
        }
        if self.x_human_check(session, false).is_err() {
            return Ok(());
        }
        let chords: Vec<_> = choice.keys(rule).iter().filter_map(|k| parse_chord(k)).collect();
        if chords.is_empty() {
            self.record(name, session, fp, rule, None, decider, request, "no_keys");
            return self.close_route(session, "no_keys");
        }
        // Decided before the keys go, so a slow sample can never type them twice.
        self.close_route(session, "sent")?;
        self.send_chords(session, &chords)?;
        if let Some(id) = decider["grant"].as_str() {
            self.x_inner(|i| {
                if let Some(g) = i.approvals.grants.iter_mut().find(|g| g.id == id)
                    && let Some(n) = g.uses_left.as_mut()
                {
                    *n = n.saturating_sub(1);
                }
            });
        }
        self.record(name, session, fp, rule, Some(choice), decider, request, "sent");
        Ok(())
    }

    /// An explicit `agent.answer` is a person's decision for the same prompt: it is recorded and
    /// closes the routed request, so the prompt is not asked twice.
    pub(crate) fn route_note_answer(&self, name: &str, session: &str, fp: &str, choice: &str, by: &str) {
        let route = self.x_inner(|i| {
            i.approvals.routes.get_mut(session).filter(|r| r.fingerprint == fp).map(|r| {
                let first = !r.decided;
                r.decided = true;
                (first, r.request.clone())
            })
        });
        let Some((first, request)) = route else { return };
        if first && let Some(id) = &request {
            self.withdraw_request(id, "answered_directly");
        }
        let choice = Choice::parse(choice);
        self.push_record(json!({"agent": name, "session": session, "fingerprint": fp,
            "choice": choice.map(Choice::name), "decider": {"type": "person", "by": by},
            "request": request, "outcome": "sent"}));
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        fp: &str,
        rule: &ScreenRule,
        choice: Option<Choice>,
        decider: Value,
        request: Option<&str>,
        outcome: &str,
    ) {
        let text = self
            .x_state(name)
            .ok()
            .and_then(|(v, _)| v["text"].as_str().map(String::from))
            .unwrap_or_default();
        let shown = super::blocked_prompt(&text, Some(&rule.id));
        let rec = json!({"agent": name, "session": session, "fingerprint": fp, "rule": rule.id,
            "choice": choice.map(Choice::name), "decider": decider, "request": request,
            "outcome": outcome, "prompt": tail_lines(&shown["lines"])});
        self.push_record(rec);
    }

    fn push_record(&self, mut rec: Value) {
        let at = now_ms();
        self.x_inner(|i| {
            i.approvals.next_record += 1;
            rec["id"] = json!(format!("decision{}", i.approvals.next_record));
            rec["at_ms"] = json!(at);
            if i.approvals.records.len() >= MAX_RECORDS {
                i.approvals.records.pop_front();
            }
            i.approvals.records.push_back(rec.clone());
        });
        self.emit("agent.approval", rec);
    }
}

/// The last few lines of a shown prompt: what a person needs to see which prompt it was.
fn tail_lines(lines: &Value) -> Value {
    let all = lines.as_array().cloned().unwrap_or_default();
    json!(all[all.len().saturating_sub(SHOWN_LINES)..])
}

fn decider_json(d: &Decider) -> Value {
    match d {
        Decider::Rule(id) => json!({"type": "rule", "rule": id}),
        Decider::Grant(id) => json!({"type": "grant", "grant": id}),
    }
}

fn grant_view(g: &Grant) -> Value {
    json!({"grant": g.id, "to": g.holder, "session": g.holder_session, "scope": "subtree",
        "kinds": g.kinds, "rules": g.rules, "decision": g.choice.name(),
        "expires_ms": g.expires_ms, "uses_left": g.uses_left, "by": g.by,
        "created_ms": g.created_ms})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_rule(id: &str, conf: &str, approve: &[&str], deny: &[&str]) -> ScreenRule {
        ScreenRule {
            id: id.into(),
            state: "blocked".into(),
            contains: vec![],
            last_line: vec![],
            tail: 25,
            confidence: conf.into(),
            approve_keys: approve.iter().map(|s| s.to_string()).collect(),
            deny_keys: deny.iter().map(|s| s.to_string()).collect(),
        }
    }
    fn grant(id: &str, holder: &str, rules: &[&str], secs: u64) -> Grant {
        Grant {
            id: id.into(),
            holder_session: holder.into(),
            holder: String::new(),
            kinds: vec![],
            rules: rules.iter().map(|s| s.to_string()).collect(),
            choice: Choice::Approve,
            expires: Instant::now() + Duration::from_secs(secs),
            expires_ms: 0,
            uses_left: None,
            by: "p".into(),
            created_ms: 0,
            revoked: false,
        }
    }
    fn anc() -> Vec<(String, Option<String>)> {
        vec![("s-lead".into(), Some("lead".into())), ("s-root".into(), None)]
    }

    #[test]
    fn rules_parse_and_an_approving_rule_must_name_its_prompt() {
        assert!(parse_rules("").unwrap().is_empty());
        let r = parse_rules(r#"[{"rule":"yn-prompt","decision":"approve","kind":"codex"}]"#).unwrap();
        assert_eq!(r[0].id, "rule1");
        assert!(parse_rules(r#"[{"decision":"approve"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny"}]"#).is_ok());
        assert!(parse_rules(r#"[{"decision":"yes","rule":"x"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny","extra":1}]"#).is_err());
        assert!(parse_rules("not json").is_err());
    }

    #[test]
    fn a_rule_beats_a_grant_and_a_grant_needs_a_live_ancestor() {
        let rule = screen_rule("yn-prompt", "high", &["y", "Enter"], &["n", "Enter"]);
        let p = Prompt { kind: "pi", rule: &rule, ancestors: &anc() };
        let rules = parse_rules(r#"[{"id":"no","rule":"yn-prompt","decision":"deny"}]"#).unwrap();
        let grants = [grant("g1", "s-lead", &["yn-prompt"], 60)];
        let now = Instant::now();
        let (c, d) = decide(&p, &rules, &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Deny, Decider::Rule("no".into())));
        let (c, d) = decide(&p, &[], &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Approve, Decider::Grant("g1".into())));
        // not an ancestor, expired, revoked, used up, other rule: a person decides
        let other = [grant("g2", "s-other", &["yn-prompt"], 60)];
        assert!(decide(&p, &[], &other, now).is_none());
        assert!(decide(&p, &[], &grants, now + Duration::from_secs(61)).is_none());
        let mut gone = grants.clone();
        gone[0].revoked = true;
        assert!(decide(&p, &[], &gone, now).is_none());
        gone[0].revoked = false;
        gone[0].uses_left = Some(0);
        assert!(decide(&p, &[], &gone, now).is_none());
        assert!(decide(&p, &[], &[grant("g3", "s-lead", &["other"], 60)], now).is_none());
    }

    #[test]
    fn automation_approves_only_a_high_rated_rule_with_keys() {
        let now = Instant::now();
        let rules = parse_rules(r#"[{"rule":"r","decision":"approve"}]"#).unwrap();
        for (conf, approve, expect) in [("high", &["y"][..], true), ("medium", &["y"], false), ("high", &[], false)] {
            let rule = screen_rule("r", conf, approve, &["n"]);
            let p = Prompt { kind: "k", rule: &rule, ancestors: &anc() };
            assert_eq!(decide(&p, &rules, &[], now).is_some(), expect, "{conf} {approve:?}");
        }
        // a deny needs only its own keys
        let deny = parse_rules(r#"[{"decision":"deny"}]"#).unwrap();
        let rule = screen_rule("any", "low", &[], &["n"]);
        let p = Prompt { kind: "k", rule: &rule, ancestors: &anc() };
        assert_eq!(decide(&p, &deny, &[], now).unwrap().0, Choice::Deny);
    }

    #[test]
    fn root_and_kind_narrow_a_rule() {
        let rule = screen_rule("r", "high", &["y"], &[]);
        let now = Instant::now();
        let p = Prompt { kind: "amp", rule: &rule, ancestors: &anc() };
        let by_root = |root: &str, kind: &str| {
            parse_rules(&format!(r#"[{{"rule":"r","decision":"approve","root":"{root}","kind":"{kind}"}}]"#)).unwrap()
        };
        assert!(decide(&p, &by_root("lead", "amp"), &[], now).is_some());
        assert!(decide(&p, &by_root("nobody", "amp"), &[], now).is_none());
        assert!(decide(&p, &by_root("lead", "bob"), &[], now).is_none());
    }
}
