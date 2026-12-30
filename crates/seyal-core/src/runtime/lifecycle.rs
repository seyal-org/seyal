//! Runtime lifecycle: admission, owned background threads and the ordered, repeatable shutdown.
//!
//! One `Lifecycle` per `Runtime`. It owns three things and nothing else:
//! - the admission gate: every entry (`Runtime::call`, a pool task, a plugin hook) holds an
//!   [`Admission`] while it runs, so shutdown can stop new work and wait (bounded) for old work;
//! - the background threads of the runtime (supervisor, watchers, drivers): started through
//!   [`Lifecycle::spawn`], woken from their sleeps by shutdown, joined within the bound;
//! - the one [`ShutdownReport`] of the first shutdown, returned again to later callers.
//!
//! Shutdown order (see `docs/runtime.md`): stop admission, wake waiters and cancel queued pool
//! work, let in-flight work finish (first half of the bound), flush durable state, close jobs and
//! PTYs, wait for what is left (second half), join threads, report. Domain state stays with its
//! owner: this module never reads a domain's data, it only asks the owner to stop.
//!
//! Lock rule: `signal` and `threads` are leaves (nothing else is locked, no callback runs, while
//! one is held). `report` is the opposite: the outermost lock, taken only by `run_shutdown`, which
//! holds it across every step (so a second shutdown waits for the first and gets its report) and
//! so takes every other runtime lock under it. Nothing else ever takes `report`, and shutdown must
//! not be called while holding a runtime lock.

use std::{
    cell::RefCell,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crate::{proto::ErrorBody, runtime::err, sync::LockExt};

/// How long a shutdown may take, in total, unless the caller says otherwise.
pub const SHUTDOWN_BOUND: Duration = Duration::from_secs(5);

const RUNNING: u8 = 0;
const DRAINING: u8 = 1;
const CLOSED: u8 = 2;
const HANDOFF: u8 = 3;
const HANDED_OFF: u8 = 4;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// The lifecycle of the runtime whose work this thread is doing (set by [`Admission::enter`]).
    static AMBIENT: RefCell<Option<(Arc<Lifecycle>, bool)>> = const { RefCell::new(None) };
}

/// What one shutdown did. Returned again, unchanged, by later calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Queued pool tasks dropped before they started.
    pub tasks_cancelled: usize,
    /// Running jobs sent a stop.
    pub jobs_stopped: usize,
    /// Terminal sessions (PTY children) closed.
    pub sessions_closed: usize,
    /// Calls, tasks or hooks still running when the bound ran out (they cannot be stopped).
    pub abandoned_ops: usize,
    /// Background threads that had not ended when the bound ran out.
    pub abandoned_threads: usize,
    /// Wall time of the shutdown.
    pub elapsed_ms: u64,
}

pub(crate) struct Lifecycle {
    id: u64,
    phase: AtomicU8,
    in_flight: AtomicUsize,
    /// Leaf lock for sleeps and drain waits; the data is the notification epoch.
    signal: Mutex<()>,
    cv: Condvar,
    threads: Mutex<Vec<(String, JoinHandle<()>)>>,
    /// Set (under `threads`) when the join loop found nothing left: a helper started after that
    /// is detached instead of pushed where nobody would join it.
    sealed: AtomicBool,
    /// Serialises shutdowns; holds the report once one has finished.
    report: Mutex<Option<ShutdownReport>>,
}

