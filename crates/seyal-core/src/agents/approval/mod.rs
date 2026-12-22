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

use serde_json::{Value, json};

mod api;
mod gate;
mod policy;
mod requests;
mod seam;
use requests::stale_request;
use seam::gap_hook;
mod store;
#[cfg(test)]
mod tests;
use store::{decider_json, tail_lines};

use super::{manifest::Rule as ScreenRule, ops::parse_chord};
use crate::{
    agent::State,
    runtime::{CallResult, Runtime, err},
};
use policy::{Choice, Grant, PolicyRule, Prompt, RuleError, decide, parse_rules};

const MAX_GRANTS: usize = 64;
pub(super) const MAX_RECORDS: usize = 256;
const MAX_GRANT_SECS: u64 = 3600;
const MAX_GRANT_USES: u32 = 100;
const MAX_LIST: usize = 16;
/// Most decisions one listing returns (newest first), so a reply stays a small, fixed shape.
const MAX_SHOWN: usize = 16;
const SHOWN_LINES: usize = 6;

/// Where a routed prompt stands. It is claimed exactly once, under the state lock, before any key
/// is typed, by whichever path answers first (rule, grant, request answer or `agent.answer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for a decision (and, if one was made but could not be applied yet, for a retry).
    Open,
    /// The keys went (or are going) out.
    Claimed,
    /// Over: stale, nothing to type, or nobody can answer.
    Closed,
}

/// A prompt being routed: one per child session while it is blocked. `lines` is the redacted text
/// that was shown when the route was made; the request, the decision record and the stale check
/// all use exactly it.
struct Route {
    digest: String,
    rule: String,
    lines: Vec<String>,
    request: Option<String>,
    phase: Phase,
    /// A decision already made whose keys wait for the person to stop typing, or for a retry.
    decision: Option<(Choice, Value)>,
    attempts: u8,
    sent_at: Option<Instant>,
    /// How many times keys left the same prompt showing and a person was asked again.
    escalations: u8,
    /// The agent stopped reading as blocked; the route survives a short flap (any phase).
    missing_since: Option<Instant>,
    first_seen_ms: u64,
    /// Set once the prompt kept changing: the route is then informational (no answer to the
    /// request is typed) and this is when it last changed.
    churned: Option<Instant>,
    /// When the supervisor last looked at this route's screen (over routes need no hot polling).
    checked: Instant,
}

