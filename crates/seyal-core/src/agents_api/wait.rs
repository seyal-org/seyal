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
    reports_pending: bool,
    settle_window: Duration,
    report_limits: crate::agent::Limits,
    report_deadline: Option<Instant>,
    submission_report_deadline: Option<Instant>,
    manifest_marker: crate::agents::manifest::ActiveMarker,
}
type WaitSample = (WaitSignature, State, Source, Instant);

fn wait_signature(
    agent: &crate::agent::Agent,
    screen_generation: u64,
    exited: bool,
    reports_pending: bool,
    settle_window: Duration,
    report_limits: crate::agent::Limits,
    manifest_marker: crate::agents::manifest::ActiveMarker,
) -> WaitSignature {
    WaitSignature {
        screen_generation,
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
        reports_pending,
        settle_window,
        report_limits,
        report_deadline: agent
            .report
            .as_ref()
            .and_then(|report| report.fresh_until(report_limits)),
        submission_report_deadline: agent
            .submission_report
            .as_ref()
            .and_then(|report| report.fresh_until(report_limits)),
        manifest_marker,
    }
}

#[cfg(test)]
mod wait_signature_tests {
    use super::*;
    use crate::agent::{Confidence, Limits, Report, Source, State, Wait, WaitKind};

    fn signature(
        report_limits: Limits,
        now: Instant,
        manifest_marker: crate::agents::manifest::ActiveMarker,
    ) -> WaitSignature {
        WaitSignature {
            screen_generation: 1,
            run_id: "run".into(),
            occupant: now,
            submission_generation: 2,
            report_generation: 3,
            submission_seq: 4,
            state: State::Blocked,
            state_since: now,
            report: None,
            submission_report: None,
            approval_guard: None,
            discovered_pgid: None,
            exited: false,
            reports_pending: false,
            settle_window: Duration::from_millis(400),
            report_limits,
            report_deadline: None,
            submission_report_deadline: None,
            manifest_marker,
        }
    }

    #[test]
    fn a_waiter_with_a_different_sample_gets_one_wake_if_the_sweep_state_returns() {
        let settled = signature(
            Limits {
                ttl: Duration::from_secs(30),
                wait_max: Duration::from_secs(120),
            },
            Instant::now(),
            crate::agents::manifest::ActiveMarker::fresh(),
        );
        let mut different = settled.clone();
        different.report_generation += 1;
        let mut slot = WaitSweepSlot::default();

        assert!(!slot.unchanged(settled.clone(), 1));
        slot.seed(&different, 1);
        assert!(!slot.unchanged(settled.clone(), 2));
        assert!(slot.unchanged(settled, 3));
    }

    #[test]
    fn changed_wait_max_invalidates_cached_approval_and_moves_its_expiry() {
        let now = Instant::now();
        let report = Report {
            state: State::Blocked,
            message: None,
            seq: 1,
            id: 1,
            at: now - Duration::from_secs(61),
            wait: Some(Wait {
                kind: WaitKind::Approval,
                source: Source::Reported,
                confidence: Confidence::High,
                detail: None,
                background: None,
            }),
            screen_gen: 1,
            set_aside: false,
            reply: None,
            via: "test",
        };
        let longer = Limits {
            ttl: Duration::from_secs(30),
            wait_max: Duration::from_secs(120),
        };
        let shorter = Limits {
            wait_max: Duration::from_secs(60),
            ..longer
        };
        let ttl_wins = Limits {
            ttl: Duration::from_secs(90),
            wait_max: Duration::from_secs(60),
        };
        assert!(report.is_fresh(now, longer));
        assert!(!report.is_fresh(now, shorter));
        assert!(report.is_fresh(now, ttl_wins));
        assert!(report.fresh_until(longer).unwrap() > now);
        assert!(report.fresh_until(shorter).unwrap() <= now);
        assert!(report.fresh_until(ttl_wins).unwrap() > now);
        let mut set_aside = report.clone();
        set_aside.set_aside = true;
        assert!(set_aside.fresh_until(longer).is_none());
        let mut ordinary = report.clone();
        ordinary.state = State::Working;
        ordinary.wait = None;
        assert_eq!(ordinary.fresh_until(longer), Some(ordinary.at + longer.ttl));

        let occupant = Instant::now();
        let marker = crate::agents::manifest::ActiveMarker::fresh();
        let cached = signature(longer, occupant, marker.clone());
        let current = signature(shorter, occupant, marker);
        assert!(cached != current);
        let sample = (
            cached.clone(),
            State::Blocked,
            Source::Reported,
            now + Duration::from_secs(5),
        );
        assert!(
            reusable_wait_sample(
                Some(&sample),
                &current,
                cached.screen_generation,
                current.screen_generation,
                now,
            )
            .is_none(),
            "changed report freshness must not reuse stale state"
        );
        assert!(
            reusable_wait_sample(
                Some(&sample),
                &cached,
                cached.screen_generation,
                cached.screen_generation,
                now + Duration::from_secs(5),
            )
            .is_none(),
            "expired cached state must not be reused"
        );
    }

