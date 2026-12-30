//! Helpers for agent state sampling and stamped completion.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ReportIdentity;
use crate::{
    agent::{
        Agent, ApprovalGuard, Report, ReportedWork, Source, State, TurnRecord, WAIT_GRACE,
        exit_failure, lifecycle, wait_for,
    },
    runtime::{CallResult, Runtime, err, screen_text},
    sync::LockExt,
};

/// An opted-in profile's observation, which may show something other than an empty composer.
#[derive(Clone)]
pub(super) struct ComposerSample {
    pub(super) manifest: crate::agents::manifest::ActiveMarker,
    pub(super) block: Option<crate::agents::manifest::ComposerBlock>,
}

/// Evidence evaluated by a lifecycle sample and checked again before input is sent.
#[derive(Clone, Copy)]
pub(crate) struct StateEvidence {
    pub(super) occupant: Instant,
    pub(crate) generation: u64,
    pub(crate) hint: Option<ReportIdentity>,
    pub(crate) correlated: Option<ReportIdentity>,
    pub(crate) approval_guard: Option<ApprovalGuard>,
    pub(crate) discovered_pgid: Option<i32>,
    pub(crate) foreground: Option<i32>,
    pub(crate) idle_report_deadline: Option<Instant>,
    pub(crate) screen_generation: u64,
    pub(crate) composer: Option<crate::agent::composer_idle::ComposerProof>,
}

impl StateEvidence {
    pub(super) fn sample_composer_idle(
        &mut self,
        runtime: &Runtime,
        name: &str,
        session: &crate::session::Session,
        sample: ComposerSample,
        now: Instant,
        window: Duration,
    ) -> Result<(Option<u64>, Option<Instant>), crate::proto::ErrorBody> {
        let mut agents = runtime.agents.locked();
        let agent = agents
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent(agent)?;
        let candidate = match sample.block {
            Some(block) => {
                let epoch = session
                    .watch_composer(self.screen_generation, block.upper)
                    .ok_or_else(|| {
                        err("screen_changed", "composer changed during state sampling")
                    })?;
                Some((sample.manifest, block.fingerprint, epoch))
            }
            None => None,
        };
        let epoch = candidate.as_ref().map(|(_, _, epoch)| *epoch);
        let (proof, deadline) = agent
            .turn_record
            .composer_idle
            .observe(self.screen_generation, now, candidate, window)
            .map_err(|()| err("screen_changed", "newer composer sample already observed"))?;
        self.composer = proof;
        Ok((epoch, deadline))
    }

    pub(crate) fn check_agent(self, agent: &Agent) -> Result<(), crate::proto::ErrorBody> {
        if agent.created != self.occupant {
            return Err(err("agent_replaced", "another agent occupies this session"));
        }
        if agent.submission_generation != self.generation {
            return Err(err("turn_replaced", "another prompt was submitted"));
        }
        if agent.report.as_ref().map(report_identity) != self.hint
            || agent.submission_report.as_ref().map(report_identity) != self.correlated
            || agent.approval_guard != self.approval_guard
            || agent.discovered_pgid != self.discovered_pgid
            || self
                .idle_report_deadline
                .is_some_and(|deadline| Instant::now() > deadline)
        {
            return Err(err(
                "report_changed",
                "agent reports changed during state sampling",
            ));
        }
        if self
            .composer
            .is_some_and(|proof| !agent.turn_record.composer_idle.contains(proof))
        {
            return Err(err(
                "screen_changed",
                "composer changed during state sampling",
            ));
        }
        Ok(())
    }

    pub(crate) fn screen_check<'a>(
        self,
        profile: &'a crate::agents::manifest::Store,
        kind: &'a str,
    ) -> impl FnOnce(u64, Option<u64>, &seyal_protocol::screen::Screen) -> crate::session::ScreenMatch + 'a
    {
        use crate::session::ScreenMatch;
        move |generation, epoch, screen| {
            let Some(proof) = self.composer else {
                return if generation == self.screen_generation {
                    ScreenMatch::Current
                } else {
                    ScreenMatch::Stale
                };
            };
            if profile.active_marker.identity() != proof.manifest
                || epoch != Some(proof.screen_epoch)
            {
                return ScreenMatch::Stale;
            }
            if generation == self.screen_generation
                || profile
                    .active
                    .detect_live(kind, screen)
                    .composer
                    .is_some_and(|block| block.fingerprint == proof.fingerprint)
            {
                ScreenMatch::Current
            } else {
                ScreenMatch::ComposerChanged
            }
        }
    }

    pub(crate) fn matches_screen(
        self,
        runtime: &Runtime,
        session: &crate::session::Session,
        kind: &str,
        exited: bool,
    ) -> bool {
        if self.composer.is_none() {
            return session.matches_screen(self.screen_generation, exited);
        }
        runtime.x_inner(|inner| {
            session.matches_screen_where(exited, self.screen_check(&inner.manifest, kind))
        })
    }
}