impl Lifecycle {
    pub(crate) fn new() -> Arc<Lifecycle> {
        Arc::new(Lifecycle {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            phase: AtomicU8::new(RUNNING),
            in_flight: AtomicUsize::new(0),
            signal: Mutex::new(()),
            cv: Condvar::new(),
            threads: Mutex::new(Vec::new()),
            sealed: AtomicBool::new(false),
            report: Mutex::new(None),
        })
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// True once shutdown has begun: no new work is admitted and waiters should return.
    pub(crate) fn stopping(&self) -> bool {
        matches!(self.phase.load(Ordering::SeqCst), DRAINING | CLOSED)
    }

    /// Counts one unit of work in. Fails with `shutting_down` once shutdown has begun.
    pub(crate) fn admit(self: &Arc<Self>) -> Result<Admission, ErrorBody> {
        // Increment first, then look at the phase: shutdown sets the phase, then reads the count,
        // so one of the two sides always sees the other.
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let phase = self.phase.load(Ordering::SeqCst);
        if phase != RUNNING {
            self.leave();
            return Err(if phase == HANDOFF || phase == HANDED_OFF {
                err("busy", "live handoff is in progress; retry this request")
            } else {
                err(
                    "shutting_down",
                    "the runtime is shutting down; no new work is admitted",
                )
            });
        }
        Ok(Admission { life: self.clone() })
    }

    /// Pauses fresh request admissions for the top-level handoff call and drains every other
    /// admitted unit. The ambient call itself is the one remaining admission. Nested handoff
    /// calls fail because only the first one can claim the lifecycle phase.
    pub(crate) fn pause_for_handoff(
        self: &Arc<Self>,
        deadline: Instant,
    ) -> Result<HandoffPause, ErrorBody> {
        if !inside(self) {
            return Err(err(
                "unsupported",
                "live handoff must run as an admitted runtime call",
            ));
        }
        self.phase
            .compare_exchange(RUNNING, HANDOFF, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|phase| {
                if phase == HANDOFF || phase == HANDED_OFF {
                    err("busy", "another live handoff is already in progress")
                } else {
                    err("shutting_down", "the runtime is shutting down")
                }
            })?;
        let mut g = self.signal.locked();
        loop {
            if self.in_flight.load(Ordering::SeqCst) == 1 {
                return Ok(HandoffPause {
                    life: self.clone(),
                    keep_paused: false,
                });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.phase.store(RUNNING, Ordering::SeqCst);
                self.cv.notify_all();
                return Err(err("busy", "runtime work did not drain for live handoff"));
            }
            g = self
                .cv
                .wait_timeout(g, left.min(Duration::from_millis(20)))
                .unwrap_or_else(crate::sync::recover)
                .0;
        }
    }

    fn leave(&self) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if self.stopping() || self.phase.load(Ordering::SeqCst) == HANDOFF {
            let _g = self.signal.locked();
            self.cv.notify_all();
        }
    }

    /// Sleeps `d`, or less when shutdown begins. True while the caller should keep running.
    pub(crate) fn sleep(&self, d: Duration) -> bool {
        let g = self.signal.locked();
        let _ = self
            .cv
            .wait_timeout_while(g, d, |_| !self.stopping())
            .unwrap_or_else(crate::sync::recover);
        !self.stopping()
    }

    /// Starts a background thread owned by this lifecycle. `f` must return soon after
    /// [`Lifecycle::stopping`] turns true (use [`Lifecycle::sleep`] for its waits).
    pub(crate) fn spawn(
        self: &Arc<Self>,
        name: &str,
        f: impl FnOnce(Arc<Lifecycle>) + Send + 'static,
    ) {
        let _ = self.try_spawn(name, f);
    }

    /// [`Lifecycle::spawn`] for a caller that needs to know whether the thread started: false
    /// once shutdown has begun or when the system refuses another thread.
    pub(crate) fn try_spawn(
        self: &Arc<Self>,
        name: &str,
        f: impl FnOnce(Arc<Lifecycle>) + Send + 'static,
    ) -> bool {
        // The check and the registration are one step under the list's lock, and `join_threads`
        // takes the list only after shutdown has begun: a thread is either joined or never started.
        let mut threads = self.threads.locked();
        if self.stopping() {
            return false;
        }
        // Finished owned threads (a pump that ran out of work, a delivered handover) need no
        // join; dropping their handles keeps the list bounded however many are started.
        threads.retain(|(_, h)| !h.is_finished());
        let me = self.clone();
        match std::thread::Builder::new()
            .name(name.into())
            .spawn(move || f(me))
        {
            Ok(handle) => {
                threads.push((name.into(), handle));
                true
            }
            Err(_) => false,
        }
    }

    /// How many thread handles are kept (a test of the list's bound).
    #[cfg(test)]
    pub(crate) fn threads_kept(&self) -> usize {
        self.threads.locked().len()
    }