    #[test]
    fn an_expired_hint_does_not_block_reuse_of_a_fresh_observed_sample() {
        let sample_started = Instant::now();
        let marker = crate::agents::manifest::ActiveMarker::fresh();
        let mut signature = signature(
            Limits {
                ttl: Duration::from_secs(30),
                wait_max: Duration::from_secs(120),
            },
            sample_started,
            marker,
        );
        signature.report_deadline = Some(sample_started - Duration::from_secs(1));
        let future_deadline = sample_started + Duration::from_secs(5);
        let deadline = wait_sample_deadline(
            sample_started,
            [signature.report_deadline, Some(future_deadline), None],
        );
        let sample = (signature.clone(), State::Idle, Source::Observed, deadline);
        assert_eq!(deadline, future_deadline);
        assert_eq!(
            wait_sample_deadline(sample_started, [Some(sample_started), None, None]),
            sample_started
        );
        assert_eq!(
            reusable_wait_sample(
                Some(&sample),
                &signature,
                signature.screen_generation,
                signature.screen_generation,
                sample_started,
            ),
            Some((State::Idle, Source::Observed))
        );
    }
}

/// What the supervisor compares a waited-for agent with: the signature of its last sweep, or of
/// the first sample a wait slept on.
#[derive(Default)]
struct WaitSweepSlot {
    last: Option<WaitSignature>,
    sweep: u64,
    wake_disagreeing_waiters: bool,
}

impl WaitSweepSlot {
    /// A wait slept on `sampled` after sweep `current`. This never replaces what a sweep is still
    /// to compare: another wait may sleep on the older state.
    fn seed(&mut self, sampled: &WaitSignature, current: u64) {
        if self.last.is_none() || self.sweep + 1 < current {
            self.last = Some(sampled.clone());
            self.sweep = current;
        } else if self.last.as_ref() != Some(sampled) {
            // The target may return to the previous signature before the next sweep.
            // Wake the new waiter once even if the sweep then sees that previous value.
            self.wake_disagreeing_waiters = true;
        }
    }

    /// Records what sweep `current` saw. True when it is what the previous sweep, or a wait since,
    /// saw too.
    fn unchanged(&mut self, seen: WaitSignature, current: u64) -> bool {
        let wake = std::mem::take(&mut self.wake_disagreeing_waiters);
        let same = !wake && self.sweep + 1 >= current && self.last.as_ref() == Some(&seen);
        self.last = Some(seen);
        self.sweep = current;
        same
    }
}

/// How long a wait sleeps when nothing is due and every state it holds is a settled sample. Changes
/// wake it, and the supervisor's sweep ([`Runtime::wake_changed_waits`]) finds one that did not
/// announce itself, so this only bounds the loss of both.
const STEADY_WAIT: Duration = Duration::from_secs(30);
/// The same for a state that could not be kept as a settled sample.
const UNSETTLED_WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct WaitReportPollSlot {
    next_probe: Option<Instant>,
    probing: bool,
    last_probe_ok: Option<bool>,
}

#[derive(Clone, Copy)]
enum ReportProbe {
    NotDue { next: Instant, usable: bool },
    Claimed,
    InFlight,
}

const REPORT_PROBE_INTERVAL: Duration = Duration::from_millis(200);

fn reusable_cached_state(
    cached: Option<(State, Source)>,
    observed_generation: u64,
    current_generation: u64,
) -> Option<(State, Source)> {
    (observed_generation == current_generation)
        .then_some(cached)
        .flatten()
}

fn reusable_wait_sample(
    sample: Option<&WaitSample>,
    current: &WaitSignature,
    observed_generation: u64,
    current_generation: u64,
    now: Instant,
) -> Option<(State, Source)> {
    let cached = if current.discovered_pgid.is_none() && !current.reports_pending {
        sample
            .filter(|(old, _, _, valid_until)| old == current && now < *valid_until)
            .map(|(_, state, source, _)| (*state, *source))
    } else {
        None
    };
    reusable_cached_state(cached, observed_generation, current_generation)
}

fn wait_sample_deadline(sample_started: Instant, deadlines: [Option<Instant>; 3]) -> Instant {
    deadlines
        .into_iter()
        .flatten()
        .filter(|deadline| *deadline >= sample_started)
        .fold(sample_started + Duration::from_secs(86_400), Instant::min)
}

#[derive(Default)]
struct ScreenDetectionSlot {
    entry: Option<ScreenDetectionEntry>,
}

fn publish_screen_detection_if_current(
    slot: &mut ScreenDetectionSlot,
    active_marker: &crate::agents::manifest::ActiveMarker,
    entry: ScreenDetectionEntry,
) -> bool {
    if active_marker != &entry.manifest_marker {
        return false;
    }
    slot.entry = Some(entry);
    true
}