pub(super) struct AgentReports {
    pub(super) occupant: Instant,
    pub(super) session: String,
    pub(super) run_id: String,
    pub(super) kind: String,
    pub(super) discovered_pgid: Option<i32>,
    pub(super) generation: u64,
    pub(super) hint: Option<Report>,
    pub(super) correlated: Option<Report>,
    pub(super) approval_guard: Option<ApprovalGuard>,
    pub(super) awaiting_reported_idle: bool,
    pub(super) reported_work: Option<ReportedWork>,
    pub(super) turn: TurnRecord,
}

/// The report as far as the pane still bears it out, and whether it was set aside. A login shell
/// back at its prompt (from its own prompt marks) means the program that reported is gone; a
/// newer screen that shows work means a reported approval or question was answered.
pub(super) fn report_in_force(
    shell_back: bool,
    report: Option<Report>,
    observed: State,
    generation: u64,
    now: Instant,
) -> (Option<Report>, bool) {
    match report {
        Some(r) if shell_back || r.answered_on_screen(observed, generation, now) => (None, true),
        other => (other, false),
    }
}

pub(super) struct ApprovalAnswerEvidence {
    pub shell_back: bool,
    pub observed: State,
    pub submission_generation: u64,
    pub screen_generation: u64,
    pub output_at: Option<Instant>,
    pub screen: Option<u64>,
    pub changed_after_baseline: bool,
    pub confirmed_idle: bool,
    pub now: Instant,
}

pub(super) fn approval_terminal_matches_guard(
    guard: ApprovalGuard,
    generation: u64,
    report: Option<&Report>,
    now: Instant,
    lim: crate::agent::Limits,
) -> bool {
    generation == guard.generation
        && report.is_some_and(|report| {
            report.at > guard.at
                && report.is_fresh(now, lim)
                && matches!(report.state, State::Idle | State::Done | State::Failed)
        })
}

pub(super) fn explicit_approval_finished(
    guard: ApprovalGuard,
    report: Option<&Report>,
    foreground: Option<i32>,
    generation: u64,
    output_at: Option<Instant>,
    now: Instant,
    limits: crate::agent::Limits,
) -> bool {
    !guard.ambiguous
        && guard.answer.is_some_and(|answer| {
            foreground == Some(answer.foreground)
                && generation > answer.screen_generation
                && output_at.is_some_and(|at| at > answer.at)
                && report.is_some_and(|report| {
                    report.via == "pane"
                        && report.at > answer.at
                        && report.is_fresh(now, limits)
                        && matches!(report.state, State::Idle | State::Done | State::Failed)
                })
        })
}

pub(super) fn approval_answered_on_screen(
    guard: ApprovalGuard,
    evidence: ApprovalAnswerEvidence,
) -> bool {
    evidence.shell_back
        || ((evidence.observed == State::Working
            || (evidence.observed == State::Idle && evidence.confirmed_idle && guard.recognized))
            && evidence.submission_generation == guard.generation
            && evidence.screen_generation > guard.screen_gen
            && evidence.output_at.is_some_and(|at| at > guard.at)
            && evidence.changed_after_baseline
            && guard
                .screen
                .is_some_and(|before| evidence.screen.is_some_and(|after| after != before))
            && evidence.now.saturating_duration_since(guard.at) >= WAIT_GRACE)
}

/// How long observed work must last for its end to count as a finished turn.
const REAL_TURN: Duration = Duration::from_secs(3);

/// Whether a change from `before` to `now_state` is the end of a real turn: work that went
/// idle, after the agent reported it (a Stop hook) or after observed work lasting a few seconds.
/// News only: the agent's state is not changed by it.
pub(crate) fn turn_ended(
    before: State,
    now_state: State,
    source: Source,
    worked: Duration,
) -> bool {
    before == State::Working
        && now_state == State::Idle
        && (source == Source::Reported || worked >= REAL_TURN)
}

pub(super) fn report_identity(report: &Report) -> ReportIdentity {
    (report.at, report.seq, report.set_aside)
}

