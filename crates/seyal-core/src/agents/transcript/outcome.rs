use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{
    MAX_LINE, TranscriptProfile, at, check_session_header, open_confined, resolve_roots, tail,
};
use crate::{
    agent::{Agent, State, TranscriptRef},
    agents::{
        launch::resume_id_ok,
        manifest::{ActiveMarker, HookProfile, TranscriptOutcomeProfile},
    },
    runtime::{CallResult, Runtime},
    sync::LockExt,
};

const MAX_PENDING_PER_AGENT: usize = 8;
const ATTEMPTS: usize = 16;
const RETRY: Duration = Duration::from_millis(50);
const MAX_REJECTION_RECORDS: usize = 256;

#[derive(Default)]
struct OutcomeSlot {
    pending: VecDeque<PendingOutcome>,
    worker: Option<Arc<()>>,
}

struct PendingOutcome {
    caller: Option<crate::access::Caller>,
    pane: String,
    session: String,
    agent: String,
    created: Instant,
    provider_session: String,
    anchor: String,
    named: TranscriptRef,
    profile: TranscriptProfile,
    guard: OutcomeGuard,
}

pub(crate) struct OutcomeGuard {
    marker: ActiveMarker,
    report: Option<(u64, std::time::Instant)>,
    generation: u64,
}

impl OutcomeGuard {
    fn matches(&self, rt: &Runtime, agent: &Agent, kind: &str, session: &str) -> bool {
        agent.kind == kind
            && agent.submission_generation == self.generation
            && agent.report.as_ref().map(|report| (report.id, report.at)) == self.report
            && agent.transcript_session().is_none_or(|id| id == session)
            && rt.x_inner(|inner| inner.manifest.active_marker == self.marker)
    }
}

pub(crate) type PaneReportOccupant<'a> = (
    &'a str,
    &'a str,
    std::time::Instant,
    Option<PaneHookIdentity>,
);

pub(crate) struct PaneHookIdentity {
    pub kind: String,
    pub session: Option<String>,
    pub malformed_session: bool,
    pub transcript: Option<TranscriptRef>,
    /// For a file profile that binds by header, whether the file was ready at hook time.
    pub header_bound: Option<bool>,
    pub outcome_guard: Option<OutcomeGuard>,
}

fn read_outcome(
    path: &str,
    profile: &TranscriptProfile,
    recipe: &TranscriptOutcomeProfile,
    home: Option<&Path>,
    session: &str,
    anchor: &str,
) -> Option<State> {
    let mut file = open_confined(path, &resolve_roots(&profile.roots, home)).ok()?;
    check_session_header(&mut file, profile, Some(session)).ok()?;
    let bytes = tail(&mut file).ok()?;
    match_outcome(&bytes, recipe, anchor)
}

/// Read only the newest outcome and require its link to the exact Stop message. For a
/// rejection without an answer, the anchored notice must belong to the rejected turn.
fn match_outcome(bytes: &[u8], recipe: &TranscriptOutcomeProfile, anchor: &str) -> Option<State> {
    let end = bytes.iter().rposition(|&b| b == b'\n')?;
    let mut records = bytes[..end]
        .rsplit(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            (line.len() <= MAX_LINE)
                .then(|| serde_json::from_slice::<Value>(line).ok())
                .flatten()
        });
    let mut recent_ids = HashSet::new();
    let mut repeated_id = false;
    let outcome = loop {
        let record = records.next()??;
        let id = at(&record, &recipe.anchor_id).and_then(Value::as_str);
        if id == Some(anchor)
            || at(&record, &recipe.started.path).and_then(Value::as_str)
                == Some(&recipe.started.equals)
        {
            return None;
        }
        if recipe.hook_event.is_some()
            && let Some(id) = id
        {
            repeated_id |= !recent_ids.insert(id.to_owned());
        }
        if at(&record, &recipe.record.path).and_then(Value::as_str) == Some(&recipe.record.equals) {
            break record;
        }
    };
    let reason = at(&outcome, &recipe.reason)?.as_str()?;
    let failed = recipe.failed.iter().any(|registered| registered == reason);
    let answer = at(&outcome, &recipe.answer_id);
    let linked = match answer {
        Some(answer) => answer.as_str() == Some(anchor),
        None if failed && !repeated_id => {
            rejection_turn(records, recipe, anchor, &outcome, recent_ids).is_some()
        }
        None => false,
    };
    if !linked {
        return None;
    }
    if failed {
        return Some(State::Failed);
    }
    (reason == recipe.completed
        && at(&outcome, &recipe.completed_when.path).and_then(Value::as_str)
            == Some(&recipe.completed_when.equals))
    .then_some(State::Idle)
}

