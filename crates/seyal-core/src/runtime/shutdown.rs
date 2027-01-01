//! `Runtime::shutdown`: the ordered, bounded, repeatable stop. The mechanics (admission, thread
//! ownership, the stored report) are in `lifecycle.rs`; this file asks each domain owner to stop,
//! in the order documented in `docs/runtime.md`.

use super::*;
use crate::sync::LockExt;

/// Grace a stopping job gets between TERM and KILL.
const JOB_GRACE: Duration = Duration::from_millis(300);

impl Runtime {
    /// Stops the runtime, taking at most about `bound`, and returns what it did. Order: stop
    /// admission (new calls fail with `shutting_down`); wake waiters and drop queued pool work;
    /// let running calls finish (until a quarter of the bound); flush durable state; stop jobs
    /// and close every PTY session; wait again for what is left (until three quarters);
    /// join the runtime's threads. Safe to call again and from any thread: later calls wait for
    /// the first and return its report. Work that ignores the shutdown is counted in
    /// `abandoned_ops`; it cannot admit new work.
    pub fn shutdown(&self, bound: Duration) -> ShutdownReport {
        self.life.run_shutdown(bound, |life, budget| {
            let mut report = ShutdownReport::default();
            self.agent_wait.publish_all();
            // Wake every waiter that sleeps on a runtime condition.
            // Each notify is made with the waiters' mutex held: a waiter that checked
            // `stopping()` under the lock is then either already waiting (and is woken) or has
            // not checked yet (and sees the flag). Without the lock the wakeup could be lost.
            {
                let _log = self.log.locked();
                self.log_cv.notify_all();
            }
            {
                let _requests = self.requests.locked();
                self.request_cv.notify_all();
            }
            report.tasks_cancelled = crate::pool::cancel_owner(life.id());
            life.drain_until(budget.at(0.25));
            // Durable state is written while the sessions still know their directories.
            self.shutdown_acp();
            self.flush_durable();
            self.more.power.stop();
            report.jobs_stopped = self.packs.stop_work(self, JOB_GRACE.min(bound / 8));
            self.packs.shutdown(self);
            report.sessions_closed = self.close_sessions();
            // A refused admission bumps the counter for an instant, so the count is read only
            // when the drain timed out, not after it succeeded.
            let drained = life.drain_until(budget.at(0.75));
            report.abandoned_ops = if drained { 0 } else { life.in_flight() };
            report.abandoned_threads = life.join_until(budget.at(1.0));
            report
        })
    }

    /// Writes the layout and the breadth-family state once, bypassing nothing: a frozen
    /// (newer-format) layout is still left alone by `save`.
    fn flush_durable(&self) {
        self.maintain_closed_store();
        self.flush_runs();
        self.save_layout();
        self.more.save();
        self.packs.flush(self);
        self.retry_failed_saves();
    }

    /// Kills every session's child and drops the sessions (their threads end and are joined by the
    /// drop, off this thread, so one stuck session cannot hold the shutdown past its bound).
    fn close_sessions(&self) -> usize {
        // Closing sessions were cleaned up and counted when they closed: only their children are
        // still to be killed here.
        type Active = Vec<(String, Arc<Session>)>;
        let (active, closing): (Active, Vec<Arc<Session>>) = {
            let mut m = self.sessions.locked();
            let active = m.drain().collect::<Vec<_>>();
            let mut closing = self.closing_sessions.locked();
            let closing = closing.drain().flat_map(|(_, sessions)| sessions).collect();
            *self.orphans.locked() = crate::runtime::Orphans::default();
            (active, closing)
        };
        // SIGHUP everyone, wait once for the lot, then SIGKILL the survivors: the wait is shared,
        // so many panes cost one grace period, not one each (CNC-03).
        let all: Vec<&Arc<Session>> = active.iter().map(|(_, s)| s).chain(&closing).collect();
        for s in &all {
            s.hangup();
        }
        let grace = std::time::Instant::now() + HANGUP_GRACE;
        while std::time::Instant::now() < grace && !all.iter().all(|s| s.child_gone()) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Each kill and terminate waits for its own child (about 100 ms on a loaded machine), so
        // they run side by side in a few threads; a panic in one session never skips the others.
        let per_thread = all.len().div_ceil(KILL_THREADS).max(1);
        std::thread::scope(|scope| {
            for chunk in all.chunks(per_thread) {
                scope.spawn(move || {
                    for s in chunk {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            if !s.child_gone() {
                                s.kill_now();
                            }
                            s.terminate();
                        }));
                    }
                });
            }
        });
        let ids = active.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        self.drop_sessions_env(&ids);
        for id in &ids {
            self.prune_session_meta(id);
        }
        let n = active.len();
        if n > 0 || !closing.is_empty() {
            let _ = std::thread::Builder::new()
                .name("seyal-close".into())
                .spawn(move || drop((active, closing)));
        }
        n
    }
}