impl Route {
    fn new(
        digest: &str,
        rule: &str,
        lines: Vec<String>,
        request: Option<String>,
        phase: Phase,
        decision: Option<(Choice, Value)>,
    ) -> Self {
        Route {
            digest: digest.to_string(),
            rule: rule.to_string(),
            lines,
            request,
            phase,
            decision,
            attempts: 0,
            sent_at: (phase == Phase::Claimed).then(Instant::now),
            escalations: 0,
            missing_since: None,
            first_seen_ms: now_ms(),
            churned: None,
            checked: Instant::now(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Routes {
    grants: Vec<Grant>,
    next_grant: u64,
    routes: HashMap<String, Route>,
    /// Per session: prompt changes seen in the current window (a child redrawing its prompt).
    churn: HashMap<String, (Instant, u32)>,
    records: VecDeque<Value>,
    next_record: u64,
}

/// A session whose open prompt changes more than this many times in `CHURN_WINDOW` keeps its first
/// request (one attention item) instead of a new request per redraw.
const MAX_CHANGES: u32 = 4;
const CHURN_WINDOW: Duration = Duration::from_secs(60);
/// A churning prompt that held still this long is routed as a new prompt again.
const CHURN_QUIET: Duration = Duration::from_secs(10);
/// A finished or claimed route's screen is looked at this often, not every tick.
const RECHECK: Duration = Duration::from_secs(2);
/// A person is asked again at most this many times when keys left the same prompt showing.
const MAX_ESCALATIONS: u8 = 3;

/// An agent that blinks out of `blocked` for less than this keeps its open request.
const FLAP: Duration = Duration::from_secs(3);
/// Keys that were typed but left the same prompt on screen this long escalate to a person.
const INEFFECTIVE: Duration = Duration::from_secs(3);
const MAX_ATTEMPTS: u8 = 3;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The connection that is calling, as Core knows it; what a caller says about itself is only
/// used when there is no connection (the embedding application).
pub(super) fn who(claimed: Option<&str>) -> String {
    crate::runtime::state::current_ctx()
        .and_then(|c| c["client"].as_str().map(String::from))
        .or_else(|| claimed.map(String::from))
        .unwrap_or_else(|| "client".into())
}

/// Digest of exactly what a person is shown for a prompt: the rule's digest and every shown line.
fn prompt_digest(rule: &ScreenRule, lines: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(rule.digest().as_bytes());
    for l in lines {
        h.update([0]);
        h.update(l.as_bytes());
    }
    h.finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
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

    fn rules_setting(&self) -> Result<Vec<PolicyRule>, RuleError> {
        parse_rules(&self.setting_str("agents.approval_rules"))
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
        let live: std::collections::HashSet<&str> = blocked.iter().map(|b| b.1.as_str()).collect();
        // A route whose agent no longer reads as blocked ends after a short grace (a flap keeps
        // the open request). Open ones are recorded as `prompt_gone` with what was shown.
        let now = Instant::now();
        let gone: Vec<(String, Route)> = self.x_inner(|i| {
            let ended: Vec<String> = i
                .approvals
                .routes
                .iter_mut()
                .filter(|(s, _)| !live.contains(s.as_str()))
                .filter_map(|(s, r)| {
                    let since = *r.missing_since.get_or_insert(now);
                    (now.duration_since(since) >= FLAP).then(|| s.clone())
                })
                .collect();
            ended
                .into_iter()
                .filter_map(|s| i.approvals.routes.remove(&s).map(|r| (s, r)))
                .collect()
        });
        for (session, r) in gone {
            if r.churned.is_some()
                && let Some(id) = &r.request
            {
                self.withdraw_request(id, "prompt_gone");
            }
            self.x_inner(|i| i.approvals.churn.remove(&session));
            if r.phase == Phase::Open {
                if let Some(id) = &r.request {
                    self.withdraw_request(id, "prompt_gone");
                }
                let agent = self.agent_of_session(&session).unwrap_or_default();
                self.push_record(json!({"agent": agent, "session": session,
                    "digest": r.digest, "rule": r.rule, "choice": null,
                    "decider": {"type": "none"}, "request": r.request,
                    "outcome": "prompt_gone", "prompt": tail_lines(&r.lines)}));
            }
        }
        for (name, session, kind) in blocked {
            if !self.route_due(&session) {
                continue;
            }
            let ancestors = self.spawn_ancestors(&session);
            if ancestors.is_empty() {
                continue;
            }
            let _ = self.route_one(&name, &session, &kind, &ancestors);
        }
    }

    /// Whether this session's screen needs sampling now: always for a new or open route, and for
    /// an over or claimed one only every `RECHECK` (or when its keys look ineffective).
    fn route_due(&self, session: &str) -> bool {
        self.x_inner(|i| match i.approvals.routes.get_mut(session) {
            None => true,
            Some(r) if r.phase == Phase::Open => true,
            Some(r) => {
                let stuck = r.phase == Phase::Claimed
                    && r.escalations < MAX_ESCALATIONS
                    && r.sent_at.is_some_and(|t| t.elapsed() >= INEFFECTIVE);
                let due = stuck || r.checked.elapsed() >= RECHECK;
                if due {
                    r.checked = Instant::now();
                }
                due
            }
        })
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

    /// The prompt as shown: redacted (patterns and configured secrets), bounded lines and their digest.
    fn shown_prompt(&self, text: &str, rule: &ScreenRule) -> (Vec<String>, String) {
        let shown = super::blocked_prompt(text, Some(&rule.id));
        let lines: Vec<String> = shown["lines"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|l| self.redact_text(l))
                    .collect()
            })
            .unwrap_or_default();
        let digest = prompt_digest(rule, &lines);
        (lines, digest)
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
        let Some(rule) = det.rule.clone() else {
            return Ok(());
        };
        let text = view["text"].as_str().unwrap_or("");
        let (lines, digest) = self.shown_prompt(text, &rule);
        enum Step {
            Idle,
            Poll(String),
            Retry(Choice, Value, Option<String>),
            Escalate,
            New,
        }
        let step = self.x_inner(|i| match i.approvals.routes.get_mut(session) {
            Some(r) if r.churned.is_some() => {
                // Changing: follow it without asking again. Held still: route it afresh.
                let quiet = r.churned.is_some_and(|t| t.elapsed() >= CHURN_QUIET);
                if r.digest == digest {
                    if quiet { Step::New } else { Step::Idle }
                } else {
                    r.digest = digest.clone();
                    r.lines = lines.clone();
                    r.churned = Some(Instant::now());
                    Step::Idle
                }
            }
            Some(r) if r.digest == digest => {
                r.missing_since = None;
                match r.phase {
                    Phase::Closed => Step::Idle,
                    Phase::Claimed => {
                        let stuck = r.sent_at.is_some_and(|t| t.elapsed() >= INEFFECTIVE);
                        if stuck && r.escalations < MAX_ESCALATIONS {
                            Step::Escalate
                        } else {
                            Step::Idle
                        }
                    }
                    Phase::Open => match (&r.decision, &r.request) {
                        (Some((c, d)), req) => Step::Retry(*c, d.clone(), req.clone()),
                        (None, Some(id)) => Step::Poll(id.clone()),
                        (None, None) => Step::Idle,
                    },
                }
            }
            _ => Step::New,
        });
        match step {
            Step::Idle => Ok(()),
            Step::Poll(id) => {
                self.poll_request(name, session, &digest, &rule, &view, ancestors, &id)
            }
            Step::Retry(choice, decider, request) => self.apply(
                name,
                session,
                &digest,
                &rule,
                choice,
                decider,
                request.as_deref(),
                ancestors,
            ),
            Step::Escalate => {
                // The keys went out and the same prompt is still there: a person must look.
                let id =
                    self.open_request(name, session, kind, &digest, &rule, &lines, ancestors)?;
                gap_hook(self, session, "escalate");
                // Only the route this request was made for takes it: an answer may have claimed
                // another prompt while it was being opened.
                let taken = self.x_inner(|i| {
                    match i.approvals.routes.get_mut(session).filter(|r| {
                        r.digest == digest && r.phase == Phase::Claimed && r.churned.is_none()
                    }) {
                        Some(r) => {
                            r.escalations += 1;
                            r.phase = Phase::Open;
                            r.decision = None;
                            r.request = Some(id.clone());
                            true
                        }
                        None => false,
                    }
                });
                if !taken {
                    self.withdraw_request(&id, "prompt_changed");
                }
                Ok(())
            }
            Step::New => {
                // A different prompt replaced the one that was open: its request is stale. A child
                // that keeps redrawing its prompt gets one informational request, not one per redraw.
                let (old, trip) = self.x_inner(|i| {
                    let a = &mut i.approvals;
                    let open = a
                        .routes
                        .get(session)
                        .is_some_and(|r| r.phase == Phase::Open);
                    let mut trip = false;
                    if open {
                        let now = Instant::now();
                        let c = a.churn.entry(session.to_string()).or_insert((now, 0));
                        if now.duration_since(c.0) > CHURN_WINDOW {
                            *c = (now, 0);
                        }
                        c.1 += 1;
                        trip = c.1 > MAX_CHANGES;
                    } else {
                        a.churn.remove(session);
                    }
                    (a.routes.remove(session), trip)
                });
                if let Some(old) = old.as_ref().filter(|o| o.phase != Phase::Claimed)
                    && let Some(id) = &old.request
                {
                    let why = if trip {
                        "prompt_keeps_changing"
                    } else if old.churned.is_some() {
                        "prompt_settled"
                    } else {
                        "prompt_changed"
                    };
                    self.withdraw_request(id, why);
                }
                if trip {
                    // The answer cannot be bound to a prompt that will not hold still: say so, and
                    // leave the answer to the person in the agent's own pane. Nothing is typed.
                    self.push_record(json!({"agent": name, "session": session,
                        "digest": digest, "rule": rule.id, "choice": null,
                        "decider": {"type": "none"}, "request": null,
                        "outcome": "prompt_churn", "prompt": tail_lines(&lines)}));
                    let id =
                        self.open_churn_request(name, session, kind, &digest, &rule, &lines)?;
                    let mut route = Route::new(
                        &digest,
                        &rule.id,
                        lines.clone(),
                        Some(id.clone()),
                        Phase::Closed,
                        None,
                    );
                    route.churned = Some(Instant::now());
                    if let Err(Some(id)) = self.insert_new_route(session, route) {
                        self.withdraw_request(&id, "prompt_changed");
                    }
                    return Ok(());
                }
                if let Some(old) = old.filter(|o| o.phase == Phase::Open || o.churned.is_some()) {
                    self.push_record(json!({"agent": name, "session": session,
                        "digest": old.digest, "rule": old.rule, "choice": null,
                        "decider": {"type": "none"}, "request": old.request,
                        "outcome": if old.churned.is_some() { "prompt_settled" } else { "prompt_changed" }, "prompt": tail_lines(&old.lines)}));
                }
                let rules = self.rules_setting().unwrap_or_default();
                let grants = self.x_inner(|i| i.approvals.grants.clone());
                let ambiguous = self
                    .x_inner(|i| i.manifest.active.clone())
                    .blocked_matches(kind, text)
                    != 1;
                let prompt = Prompt {
                    kind,
                    rule: &rule,
                    ambiguous,
                    ancestors,
                };
                let decided = decide(&prompt, &rules, &grants, Instant::now());
                let can_answer = !rule.approve_keys.is_empty() || !rule.deny_keys.is_empty();
                // No keys to type: the person answers in the agent's own pane (attention).
                let request = if decided.is_none() && can_answer {
                    Some(self.open_request(name, session, kind, &digest, &rule, &lines, ancestors)?)
                } else {
                    None
                };
                let decision = decided.as_ref().map(|(c, d)| (*c, decider_json(d)));
                let phase = if decided.is_none() && !can_answer {
                    Phase::Closed
                } else {
                    Phase::Open
                };
                let route = Route::new(
                    &digest,
                    &rule.id,
                    lines.clone(),
                    request,
                    phase,
                    decision.clone(),
                );
                gap_hook(self, session, "new");
                if let Err(request) = self.insert_new_route(session, route) {
                    // An answer claimed this prompt while the rules were being read: it types, we
                    // do not (a second yes would be typed over the first).
                    if let Some(id) = request {
                        self.withdraw_request(&id, "answered_directly");
                    }
                    return Ok(());
                }
                if let Some((choice, decider)) = decision {
                    return self.apply(
                        name, session, &digest, &rule, choice, decider, None, ancestors,
                    );
                }
                Ok(())
            }
        }
    }

    /// Puts a freshly made route in its slot only if the slot is still empty. Another path (an
    /// `agent.answer` that claimed the prompt) may have filled it meanwhile; that route stands and
    /// the caller gets its own request id back to withdraw.
    fn insert_new_route(&self, session: &str, route: Route) -> Result<(), Option<String>> {
        self.x_inner(|i| match i.approvals.routes.entry(session.to_string()) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(route);
                Ok(())
            }
            std::collections::hash_map::Entry::Occupied(_) => Err(route.request),
        })
    }

    /// A person's answer to the request becomes keys, once. A request that lapsed while the same
    /// prompt still shows is asked again; one a person cancelled stays cancelled.
    #[allow(clippy::too_many_arguments)]
    fn poll_request(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        digest: &str,
        rule: &ScreenRule,
        view: &Value,
        ancestors: &[(String, Option<String>)],
        id: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        use crate::requests::Status;
        let (status, answer, by) = {
            let mut rq = self.requests.locked();
            let _ = rq.expire();
            match rq.items.get(id) {
                Some(r) => (
                    r.status.clone(),
                    r.answer.clone(),
                    r.resolved_by.clone().unwrap_or_else(|| "client".into()),
                ),
                None => (Status::Cancelled, None, String::new()),
            }
        };
        match status {
            Status::Pending => Ok(()),
            Status::Answered => {
                let choice = match answer.as_ref().and_then(Value::as_bool) {
                    Some(true) => Choice::Approve,
                    Some(false) => Choice::Deny,
                    None => {
                        self.set_phase(session, Phase::Closed);
                        return Ok(());
                    }
                };
                let decider = json!({"type": "person", "by": by});
                // Kept on the route so a deferral (a person typing) retries on the next tick.
                self.x_inner(|i| {
                    if let Some(r) = i.approvals.routes.get_mut(session) {
                        r.decision = Some((choice, decider.clone()));
                    }
                });
                self.apply(
                    name,
                    session,
                    digest,
                    rule,
                    choice,
                    decider,
                    Some(id),
                    ancestors,
                )
            }
            Status::Expired | Status::Cancelled => {
                let lines = self.route_lines(session);
                self.push_record(json!({"agent": name, "session": session, "digest": digest,
                    "rule": rule.id, "choice": null, "decider": {"type": "none"}, "request": id,
                    "outcome": "request_ended", "prompt": tail_lines(&lines)}));
                if status == Status::Expired {
                    let kind = view["kind"].as_str().unwrap_or("");
                    let again =
                        self.open_request(name, session, kind, digest, rule, &lines, ancestors)?;
                    self.x_inner(|i| {
                        if let Some(r) = i.approvals.routes.get_mut(session) {
                            r.request = Some(again);
                        }
                    });
                } else {
                    self.set_phase(session, Phase::Closed);
                }
                Ok(())
            }
        }
    }

    fn set_phase(&self, session: &str, phase: Phase) {
        self.x_inner(|i| {
            if let Some(r) = i.approvals.routes.get_mut(session) {
                r.phase = phase;
            }
        });
    }

    fn route_lines(&self, session: &str) -> Vec<String> {
        self.x_inner(|i| {
            i.approvals
                .routes
                .get(session)
                .map(|r| r.lines.clone())
                .unwrap_or_default()
        })
    }

    /// Claims the route for one answer. Everything that decides it (revocation, expiry and use of a
    /// grant, the holder still being an ancestor, the rule still present) is checked in the same
    /// critical section as the claim, so no second answer and no revoked grant gets through.
    fn claim(
        &self,
        session: &str,
        digest: &str,
        decider: &Value,
        choice: Choice,
        rule: &ScreenRule,
        ancestors: &[(String, Option<String>)],
    ) -> Result<(), &'static str> {
        let rules = self.rules_setting().unwrap_or_default();
        self.x_inner(|i| {
            let r = i.approvals.routes.get_mut(session).ok_or("no_route")?;
            if r.digest != digest {
                return Err("stale_prompt");
            }
            if r.phase != Phase::Open {
                return Err("already_decided");
            }
            match decider["type"].as_str() {
                Some("grant") => {
                    let id = decider["grant"].as_str().unwrap_or_default();
                    let now = Instant::now();
                    let g = i
                        .approvals
                        .grants
                        .iter_mut()
                        .find(|g| g.id == id)
                        .ok_or("grant_gone")?;
                    if g.revoked
                        || g.expires <= now
                        || g.uses_left == Some(0)
                        || !ancestors.iter().any(|a| a.0 == g.holder_session)
                    {
                        return Err("grant_gone");
                    }
                    if let Some(n) = g.uses_left.as_mut() {
                        *n -= 1;
                    }
                }
                Some("rule") => {
                    let id = decider["rule"].as_str().unwrap_or_default();
                    // The rule must still say this: same choice, same prompt rule and digest.
                    let rule_digest = rule.digest();
                    if !rules.iter().any(|x| {
                        x.id == id
                            && Choice::parse(&x.decision) == Some(choice)
                            && x.rule.as_deref().is_none_or(|r| r == rule.id)
                            && x.digest.as_deref().is_none_or(|d| d == rule_digest)
                    }) {
                        return Err("rule_gone");
                    }
                }
                _ => {}
            }
            let r = i.approvals.routes.get_mut(session).ok_or("no_route")?;
            r.phase = Phase::Claimed;
            r.sent_at = Some(Instant::now());
            Ok(())
        })
    }