fn rejection_turn(
    mut records: impl Iterator<Item = Option<Value>>,
    recipe: &TranscriptOutcomeProfile,
    anchor: &str,
    outcome: &Value,
    mut seen: HashSet<String>,
) -> Option<()> {
    let turn = at(outcome, &recipe.turn_id)?.as_str()?;
    let receipt = records.next()??;
    if turn == anchor
        || !resume_id_ok(turn)
        || at(&receipt, &recipe.anchor_parent).and_then(Value::as_str) != Some(anchor)
    {
        return None;
    }
    let Some(hook_event) = &recipe.hook_event else {
        // Profiles without a receipt marker retain their direct-parent rule.
        let notice = records.next()??;
        return (at(&notice, &recipe.anchor_id).and_then(Value::as_str) == Some(anchor)
            && at(&notice, &recipe.anchor_parent).and_then(Value::as_str) == Some(turn))
        .then_some(());
    };
    if at(&receipt, hook_event).and_then(Value::as_str) != Some(&recipe.event) {
        return None;
    }

    // Scan backward within the turn. Every parent must precede its child, and an ID
    // must occur only once in this window. Only hook receipts may appear between the
    // Stop receipt and the anchored notice.
    if let Some(id) = at(&receipt, &recipe.anchor_id).and_then(Value::as_str)
        && !seen.insert(id.to_owned())
    {
        return None;
    }
    let mut wanted = Some(anchor.to_owned());
    let mut direct_reference = false;
    for _ in 0..MAX_REJECTION_RECORDS {
        let Some(record) = records.next() else {
            // The direct link remains valid when the tail starts after the turn record.
            return (wanted.is_none() || direct_reference).then_some(());
        };
        let record = record?;
        let id = at(&record, &recipe.anchor_id).and_then(Value::as_str);
        if id.is_some_and(|id| !seen.insert(id.to_owned())) {
            return None;
        }
        if at(&record, &recipe.started.path).and_then(Value::as_str) == Some(&recipe.started.equals)
        {
            return wanted.is_none().then_some(());
        }
        if let Some(parent) = wanted.as_deref() {
            if id == Some(parent) {
                if parent == turn {
                    wanted = None;
                } else {
                    let next = at(&record, &recipe.anchor_parent)?.as_str()?;
                    if !resume_id_ok(next) || seen.contains(next) {
                        return None;
                    }
                    direct_reference = parent == anchor && next == turn;
                    wanted = Some(next.to_owned());
                }
            } else if parent == anchor
                && !at(&record, hook_event)
                    .and_then(Value::as_str)
                    .is_some_and(resume_id_ok)
            {
                return None;
            }
        }
    }
    None
}

impl Runtime {
    pub(crate) fn outcome_is_current(
        &self,
        agent: &Agent,
        occupant: Option<&PaneReportOccupant<'_>>,
    ) -> bool {
        let Some(identity) = occupant.and_then(|(_, _, _, hook)| hook.as_ref()) else {
            return true;
        };
        let Some(guard) = &identity.outcome_guard else {
            return true;
        };
        identity
            .session
            .as_deref()
            .is_some_and(|session| guard.matches(self, agent, &identity.kind, session))
    }