    /// Waits until no admitted work is left or `deadline` passes. True when it drained.
    fn drain(&self, deadline: Instant) -> bool {
        let mut g = self.signal.locked();
        loop {
            if self.in_flight.load(Ordering::SeqCst) == 0 {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            g = self
                .cv
                .wait_timeout(g, left.min(Duration::from_millis(20)))
                .unwrap_or_else(crate::sync::recover)
                .0;
        }
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// Joins the owned threads until `deadline`; returns how many were still running.
    fn join_threads(&self, deadline: Instant) -> usize {
        let mut pending = Vec::new();
        loop {
            // Helpers started while the joins run (a reader starting its own helper) are taken
            // up on every pass.
            pending.extend(std::mem::take(&mut *self.threads.locked()));
            let (done, rest): (Vec<_>, Vec<_>) =
                pending.into_iter().partition(|(_, h)| h.is_finished());
            for (_, h) in done {
                let _ = h.join();
            }
            pending = rest;
            if pending.is_empty() {
                // A helper may have been started by a thread that has just ended: look once more,
                // and seal the list under its lock so that nothing is pushed after the last look.
                let list = self.threads.locked();
                if list.is_empty() {
                    self.sealed.store(true, Ordering::SeqCst);
                    return 0;
                }
                continue;
            }
            if Instant::now() >= deadline {
                // Detached: they hold no admission and stop at their next wake.
                let _list = self.threads.locked();
                self.sealed.store(true, Ordering::SeqCst);
                return pending.len();
            }
            let g = self.signal.locked();
            let _ = self
                .cv
                .wait_timeout(g, Duration::from_millis(5))
                .unwrap_or_else(crate::sync::recover);
        }
    }

    /// Runs `steps` once for the first caller; later callers wait for it and get its report.
    pub(crate) fn run_shutdown(
        self: &Arc<Self>,
        bound: Duration,
        steps: impl FnOnce(&Arc<Lifecycle>, &Budget) -> ShutdownReport,
    ) -> ShutdownReport {
        let mut slot = self.report.locked();
        if let Some(done) = &*slot {
            return done.clone();
        }
        // Handoff and shutdown own the runtime exclusively. A stop requested during handoff
        // waits: rollback reopens the runtime and lets it proceed, while a committed handoff
        // exits the old process without closing sessions now owned by its successor.
        loop {
            match self.phase.load(Ordering::SeqCst) {
                RUNNING => {
                    if self
                        .phase
                        .compare_exchange(RUNNING, DRAINING, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                    {
                        break;
                    }
                }
                DRAINING | CLOSED => {
                    if let Some(done) = &*slot {
                        return done.clone();
                    }
                    std::thread::yield_now();
                }
                HANDOFF | HANDED_OFF => {
                    let mut g = self.signal.locked();
                    while matches!(self.phase.load(Ordering::SeqCst), HANDOFF | HANDED_OFF) {
                        g = self.cv.wait(g).unwrap_or_else(crate::sync::recover);
                    }
                }
                _ => unreachable!("unknown lifecycle phase"),
            }
        }
        let start = Instant::now();
        {
            let _g = self.signal.locked();
            self.cv.notify_all();
        }
        let budget = Budget { start, bound };
        let mut report = steps(self, &budget);
        report.elapsed_ms = start.elapsed().as_millis() as u64;
        self.phase.store(CLOSED, Ordering::SeqCst);
        *slot = Some(report.clone());
        report
    }

    pub(crate) fn drain_until(&self, deadline: Instant) -> bool {
        self.drain(deadline)
    }

    pub(crate) fn join_until(&self, deadline: Instant) -> usize {
        self.join_threads(deadline)
    }
}

/// How much of the shutdown bound each stage may use.
pub(crate) struct Budget {
    start: Instant,
    bound: Duration,
}

impl Budget {
    /// The point `fraction` (0..=1) of the way through the bound.
    pub(crate) fn at(&self, fraction: f64) -> Instant {
        self.start + self.bound.mul_f64(fraction.clamp(0.0, 1.0))
    }
}

/// One unit of admitted work. Dropping it counts the work out. It may move between threads;
/// call [`Admission::enter`] on the thread that does the work.
#[must_use]
pub(crate) struct Admission {
    life: Arc<Lifecycle>,
}

impl Admission {
    /// Makes this thread's blocking loops see the shutdown (see [`cancelled`]).
    pub(crate) fn enter(&self) -> Scope {
        let prev = AMBIENT.with(|a| a.borrow_mut().replace((self.life.clone(), false)));
        Scope { prev }
    }

    /// Like [`Admission::enter`] for a pool task that has started. Such work is committed: the
    /// work it hands on (a nested pool task) is counted in even after shutdown began and is not
    /// dropped from the queue, so a unit that started finishes as a whole.
    pub(crate) fn enter_committed(&self) -> Scope {
        let prev = AMBIENT.with(|a| a.borrow_mut().replace((self.life.clone(), true)));
        Scope { prev }
    }

    /// The lifecycle id, to tag work that shutdown must find (pool tasks).
    pub(crate) fn owner(&self) -> u64 {
        self.life.id
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        self.life.leave();
    }
}

/// Reopens request admission on rollback; successful takeover keeps the old service paused until
/// it exits. Callers arrange state-lock rollback before this value is dropped.
pub(crate) struct HandoffPause {
    life: Arc<Lifecycle>,
    keep_paused: bool,
}

impl HandoffPause {
    pub(crate) fn commit(&mut self) {
        self.life.phase.store(HANDED_OFF, Ordering::SeqCst);
        self.keep_paused = true;
        let _g = self.life.signal.locked();
        self.life.cv.notify_all();
    }
}

impl Drop for HandoffPause {
    fn drop(&mut self) {
        if !self.keep_paused {
            let _ = self.life.phase.compare_exchange(
                HANDOFF,
                RUNNING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            let _g = self.life.signal.locked();
            self.life.cv.notify_all();
        }
    }
}

/// Restores the previous ambient lifecycle of the thread.
#[must_use]
pub(crate) struct Scope {
    prev: Option<(Arc<Lifecycle>, bool)>,
}

impl Drop for Scope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        AMBIENT.with(|a| *a.borrow_mut() = prev);
    }
}

/// True when the runtime this thread works for is shutting down. Loops that wait on a subprocess
/// or the network check it with each poll and stop early.
pub(crate) fn cancelled() -> bool {
    AMBIENT.with(|a| a.borrow().as_ref().is_some_and(|(l, _)| l.stopping())) || request_gone()
}

/// How often a waiting request looks up from its wait: the longest a hang-up or a revoked token
/// goes unnoticed by a condvar wait (see [`wait_timeout_while`]).
pub(crate) const WAIT_SLICE: Duration = Duration::from_millis(200);

/// A "caller is gone" check. A thread that watches many waiting callers holds a clone.
pub(crate) type Gone = Arc<dyn Fn() -> bool + Send + Sync>;

thread_local! {
    /// Set by the service for one waiting request: true once the request's caller is gone (its
    /// connection hung up, or its token was revoked). Sticky once true.
    static GONE: RefCell<Option<(Gone, bool)>> = const { RefCell::new(None) };
}

/// The "caller is gone" check of the request this thread serves, when it has one.
pub(crate) fn gone_probe() -> Option<Gone> {
    GONE.with(|g| g.borrow().as_ref().map(|(probe, _)| Arc::clone(probe)))
}

fn request_gone() -> bool {
    GONE.with(|g| match g.borrow_mut().as_mut() {
        None => false,
        Some((_, true)) => true,
        Some((probe, seen)) => {
            *seen = probe();
            *seen
        }
    })
}

/// Runs `f` with `probe` as the "caller is gone" check of this thread: while it runs,
/// [`cancelled`] is also true once the probe is. Waits that already end on `cancelled()` then end
/// for a vanished caller as they do for shutdown.
pub(crate) fn with_gone_probe<T>(
    probe: impl Fn() -> bool + Send + Sync + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<(Gone, bool)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            GONE.with(|g| *g.borrow_mut() = prev);
        }
    }
    let _restore = Restore(GONE.with(|g| g.borrow_mut().replace((Arc::new(probe), false))));
    f()
}

