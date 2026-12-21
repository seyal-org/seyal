//! Helpers for agent state sampling and stamped completion.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ReportIdentity;
use crate::{
    agent::{Agent, Report, ReportedWork, Source, State, exit_failure, lifecycle, wait_for},
    runtime::{Runtime, screen_text},
    sync::LockExt,
};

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
) -> (u64, Option<ReportedWork>) {
    let Some(session) = session else {
        return (
            0,
            (state == State::Working).then(|| ReportedWork::new(Instant::now(), None)),
        );
    };
    if state != State::Working {
        return (session.generation(), None);
    }
    let (generation, at, screen) = session.begin_work_screen();
    let work = match screen {
        Some(screen) => ReportedWork::new(at, live_screen_fingerprint(&screen)),
        None => ReportedWork::after_pending_output(at),
    };
    (generation, Some(work))
}

/// The screen a prompt was typed into: its text, and whether it was the live view.
pub(super) struct PreSubmit {
    pub(super) text: String,
    pub(super) live: bool,
}

impl PreSubmit {
    pub(super) fn of(snap: &crate::session::Snapshot) -> Self {
        Self {
            text: screen_text(&snap.screen),
            live: snap.screen.scroll.offset == 0,
        }
    }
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
        let report = agent.submission_report.as_ref()?;
        if agent.completion_emitted
            || !matches!(report.state, State::Idle | State::Done | State::Failed)
        {
            return None;
        }
        let live = snap.screen.scroll.offset == 0;
        let observed = if live {
            self.observe_agent_screen(&agent.kind, &screen_text(&snap.screen))
                .0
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
            .or_else(|| wait_for(Some(report), state, source, Instant::now(), limits))
            .map(|wait| wait.to_json(0));
        agent.completion_emitted = true;
        Some(json!({
            "agent": agent.name, "session": agent.session, "state": state, "wait": wait,
            "turn_finished": true,
            "submission": {"session": agent.session, "generation": agent.submission_generation},
        }))
    }

    /// Record fresh work the prompt waiter sampled for the current barrier. Returns the
    /// barrier now in force and whether the submission has shown activity.
    pub(super) fn retain_seen_work(
        &self,
        name: &str,
        submission: &crate::agent::Submission,
        work: ReportedWork,
        output_at: Instant,
    ) -> (Option<ReportedWork>, bool) {
        let mut agents = self.agents.locked();
        let Some(agent) = agents
            .get_mut(name)
            .filter(|agent| agent.matches_submission(submission))
        else {
            // The next loop pass sees the new generation and ends the wait.
            return (Some(work), false);
        };
        agent.note_fresh_work(work, output_at);
        (agent.reported_work, agent.turn_record.activity())
    }
}