    /// Let the provider finish writing after its synchronous hook returns. The bounded worker
    /// carries only a pane-authenticated receipt, and applies through the usual report path.
    pub(crate) fn queue_transcript_outcome(
        self: &Arc<Self>,
        pane: &str,
        kind: &str,
        event: &str,
        raw_fields: &Value,
        fields: &Value,
        hooks: &HookProfile,
    ) -> Option<CallResult> {
        let (profile, marker) = self.x_inner(|inner| {
            let kind = inner.manifest.active.kind(kind)?;
            let profile = kind.transcript.as_ref()?;
            if profile.outcome.as_ref()?.event != event || kind.hooks.as_ref()? != hooks {
                return None;
            }
            Some((profile.clone(), inner.manifest.active_marker.clone()))
        })?;
        let outcome = profile.outcome.clone()?;
        let receipt = || {
            let provider_session = fields.get(hooks.session_field.as_ref()?)?.as_str()?;
            let anchor = raw_fields.get(&outcome.anchor_field)?.as_str()?;
            if !resume_id_ok(provider_session) || !resume_id_ok(anchor) {
                return None;
            }
            let path = crate::hooks::transcript_field_value(hooks, fields)?;
            let session = self.caller_pane_token_session()?;
            let agents = self.agents.locked();
            let agent = agents.values().find(|agent| {
                agent.session == session
                    && agent.kind == kind
                    && agent.pane.as_deref() == Some(pane)
            })?;
            if agent
                .transcript_session()
                .is_some_and(|id| id != provider_session)
            {
                return None;
            }
            let guard = OutcomeGuard {
                marker,
                report: agent.report.as_ref().map(|report| (report.id, report.at)),
                generation: agent.submission_generation,
            };
            Some((
                session,
                agent.name.clone(),
                agent.created,
                provider_session.to_owned(),
                anchor.to_owned(),
                path,
                guard,
            ))
        };
        let Some((session, name, created, provider_session, anchor, path, guard)) = receipt()
        else {
            return Some(Ok(
                json!({"applied": false, "reason": "unbound transcript outcome"}),
            ));
        };
        let mut receipt = PendingOutcome {
            caller: crate::access::ambient(),
            pane: pane.to_owned(),
            session,
            agent: name,
            created,
            provider_session,
            anchor,
            named: TranscriptRef {
                kind: kind.to_owned(),
                path,
            },
            profile,
            guard,
        };
        let queue_key = (receipt.agent.clone(), receipt.session.clone());
        // The worker gives each receipt at most `ATTEMPTS` tries, so a full queue has room again
        // within this many waits.
        let mut waits = MAX_PENDING_PER_AGENT * ATTEMPTS * 2;
        loop {
            // Admission is per agent. A full queue backpressures this request rather than
            // acknowledging a Stop that will never be checked. The worker takes no pane lock
            // while reading the transcript.
            let pushed = self.x_per_of(&queue_key.0, &queue_key.1, |per| {
                let slot = per.slots.get_mut::<OutcomeSlot>();
                if slot.pending.len() == MAX_PENDING_PER_AGENT {
                    return Ok(Some(receipt));
                }
                if slot.worker.is_none() {
                    let weak = Arc::downgrade(self);
                    let marker = Arc::new(());
                    let worker = marker.clone();
                    if !self.life.try_spawn("hook-outcome", move |life| {
                        drain(&weak, &life, &worker);
                    }) {
                        return Err(crate::runtime::err(
                            "busy",
                            "could not start transcript outcome worker",
                        ));
                    }
                    slot.worker = Some(marker);
                }
                slot.pending.push_back(receipt);
                Ok(None)
            });
            match pushed {
                Some(Ok(None)) => break,
                Some(Ok(Some(returned))) => {
                    receipt = returned;
                    waits -= 1;
                    if waits == 0 || !self.life.sleep(RETRY) {
                        return Some(Err(crate::runtime::err(
                            "busy",
                            "transcript outcome worker stopped",
                        )));
                    }
                }
                None => {
                    return Some(Ok(
                        json!({"applied":false,"reason":"pane occupant changed"}),
                    ));
                }
                Some(Err(error)) => return Some(Err(error)),
            }
        }
        Some(Ok(
            json!({"applied": false, "reason": "transcript outcome pending"}),
        ))
    }
}