#[derive(Clone)]
pub(super) struct ScreenObservation {
    pub(super) state: State,
    pub(super) rule: Option<String>,
    pub(super) wait: Option<crate::agent::WaitKind>,
    pub(super) detail: Option<String>,
    pub(super) composer: Option<super::state_evidence::ComposerSample>,
    pub(super) own_idle: Option<crate::agents::manifest::ActiveMarker>,
}

#[derive(Clone)]
struct ScreenDetectionEntry {
    occupant: Instant,
    session: String,
    run_id: String,
    kind: String,
    manifest_marker: crate::agents::manifest::ActiveMarker,
    screen: std::sync::Weak<seyal_protocol::screen::Screen>,
    observation: ScreenObservation,
}

impl ScreenDetectionEntry {
    fn matches(
        &self,
        occupant: Instant,
        session: &str,
        run_id: &str,
        kind: &str,
        manifest_marker: &crate::agents::manifest::ActiveMarker,
        screen: &std::sync::Arc<seyal_protocol::screen::Screen>,
    ) -> bool {
        self.occupant == occupant
            && self.session == session
            && self.run_id == run_id
            && self.kind == kind
            && &self.manifest_marker == manifest_marker
            && self.screen.as_ptr() == std::sync::Arc::as_ptr(screen)
    }
}

impl Runtime {
    pub(super) fn observe_agent_live_screen_cached(
        &self,
        name: &str,
        session: &str,
        occupant: Instant,
        run_id: &str,
        kind: &str,
        screen: &std::sync::Arc<seyal_protocol::screen::Screen>,
    ) -> ScreenObservation {
        let (manifest_marker, cached) = self.x_inner(|inner| {
            let cached = inner
                .per
                .get_mut(name)
                .filter(|per| per.session == session)
                .and_then(|per| per.slots.get_mut::<ScreenDetectionSlot>().entry.clone());
            (inner.manifest.active_marker.clone(), cached)
        });
        if let Some(cached) = cached.filter(|entry| {
            entry.matches(occupant, session, run_id, kind, &manifest_marker, screen)
        }) {
            return cached.observation;
        }
        let (manifest_marker, result) = self.x_inner(|inner| {
            let detection = inner.manifest.active.detect_live(kind, screen);
            let wait = detection
                .rule
                .as_ref()
                .and_then(|rule| rule.wait)
                .map(crate::agents::manifest::HookWait::kind);
            let state = detection.observed();
            let own_idle = state == State::Idle
                && detection.scope == "kind"
                && kind != crate::agents::manifest::GENERIC;
            let detail = if state == State::Failed {
                detection.evidence.first().cloned()
            } else {
                detection.rule.as_ref().and_then(|rule| rule.detail.clone())
            };
            (
                inner.manifest.active_marker.clone(),
                ScreenObservation {
                    state,
                    rule: detection.rule.map(|rule| rule.id),
                    wait,
                    detail,
                    composer: inner
                        .manifest
                        .active
                        .manifest
                        .settles_on_composer(kind)
                        .then(|| super::state_evidence::ComposerSample {
                            manifest: inner.manifest.active_marker.clone(),
                            block: detection.composer,
                        }),
                    own_idle: own_idle.then(|| inner.manifest.active_marker.clone()),
                },
            )
        });
        let entry = ScreenDetectionEntry {
            occupant,
            session: session.to_owned(),
            run_id: run_id.to_owned(),
            kind: kind.to_owned(),
            manifest_marker: manifest_marker.clone(),
            screen: std::sync::Arc::downgrade(screen),
            observation: result.clone(),
        };
        let agents = self.agents.locked();
        if agents.get(name).is_some_and(|agent| {
            agent.session == session
                && agent.created == occupant
                && agent.run.id == run_id
                && agent.kind == kind
        }) {
            self.x_inner(|inner| {
                if let Some(per) = inner.per.get_mut(name).filter(|per| per.session == session) {
                    publish_screen_detection_if_current(
                        per.slots.get_mut::<ScreenDetectionSlot>(),
                        &inner.manifest.active_marker,
                        entry,
                    );
                }
            });
        }
        result
    }

