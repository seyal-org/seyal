//! Bounds on what the window's event loop queue can hold (F10). The winit proxy queue itself is
//! unbounded, so producers never put more than one wake of each kind in it: a [`Gate`] is armed
//! when an event is sent and cleared by the handler that consumes it. A stalled UI thread then
//! leaves at most one `SessionOutput` and one `RuntimeEvents` in the queue; what happens meanwhile
//! is kept (and bounded) at the source: screens are pulled as the latest state, and runtime events
//! stay in the service's bounded history, where an overrun is reported as an explicit gap.

use std::{
    sync::{Condvar, Mutex},
    time::Duration,
};

use crate::lock::LockExt;

pub(crate) struct Gate {
    armed: Mutex<bool>,
    cleared: Condvar,
}

impl Gate {
    pub(crate) const fn new() -> Gate {
        Gate {
            armed: Mutex::new(false),
            cleared: Condvar::new(),
        }
    }

    /// True when the caller should send its event now (none is outstanding); false when one
    /// already waits in the queue, which will see the newest state anyway.
    pub(crate) fn arm(&self) -> bool {
        !std::mem::replace(&mut *self.armed.locked(), true)
    }

    /// The consumer has taken the outstanding event and is about to read current state.
    pub(crate) fn clear(&self) {
        *self.armed.locked() = false;
        self.cleared.notify_all();
    }

    /// Waits up to `timeout` for the outstanding event to be consumed; true when none is.
    pub(crate) fn wait_clear(&self, timeout: Duration) -> bool {
        let guard = self.armed.locked();
        let (guard, _) = self
            .cleared
            .wait_timeout_while(guard, timeout, |armed| *armed)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !*guard
    }
}

/// Screen-change wakes (`UserEvent::SessionOutput`): at most one queued.
pub(crate) static SESSION_OUTPUT: Gate = Gate::new();
/// Runtime event batches (`UserEvent::RuntimeEvents`): at most one queued.
pub(crate) static RUNTIME_EVENTS: Gate = Gate::new();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_event_outstanding_until_consumed() {
        let g = Gate::new();
        assert!(g.arm(), "first send goes out");
        assert!(!g.arm(), "a second is coalesced into the queued one");
        assert!(!g.arm());
        assert!(!g.wait_clear(Duration::from_millis(1)), "still outstanding");
        g.clear();
        assert!(g.wait_clear(Duration::from_millis(1)));
        assert!(g.arm(), "after consumption the next one goes out");
    }

    #[test]
    fn a_waiter_is_released_by_the_consumer() {
        static G: Gate = Gate::new();
        assert!(G.arm());
        let t = std::thread::spawn(|| G.wait_clear(Duration::from_secs(30)));
        G.clear();
        assert!(t.join().unwrap());
    }

    #[test]
    fn a_flood_of_wakes_queues_exactly_one() {
        let g = Gate::new();
        let sent = (0..10_000).filter(|_| g.arm()).count();
        assert_eq!(sent, 1);
    }
}
