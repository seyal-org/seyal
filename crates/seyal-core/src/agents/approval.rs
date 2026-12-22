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
    /// That rule's `digest` (`agent.blocked` shows it). Required to approve: a rule of the same id
    /// that was redefined no longer matches.
    pub digest: Option<String>,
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
        if choice == Choice::Approve && (r.rule.is_none() || r.digest.is_none()) {
            return Err(format!(
                "{}: an approving rule must name the prompt rule and its digest (agent.blocked shows both)",
                r.id
            ));
        }
        for w in [&r.id]
            .into_iter()
            .chain(r.kind.iter())
            .chain(r.rule.iter())
            .chain(r.digest.iter())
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
    /// (prompt rule id, that rule's digest) pairs.
    pub rules: Vec<(String, String)>,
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
    /// More than one blocked rule matches the screen.
    pub ambiguous: bool,
    /// Spawn ancestors of the child: (session, agent name if it has one).
    pub ancestors: &'a [(String, Option<String>)],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decider {
    Rule(String),
    Grant(String),
}

/// Unattended answers need the rule author's opt-in, a prompt anchored as the last line of the
/// screen, exactly one blocked rule matching, and keys for the choice. Anything else is attention.
fn may_decide(choice: Choice, p: &Prompt) -> bool {
    p.rule.auto && !p.rule.last_line.is_empty() && !p.ambiguous && !choice.keys(p.rule).is_empty()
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
            && r.digest.as_deref().is_none_or(|d| d == p.rule.digest())
            && r.root
                .as_deref()
                .is_none_or(|n| p.ancestors.iter().any(|a| a.1.as_deref() == Some(n)));
        if hit && may_decide(choice, p) {
            return Some((choice, Decider::Rule(r.id.clone())));
        }
    }
    grants.iter().find_map(|g| {
        let hit = !g.revoked
            && g.expires > now
            && g.uses_left != Some(0)
            && p.ancestors.iter().any(|a| a.0 == g.holder_session)
            && (g.kinds.is_empty() || g.kinds.iter().any(|k| k == p.kind))
            && g.rules.iter().any(|(id, d)| *id == p.rule.id && *d == p.rule.digest());
        (hit && may_decide(g.choice, p)).then(|| (g.choice, Decider::Grant(g.id.clone())))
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
        let rules: Vec<(String, String)> = word_list(p, "rules")?
            .into_iter()
            .map(|w| {
                w.rsplit_once(':')
                    .filter(|(i, d)| !i.is_empty() && d.len() == 16)
                    .map(|(i, d)| (i.to_string(), d.to_string()))
                    .ok_or_else(|| {
                        err(
                            "invalid_params",
                            "rules: name each prompt rule as id:digest (agent.blocked shows both)",
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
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
                let ambiguous = self
                    .x_inner(|i| i.manifest.active.clone())
                    .blocked_matches(kind, view["text"].as_str().unwrap_or(""))
                    != 1;
                let prompt = Prompt {
                    kind,
                    rule: &rule,
                    ambiguous,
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
        "kinds": g.kinds, "rules": g.rules.iter().map(|(i, d)| format!("{i}:{d}")).collect::<Vec<_>>(), "decision": g.choice.name(),
        "expires_ms": g.expires_ms, "uses_left": g.uses_left, "by": g.by,
        "created_ms": g.created_ms})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_rule(id: &str, auto: bool, approve: &[&str], deny: &[&str]) -> ScreenRule {
        ScreenRule {
            id: id.into(),
            state: "blocked".into(),
            contains: vec![],
            last_line: vec!["allow? (y/n)".into()],
            tail: 25,
            confidence: "high".into(),
            approve_keys: approve.iter().map(|s| s.to_string()).collect(),
            deny_keys: deny.iter().map(|s| s.to_string()).collect(),
            auto,
        }
    }
    fn grant(id: &str, holder: &str, rule: &ScreenRule, secs: u64) -> Grant {
        Grant {
            id: id.into(),
            holder_session: holder.into(),
            holder: String::new(),
            kinds: vec![],
            rules: vec![(rule.id.clone(), rule.digest())],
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
    fn prompt<'a>(kind: &'a str, rule: &'a ScreenRule, anc: &'a [(String, Option<String>)]) -> Prompt<'a> {
        Prompt { kind, rule, ambiguous: false, ancestors: anc }
    }
    fn rules_for(rule: &ScreenRule, decision: &str, extra: &str) -> Vec<PolicyRule> {
        parse_rules(&format!(
            r#"[{{"id":"r","rule":"{}","digest":"{}","decision":"{decision}"{extra}}}]"#,
            rule.id,
            rule.digest()
        ))
        .unwrap()
    }

    #[test]
    fn rules_parse_and_an_approving_rule_must_name_its_prompt_and_digest() {
        assert!(parse_rules("").unwrap().is_empty());
        assert!(parse_rules(r#"[{"rule":"x","digest":"d","decision":"approve","kind":"kind-a"}]"#).is_ok());
        assert!(parse_rules(r#"[{"rule":"x","decision":"approve"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"approve"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny"}]"#).is_ok());
        assert!(parse_rules(r#"[{"decision":"yes","rule":"x"}]"#).is_err());
        assert!(parse_rules(r#"[{"decision":"deny","extra":1}]"#).is_err());
        assert!(parse_rules("not json").is_err());
    }

    #[test]
    fn a_rule_beats_a_grant_and_a_grant_needs_a_live_ancestor() {
        let rule = screen_rule("ask", true, &["y", "Enter"], &["n", "Enter"]);
        let a = anc();
        let p = prompt("kind-a", &rule, &a);
        let rules = rules_for(&rule, "deny", "");
        let grants = [grant("g1", "s-lead", &rule, 60)];
        let now = Instant::now();
        let (c, d) = decide(&p, &rules, &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Deny, Decider::Rule("r".into())));
        let (c, d) = decide(&p, &[], &grants, now).unwrap();
        assert_eq!((c, d), (Choice::Approve, Decider::Grant("g1".into())));
        let other = [grant("g2", "s-other", &rule, 60)];
        assert!(decide(&p, &[], &other, now).is_none());
        assert!(decide(&p, &[], &grants, now + Duration::from_secs(61)).is_none());
        let mut gone = grants.clone();
        gone[0].revoked = true;
        assert!(decide(&p, &[], &gone, now).is_none());
        gone[0].revoked = false;
        gone[0].uses_left = Some(0);
        assert!(decide(&p, &[], &gone, now).is_none());
        // a grant made for another rule or another digest of it does not cover this one
        let mut moved = grants.clone();
        moved[0].rules = vec![("ask".into(), "0000000000000000".into())];
        assert!(decide(&p, &[], &moved, now).is_none());
    }

    #[test]
    fn automation_needs_opt_in_an_anchor_one_matching_rule_and_keys() {
        let now = Instant::now();
        let a = anc();
        let base = screen_rule("ask", true, &["y"], &["n"]);
        let ok = |rule: &ScreenRule, ambiguous: bool| {
            let p = Prompt { kind: "k", rule, ambiguous, ancestors: &a };
            decide(&p, &rules_for(&base, "approve", ""), &[], now).is_some()
        };
        assert!(ok(&base, false));
        assert!(!ok(&base, true), "ambiguous screens are attention");
        let mut no_opt_in = base.clone();
        no_opt_in.auto = false;
        assert!(!ok(&no_opt_in, false));
        let mut floating = base.clone();
        floating.last_line.clear();
        assert!(!ok(&floating, false), "an unanchored prompt is never automated");
        let mut keyless = base.clone();
        keyless.approve_keys.clear();
        assert!(!ok(&keyless, false));
        // a redefined rule of the same id has another digest: the user rule no longer matches
        let mut redefined = base.clone();
        redefined.approve_keys = vec!["x".into()];
        assert!(!ok(&redefined, false));
    }

    #[test]
    fn root_and_kind_narrow_a_rule() {
        let rule = screen_rule("ask", true, &["y"], &[]);
        let now = Instant::now();
        let a = anc();
        let p = prompt("kind-a", &rule, &a);
        let by = |root: &str, kind: &str| {
            rules_for(&rule, "approve", &format!(r#","root":"{root}","kind":"{kind}""#))
        };
        assert!(decide(&p, &by("lead", "kind-a"), &[], now).is_some());
        assert!(decide(&p, &by("nobody", "kind-a"), &[], now).is_none());
        assert!(decide(&p, &by("lead", "kind-b"), &[], now).is_none());
    }
}