    /// Wakes the waits of every agent that changed, or went away, since the last call. The
    /// supervisor does this once for all waits, after it has sampled the agents, so a change that
    /// published nothing is still found and no wait has to look for itself. ACP agents publish
    /// their run changes and their waits keep a timer of their own.
    pub(crate) fn wake_changed_waits(&self) {
        let sweep = 1 + self
            .agent_wait
            .sweeps
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let targets = self.agent_wait.targets();
        if targets.is_empty() {
            return;
        }
        let settle_window = self.settle_window();
        let report_limits = self.report_limits();
        let manifest_marker = self.x_inner(|inner| inner.manifest.active_marker.clone());
        let names: std::collections::HashMap<String, String> = self
            .agents
            .locked()
            .values()
            .map(|agent| (agent.session.clone(), agent.name.clone()))
            .collect();
        for target in targets {
            let name = names.get(&target.session);
            if name.is_some_and(|name| self.is_acp(name)) {
                continue;
            }
            let unchanged = name.and_then(|name| {
                let snapshot = self.get(&target.session).ok()?.snapshot();
                let signature = self
                    .agents
                    .locked()
                    .get(name)
                    .filter(|agent| {
                        agent.session == target.session && agent.run.id == target.run_id
                    })
                    .map(|agent| {
                        wait_signature(
                            agent,
                            snapshot.generation,
                            snapshot.exited,
                            snapshot.reports_pending,
                            settle_window,
                            report_limits,
                            manifest_marker.clone(),
                        )
                    })?;
                self.x_per_of(name, &target.session, |per| {
                    per.slots
                        .get_mut::<WaitSweepSlot>()
                        .unchanged(signature, sweep)
                })
            });
            if unchanged != Some(true) {
                self.agent_wait.publish_target(&target);
            }
        }
    }

