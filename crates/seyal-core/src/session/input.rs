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
        let admitted = match self.input_gate.try_lock() {
            Ok(admitted) => admitted,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(crate::runtime::err("busy", "terminal input is busy"));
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