pub(super) fn live_screen_fingerprint(screen: &crate::engine::api::Screen) -> Option<u64> {
    (screen.scroll.offset == 0).then(|| crate::session::screen_fingerprint(&screen_text(screen)))
}

pub(super) fn session_exit_failure(
    session: &crate::session::Session,
    last: State,
) -> Option<crate::agent::Wait> {
    let (code, signal) = session.exit_info()?;
    exit_failure(Some(code), signal.as_deref(), last)
}

pub(super) fn capture_report_screen(
    session: Option<&crate::session::Session>,
    state: State,
    capture_approval: bool,
) -> (u64, Option<ReportedWork>, Option<u64>) {
    let Some(session) = session else {
        return (
            0,
            (state == State::Working).then(|| ReportedWork::new(Instant::now(), None)),
            None,
        );
    };
    if state != State::Working {
        let snap = session.snapshot();
        return (
            snap.generation,
            None,
            capture_approval
                .then(|| live_screen_fingerprint(&snap.screen))
                .flatten(),
        );
    }
    let (generation, at, screen) = session.begin_work_screen();
    let fingerprint = capture_approval
        .then(|| screen.as_deref().and_then(live_screen_fingerprint))
        .flatten();
    let work = match screen {
        Some(screen) => ReportedWork::new(at, live_screen_fingerprint(&screen)),
        None => ReportedWork::after_pending_output(at),
    };
    (generation, Some(work), fingerprint)
}

impl Runtime {
    /// Reserve a stamped completion against the screen publication captured at
    /// report intake. The caller holds the agent lock so a newer report cannot
    /// replace the submission before this decision is recorded.
    pub(crate) fn reserve_report_completion(
        &self,
        agent: &mut Agent,
        session: &crate::session::Session,
        snap: &crate::session::Snapshot,
    ) -> Option<Value> {
        // An approval safety fact remains active even when a later or expired completion report
        // would otherwise make this submission look settled.
        if agent.approval_guard.is_some() {
            return None;
        }
        let report = agent.submission_report.as_ref()?;
        if agent.completion_emitted
            || !matches!(report.state, State::Idle | State::Done | State::Failed)
        {
            return None;
        }
        let live = snap.screen.scroll.offset == 0;
        let observed = if live {
            self.observe_agent_live_screen(&agent.kind, &snap.screen).0
        } else {
            State::Unknown
        };
        let limits = self.report_limits();
        let (mut state, mut source) = lifecycle(
            Some(report),
            agent.report.as_ref(),
            (observed, live),
            snap.exited,
            true,
            agent.awaiting_reported_idle,
            limits,
        );
        let failed_exit = if snap.exited {
            session_exit_failure(session, report.state)
        } else {
            None
        };
        if failed_exit.is_some() {
            (state, source) = (State::Failed, Source::Observed);
        }
        if !matches!(state, State::Idle | State::Done | State::Failed) {
            return None;
        }
        let wait = failed_exit
            .or_else(|| wait_for(Some(report), state, source, Instant::now(), limits, None))
            .map(|wait| wait.to_json(0));
        agent.completion_emitted = true;
        self.project_run_state(agent, state, source, true, true);
        Some(json!({
            "agent": agent.name, "session": agent.session, "run_id": agent.run.id, "state": state, "wait": wait,
            "turn_finished": true,
            "submission": {"session": agent.session, "generation": agent.submission_generation},
        }))
    }
}

impl Runtime {
    pub(crate) fn agent_json_for_list(&self, name: &str, expected: Option<&str>) -> CallResult {
        self.agent_json_for_list_with_current_dir(name, expected)
            .map(|(view, _)| view)
    }