    pub(super) fn agent_wait(self: &Arc<Self>, p: Value) -> CallResult {
        let a: Wait = params(p)?;
        let until = a
            .until
            .unwrap_or_else(|| vec![State::Idle, State::Blocked, State::Done, State::Failed]);
        // A mistyped mode must not fall back to "any": a lead would read one finished agent as
        // the whole group finished.
        let all = match a.mode.as_deref().unwrap_or("any") {
            "any" => false,
            "all" => true,
            o => return Err(err("invalid_params", format!("mode {o}: use any or all"))),
        };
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
        // A new wait checks its report files even when another waiter polled recently.
        // The supervisor continues to consume reports for other agents.
        let mut refreshed = std::collections::HashSet::new();
        for (name, sid, target) in &targets {
            if refreshed.insert(target) && !self.is_acp(name) {
                let _ = self.poll_report(name, Some(sid));
            }
        }
        let mut subscription = self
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
            let mut states: Vec<(String, State, String, Option<String>)> = vec![];
            let mut any_matched = false;
            let mut all_matched = true;
            let mut fallback = STEADY_WAIT;
            for (name, sid, target) in &targets {
                if self.is_acp(name) {
                    fallback = fallback.min(UNSETTLED_WAIT);
                    let v = self.structured_view(name, Some(sid), false)?;
                    if v["run_id"].as_str() != Some(target.run_id.as_str()) {
                        return Err(err("stale", "agent run changed while waiting"));
                    }
                    let st = serde_json::from_value::<State>(v["lifecycle_state"].clone())
                        .unwrap_or(State::Unknown);
                    let matched = until.contains(&st);
                    any_matched |= matched;
                    all_matched &= matched;
                    states.push((
                        name.clone(),
                        st,
                        "acp".to_owned(),
                        v["run_id"].as_str().map(str::to_owned),
                    ));
                    continue;
                }
                let session_obj = self.get(sid)?;
                let session_snapshot = session_obj.snapshot();
                let now = Instant::now();
                let probe = match self.x_per_of(name, sid, |per| {
                    let has_report_file = per.report_path.is_some() && !per.report_file_disabled;
                    // A healthy file is checked when sampling, but does not schedule its own
                    // waiter tick. Reports found by the supervisor wake the exact target.
                    if !session_snapshot.reports_pending && !has_report_file {
                        return None;
                    }
                    let slot = per.slots.get_mut::<WaitReportPollSlot>();
                    Some(if slot.probing {
                        ReportProbe::InFlight
                    } else if let Some(next) = slot.next_probe.filter(|next| *next > now) {
                        ReportProbe::NotDue {
                            next,
                            usable: slot.last_probe_ok != Some(false),
                        }
                    } else {
                        slot.probing = true;
                        slot.next_probe = Some(now + REPORT_PROBE_INTERVAL);
                        ReportProbe::Claimed
                    })
                }) {
                    Some(probe) => probe,
                    None if session_snapshot.reports_pending => {
                        return Err(err("stale", "agent session changed while waiting"));
                    }
                    None => None,
                };
                let report_was_polled = matches!(probe, Some(ReportProbe::Claimed));
                if let Some(ReportProbe::NotDue { next, usable }) = probe
                    && (!usable || session_snapshot.reports_pending)
                {
                    fallback = fallback.min(next.saturating_duration_since(now));
                }
                // Until the report file has been read, the old sample must not set the next wakeup.
                if matches!(
                    probe,
                    Some(ReportProbe::InFlight | ReportProbe::NotDue { usable: false, .. })
                ) {
                    sampled.remove(name);
                }
                if matches!(probe, Some(ReportProbe::InFlight)) {
                    fallback = fallback.min(REPORT_PROBE_INTERVAL);
                    states.push((name.clone(), State::Unknown, "observed".to_owned(), None));
                    all_matched = false;
                    continue;
                }
                if matches!(probe, Some(ReportProbe::NotDue { usable: false, .. })) {
                    states.push((name.clone(), State::Unknown, "observed".to_owned(), None));
                    all_matched = false;
                    continue;
                }
                if matches!(probe, Some(ReportProbe::Claimed)) {
                    let poll_result = self.poll_report(name, Some(sid));
                    let probe_done = Instant::now();
                    let successful = poll_result.is_ok();
                    let updated = self.x_per_of(name, sid, |per| {
                        let slot = per.slots.get_mut::<WaitReportPollSlot>();
                        slot.probing = false;
                        slot.next_probe = Some(probe_done + REPORT_PROBE_INTERVAL);
                        slot.last_probe_ok = Some(successful);
                    });
                    if updated.is_none() {
                        return Err(err("stale", "agent session changed while waiting"));
                    }
                    if let Err(error) = poll_result {
                        if crate::agents::transient_state_error(&error) {
                            sampled.remove(name);
                            fallback = fallback.min(REPORT_PROBE_INTERVAL);
                            states.push((
                                name.clone(),
                                State::Unknown,
                                "observed".to_owned(),
                                None,
                            ));
                            all_matched = false;
                            continue;
                        }
                        return Err(error);
                    }
                }
                let current_snapshot = if report_was_polled {
                    self.get(sid)?.snapshot()
                } else {
                    session_snapshot
                };
                let settle_window = self.settle_window();
                let report_limits = self.report_limits();
                let manifest_marker = self.x_inner(|inner| inner.manifest.active_marker.clone());
                let signature = self
                    .agents
                    .locked()
                    .get(name)
                    .filter(|agent| agent.session == *sid && agent.run.id == target.run_id)
                    .map(|agent| {
                        wait_signature(
                            agent,
                            current_snapshot.generation,
                            current_snapshot.exited,
                            current_snapshot.reports_pending,
                            settle_window,
                            report_limits,
                            manifest_marker,
                        )
                    });
                if signature.is_none() {
                    return Err(err("stale", "agent changed while waiting"));
                }
                if signature
                    .as_ref()
                    .is_some_and(|sig| sig.discovered_pgid.is_some())
                {
                    fallback = fallback.min(Duration::from_millis(200));
                }
                let (st, src) = {
                    let current = signature.as_ref();
                    let cached = current.and_then(|sig| {
                        reusable_wait_sample(
                            sampled.get(name),
                            sig,
                            observed,
                            subscription.generation(),
                            Instant::now(),
                        )
                    });
                    if let Some(cached) = cached {
                        cached
                    } else {
                        // An outdated sample must not set the next wakeup.
                        sampled.remove(name);
                        let before_view = signature.clone();
                        let sample_started = Instant::now();
                        match self.agent_state(name, Some(sid)) {
                            Ok(view) => {
                                let (st, src) = view.lifecycle;
                                let after_snapshot = self.get(sid)?.snapshot();
                                let after_settle_window = self.settle_window();
                                let after_report_limits = self.report_limits();
                                let after_manifest_marker =
                                    self.x_inner(|inner| inner.manifest.active_marker.clone());
                                let after_view = self
                                    .agents
                                    .locked()
                                    .get(name)
                                    .filter(|agent| {
                                        agent.session == *sid && agent.run.id == target.run_id
                                    })
                                    .map(|agent| {
                                        wait_signature(
                                            agent,
                                            after_snapshot.generation,
                                            after_snapshot.exited,
                                            after_snapshot.reports_pending,
                                            after_settle_window,
                                            after_report_limits,
                                            after_manifest_marker.clone(),
                                        )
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
                                    let mut deadline = wait_sample_deadline(
                                        sample_started,
                                        [
                                            view.evidence.idle_report_deadline,
                                            sig.report_deadline,
                                            sig.submission_report_deadline,
                                        ],
                                    );
                                    let session = self.get(sid)?;
                                    if let Some(quiet) = session.quiet_for()
                                        && quiet < self.settle_window()
                                    {
                                        deadline = deadline.min(
                                            Instant::now()
                                                + self.settle_window().saturating_sub(quiet),
                                        );
                                    }
                                    if let Some(composer_deadline) = view.composer_deadline {
                                        deadline = deadline.min(composer_deadline);
                                    }
                                    let sweep = self
                                        .agent_wait
                                        .sweeps
                                        .load(std::sync::atomic::Ordering::Acquire);
                                    self.x_per_of(name, sid, |per| {
                                        per.slots.get_mut::<WaitSweepSlot>().seed(&sig, sweep);
                                    });
                                    sampled.insert(name.clone(), (sig, st, src, deadline));
                                } else {
                                    fallback = fallback.min(UNSETTLED_WAIT);
                                }
                                if let Some(deadline) = view.composer_deadline {
                                    fallback = fallback
                                        .min(deadline.saturating_duration_since(Instant::now()));
                                }
                                (st, src)
                            }
                            Err(ref e) if crate::agents::transient_state_error(e) => {
                                fallback = fallback.min(Duration::from_millis(200));
                                (State::Unknown, Source::Observed)
                            }
                            Err(e) => return Err(e),
                        }
                    }
                };
                let matched = until.contains(&st);
                any_matched |= matched;
                all_matched &= matched;
                states.push((
                    name.clone(),
                    st,
                    match src {
                        Source::Reported => "reported",
                        Source::Observed => "observed",
                    }
                    .to_owned(),
                    None,
                ));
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
                let states = states
                    .into_iter()
                    .map(|(agent, state, source, run_id)| {
                        let mut row = json!({"agent": agent, "state": state, "source": source});
                        if let Some(run_id) = run_id {
                            row["run_id"] = json!(run_id);
                        }
                        row
                    })
                    .collect::<Vec<_>>();
                return Ok(
                    json!({"satisfied": done, "timed_out": !done, "agents": states,
                            "already_matched": done && first, "waited_ms": begun.elapsed().as_millis() as u64,
                            "note": "a state is what was seen or reported; idle or done does not mean the task succeeded"}),
                );
            }
            if first {
                subscription.watch_caller(&self.life);
            }
            first = false;
            let now = Instant::now();
            // A deadline that has just passed means a fresh sample at once.
            let next_sample = sampled
                .values()
                .map(|(_, _, _, deadline)| *deadline)
                .min()
                .map(|deadline| deadline.saturating_duration_since(now))
                .unwrap_or(fallback);
            subscription.wait(observed, left.min(fallback).min(next_sample));
        }
    }
}