fn drain(weak: &Weak<Runtime>, life: &Arc<crate::runtime::lifecycle::Lifecycle>, marker: &Arc<()>) {
    while !life.stopping() {
        let Some(rt) = weak.upgrade() else { return };
        // A rename moves the slot to the new name, so find it by this worker's marker.
        let next = rt.x_inner(|inner| {
            let per = inner.per.values_mut().find(|per| {
                per.slots
                    .get::<OutcomeSlot>()
                    .and_then(|slot| slot.worker.as_ref())
                    .is_some_and(|current| Arc::ptr_eq(current, marker))
            })?;
            let slot = per.slots.get_mut::<OutcomeSlot>();
            let next = slot.pending.pop_front();
            if next.is_none() {
                slot.worker = None;
            }
            next
        });
        drop(rt);
        let Some(receipt) = next else { return };
        receipt.retry(weak, life);
    }
}

impl PendingOutcome {
    /// The same agent may have a new name since its Stop arrived.
    fn follow_rename(&mut self, rt: &Runtime) {
        if let Some(agent) = rt
            .agents
            .locked()
            .values()
            .find(|agent| agent.created == self.created && agent.session == self.session)
        {
            self.agent.clone_from(&agent.name);
        }
    }

    fn retry(mut self, weak: &Weak<Runtime>, life: &Arc<crate::runtime::lifecycle::Lifecycle>) {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let Some(recipe) = self.profile.outcome.clone() else {
            return;
        };
        let token = self.caller.as_ref().and_then(|caller| caller.token.clone());
        let mut outcome = None;
        for _ in 0..ATTEMPTS {
            if !life.sleep(RETRY) {
                return;
            }
            let Some(rt) = weak.upgrade() else { return };
            if token.as_deref().is_some_and(|id| !rt.grant_alive(id)) {
                return;
            }
            self.follow_rename(&rt);
            let current = rt.agents.locked().get(&self.agent).is_some_and(|agent| {
                agent.created == self.created
                    && agent.session == self.session
                    && self
                        .guard
                        .matches(&rt, agent, &self.named.kind, &self.provider_session)
            });
            if !current {
                return;
            }
            outcome = read_outcome(
                &self.named.path,
                &self.profile,
                &recipe,
                home.as_deref(),
                &self.provider_session,
                &self.anchor,
            );
            if outcome.is_some() {
                break;
            }
        }
        let Some(rt) = weak.upgrade() else { return };
        self.follow_rename(&rt);
        let Ok(admission) = life.admit() else { return };
        let _scope = admission.enter();
        let caller = self.caller.take();
        let apply = || {
            crate::access::with_caller(caller, || {
                if rt.caller_pane_token_session().as_deref() != Some(&self.session) {
                    return;
                }
                if let Some(state) = outcome {
                    let identity = PaneHookIdentity {
                        kind: self.named.kind.clone(),
                        session: Some(self.provider_session),
                        malformed_session: false,
                        transcript: Some(self.named),
                        header_bound: Some(true),
                        outcome_guard: Some(self.guard),
                    };
                    let _ = rt.apply_agent_report(
                        json!({"agent":self.agent,"state":state}),
                        Some((&self.pane, &self.session, self.created, Some(identity))),
                    );
                } else {
                    rt.retire_unmatched_stop(&self);
                }
            })
        };
        if let Some(id) = token.as_deref() {
            let _ = rt.with_grant_effect(id, apply);
        } else {
            apply();
        }
    }
}