    pub(crate) fn agent_json_for_list_with_current_dir(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(Value, Option<String>), crate::proto::ErrorBody> {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        let current_dir = self.observe_agent_dir(name, &sid);
        if self.is_acp(name) {
            return self
                .structured_view_for_list(name, Some(&sid))
                .map(|view| (view, current_dir));
        }
        let result = self.retry_agent_sample(name, Some(&sid), |sid| {
            self.agent_json_with_evidence_projection(name, false, Some(sid), false)
                .map(|(view, _)| view)
        });
        let view = match result {
            Err(ref e) if crate::agents::transient_state_error(e) => {
                self.pending_agent_view(name, &sid, false, e.code == "foreground_changed", false)?
            }
            result => result?,
        };
        Ok((view, current_dir))
    }

    pub(crate) fn agent_json(
        &self,
        name: &str,
        with_text: bool,
        expected: Option<&str>,
    ) -> CallResult {
        self.agent_json_with_current_dir(name, with_text, expected)
            .map(|(view, _)| view)
    }

    pub(crate) fn agent_json_with_current_dir(
        &self,
        name: &str,
        with_text: bool,
        expected: Option<&str>,
    ) -> Result<(Value, Option<String>), crate::proto::ErrorBody> {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        let current_dir = self.observe_agent_dir(name, &sid);
        if self.is_acp(name) {
            return self
                .structured_view(name, Some(&sid), with_text)
                .map(|view| (view, current_dir));
        }
        let view = match self.retry_agent_sample(name, Some(&sid), |sid| {
            self.agent_json_with_evidence(name, with_text, Some(sid))
                .map(|(view, _)| view)
        }) {
            Err(ref e) if crate::agents::transient_state_error(e) => {
                self.pending_agent_view(name, &sid, with_text, e.code == "foreground_changed", true)
            }
            result => result,
        }?;
        Ok((view, current_dir))
    }

    pub(crate) fn agent_view_identity(&self, ag: &Agent) -> Value {
        self.agent_view_identity_projection(ag, true)
    }

    pub(crate) fn agent_view_identity_for_list(&self, ag: &Agent) -> Value {
        self.agent_view_identity_projection(ag, false)
    }

    fn agent_view_identity_projection(&self, ag: &Agent, include_places: bool) -> Value {
        let mut view = json!({"agent": ag.name, "kind": ag.kind, "run_id": ag.run.id,
            "root_run_id": ag.run.root, "parent_run_id": ag.run.parent, "driver": "pty", "session": ag.session, "pane": ag.pane,
            "parent": ag.parent, "role": ag.role, "lifetime": ag.lifetime,
            "state_secs": ag.state_since.elapsed().as_secs(), "age_secs": ag.created.elapsed().as_secs(),
            "provider_session": ag.provider_session, "observed_provider_session": ag.observed_provider_session, "reported_message": ag.report.as_ref().map(|r| &r.message)});
        if let Some(diagnostics) = self
            .x_per_of(&ag.name, &ag.session, |per| {
                per.slots
                    .get::<crate::pane_env::IgnoredHookReports>()?
                    .diagnostics()
            })
            .flatten()
        {
            view["diagnostics"] = diagnostics;
        }
        if crate::access::acts_for_person(&crate::access::current())
            && self.pack_state("teamwork") == crate::packs::PackState::On
            && let Some(task) = self
                .packs
                .agent_facts(self, &ag.name, &ag.session, None)
                .current_task
            && task.run_id == ag.run.id
            && task
                .submission_generation
                .is_none_or(|g| g == ag.submission_generation)
        {
            view["current_task"] = json!(task);
        }
        if include_places
            && let (Some(view), Value::Object(places)) = (
                view.as_object_mut(),
                self.agent_places(&ag.name, &ag.session),
            )
        {
            view.extend(places);
        }
        view
    }

    fn pending_agent_view(
        &self,
        name: &str,
        sid: &str,
        with_text: bool,
        foreground_was_changed: bool,
        include_places: bool,
    ) -> crate::runtime::CallResult {
        let snap = self.get(sid)?.snapshot();
        let foreground = self.get(sid)?.pids().1;
        let agents = self.agents.locked();
        let agent = agents
            .get(name)
            .ok_or_else(|| crate::runtime::err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &agent.session, Some(sid))?;
        let mut view = if include_places {
            self.agent_view_identity(agent)
        } else {
            self.agent_view_identity_for_list(agent)
        };
        view["state"] = json!(State::Unknown);
        view["source"] = json!(Source::Observed);
        view["lifecycle_state"] = json!(State::Unknown);
        view["lifecycle_source"] = json!(Source::Observed);
        view["submission_settled"] = json!(false);
        view["sample_pending"] = json!(true);
        view["process"] = json!({"exited": snap.exited});
        let foreground_changed = foreground_was_changed
            || agent
                .discovered_pgid
                .is_some_and(|pgid| foreground != Some(pgid));
        view["approval_pending"] = json!(agent.approval_guard.is_some());
        view["submission"] =
            json!(
                (agent.submission_generation != 0).then(|| crate::agent::Submission {
                    session: sid.to_owned(),
                    generation: agent.submission_generation,
                })
            );
        if with_text && foreground_changed {
            view["text"] = json!("");
            view["text_withheld"] = json!("foreground_changed");
        } else if with_text {
            view["text"] = json!(screen_text(&snap.screen));
        }
        Ok(view)
    }
}