#[cfg(test)]
mod detection_cache_tests {
    use super::ScreenDetectionEntry;
    use crate::{agent::State, agents::manifest::ActiveMarker};
    use seyal_protocol::screen::{Cell, Cursor, Screen, ScrollState};
    use std::{sync::Arc, time::Instant};

    fn entry(
        screen: &Arc<Screen>,
        occupant: Instant,
        session: &str,
        run_id: &str,
        kind: &str,
        marker: &ActiveMarker,
    ) -> ScreenDetectionEntry {
        ScreenDetectionEntry {
            occupant,
            session: session.into(),
            run_id: run_id.into(),
            kind: kind.into(),
            manifest_marker: marker.clone(),
            screen: Arc::downgrade(screen),
            observation: super::ScreenObservation {
                state: State::Idle,
                rule: Some("prompt".into()),
                wait: None,
                detail: None,
                composer: None,
                own_idle: None,
            },
        }
    }

    #[test]
    fn detection_cache_requires_exact_screen_occupant_kind_and_manifest_identity() {
        let marker = ActiveMarker::fresh();
        let occupant = Instant::now();
        let screen = Arc::new(Screen {
            cols: 1,
            rows: vec![vec![Cell::default()]],
            cursor: Some(Cursor { x: 0, y: 0 }),
            ..Screen::default()
        });
        let cached = entry(&screen, occupant, "session", "run", "fixture", &marker);
        assert!(cached.matches(occupant, "session", "run", "fixture", &marker, &screen));

        let same_text_new_screen = Arc::new((*screen).clone());
        assert!(!cached.matches(
            occupant,
            "session",
            "run",
            "fixture",
            &marker,
            &same_text_new_screen
        ));
        let mut changed_cursor = (*screen).clone();
        changed_cursor.cursor = Some(Cursor { x: 0, y: 1 });
        let changed_cursor = Arc::new(changed_cursor);
        assert!(!cached.matches(
            occupant,
            "session",
            "run",
            "fixture",
            &marker,
            &changed_cursor
        ));
        let mut changed_scroll = (*screen).clone();
        changed_scroll.scroll = ScrollState {
            history: 1,
            offset: 1,
        };
        assert!(!cached.matches(
            occupant,
            "session",
            "run",
            "fixture",
            &marker,
            &Arc::new(changed_scroll)
        ));
        let mut changed_style = (*screen).clone();
        changed_style.rows[0][0].fg = seyal_protocol::screen::Rgb(1, 2, 3);
        assert!(!cached.matches(
            occupant,
            "session",
            "run",
            "fixture",
            &marker,
            &Arc::new(changed_style)
        ));
        assert!(!cached.matches(
            Instant::now(),
            "session",
            "run",
            "fixture",
            &marker,
            &screen
        ));
        assert!(!cached.matches(
            occupant,
            "replacement-session",
            "run",
            "fixture",
            &marker,
            &screen
        ));
        assert!(!cached.matches(
            occupant,
            "session",
            "replacement-run",
            "fixture",
            &marker,
            &screen
        ));
        assert!(!cached.matches(occupant, "session", "run", "other-kind", &marker, &screen));
        assert!(!cached.matches(
            occupant,
            "session",
            "run",
            "fixture",
            &ActiveMarker::fresh(),
            &screen
        ));
    }