impl Runtime {
    fn retire_unmatched_stop(&self, receipt: &PendingOutcome) {
        let target = {
            let mut agents = self.agents.locked();
            let Some(agent) = agents.get_mut(&receipt.agent) else {
                return;
            };
            if agent.created != receipt.created
                || agent.session != receipt.session
                || agent.pane.as_deref() != Some(&receipt.pane)
                || !receipt.guard.matches(
                    self,
                    agent,
                    &receipt.named.kind,
                    &receipt.provider_session,
                )
            {
                return;
            }
            let model = self.model.locked();
            if !model
                .panes
                .iter()
                .any(|pane| pane.id == receipt.pane && pane.session == receipt.session)
            {
                return;
            }
            let Some(report) = agent.report.as_mut().filter(|r| r.state == State::Working) else {
                return;
            };
            let is_captured = |r: &crate::agent::Report| Some((r.id, r.at)) == receipt.guard.report;
            report.set_aside = true;
            if let Some(report) = agent.submission_report.as_mut().filter(|r| is_captured(r)) {
                report.set_aside = true;
            }
            agent.reported_work = None;
            agent.awaiting_reported_idle = false;
            crate::agent_wait::WaitTarget {
                session: agent.session.clone(),
                run_id: agent.run.id.clone(),
            }
        };
        self.publish_team_wait();
        self.agent_wait.publish_target(&target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jsonl(records: &[Value]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for record in records {
            serde_json::to_writer(&mut bytes, record).unwrap();
            bytes.push(b'\n');
        }
        bytes
    }

    #[test]
    fn denied_interactive_outcome_follows_tool_result_ancestry() {
        let manifest = crate::agents::manifest::Manifest::builtin();
        let recipe = manifest.kinds["droid"]
            .transcript
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let evidence: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/agents/droid/outcomes/denied-interactive.json"
        ))
        .unwrap();
        let anchor = evidence["stop"][&recipe.anchor_field].as_str().unwrap();
        let bytes = jsonl(evidence["session_tail"].as_array().unwrap());
        assert_eq!(match_outcome(&bytes, recipe, anchor), Some(State::Failed));
    }

    #[test]
    fn answerless_rejection_requires_one_bounded_chain_in_the_current_turn() {
        let manifest = crate::agents::manifest::Manifest::builtin();
        let recipe = manifest.kinds["droid"]
            .transcript
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let started = || json!({"message":{"hookEventName":"UserPromptSubmit"}});
        let message = |id: &str, parent: &str| json!({"id":id,"parentId":parent});
        let hook = |id: &str, event: &str, parent: &str| json!({"id":id,"parentId":parent,"message":{"hookEventName":event}});
        let records = vec![
            started(),
            message("turn", "prompt"),
            message("use-first", "turn"),
            message("result-first", "use-first"),
            message("use-second", "result-first"),
            message("notice", "use-second"),
            hook("pre-stop-hook", "Notification", "notice"),
            hook("receipt", "Stop", "notice"),
            json!({"type":"agent_turn_outcome","turnId":"turn","reason":"permission_rejected"}),
        ];
        let check = |records: &[Value]| match_outcome(&jsonl(records), recipe, "notice");
        assert_eq!(check(&records), Some(State::Failed));
        let mut direct = records.clone();
        direct[5]["parentId"] = json!("turn");
        direct.remove(6);
        assert_eq!(check(&direct), Some(State::Failed));
        assert_eq!(
            check(&direct[5..]),
            Some(State::Failed),
            "direct link in a truncated tail"
        );

        let mut broken = records.clone();
        broken.remove(4);
        assert_eq!(check(&broken), None, "missing link");
        let mut broken = records.clone();
        broken.insert(2, message("use-second", "turn"));
        assert_eq!(check(&broken), None, "duplicate record ID");
        let mut broken = records.clone();
        broken[0]["id"] = json!("use-second");
        assert_eq!(check(&broken), None, "duplicate ID on the turn boundary");
        let mut broken = records.clone();
        broken.push(message("use-second", "notice"));
        assert_eq!(check(&broken), None, "duplicate ID after the outcome");
        let mut broken = records.clone();
        broken[2]["parentId"] = json!("use-second");
        assert_eq!(check(&broken), None, "cycle");
        let mut broken = records.clone();
        broken.insert(3, started());
        assert_eq!(check(&broken), None, "chain crosses a newer turn boundary");
        let mut broken = records.clone();
        broken.push(started());
        assert_eq!(check(&broken), None, "newer turn after outcome");
        let mut broken = records.clone();
        broken[8]["turnId"] = json!("other-turn");
        assert_eq!(check(&broken), None, "the claimed turn was never reached");
        let mut broken = records.clone();
        broken[6] = message("ordinary-output", "notice");
        assert_eq!(check(&broken), None, "non-hook before the Stop receipt");
        let mut broken = records.clone();
        broken[7] = hook("receipt", "Notification", "notice");
        assert_eq!(check(&broken), None, "no adjacent Stop receipt");
        let mut broken = records.clone();
        broken.splice(2..2, (0..MAX_REJECTION_RECORDS).map(|_| json!({})));
        assert_eq!(check(&broken), None, "bounded record search");
    }

