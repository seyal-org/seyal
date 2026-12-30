//! Release evidence for approval dialogs that end with a native cancellation or background Stop.
use super::*;
use crate::agent::ApprovalGuard;

use crate::session::{Session, Snapshot};

pub(super) fn cancellation_sample(
    runtime: &Runtime,
    kind: &str,
    snap: &Snapshot,
    foreground: Option<i32>,
    beside_editor: bool,
) -> Option<(usize, i32, u16)> {
    let foreground = foreground?;
    runtime.x_inner(|inner| {
        let count =
            inner
                .manifest
                .active
                .approval_cancel_notices(kind, &snap.screen, beside_editor)?;
        Some((inner.manifest.active_marker.identity(), foreground, count))
    })
}

pub(super) fn native_approval_cancelled(
    runtime: &Runtime,
    kind: &str,
    session: &Session,
    guard: ApprovalGuard,
    snap: &Snapshot,
    generation: u64,
    observed: State,
) -> bool {
    if guard.ambiguous
        || !guard.recognized
        || guard.generation != generation
        || snap.output_ended
        || observed != State::Idle
        || snap.generation <= guard.screen_gen
        || snap.output_at.is_none_or(|at| at <= guard.at)
    {
        return false;
    }
    let foreground = session.pids().1;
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
        .zip(cancellation_sample(runtime, kind, snap, foreground, true))
        .is_some_and(
            |((before_marker, before_pgid, prior), (marker, pgid, count))| {
                before_marker == marker && before_pgid == pgid && count > prior
            },
        )
}

pub(super) fn approval_background_finished(
    guard: ApprovalGuard,
    report: Option<&Report>,
    generation: u64,
    now: Instant,
    limits: Limits,
) -> bool {
    !guard.ambiguous
        && guard.generation == generation
        && report.is_some_and(|report| {
            report.via == "pane"
                && report.state == State::Idle
                && report.at > guard.at
                && report.screen_gen >= guard.screen_gen
                && report.is_fresh(now, limits)
                && report
                    .wait
                    .as_ref()
                    .is_some_and(|wait| wait.kind == crate::agent::WaitKind::Background)
        })
}
