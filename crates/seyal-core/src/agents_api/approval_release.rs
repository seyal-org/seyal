//! Release evidence for approval dialogs answered in their own pane.
use super::*;
use crate::agent::ApprovalGuard;

use seyal_protocol::screen::Screen;

pub(super) struct ApprovalScreen<'a> {
    pub screen: &'a Screen,
    pub generation: u64,
    pub output_at: Option<Instant>,
    pub observed: State,
}

pub(super) fn cancellation_sample(
    runtime: &Runtime,
    kind: &str,
    screen: &Screen,
    foreground: Option<i32>,
    beside_editor: bool,
) -> Option<(usize, i32, u16)> {
    let foreground = foreground?;
    runtime.x_inner(|inner| {
        let count = inner
            .manifest
            .active
            .approval_cancel_notices(kind, screen, beside_editor)?;
        Some((inner.manifest.active_marker.identity(), foreground, count))
    })
}

pub(super) fn native_approval_cancelled(
    runtime: &Runtime,
    kind: &str,
    foreground: Option<i32>,
    guard: ApprovalGuard,
    snap: &ApprovalScreen<'_>,
    generation: u64,
) -> bool {
    if guard.ambiguous
        || !guard.recognized
        || guard.generation != generation
        || snap.observed != State::Idle
        || snap.generation <= guard.screen_gen
        || snap.output_at.is_none_or(|at| at <= guard.at)
    {
        return false;
    }
    if let Some(answer) = guard.answer
        && (!answer.denied
            || foreground != Some(answer.foreground)
            || snap.generation <= answer.screen_generation
            || snap.output_at.is_none_or(|at| at <= answer.at))
    {
        return false;
    }
    guard
        .cancel_baseline
        .zip(cancellation_sample(
            runtime,
            kind,
            snap.screen,
            foreground,
            true,
        ))
        .is_some_and(
            |((before_marker, before_pgid, prior), (marker, pgid, count))| {
                before_marker == marker && before_pgid == pgid && count > prior
            },
        )
}

pub(super) fn pane_approval_finished(
    guard: ApprovalGuard,
    report: Option<&Report>,
    snap: &ApprovalScreen<'_>,
    generation: u64,
    now: Instant,
    limits: Limits,
    own_idle: bool,
) -> bool {
    guard.answer.is_none()
        && !guard.ambiguous
        && guard.generation == generation
        && snap.generation > guard.screen_gen
        && snap.output_at.is_some_and(|at| at > guard.at)
        && guard.screen.is_some_and(|before| {
            live_screen_fingerprint(snap.screen).is_some_and(|after| after != before)
        })
        && report.is_some_and(|report| {
            report.via == "pane"
                && match snap.observed {
                    State::Idle if guard.recognized => {
                        matches!(report.state, State::Idle | State::Done | State::Failed)
                    }
                    // A command can emit a permission hook without opening a dialog, then fail.
                    State::Idle => own_idle && matches!(report.state, State::Idle | State::Failed),
                    State::Failed => report.state == State::Failed,
                    _ => false,
                }
                && report.at > guard.at
                && report.screen_gen >= guard.screen_gen
                && report.is_fresh(now, limits)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_terminal_release_requires_current_unambiguous_evidence() {
        let now = Instant::now();
        let at = now - Duration::from_secs(1);
        let guard = ApprovalGuard {
            report_id: 1,
            at,
            screen_gen: 1,
            screen: Some(7),
            generation: 2,
            recognized: false,
            ambiguous: false,
            answer: None,
            cancel_baseline: None,
        };
        let report = Report {
            state: State::Idle,
            message: None,
            seq: 0,
            id: 2,
            at: now,
            wait: None,
            screen_gen: 2,
            set_aside: false,
            reply: None,
            via: "pane",
        };
        let screen = Screen::default();
        let mut scrolled = screen.clone();
        scrolled.scroll.offset = 1;
        let evaluate = |guard, report: &Report, screen, observed, own_idle| {
            pane_approval_finished(
                guard,
                Some(report),
                &ApprovalScreen {
                    screen,
                    observed,
                    generation: 2,
                    output_at: Some(now),
                },
                2,
                now,
                Limits {
                    ttl: Duration::from_secs(60),
                    wait_max: Duration::from_secs(60),
                },
                own_idle,
            )
        };

        assert!(evaluate(guard, &report, &screen, State::Idle, true));
        assert!(!evaluate(guard, &report, &screen, State::Idle, false));
        let recognized = ApprovalGuard {
            recognized: true,
            ..guard
        };
        assert!(!evaluate(
            recognized,
            &report,
            &screen,
            State::Blocked,
            true
        ));
        assert!(!evaluate(guard, &report, &screen, State::Unknown, true));
        assert!(!evaluate(guard, &report, &scrolled, State::Idle, true));
        assert!(!evaluate(
            ApprovalGuard {
                ambiguous: true,
                ..guard
            },
            &report,
            &screen,
            State::Idle,
            true
        ));
        for invalid in [
            Report {
                at,
                ..report.clone()
            },
            Report {
                screen_gen: 0,
                ..report.clone()
            },
            Report {
                via: "control",
                ..report.clone()
            },
        ] {
            assert!(!evaluate(guard, &invalid, &screen, State::Idle, true));
        }
        let failure = Report {
            state: State::Failed,
            ..report.clone()
        };
        assert!(!evaluate(
            recognized,
            &report,
            &screen,
            State::Failed,
            false
        ));
        assert!(evaluate(
            recognized,
            &failure,
            &screen,
            State::Failed,
            false
        ));
        assert!(evaluate(guard, &failure, &screen, State::Idle, true));
        assert!(!evaluate(guard, &failure, &screen, State::Idle, false));
    }
}