    fn prepare_unknown_stop(
        rt: &Arc<Runtime>,
        index: usize,
    ) -> (String, crate::access::Caller, Value) {
        use crate::access::{Caller, with_caller};
        let manifest = crate::agents::manifest::Manifest::builtin();
        let (kind, profile) = manifest
            .kinds
            .iter()
            .find(|(_, kind)| {
                kind.transcript
                    .as_ref()
                    .is_some_and(|profile| profile.outcome.is_some())
            })
            .unwrap();
        let hooks = profile.hooks.as_ref().unwrap();
        let recipe = profile
            .transcript
            .as_ref()
            .unwrap()
            .outcome
            .as_ref()
            .unwrap();
        let name = format!("pending-outcome-{index}");
        let started = rt.call("agent.start", json!({
            "name":name, "kind":kind, "placement":"tab", "argv":["/bin/sh","-c","printf '> '; exec sleep 30"],
        })).unwrap();
        let pane = started["pane"].as_str().unwrap();
        let caller = Caller {
            scopes: vec!["read".into(), "input".into()],
            sessions: Some(vec![started["session"].as_str().unwrap().to_owned()]),
            panes: Some(vec![pane.to_owned()]),
            ..Caller::full()
        };
        with_caller(Some(caller.clone()), || {
            let working = rt
                .call("pane.report", json!({"pane":pane,"state":"working"}))
                .unwrap();
            assert_eq!(working["applied"], true);
        });
        let fields = json!({
            (hooks.session_field.as_ref().unwrap()):"fixture-session",
            (recipe.anchor_field.clone()):"fixture-anchor",
            (hooks.transcript_field.as_ref().unwrap()):"/nonexistent/fixture-transcript.jsonl",
        });
        (
            name,
            caller,
            json!({
                "pane":pane, "hook":{"kind":kind,"event":recipe.event,"fields":fields},
            }),
        )
    }