    /// Drops an automatic decision and opens the one request a person answers (if none is open).
    fn ask_person(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        digest: &str,
        rule: &ScreenRule,
        lines: &[String],
        ancestors: &[(String, Option<String>)],
    ) -> Result<(), crate::proto::ErrorBody> {
        // Only the route of this very prompt, and only one nobody else has claimed.
        let has = self.x_inner(|i| {
            i.approvals
                .routes
                .get_mut(session)
                .filter(|r| r.digest == digest && r.phase != Phase::Claimed && r.churned.is_none())
                .is_none_or(|r| {
                    r.decision = None;
                    r.phase = Phase::Open;
                    r.request.is_some()
                })
        });
        if has {
            return Ok(());
        }
        let kind = self
            .agents
            .locked()
            .get(name)
            .map(|a| a.kind.clone())
            .unwrap_or_default();
        let id = self.open_request(name, session, &kind, digest, rule, lines, ancestors)?;
        gap_hook(self, session, "ask");
        let taken = self.x_inner(|i| {
            match i.approvals.routes.get_mut(session).filter(|r| {
                r.digest == digest
                    && r.phase == Phase::Open
                    && r.request.is_none()
                    && r.churned.is_none()
            }) {
                Some(r) => {
                    r.request = Some(id.clone());
                    true
                }
                None => false,
            }
        });
        if !taken {
            self.withdraw_request(&id, "prompt_changed");
        }
        Ok(())
    }