/// The most threads that kill and terminate sessions at once.
const KILL_THREADS: usize = 8;

/// How long shutdown waits, once for all panes together, after SIGHUP before it kills what is left.
const HANGUP_GRACE: std::time::Duration = std::time::Duration::from_millis(1000);

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// The worker pool is process-wide: tests that fill or watch its lanes take turns.
    fn pool_turn() -> std::sync::MutexGuard<'static, ()> {
        crate::pool::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// A private directory removed on drop, also when the test fails.
    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let d = crate::test_support::root().join(format!("{name}-{}", std::process::id()));
            let _ = crate::test_support::remove_own(&d);
            std::fs::create_dir_all(&d).unwrap();
            TempDir(d)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = crate::test_support::remove_own(&self.0);
        }
    }

    /// A slow layout write must not hold the model lock: reads, writes and unrelated calls go on
    /// while the disk is busy (F07 negative test: no lock held across I/O).
    #[test]
    fn a_slow_layout_write_does_not_hold_the_model_lock() {
        let dir = TempDir::new("sy-f07-slow");
        let rt = Runtime::with_state(Some(dir.0.join("layout.json")));
        // The write is held at the disk step until the test releases it: no timing involved.
        rt.save_hold.store(true, Ordering::SeqCst);
        let saver = {
            let rt = rt.clone();
            std::thread::spawn(move || rt.save_layout())
        };
        let end = Instant::now() + Duration::from_secs(60);
        while !rt.save_entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < end,
                "the write never reached the disk step"
            );
            std::thread::yield_now();
        }
        // Whatever happens next, the held write is released when the test ends (also on failure),
        // so a regression fails the assertion below instead of leaving the saver spinning.
        struct Release(Arc<Runtime>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.save_hold.store(false, Ordering::SeqCst);
            }
        }
        let _release = Release(rt.clone());
        // The saver is inside the write now. Everything else must go on, on its own thread, so
        // that code which blocks on the held write fails here (after the deadline) rather than
        // hanging the test.
        let (tx, rx) = std::sync::mpsc::channel();
        let r = rt.clone();
        std::thread::spawn(move || {
            drop(r.model.locked());
            r.call("layout.get", json!({})).unwrap();
            r.call("session.list", json!({})).unwrap();
            let _ = tx.send(());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(60)),
            Ok(()),
            "calls waited for the disk"
        );
        assert!(
            !saver.is_finished(),
            "the write is still held at the disk step"
        );
        rt.save_hold.store(false, Ordering::SeqCst);
        saver.join().unwrap();
    }

    /// Waiters that check `stopping()` under their mutex can lose a wakeup unless the notifier
    /// holds the same mutex: shutdown must take the log and request locks to notify. With a lock
    /// held here, shutdown cannot finish; it finishes as soon as the lock is released.
    fn shutdown_waits_for_a_waiters_lock_before_notifying(
        hold: impl Fn(&Runtime, &mut dyn FnMut()),
    ) {
        let rt = Runtime::new();
        let mut done = None;
        hold(&rt, &mut || {
            let r2 = rt.clone();
            let handle = std::thread::spawn(move || r2.shutdown(Duration::from_secs(5)));
            let end = Instant::now() + Duration::from_secs(10);
            while !rt.life.stopping() {
                assert!(Instant::now() < end, "shutdown never began");
                std::thread::yield_now();
            }
            // Lock held: the notification is stuck behind it for the whole window.
            let window = Instant::now() + Duration::from_millis(300);
            while Instant::now() < window {
                assert!(
                    !handle.is_finished(),
                    "shutdown notified without the waiter's lock"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            done = Some(handle);
        });
        done.unwrap().join().unwrap();
    }

    #[test]
    fn shutdown_notifies_event_waiters_with_the_log_lock_held() {
        shutdown_waits_for_a_waiters_lock_before_notifying(|rt, body| {
            let _guard = rt.log.locked();
            body();
        });
    }

    #[test]
    fn shutdown_notifies_request_waiters_with_the_requests_lock_held() {
        shutdown_waits_for_a_waiters_lock_before_notifying(|rt, body| {
            let _guard = rt.requests.locked();
            body();
        });
    }

    fn begin_shutdown(rt: &Arc<Runtime>) -> std::thread::JoinHandle<ShutdownReport> {
        let r2 = rt.clone();
        let h = std::thread::spawn(move || r2.shutdown(Duration::from_secs(5)));
        let end = Instant::now() + Duration::from_secs(10);
        while !rt.life.stopping() {
            assert!(Instant::now() < end, "shutdown never began");
            std::thread::yield_now();
        }
        h
    }

    /// Work a started pool task hands on is committed: shutdown counts it in, keeps it queued
    /// and lets it run, so the unit finishes as a whole (a firing is not cut off by the gate between steps).
    #[test]
    fn a_started_pool_task_can_hand_on_work_after_shutdown_began() {
        let _turn = pool_turn();
        let rt = Runtime::new();
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter_committed();
        let stopper = begin_shutdown(&rt);
        let (tx, rx) = std::sync::mpsc::channel();
        crate::pool::submit_in(crate::pool::Class::Script, move || {
            let _ = tx.send(1);
        })
        .expect("committed work may hand on a task during shutdown");
        assert_eq!(rx.recv_timeout(Duration::from_secs(60)), Ok(1));
        drop(scope);
        drop(admission);
        let report = stopper.join().unwrap();
        assert_eq!(report.tasks_cancelled, 0, "{report:?}");
        assert_eq!(report.abandoned_ops, 0, "{report:?}");
    }

    /// Work that is not committed (an ordinary call) gets no such privilege.
    #[test]
    fn an_ordinary_call_cannot_hand_on_work_after_shutdown_began() {
        let _turn = pool_turn();
        let rt = Runtime::new();
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter();
        let stopper = begin_shutdown(&rt);
        let e = crate::pool::submit_in(crate::pool::Class::Script, || {})
            .err()
            .expect("refused");
        assert_eq!(e.code, "shutting_down");
        drop(scope);
        drop(admission);
        stopper.join().unwrap();
    }

    /// A REAL pool task that started before shutdown submits more work after shutdown began: the
    /// work is accepted and runs (the worker enters the task's scope as committed).
    #[test]
    fn a_real_pool_task_started_before_shutdown_hands_on_work_that_runs() {
        let _turn = pool_turn();
        use crate::pool::{self, Class};
        use std::sync::mpsc::channel;
        let rt = Runtime::new();
        let (go_tx, go_rx) = channel::<()>();
        let (started_tx, started_rx) = channel::<()>();
        let (res_tx, res_rx) = channel();
        let (ran_tx, ran_rx) = channel();
        // An ordinary call submits the parent task, then leaves.
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter();
        pool::submit_in(Class::Script, move || {
            let _ = started_tx.send(());
            let _ = go_rx.recv(); // started; now wait until shutdown has begun
            let handed = pool::submit_in(Class::Script, move || {
                let _ = ran_tx.send(());
            });
            let _ = res_tx.send(handed.is_ok());
        })
        .unwrap();
        drop(scope);
        drop(admission);
        // Order: parent started -> shutdown began -> parent hands on (a still-queued parent is
        // an ordinary task and shutdown would rightly drop it).
        assert_eq!(started_rx.recv_timeout(Duration::from_secs(60)), Ok(()));
        let stopper = begin_shutdown(&rt);
        go_tx.send(()).unwrap();
        assert_eq!(res_rx.recv_timeout(Duration::from_secs(60)), Ok(true));
        assert_eq!(ran_rx.recv_timeout(Duration::from_secs(60)), Ok(()));
        let report = stopper.join().unwrap();
        assert_eq!(report.tasks_cancelled, 0, "{report:?}");
        assert_eq!(report.abandoned_ops, 0, "{report:?}");
    }

    /// A committed task that is still QUEUED (its lane is held full) when shutdown starts is kept,
    /// not cancelled, and runs once the lane frees.
    #[test]
    fn a_queued_committed_task_survives_shutdown_and_runs() {
        let _turn = pool_turn();
        use crate::pool::{self, Class};
        use std::sync::{atomic::AtomicBool, mpsc::channel};
        let rt = Runtime::new();
        // The Dispatch lane (one worker) is held by a task of no runtime.
        let release = Arc::new(AtomicBool::new(false));
        let r2 = release.clone();
        pool::submit_in(Class::Dispatch, move || {
            while !r2.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
        })
        .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while pool::lanes()
            .0
            .iter()
            .any(|(c, r, _)| *c == Class::Dispatch && *r == 0)
        {
            assert!(Instant::now() < end, "holder never started");
            std::thread::sleep(Duration::from_millis(2));
        }
        // A real task of this runtime queues a committed child behind it.
        let (queued_tx, queued_rx) = channel();
        let (ran_tx, ran_rx) = channel();
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter();
        pool::submit_in(Class::Script, move || {
            let child = pool::submit_in(Class::Dispatch, move || {
                let _ = ran_tx.send(());
            });
            let _ = queued_tx.send(child.is_ok());
        })
        .unwrap();
        drop(scope);
        drop(admission);
        assert_eq!(queued_rx.recv_timeout(Duration::from_secs(60)), Ok(true));
        assert!(
            ran_rx.try_recv().is_err(),
            "the child is queued behind the holder"
        );
        // Shutdown starts with the committed child still queued.
        let stopper = begin_shutdown(&rt);
        release.store(true, Ordering::SeqCst);
        assert_eq!(ran_rx.recv_timeout(Duration::from_secs(60)), Ok(()));
        let report = stopper.join().unwrap();
        assert_eq!(
            report.tasks_cancelled, 0,
            "committed work is not cancelled: {report:?}"
        );
    }

    /// After the runtime has closed, even committed work is refused.
    #[test]
    fn committed_work_is_refused_once_the_runtime_has_closed() {
        let _turn = pool_turn();
        let rt = Runtime::new();
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter_committed();
        let report = rt.shutdown(Duration::from_millis(200));
        assert_eq!(report.abandoned_ops, 1, "{report:?}"); // this test's own admission
        let e = crate::pool::submit_in(crate::pool::Class::Script, || {})
            .err()
            .expect("closed");
        assert_eq!(e.code, "shutting_down");
        drop(scope);
        drop(admission);
    }

    /// Helper threads (output readers, waiters, deliveries) started from inside the runtime are
    /// joined by shutdown; one that outlives the bound is reported, not waited for forever.
    #[test]
    fn shutdown_joins_helper_threads_and_reports_one_that_will_not_end() {
        use std::sync::{atomic::AtomicBool, mpsc::channel};
        let rt = Runtime::new();
        let done = Arc::new(AtomicBool::new(false));
        let (go_tx, go_rx) = channel::<()>();
        let (block_tx, block_rx) = channel::<()>();
        let admission = rt.life.admit().unwrap();
        let scope = admission.enter();
        let d2 = done.clone();
        super::lifecycle::spawn_tracked(move || {
            let _ = go_rx.recv();
            d2.store(true, Ordering::SeqCst);
        });
        super::lifecycle::spawn_tracked(move || {
            let _ = block_rx.recv(); // ends only when the sender is dropped
        });
        drop(scope);
        drop(admission);
        // The short helper is released first; it only needs to be scheduled before the join
        // deadline (a generous second), never raced against a sleep.
        go_tx.send(()).unwrap();
        let report = rt.shutdown(Duration::from_secs(1));
        assert!(done.load(Ordering::SeqCst), "the short helper was joined");
        assert_eq!(report.abandoned_threads, 1, "{report:?}");
        drop(block_tx);
    }

    #[test]
    fn many_panes_that_ignore_hangup_cost_one_grace_period() {
        // CNC-03: the old loop paid the per-session kill wait (up to 200 ms) one after another.
        let rt = Runtime::new();
        for _ in 0..24 {
            rt.call(
                "pane.new",
                json!({"argv":["/bin/sh", "-c", "trap '' HUP; sleep 30"]}),
            )
            .unwrap();
        }
        let started = std::time::Instant::now();
        let report = rt.shutdown(Duration::from_secs(5));
        assert_eq!(report.sessions_closed, 24);
        // The grace period is 1 s. The serial loop this guards against costs another 24 x 200 ms
        // on top of it; 3 s tells them apart yet leaves room for a loaded CI runner.
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn shutdown_signals_all_panes_then_retires_their_credentials_together() {
        let rt = Runtime::new();
        for _ in 0..3 {
            rt.call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
                .unwrap();
        }
        assert_eq!(
            rt.tokens()
                .items
                .iter()
                .filter(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(_))))
                .count(),
            3
        );
        let report = rt.shutdown(Duration::from_secs(2));
        assert_eq!(report.sessions_closed, 3);
        assert!(
            !rt.tokens()
                .items
                .iter()
                .any(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(_))))
        );
        assert!(rt.sessions.locked().is_empty());
        assert_eq!(
            rt.model.locked().panes.len(),
            3,
            "shutdown retains saved pane references"
        );
        assert_eq!(
            rt.st.meta.locked().len(),
            3,
            "pane-referenced launch metadata remains available"
        );
    }

    /// A helper started while shutdown is already joining (a reader that starts its own helper) is
    /// taken up by the join loop and, if it will not end, counted.
    #[test]
    fn a_helper_started_during_the_joins_is_joined_and_counted() {
        use std::sync::mpsc::channel;
        let rt = Runtime::new();
        let (release_tx, release_rx) = channel::<()>();
        let life = rt.life.clone();
        let l2 = life.clone();
        super::lifecycle::spawn_tracked_in(&life, move || {
            // Wait for shutdown to begin, then start a helper of our own that will not end yet.
            // Shutdown has begun AND its join loop has taken the list (it is empty again): the
            // inner helper is started while the joins run, not before them.
            while !(l2.stopping() && l2.threads_kept() == 0) {
                std::thread::yield_now();
            }
            super::lifecycle::spawn_tracked_in(&l2, move || {
                let _ = release_rx.recv();
            });
        });
        let report = rt.shutdown(Duration::from_millis(500));
        assert_eq!(report.abandoned_threads, 1, "{report:?}");
        drop(release_tx);
    }

    /// Helper thread lists stay small however many short helpers are started.
    #[test]
    fn the_helper_list_does_not_grow_with_finished_helpers() {
        let rt = Runtime::new();
        let life = rt.life.clone();
        for _ in 0..300 {
            let (tx, rx) = std::sync::mpsc::channel();
            super::lifecycle::spawn_tracked_in(&life, move || {
                let _ = tx.send(());
            });
            rx.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        assert!(life.threads_kept() < 40, "kept {}", life.threads_kept());
    }

    /// Owned thread lists stay small however many short owned threads are started.
    #[test]
    fn the_owned_thread_list_does_not_grow_with_finished_threads() {
        let rt = Runtime::new();
        let life = rt.life.clone();
        for _ in 0..300 {
            let (tx, rx) = std::sync::mpsc::channel();
            life.spawn("short", move |_| {
                let _ = tx.send(());
            });
            rx.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        assert!(life.threads_kept() < 40, "kept {}", life.threads_kept());
    }
}
