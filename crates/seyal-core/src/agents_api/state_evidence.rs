//! Pure helpers for agent state sampling.

use std::time::{Duration, Instant};

use super::ReportIdentity;
use crate::{
    agent::{ReportedWork, Source, State, Report, exit_failure},
    runtime::screen_text,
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
