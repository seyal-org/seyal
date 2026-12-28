//! Revision-driven agent wait sampling.
use super::*;

#[derive(Deserialize)]
struct Wait {
    agents: Vec<String>,
    until: Option<Vec<State>>,
    mode: Option<String>,
    timeout_ms: Option<u64>,
}
#[derive(Clone, PartialEq, Eq)]
struct WaitSignature {
    screen_generation: u64,
    run_id: String,
    occupant: Instant,
    submission_generation: u64,
    report_generation: u64,
    submission_seq: u64,
    state: State,
    state_since: Instant,
    report: Option<(Instant, u64, bool)>,
    submission_report: Option<(Instant, u64, bool)>,
    approval_guard: Option<crate::agent::ApprovalGuard>,
    discovered_pgid: Option<i32>,
    exited: bool,
    settle_window: Duration,
}
type WaitSample = (WaitSignature, State, Source, Instant);

#[derive(Default)]
struct WaitReportPollSlot {
    until: Option<Instant>,
}

impl Runtime {
    pub(super) fn agent_wait(self: &Arc<Self>, p: Value) -> CallResult {
        let a: Wait = params(p)?;
        let until = a
            .until
            .unwrap_or_else(|| vec![State::Idle, State::Blocked, State::Done, State::Failed]);
        let all = a.mode.as_deref() == Some("all");
        if a.agents.is_empty() {
            return Err(err("invalid_params", "agents must not be empty"));
        }
        let targets = a
            .agents
            .into_iter()
            .map(|name| -> Result<_, crate::proto::ErrorBody> {
                let session = self.x_session(&name)?;
                let run_id = self
                    .agents
                    .locked()
                    .get(&name)
                    .filter(|agent| agent.session == session)
                    .map(|agent| agent.run.id.clone())
                    .ok_or_else(|| err("not_found", "agent occupant changed"))?;
                Ok((
                    name,
                    session.clone(),
                    crate::agent_wait::WaitTarget { session, run_id },
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let subscription = self
            .agent_wait
            .subscribe(targets.iter().map(|(_, _, target)| target.clone()));
        let begun = Instant::now();
        let end = begun + crate::pool::wait(a.timeout_ms, 120_000);
        let mut first = true;
        let mut sampled: std::collections::HashMap<String, WaitSample> =
            std::collections::HashMap::new();
        loop {
            // Taken before the states are read, so a change while they are computed
            // wakes the next wait at once instead of after the tick.
            let observed = subscription.generation();
            let mut states = vec![];
            let mut any_matched = false;
            let mut all_matched = true;
            let mut fallback = Duration::from_secs(1);
            for (name, sid, target) in &targets {
                if self.is_acp(name) {
                    let v = self.structured_view(name, Some(sid), false)?;
                    if v["run_id"].as_str() != Some(target.run_id.as_str()) {
                        return Err(err("stale", "agent run changed while waiting"));
                    }
                    let st = serde_json::from_value::<State>(v["lifecycle_state"].clone())
                        .unwrap_or(State::Unknown);
                    let matched = until.contains(&st);
                    any_matched |= matched;
                    all_matched &= matched;
                    states
                        .push(json!({"agent":name,"state":st,"source":"acp","run_id":v["run_id"]}));
                    continue;
                }
                let screen_gen = self.get(sid)?.generation();
                let session_obj = self.get(sid)?;
                let exited = session_obj.has_exited();
                let settle_window = self.settle_window();
                let signature = self
                    .agents
                    .locked()
                    .get(name)
                    .filter(|agent| agent.session == *sid && agent.run.id == target.run_id)
                    .map(|agent| WaitSignature {
                        screen_generation: screen_gen,
                        run_id: agent.run.id.clone(),
                        occupant: agent.created,
                        submission_generation: agent.submission_generation,
                        report_generation: agent.report_generation,
                        submission_seq: agent.submission_seq,
                        state: agent.last_state,
                        state_since: agent.state_since,
                        report: agent.report.as_ref().map(report_identity),
                        submission_report: agent.submission_report.as_ref().map(report_identity),
                        approval_guard: agent.approval_guard,
                        discovered_pgid: agent.discovered_pgid,
                        exited,
                        settle_window,
                    });
                if signature
                    .as_ref()
                    .is_some_and(|sig| sig.discovered_pgid.is_some())
                {
                    fallback = fallback.min(Duration::from_millis(200));
                }
                let cached = signature
                    .as_ref()
                    .filter(|sig| sig.discovered_pgid.is_none())
                    .and_then(|sig| {
                        sampled
                            .get(name)
                            .filter(|(old, _, _, until)| old == sig && Instant::now() < *until)
                            .map(|(_, state, source, _)| (*state, *source))
                    });
                let (st, src) = if let Some(cached) = cached {
                    cached
                } else {
                    let has_report_file = self
                        .x_per_of(name, sid, |per| per.report_path.is_some())
                        .unwrap_or(false);
                    let poll_file = has_report_file
                        && self.x_per(name, sid, |per| {
                            let slot = per.slots.get_mut::<WaitReportPollSlot>();
                            let now = Instant::now();
                            if slot.until.is_some_and(|until| now < until) {
                                false
                            } else {
                                slot.until = Some(now + Duration::from_millis(200));
                                true
                            }
                        });
                    if has_report_file {
                        fallback = fallback.min(Duration::from_millis(200));
                    }
                    if poll_file && let Err(error) = self.poll_report(name, Some(sid)) {
                        if crate::agents::transient_state_error(&error) {
                            fallback = fallback.min(Duration::from_millis(200));
                            states.push(json!({"agent":name,"state":State::Unknown,"source":Source::Observed}));
                            all_matched = false;
                            continue;
                        }
                        return Err(error);
                    }
                    let before_gen = self.get(sid)?.generation();
                    let before_exited = self.get(sid)?.has_exited();
                    let settle_window = self.settle_window();
                    let before_view = self
                        .agents
                        .locked()
                        .get(name)
                        .filter(|agent| agent.session == *sid && agent.run.id == target.run_id)
                        .map(|agent| WaitSignature {
                            screen_generation: before_gen,
                            run_id: agent.run.id.clone(),
                            occupant: agent.created,
                            submission_generation: agent.submission_generation,
                            report_generation: agent.report_generation,
                            submission_seq: agent.submission_seq,
                            state: agent.last_state,
                            state_since: agent.state_since,
                            report: agent.report.as_ref().map(report_identity),
                            submission_report: agent
                                .submission_report
                                .as_ref()
                                .map(report_identity),
                            approval_guard: agent.approval_guard,
                            discovered_pgid: agent.discovered_pgid,
                            exited: before_exited,
                            settle_window,
                        });
                    match self.agent_state(name, Some(sid)) {
                        Ok(view) => {
                            let (st, src) = view.lifecycle;
                            let after_gen = self.get(sid)?.generation();
                            let after_exited = self.get(sid)?.has_exited();
                            let after_settle_window = self.settle_window();
                            let after_view = self
                                .agents
                                .locked()
                                .get(name)
                                .filter(|agent| {
                                    agent.session == *sid && agent.run.id == target.run_id
                                })
                                .map(|agent| WaitSignature {
                                    screen_generation: after_gen,
                                    run_id: agent.run.id.clone(),
                                    occupant: agent.created,
                                    submission_generation: agent.submission_generation,
                                    report_generation: agent.report_generation,
                                    submission_seq: agent.submission_seq,
                                    state: agent.last_state,
                                    state_since: agent.state_since,
                                    report: agent.report.as_ref().map(report_identity),
                                    submission_report: agent
                                        .submission_report
                                        .as_ref()
                                        .map(report_identity),
                                    approval_guard: agent.approval_guard,
                                    discovered_pgid: agent.discovered_pgid,
                                    exited: after_exited,
                                    settle_window: after_settle_window,
                                });
                            if before_view == after_view
                                && before_view.as_ref().is_some_and(|sig| {
                                    sig.screen_generation == view.evidence.screen_generation
                                        && sig.submission_generation == view.evidence.generation
                                        && sig.discovered_pgid.is_none()
                                })
                                && !view.reports_pending
                                && let Some(sig) = after_view
                            {
                                let mut deadline = Instant::now() + Duration::from_secs(86_400);
                                if has_report_file
                                    && let Some(until) = self
                                        .x_per_of(name, sid, |per| {
                                            per.slots
                                                .get::<WaitReportPollSlot>()
                                                .and_then(|slot| slot.until)
                                        })
                                        .flatten()
                                {
                                    deadline = deadline.min(until);
                                }
                                if let Some(report_deadline) = view
                                    .evidence
                                    .idle_report_deadline
                                    .filter(|deadline| *deadline > Instant::now())
                                {
                                    deadline = deadline.min(report_deadline);
                                }
                                if let Some((at, _, _)) =
                                    view.evidence.correlated.filter(|(at, _, _)| {
                                        *at + self.report_limits().ttl > Instant::now()
                                    })
                                {
                                    deadline = deadline.min(at + self.report_limits().ttl);
                                }
                                if let Some((at, _, _)) = view.evidence.hint.filter(|(at, _, _)| {
                                    *at + self.report_limits().ttl > Instant::now()
                                }) {
                                    deadline = deadline.min(at + self.report_limits().ttl);
                                }
                                let session = self.get(sid)?;
                                if let Some(quiet) = session.quiet_for()
                                    && quiet < self.settle_window()
                                {
                                    deadline = deadline.min(
                                        Instant::now() + self.settle_window().saturating_sub(quiet),
                                    );
                                }
                                sampled.insert(name.clone(), (sig, st, src, deadline));
                            }
                            (st, src)
                        }
                        Err(ref e) if crate::agents::transient_state_error(e) => {
                            fallback = fallback.min(Duration::from_millis(200));
                            (State::Unknown, Source::Observed)
                        }
                        Err(e) => return Err(e),
                    }
                };
                let matched = until.contains(&st);
                any_matched |= matched;
                all_matched &= matched;
                states.push(json!({"agent": name, "state": st, "source": src}));
            }
            let done = if all { all_matched } else { any_matched };
            let left = end.saturating_duration_since(Instant::now());
            if !done && crate::runtime::lifecycle::cancelled() {
                return Err(err(
                    "shutting_down",
                    "the wait was ended (the runtime is shutting down or the caller is gone)",
                ));
            }
            if done || left.is_zero() {
                return Ok(
                    json!({"satisfied": done, "timed_out": !done, "agents": states,
                            "already_matched": done && first, "waited_ms": begun.elapsed().as_millis() as u64,
                            "note": "a state is what was seen or reported; idle or done does not mean the task succeeded"}),
                );
            }
            first = false;
            let now = Instant::now();
            let next_sample = sampled
                .values()
                .map(|(_, _, _, deadline)| *deadline)
                .filter(|deadline| *deadline > now)
                .min()
                .map(|deadline| deadline.saturating_duration_since(now))
                .unwrap_or(fallback);
            subscription.wait(observed, left.min(fallback).min(next_sample));
        }
    }
}