    #[test]
    fn simultaneous_stops_from_five_panes_are_all_queued() {
        let rt = Runtime::new();
        // Prepare each PTY before starting any of the Stop workers.
        let panes: Vec<_> = (0..5).map(|i| prepare_unknown_stop(&rt, i)).collect();
        for (_, caller, params) in &panes {
            let receipt = crate::access::with_caller(Some(caller.clone()), || {
                rt.call("pane.report", params.clone()).unwrap()
            });
            assert_eq!(receipt["reason"], "transcript outcome pending", "{receipt}");
        }
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if panes
                .iter()
                .all(|(name, _, _)| rt.agents.locked()[name].report.as_ref().unwrap().set_aside)
            {
                break;
            }
            assert!(
                Instant::now() < until,
                "one of the accepted Stops did not run"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn a_rename_keeps_the_pending_stop_and_the_ones_after_it() {
        let rt = Runtime::new();
        let (name, caller, params) = prepare_unknown_stop(&rt, 0);
        let report = |params: Value| {
            crate::access::with_caller(Some(caller.clone()), || {
                rt.call("pane.report", params).unwrap()
            })
        };
        let set_aside = |name: &str| {
            let until = Instant::now() + Duration::from_secs(5);
            while !rt.agents.locked()[name].report.as_ref().unwrap().set_aside {
                assert!(Instant::now() < until, "the Stop of {name} did not run");
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        assert_eq!(
            report(params.clone())["reason"],
            "transcript outcome pending"
        );
        rt.call("agent.rename", json!({"agent":name,"to":"renamed"}))
            .unwrap();
        set_aside("renamed");

        report(json!({"pane":params["pane"],"state":"working"}));
        assert_eq!(report(params)["reason"], "transcript outcome pending");
        set_aside("renamed");
    }

    #[test]
    fn unknown_stop_retires_only_the_captured_working_hint() {
        let rt = Runtime::new();
        let (name, caller, params) = prepare_unknown_stop(&rt, 0);
        let response =
            crate::access::with_caller(Some(caller), || rt.call("pane.report", params).unwrap());
        assert_eq!(response["reason"], "transcript outcome pending");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let agents = rt.agents.locked();
            let agent = &agents[&name];
            let report = agent.report.as_ref().unwrap();
            assert_eq!(
                report.state,
                State::Working,
                "the Stop cannot invent a terminal state"
            );
            if report.set_aside {
                assert!(agent.reported_work.is_none());
                assert!(!agent.awaiting_reported_idle);
                break;
            }
            drop(agents);
            assert!(
                Instant::now() < until,
                "working hint survived its unmatched Stop"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn an_older_hook_override_keeps_its_file_transcript() {
        let mut store = crate::agents::manifest::Store::default();
        let (kind, profile) = store
            .active
            .manifest
            .kinds
            .iter()
            .find(|(_, profile)| {
                profile
                    .transcript
                    .as_ref()
                    .is_some_and(|t| t.outcome.is_some())
            })
            .unwrap();
        let kind = kind.clone();
        let mut hooks = profile.hooks.clone().unwrap();
        hooks.session_field = None;
        let root = profile.transcript.as_ref().unwrap().roots.clone();
        let overlay =
            json!({"version":1,"kinds":{(&kind):{"command": profile.command, "hooks":hooks}}});
        store.load(&overlay.to_string(), "test", None).unwrap();
        let inherited = store.active.manifest.kinds[&kind]
            .transcript
            .as_ref()
            .unwrap();
        assert_eq!(inherited.roots, root);
        assert!(inherited.outcome.is_none());
        assert!(inherited.session_path.is_none());
    }

    #[test]
    fn an_old_outcome_is_unavailable_once_a_newer_turn_starts() {
        let manifest = crate::agents::manifest::Manifest::builtin();
        let (kind, recipe) = manifest
            .kinds
            .iter()
            .find_map(|(kind, profile)| {
                Some((kind, profile.transcript.as_ref()?.outcome.as_ref()?))
            })
            .unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/agents")
            .join(kind)
            .join("outcomes");
        let stop: Value =
            serde_json::from_slice(&std::fs::read(fixture.join("completed-stop.json")).unwrap())
                .unwrap();
        let anchor = stop[&recipe.anchor_field].as_str().unwrap();
        let mut records = std::fs::read(fixture.join("completed.jsonl")).unwrap();
        assert_eq!(match_outcome(&records, recipe, anchor), Some(State::Idle));
        let newer = recipe.started.path.iter().rev().fold(
            json!(recipe.started.equals),
            |value, key| json!({(key): value}),
        );
        records.extend_from_slice(&serde_json::to_vec(&newer).unwrap());
        records.push(b'\n');
        assert_eq!(match_outcome(&records, recipe, anchor), None);
    }
}
