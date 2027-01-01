//! Ordered PTY input that reports whether the writer admitted it.

use super::{Arc, ENGINE_REPLY_TIMEOUT, Msg, Session};
use crate::sync::LockExt;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The low bit says whether a draft is pending. The other bits version it so
/// the engine can clear an older key's draft without racing newer human input.
#[derive(Default)]
pub(super) struct PersonDraft(AtomicU64);

impl PersonDraft {
    pub(super) fn set(&self, pending: bool) {
        let _ = self.0.try_update(Relaxed, Relaxed, |state| {
            Some((state.wrapping_add(2) & !1) | u64::from(pending))
        });
    }

    pub(super) fn pending_revision(&self) -> Option<u64> {
        let state = self.0.load(Relaxed);
        (state & 1 != 0).then_some(state)
    }

    pub(super) fn clear_if_current(&self, revision: u64) {
        let _ = self
            .0
            .compare_exchange(revision, revision & !1, Relaxed, Relaxed);
    }
}

impl Session {
    /// Reports whether the ordered PTY writer queue accepted this input. The engine never
    /// blocks on the child, and a timed-out caller cancels a message the engine has yet to claim.
    pub(crate) fn try_write_text(
        &self,
        text: String,
        human: bool,
    ) -> Result<(), crate::proto::ErrorBody> {
        let mut human = human.then(|| self.human.locked());
        // Hold handoff admission until the engine replies. The barrier can only be queued
        // after the accepted input or a cancellation.
        // Wait for the gate as `send` does, so a person's letters are never refused because an
        // agent's text holds it for a moment. The holder only waits on the engine, at most
        // `ENGINE_REPLY_TIMEOUT`, so the wait is bounded and ends in `busy`, never a hang. The
        // person's own letters are already serialised by `human`, which keeps their order.
        let deadline = std::time::Instant::now() + ENGINE_REPLY_TIMEOUT;
        let mut spins = 0_u32;
        let admitted = loop {
            match self.input_gate.try_lock() {
                Ok(admitted) => break admitted,
                Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if std::time::Instant::now() >= deadline {
                        return Err(crate::runtime::err("busy", "terminal input is busy"));
                    }
                    spins += 1;
                    if spins < 64 {
                        std::thread::yield_now();
                    } else {
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                }
            }
        };
        if !*admitted {
            return Err(crate::runtime::err(
                "busy",
                "terminal input is paused for live handoff",
            ));
        }
        let unsent = !text.ends_with(['\r', '\n']);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.screen_reply_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let queued = self.ask_claimed(ENGINE_REPLY_TIMEOUT, Some(&cancel), |reply| {
            Msg::RawAdmitted(text.into_bytes(), reply, cancel.clone())
        })?;
        match queued {
            Some(Ok(())) => {
                if let Some(human) = human.as_mut() {
                    **human = Some(std::time::Instant::now());
                    self.person_draft.set(unsent);
                }
                Ok(())
            }
            Some(Err(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {
                Err(crate::runtime::err("busy", "terminal input queue is full"))
            }
            _ => Err(crate::runtime::err(
                "not_found",
                "terminal session has ended",
            )),
        }
    }
}

impl Session {
    /// Insert a workflow line without submission. Prompt evidence and the writable draft
    /// stay ordered with PTY admission so newer input cannot be overtaken by this line.
    pub(crate) fn try_type_workflow(&self, text: String) -> Result<(), crate::proto::ErrorBody> {
        use super::ShellPhase;
        use crate::runtime::err;
        use std::{
            io::ErrorKind,
            time::{Duration, Instant},
        };
        if text.is_empty()
            || text.chars().any(char::is_control)
            || text.len() > seyal_protocol::limits::INPUT_MESSAGE_BYTES
        {
            return Err(err(
                "invalid_params",
                "Type It needs a single line without control characters",
            ));
        }
        let mut human = self.human.locked();
        let admitted = self.input_gate.locked();
        if !*admitted || !self.is_login_shell() || self.person_unsent() {
            return Err(err(
                "unavailable",
                "wait for an empty shell prompt before using Type It",
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        // This existing engine barrier drains earlier keys or raw input without overtaking
        // their PTY writes. The input gate excludes later writes while the command is checked.
        let barrier = self.ask(
            deadline.saturating_duration_since(Instant::now()),
            Msg::HandoffBarrier,
        )?;
        if !matches!(barrier, Some(Ok(()))) || Instant::now() >= deadline {
            return Err(err("busy", "the terminal did not drain earlier input"));
        }
        let shared = self.shared.0.locked();
        if shared.exit.is_some()
            || shared.exited
            || !shared.screen_ready_for_input()
            || shared.screen.scroll.offset != 0
            || self.person_unsent()
            || !matches!(
                shared.shell_phase,
                ShellPhase::Prompt | ShellPhase::Completed(_)
            )
        {
            return Err(err(
                "unavailable",
                "wait for an empty shell prompt before using Type It",
            ));
        }
        let (child, foreground) = self.pids();
        if child.is_none() || foreground.and_then(|pid| u32::try_from(pid).ok()) != child {
            return Err(err(
                "unavailable",
                "the shell no longer owns the foreground",
            ));
        }
        let generation = shared.generation;
        let pty = Arc::clone(&self.pty);
        let publication = Arc::clone(&self.shared);
        drop(shared);
        let input = self.input_control.checked_line(
            text.into_bytes(),
            move || {
                let shared = publication.0.locked();
                shared.generation == generation
                    && shared.screen_ready_for_input()
                    && shared.exit.is_none()
                    && pty.locked().foreground() == foreground
            },
            deadline,
        );
        if !matches!(&input, Err(error) if matches!(error.kind(), ErrorKind::PermissionDenied | ErrorKind::TimedOut | ErrorKind::WouldBlock))
        {
            self.screen_reply_epoch.fetch_add(1, Relaxed);
            *human = Some(Instant::now());
            self.person_draft.set(true);
        }
        input.map_err(|error| match error.kind() {
            ErrorKind::PermissionDenied => err(
                "unavailable",
                "the shell changed before the writer inserted the command",
            ),
            ErrorKind::TimedOut | ErrorKind::WouldBlock => {
                err("busy", "the terminal could not admit the workflow command")
            }
            _ => err(
                "outcome_uncertain",
                "the terminal did not confirm that it inserted all of the command",
            ),
        })
    }
}
