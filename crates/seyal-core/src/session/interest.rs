//! Whether anyone is looking at a session. The engine thread rebuilds the screen at most every
//! `WATCHED_GAP` while output keeps arriving; a session nobody has read for `WATCH_WINDOW` (and
//! nobody waits on) rebuilds it every `UNWATCHED_GAP` instead. A read marks the session watched
//! at once and wakes the engine thread, so the next frame is on the fast cadence.
//!
//! Reads by the supervisor's own passes (`internal`) do not count: a session no client reads
//! must not stay fast because the runtime itself looks at it every few hundred milliseconds.

use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Minimum gap between screen publications of a watched session while output keeps arriving.
pub(super) const WATCHED_GAP: Duration = Duration::from_millis(8);
/// The same for a session nobody is reading.
pub(super) const UNWATCHED_GAP: Duration = Duration::from_millis(100);
/// How long after its last read a session counts as watched.
const WATCH_WINDOW: Duration = Duration::from_secs(2);

thread_local! {
    static INTERNAL: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` as the runtime's own work: its reads of sessions are not a client watching.
pub(crate) fn internal<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            INTERNAL.with(|i| i.set(self.0));
        }
    }
    let _restore = Restore(INTERNAL.with(|i| i.replace(true)));
    f()
}

#[path = "command_results.rs"]
mod command_results;

pub(super) struct Interest {
    pub(super) commands: command_results::Commands,
    start: Instant,
    /// Milliseconds after `start` of the last read, plus one (0: never read).
    last: AtomicU64,
    waiters: AtomicUsize,
    window: Duration,
}

/// Counts one waiter while alive.
pub(super) struct Waiting<'a>(Option<&'a Interest>);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(i) = self.0 {
            i.waiters.fetch_sub(1, Relaxed);
        }
    }
}

impl Interest {
    /// A new session counts as watched, so its first output is not delayed.
    pub(super) fn new() -> Interest {
        let i = Interest {
            commands: Default::default(),
            start: Instant::now(),
            last: AtomicU64::new(0),
            waiters: AtomicUsize::new(0),
            window: WATCH_WINDOW,
        };
        i.last.store(1, Relaxed);
        i
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64 + 1
    }

    pub(super) fn watched(&self) -> bool {
        self.waiters.load(Relaxed) > 0
            || self.now_ms().saturating_sub(self.last.load(Relaxed))
                < self.window.as_millis() as u64
    }

    /// Records a read. True when the session was not watched before it (the engine thread
    /// should be woken to leave the slow cadence).
    pub(super) fn touch(&self) -> bool {
        if INTERNAL.with(Cell::get) {
            return false;
        }
        let was = self.watched();
        self.last.store(self.now_ms(), Relaxed);
        !was
    }

    /// Marks the caller as waiting for the screen until the guard drops.
    pub(super) fn waiting(&self) -> Waiting<'_> {
        if INTERNAL.with(Cell::get) {
            return Waiting(None);
        }
        self.waiters.fetch_add(1, Relaxed);
        Waiting(Some(self))
    }

    pub(super) fn gap(&self) -> Duration {
        if self.watched() {
            WATCHED_GAP
        } else {
            UNWATCHED_GAP
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_is_watched_a_read_marks_it_and_the_runtime_s_own_reads_do_not() {
        let i = Interest::new();
        assert!(i.watched());
        assert_eq!(i.gap(), WATCHED_GAP);
        // Pretend the last read was long ago.
        i.last.store(1, Relaxed);
        let long = i.window.as_millis() as u64 + 50;
        let aged = Interest {
            commands: Default::default(),
            start: Instant::now() - Duration::from_millis(long),
            last: AtomicU64::new(1),
            waiters: AtomicUsize::new(0),
            window: WATCH_WINDOW,
        };
        assert!(!aged.watched());
        assert_eq!(aged.gap(), UNWATCHED_GAP);
        assert!(
            !internal(|| aged.touch()),
            "an internal read is not a watcher"
        );
        assert!(!aged.watched());
        {
            let _w = internal(|| aged.waiting());
            assert!(!aged.watched(), "an internal wait is not a watcher");
        }
        {
            let _w = aged.waiting();
            assert!(aged.watched(), "a waiter watches");
        }
        assert!(!aged.watched());
        assert!(aged.touch(), "the first read after idle reports the change");
        assert!(aged.watched());
        assert!(!aged.touch(), "later reads need no wake");
    }
}