    #[test]
    fn manifest_activation_between_detection_and_publish_does_not_cache_old_rules() {
        use super::{ScreenDetectionSlot, publish_screen_detection_if_current};

        let screen = Arc::new(Screen {
            cols: 1,
            rows: vec![vec![Cell::default()]],
            cursor: Some(Cursor { x: 0, y: 0 }),
            ..Screen::default()
        });
        let detected_under = ActiveMarker::fresh();
        let detected = entry(
            &screen,
            Instant::now(),
            "session",
            "run",
            "fixture",
            &detected_under,
        );

        // This represents a successful overlay/rollback publication after detection returned
        // but before the cache slot is published.
        let activated_before_publish = ActiveMarker::fresh();
        let mut slot = ScreenDetectionSlot::default();
        assert!(!publish_screen_detection_if_current(
            &mut slot,
            &activated_before_publish,
            detected
        ));
        assert!(slot.entry.is_none());
    }
    #[test]
    fn invalidated_cached_targets_are_fresh_sampled_and_never_omitted() {
        use super::reusable_cached_state;
        for target_count in [1, 3] {
            let observed = 7;
            let current = 8;
            let mut rows = Vec::new();
            let mut all_matched = true;
            for index in 0..target_count {
                let cached = Some((State::Idle, crate::agent::Source::Observed));
                let value = reusable_cached_state(cached, observed, current)
                    .unwrap_or((State::Blocked, crate::agent::Source::Reported));
                all_matched &= value.0 == State::Idle;
                rows.push((format!("target-{index}"), value.0));
            }
            assert_eq!(rows.len(), target_count);
            assert!(
                rows.iter()
                    .all(|(name, state)| { !name.is_empty() && *state == State::Blocked })
            );
            assert!(
                !all_matched,
                "fresh blocked samples prevent mode:all success"
            );
            let timeout_result = serde_json::json!({
                "satisfied": false,
                "timed_out": true,
                "agents": rows.iter().map(|(agent, state)| {
                    serde_json::json!({"agent": agent, "state": state, "source": "reported"})
                }).collect::<Vec<_>>()
            });
            assert_eq!(
                timeout_result["agents"].as_array().unwrap().len(),
                target_count
            );
        }
    }
}

#[cfg(test)]
mod file_wait_tests {
    use super::*;

    fn start_report_worker(rt: &Arc<Runtime>, name: &str) -> String {
        let started = rt
            .call(
                "agent.start",
                json!({"name": name, "kind": "generic",
                    "argv": ["/bin/sh", "-c", "echo 'esc to interrupt'; exec sleep 60"]}),
            )
            .unwrap();
        let sid = started["session"].as_str().unwrap();
        let ready = rt
            .call(
                "agent.wait",
                json!({"agents": [name], "until": ["working"], "timeout_ms": 3000}),
            )
            .unwrap();
        assert_eq!(ready["satisfied"], true);
        sid.to_owned()
    }