    /// Gives back the use a failed send spent.
    fn refund_grant(&self, decider: &Value) {
        if decider["type"] != "grant" {
            return;
        }
        let id = decider["grant"].as_str().unwrap_or_default();
        self.x_inner(|i| {
            if let Some(n) = i
                .approvals
                .grants
                .iter_mut()
                .find(|g| g.id == id)
                .and_then(|g| g.uses_left.as_mut())
            {
                *n += 1;
            }
        });
    }

    /// Sends the choice's keys if, and only if, the prompt the decision was made for is still the
    /// one on that session, and only for the path that claims the route. A person typing right now
    /// defers it to the next tick.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        digest: &str,
        rule: &ScreenRule,
        choice: Choice,
        decider: Value,
        request: Option<&str>,
        ancestors: &[(String, Option<String>)],
    ) -> Result<(), crate::proto::ErrorBody> {
        let (view, sid, det) = self.blocked_info(name)?;
        let now_digest = det
            .rule
            .as_ref()
            .map(|r| self.shown_prompt(view["text"].as_str().unwrap_or(""), r).1);
        let lines = self.route_lines(session);
        if sid != session
            || view["state"] != "blocked"
            || det.state != "blocked"
            || now_digest.as_deref() != Some(digest)
        {
            self.record_lines(
                name,
                session,
                digest,
                rule,
                None,
                decider,
                request,
                "stale_prompt",
                &lines,
            );
            if let Some(id) = request {
                self.withdraw_request(id, "prompt_changed");
            }
            self.set_phase(session, Phase::Closed);
            return Ok(());
        }
        if self.x_human_check(session, false).is_err() {
            // A person is typing in that pane. Their own yes waits for them to stop; an automatic
            // one is never appended to what they typed: the prompt goes to the person instead.
            if decider["type"] != "person" {
                self.record_lines(
                    name,
                    session,
                    digest,
                    rule,
                    None,
                    decider,
                    request,
                    "person_typing",
                    &lines,
                );
                self.ask_person(name, session, digest, rule, &lines, ancestors)?;
            }
            return Ok(());
        }
        let chords: Vec<_> = choice
            .keys(rule)
            .iter()
            .filter_map(|k| parse_chord(k))
            .collect();
        if chords.is_empty() {
            self.record_lines(
                name, session, digest, rule, None, decider, request, "no_keys", &lines,
            );
            self.set_phase(session, Phase::Closed);
            return Ok(());
        }
        if let Err(why) = self.claim(session, digest, &decider, choice, rule, ancestors) {
            // Lost the race, or the permission went away: nothing is typed.
            if why != "already_decided" && why != "no_route" {
                self.record_lines(
                    name, session, digest, rule, None, decider, request, why, &lines,
                );
                self.x_inner(|i| {
                    if let Some(r) = i.approvals.routes.get_mut(session) {
                        r.decision = None;
                        if request.is_none() && r.request.is_none() {
                            r.phase = Phase::Open;
                        }
                    }
                });
                if request.is_none() {
                    // The automatic decision fell through: ask a person instead.
                    self.ask_person(name, session, digest, rule, &lines, ancestors)?;
                }
            }
            return Ok(());
        }
        // Queued, not awaited: this runs on the supervisor tick, which must not block on the
        // program's reaction (the next tick sees it, or escalates when the prompt stays).
        if let Err(e) = self.queue_chords(session, &chords) {
            self.refund_grant(&decider);
            // Nothing is known to have been typed: reopen, and ask a person after a few failures.
            let give_up = self.x_inner(|i| {
                i.approvals.routes.get_mut(session).is_some_and(|r| {
                    r.phase = Phase::Open;
                    r.attempts += 1;
                    r.attempts >= MAX_ATTEMPTS
                })
            });
            if give_up {
                self.record_lines(
                    name,
                    session,
                    digest,
                    rule,
                    None,
                    decider,
                    request,
                    "send_failed",
                    &lines,
                );
                self.x_inner(|i| {
                    if let Some(r) = i.approvals.routes.get_mut(session) {
                        r.decision = None;
                        r.phase = Phase::Closed;
                    }
                });
            }
            return Err(e);
        }
        self.record_lines(
            name,
            session,
            digest,
            rule,
            Some(choice),
            decider,
            request,
            "sent",
            &lines,
        );
        Ok(())
    }

    /// An explicit `agent.answer` is a decision for the prompt the answerer saw (`digest` when they
    /// name it). It claims the route like any other path, so it cannot double an answer already
    /// given, and is recorded with the lines that were shown. A prompt that is not routed (the
    /// agent has no ancestor) is only recorded.
    pub(crate) fn route_claim_manual(
        self: &Arc<Self>,
        session: &str,
        text: &str,
        rule: &ScreenRule,
        want_digest: Option<&str>,
    ) -> Result<(String, Vec<String>, Option<String>), crate::proto::ErrorBody> {
        let (lines, digest) = self.shown_prompt(text, rule);
        if want_digest.is_some_and(|d| d != digest) {
            return Err(err(
                "stale_prompt",
                "the prompt on screen is not the one you saw; call agent.blocked again",
            ));
        }
        // A child (it has spawn ancestors) always has its answer claimed, even before the tick made
        // its route: the tick then finds a claimed route for this very prompt and types nothing.
        let routed = !self.pane_tree.locked().ancestors_of(session).is_empty();
        let (out, stale) = self.x_inner(|i| {
            let routes = &mut i.approvals.routes;
            match routes.get_mut(session) {
                Some(r) if r.digest == digest => {
                    match r.phase {
                        Phase::Open => {}
                        Phase::Claimed => {
                            return Err(err("already_decided", "this prompt was already answered"));
                        }
                        Phase::Closed if r.churned.is_some() => {
                            return Err(err(
                                "conflict",
                                "this prompt keeps changing, so an answer cannot be bound to it: answer it in the agent's own pane",
                            ));
                        }
                        Phase::Closed => {
                            return Err(err(
                                "conflict",
                                "routing of this prompt is over (its request was cancelled or ended, it had no keys to type, or it went stale): answer it in the agent's own pane",
                            ));
                        }
                    }
                    r.phase = Phase::Claimed;
                    r.sent_at = Some(Instant::now());
                    Ok(((r.lines.clone(), r.request.clone()), None))
                }
                _ if routed => {
                    let old = routes.insert(
                        session.to_string(),
                        Route::new(&digest, &rule.id, lines.clone(), None, Phase::Claimed, None),
                    );
                    let stale = stale_request(old);
                    Ok(((lines.clone(), None), stale))
                }
                _ => Ok(((lines.clone(), None), None)),
            }
        })?;
        if let Some(id) = stale {
            self.withdraw_request(&id, "prompt_changed");
        }
        Ok((digest, out.0, out.1))
    }

    /// After the keys of `agent.answer` went out.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn route_note_answer(
        &self,
        name: &str,
        session: &str,
        digest: &str,
        rule: &str,
        lines: &[String],
        request: Option<&str>,
        choice: &str,
        claimed_by: Option<&str>,
    ) {
        if let Some(id) = request {
            self.withdraw_request(id, "answered_directly");
        }
        self.push_record(
            json!({"agent": name, "session": session, "digest": digest, "rule": rule,
            "choice": Choice::parse(choice).map(Choice::name),
            "decider": {"type": "person", "by": who(claimed_by)},
            "request": request, "outcome": "sent", "prompt": tail_lines(lines)}),
        );
    }
}