/// `Condvar::wait_timeout_while` that also ends when [`cancelled`]: it waits in [`WAIT_SLICE`]s
/// and looks between them, with the lock released (the check reads a socket and the token store,
/// which no runtime lock may be held across). Returns the locked guard; callers re-check their
/// condition.
pub(crate) fn wait_timeout_while<'a, T>(
    lock: &'a Mutex<T>,
    cv: &Condvar,
    timeout: Duration,
    mut keep_waiting: impl FnMut(&mut T) -> bool,
) -> std::sync::MutexGuard<'a, T> {
    let end = Instant::now() + timeout;
    let mut guard = lock.lock().unwrap_or_else(crate::sync::recover);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || !keep_waiting(&mut guard) {
            return guard;
        }
        guard = cv
            .wait_timeout_while(guard, left.min(WAIT_SLICE), |t| keep_waiting(t))
            .unwrap_or_else(crate::sync::recover)
            .0;
        drop(guard);
        let gone = cancelled();
        guard = lock.lock().unwrap_or_else(crate::sync::recover);
        if gone {
            return guard;
        }
    }
}

/// True when this thread is already doing admitted work for `life`'s runtime. Such a thread
/// holds an admission (a call, a pool task, a hook) that shutdown waits for, so its own nested
/// calls need no second one and cannot be refused half way through: work that started finishes
/// as the same unit (and is recorded by its owner) instead of failing part-way with side effects.
pub(crate) fn inside(life: &Lifecycle) -> bool {
    AMBIENT.with(|a| a.borrow().as_ref().is_some_and(|(l, _)| l.id == life.id))
}

/// Starts a helper thread (an output reader, a waiter, a delivery) that the runtime this thread
/// works for joins at shutdown, within the bound; the thread must end on its own soon (its
/// process ends, its pipe closes, its timeout passes). Outside any runtime it is a plain
/// detached thread. Prefer [`spawn_tracked_in`] where the runtime is at hand: this one finds
/// the runtime through the calling thread, which only threads inside an admitted unit of work
/// know.
pub(crate) fn spawn_tracked(f: impl FnOnce() + Send + 'static) -> Helper {
    let life = AMBIENT.with(|a| a.borrow().as_ref().map(|(l, _)| l.clone()));
    spawn_tracked_for(life.as_ref(), f)
}