    #[test]
    fn a_missing_report_file_does_not_repeatedly_wake_an_idle_waiter() {
        let rt = Runtime::new();
        let name = "quiet-file";
        let sid = start_report_worker(&rt, name);
        // Start beyond the initial screen publication, the quiet window and the sweeps that
        // still compare with the wait above.
        std::thread::sleep(Duration::from_millis(1800));
        let last_probe = || {
            rt.x_per_of(name, &sid, |per| {
                per.slots.get::<WaitReportPollSlot>().and_then(|slot| {
                    (!slot.probing && slot.last_probe_ok == Some(true)).then_some(slot.next_probe)
                })
            })
            .flatten()
            .flatten()
        };
        let before_wait = last_probe();
        let worker = rt.clone();
        let wait = std::thread::spawn(move || {
            worker.call(
                "agent.wait",
                json!({"agents": [name], "until": ["blocked"], "timeout_ms": 30_000}),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let first_probe = loop {
            if let Some(observed) = last_probe()
                && Some(observed) != before_wait
            {
                break observed;
            }
            assert!(
                Instant::now() < deadline,
                "the waiter never sampled its report file"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        // A window long enough for the old 200 ms fallback, shorter than ordinary cancellation and
        // recovery fallback, in which nothing probes the file again. On a loaded machine one late
        // sweep or screen change may still probe it once, so the next window is looked at then: a
        // missing file that rearms the waiter does so in every window.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Some(first_probe);
        let quiet = loop {
            std::thread::sleep(Duration::from_millis(650));
            let now = last_probe();
            if now == seen && now.is_some() {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            seen = now;
        };
        let was_waiting = !wait.is_finished();
        let _ = rt.shutdown(Duration::from_secs(5));
        let _ = wait.join().unwrap();
        assert!(was_waiting);
        assert!(quiet, "a missing file rearmed the waiter in every window");
    }

    #[test]
    fn a_change_that_published_nothing_still_ends_a_wait() {
        let rt = Runtime::new();
        let name = "silent-change";
        start_report_worker(&rt, name);
        let wait_for = |until: &str| {
            let (rt, until) = (rt.clone(), until.to_owned());
            std::thread::spawn(move || {
                let out = rt.call(
                    "agent.wait",
                    json!({"agents": [name], "until": [until], "timeout_ms": 30_000}),
                );
                (Instant::now(), out)
            })
        };
        let blocked = wait_for("blocked");
        // Past the launch, the quiet window and the first sweeps: the wait sleeps.
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!blocked.is_finished());
        // Straight into the record, as no publisher would do it.
        let report = crate::agent::Report {
            state: State::Blocked,
            message: None,
            seq: 1,
            id: u64::MAX,
            at: Instant::now(),
            wait: Some(crate::agent::Wait {
                kind: crate::agent::WaitKind::Approval,
                source: Source::Reported,
                confidence: crate::agent::Confidence::High,
                detail: None,
                background: None,
            }),
            screen_gen: 0,
            set_aside: false,
            reply: None,
            via: "test",
        };
        rt.agents.locked().get_mut(name).unwrap().report = Some(report);
        let changed = Instant::now();
        let (returned, out) = blocked.join().unwrap();
        assert_eq!(out.unwrap()["satisfied"], true);
        let took = returned.duration_since(changed);
        assert!(took < Duration::from_secs(5), "{took:?}: found by timer");

        // The same for an agent that is no longer there.
        let gone = wait_for("done");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!gone.is_finished());
        rt.agents.locked().remove(name);
        let removed = Instant::now();
        let (returned, out) = gone.join().unwrap();
        let _ = rt.shutdown(Duration::from_secs(5));
        assert!(out.is_err(), "{out:?}");
        let took = returned.duration_since(removed);
        assert!(took < Duration::from_secs(5), "{took:?}: found by timer");
    }

    #[test]
    fn a_new_wait_reads_a_report_appended_after_another_waiters_sample() {
        let rt = Runtime::new();
        // Keep the independent supervisor from racing the new wait to the report.
        rt.adoption_pending
            .store(true, std::sync::atomic::Ordering::Release);
        let name = "fresh-file";
        let sid = start_report_worker(&rt, name);
        let (path, token) = rt
            .x_per_of(name, &sid, |per| {
                let slot = per.slots.get_mut::<WaitReportPollSlot>();
                slot.next_probe = Some(Instant::now() + Duration::from_secs(5));
                slot.last_probe_ok = Some(true);
                (per.report_path.clone().unwrap(), per.token.clone())
            })
            .unwrap();
        std::fs::write(
            path,
            format!(
                "{}\n",
                json!({"token":token,"seq":1,"state":"blocked","wait":{"kind":"approval"}})
            ),
        )
        .unwrap();

        let view = rt
            .call(
                "agent.wait",
                json!({"agents":[name],"until":["working","blocked"],"timeout_ms":1000}),
            )
            .unwrap();
        let _ = rt.shutdown(Duration::from_secs(5));
        assert_eq!(view["agents"][0]["state"], "blocked", "{view}");
        assert_eq!(view["agents"][0]["source"], "reported", "{view}");
    }

    #[test]
    fn a_late_uncorrelated_file_report_wakes_only_its_exact_target() {
        let rt = Runtime::new();
        let name = "late-file";
        let sid = start_report_worker(&rt, name);
        // Only the report scan runs from here: the supervisor's sweep also wakes a wait for a run
        // that is not there, which is what the unrelated target below looks like.
        rt.adoption_pending
            .store(true, std::sync::atomic::Ordering::Release);
        std::thread::sleep(Duration::from_millis(200));
        let run_id = rt.agents.locked().get(name).unwrap().run.id.clone();
        let target = rt.agent_wait.subscribe([crate::agent_wait::WaitTarget {
            session: sid.clone(),
            run_id,
        }]);
        let unrelated = rt.agent_wait.subscribe([crate::agent_wait::WaitTarget {
            session: sid.clone(),
            run_id: "unrelated-run".into(),
        }]);
        let generation = target.generation();
        let unrelated_generation = unrelated.generation();
        let (path, token) = rt
            .x_per_of(name, &sid, |per| {
                (per.report_path.clone().unwrap(), per.token.clone())
            })
            .unwrap();
        assert!(!path.exists());
        std::fs::write(
            &path,
            format!(
                "{}\n",
                json!({"token": token, "seq": 1, "state": "blocked", "wait": {"kind": "approval"}})
            ),
        )
        .unwrap();
        rt.poll_reports();
        let observed = target.generation();
        let other = unrelated.generation();
        let state = rt.agent_state(name, Some(&sid)).unwrap().lifecycle.0;
        let _ = rt.shutdown(Duration::from_secs(5));
        assert_eq!(
            state,
            State::Blocked,
            "the scan applied the append-only report"
        );
        assert_ne!(observed, generation, "the exact target was not woken");
        assert_eq!(other, unrelated_generation, "an unrelated run woke");
    }
}
