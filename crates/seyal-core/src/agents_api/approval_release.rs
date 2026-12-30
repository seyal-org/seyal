//! Release evidence for approval dialogs answered in their own pane.
use super::*;
use crate::agent::ApprovalGuard;

use seyal_protocol::screen::Screen;

pub(super) struct ApprovalScreen<'a> {
    pub screen: &'a Screen,
    pub generation: u64,
    pub output_at: Option<Instant>,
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
    observed: State,
) -> bool {
    if guard.ambiguous
        || !guard.recognized
        || guard.generation != generation
        || observed != State::Idle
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
    native_background: bool,
) -> bool {
    guard.answer.is_none()
        && !guard.ambiguous
        // Some providers emit PermissionRequest even when their own policy allows
        // a background command without ever painting an interactive approval.
        && (guard.recognized || native_background)
        && guard.generation == generation
        && snap.generation > guard.screen_gen
        && snap.output_at.is_some_and(|at| at > guard.at)
        && guard.screen.is_some_and(|before| {
            live_screen_fingerprint(snap.screen).is_some_and(|after| after != before)
        })
        && report.is_some_and(|report| {
            report.via == "pane"
                && matches!(report.state, State::Idle | State::Done | State::Failed)
                && report.at > guard.at
                && report.screen_gen >= guard.screen_gen
                && report.is_fresh(now, limits)
        })
}