/// [`spawn_tracked`] under a named runtime: right on any thread (job waiters, the scheduler, a
/// session thread), whether or not it is inside admitted work.
pub(crate) fn spawn_tracked_in(life: &Arc<Lifecycle>, f: impl FnOnce() + Send + 'static) -> Helper {
    spawn_tracked_for(Some(life), f)
}

fn spawn_tracked_for(life: Option<&Arc<Lifecycle>>, f: impl FnOnce() + Send + 'static) -> Helper {
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let handle = std::thread::spawn(move || {
        f();
        flag.store(true, Ordering::SeqCst);
    });
    if let Some(l) = life {
        let mut threads = l.threads.locked();
        // Finished helpers need no join; dropping their handles keeps the list bounded. After
        // the runtime has closed nothing joins any more: the helper is simply detached.
        threads.retain(|(_, h)| !h.is_finished());
        if l.phase.load(Ordering::SeqCst) != CLOSED && !l.sealed.load(Ordering::SeqCst) {
            threads.push(("helper".into(), handle));
        }
    }
    Helper(done)
}

/// Whether a helper started by [`spawn_tracked`] has finished.
pub(crate) struct Helper(Arc<AtomicBool>);

impl Helper {
    pub(crate) fn is_finished(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Admission for work the current thread hands to another thread (pool tasks), under the runtime
/// it is working for: `Ok(Some((admission, committed)))`. Work handed on by a started pool task
/// is `committed`: counted in even while shutting down, and kept (not dropped) by shutdown.
/// Anything else is refused once shutdown has begun. `Ok(None)` outside any runtime (a bare pool
/// test, a CLI).
pub(crate) fn admit_ambient() -> Result<Option<(Admission, bool)>, ErrorBody> {
    let ambient = AMBIENT.with(|a| a.borrow().clone());
    match ambient {
        Some((l, true)) => {
            // Committed work may finish its unit while the runtime drains, but not after the
            // state flush and the close: nothing is left to record it.
            if l.phase.load(Ordering::SeqCst) == CLOSED {
                return Err(err(
                    "shutting_down",
                    "the runtime has shut down; no work is admitted",
                ));
            }
            l.in_flight.fetch_add(1, Ordering::SeqCst);
            Ok(Some((Admission { life: l }, true)))
        }
        Some((l, false)) => l.admit().map(|a| Some((a, false))),
        None => Ok(None),
    }
}

#[cfg(test)]
mod handoff_tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn shutdown_waits_for_handoff_rollback_then_runs() {
        let life = Lifecycle::new();
        let admission = life.admit().unwrap();
        let _scope = admission.enter();
        let pause = life
            .pause_for_handoff(Instant::now() + Duration::from_secs(1))
            .unwrap();
        assert_eq!(life.phase.load(Ordering::SeqCst), HANDOFF);
        assert!(matches!(life.admit(), Err(ref error) if error.code == "busy"));

        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let shutdown_life = life.clone();
        let shutdown = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            shutdown_life.run_shutdown(Duration::from_secs(1), |_, _| {
                done_tx.send(()).unwrap();
                ShutdownReport::default()
            });
        });
        started_rx.recv().unwrap();
        let lock_deadline = Instant::now() + Duration::from_secs(1);
        while life.report.try_lock().is_ok() && Instant::now() < lock_deadline {
            std::thread::yield_now();
        }
        assert!(
            life.report.try_lock().is_err(),
            "shutdown did not reach its lifecycle serialization lock"
        );
        assert_eq!(life.phase.load(Ordering::SeqCst), HANDOFF);
        assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err());

        drop(pause);
        done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        shutdown.join().unwrap();
        assert_eq!(life.phase.load(Ordering::SeqCst), CLOSED);
    }

    #[test]
    fn committed_handoff_keeps_shutdown_from_claiming_the_runtime() {
        let life = Lifecycle::new();
        let admission = life.admit().unwrap();
        let _scope = admission.enter();
        let mut pause = life
            .pause_for_handoff(Instant::now() + Duration::from_secs(1))
            .unwrap();
        pause.commit();

        assert_eq!(life.phase.load(Ordering::SeqCst), HANDED_OFF);
        assert!(matches!(life.admit(), Err(ref error) if error.code == "busy"));
        assert!(
            life.phase
                .compare_exchange(RUNNING, DRAINING, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        );
    }
}
