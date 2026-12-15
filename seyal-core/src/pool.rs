//! One bounded worker pool for composed and unattended work (script.invoke, schedule and
//! subscription firings, flows), and the single place wait timeouts are clamped.
//!
//! At most [`MAX_WORKERS`] tasks run at once and at most [`MAX_QUEUED`] wait; beyond that a
//! submit fails with `busy` instead of growing threads. A task carries the submitter's ambient
//! caller and action context, and a cancel flag: one cancelled before it starts is skipped.
//!
//! Fairness: production work is submitted under a [`Class`], and each class has its own ceiling
//! on running tasks and on queued tasks, both below the pool totals, so one workload class (a
//! script storm, a busy schedule) can never take every worker or every queue slot. A worker takes
//! the oldest queued task whose class is under its running ceiling. Unclassed work (`submit`)
//! only meets the pool totals.
//!
//! Ownership: a task submitted from inside a runtime holds that runtime's admission, so the
//! runtime's shutdown refuses new submissions, drops its queued tasks ([`cancel_owner`]) and
//! waits for its running ones.

use std::{
    collections::VecDeque,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde_json::Value;

use crate::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::{err, lifecycle},
};

pub const MAX_WORKERS: usize = 8;
pub const MAX_QUEUED: usize = 32;
/// The longest any `*.wait` or invoke timeout may be.
pub const MAX_WAIT_MS: u64 = seyal_protocol::limits::MAX_WAIT_MS;
const IDLE_EXIT: Duration = Duration::from_secs(20);

/// Clamps a caller-supplied wait timeout (milliseconds) to [`MAX_WAIT_MS`].
pub fn wait_ms(requested: Option<u64>, default_ms: u64) -> u64 {
    requested.unwrap_or(default_ms).min(MAX_WAIT_MS)
}

/// [`wait_ms`] as a duration.
pub fn wait(requested: Option<u64>, default_ms: u64) -> Duration {
    Duration::from_millis(wait_ms(requested, default_ms))
}

/// A workload class with its own ceilings (see the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// `script.invoke` calls.
    Script,
    /// Schedule firings.
    Schedule,
    /// Event-subscription handlers.
    Subscription,
    /// Automatic dispatch passes.
    Dispatch,
    /// Composed calls made from inside another composed call. Their parent already holds a
    /// `Script` slot and waits, so they get their own small lane: they can neither starve the top
    /// level of slots nor take every worker.
    Nested,
}

const CLASSES: [Class; 5] = [
    Class::Script,
    Class::Schedule,
    Class::Subscription,
    Class::Dispatch,
    Class::Nested,
];

impl Class {
    fn index(self) -> usize {
        self as usize
    }
    /// Most tasks of the class running at once.
    pub const fn max_running(self) -> usize {
        match self {
            Class::Script => 4,
            Class::Schedule | Class::Subscription | Class::Nested => 3,
            Class::Dispatch => 1,
        }
    }
    /// Most tasks of the class waiting at once.
    pub const fn max_queued(self) -> usize {
        match self {
            Class::Script | Class::Schedule | Class::Subscription => 16,
            Class::Nested => 8,
            Class::Dispatch => 2,
        }
    }
}

struct Task {
    run: Box<dyn FnOnce() + Send>,
    cancelled: Arc<AtomicBool>,
    caller: Option<Caller>,
    ctx: Option<Value>,
    class: Option<Class>,
    /// Held while queued and running; dropped with the task if it never runs.
    admission: Option<lifecycle::Admission>,
    /// Handed on by a started pool task: shutdown keeps it queued and lets it run.
    committed: bool,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Task>,
    workers: usize,
    idle: usize,
    running: [usize; 5],
    /// Most workers ever alive at once (a measurement for tests and diagnostics).
    peak_workers: usize,
}

/// Unit tests that fill or watch the (process-wide) pool take this lock, one at a time.
#[cfg(test)]
pub(crate) static TEST_TURN: Mutex<()> = Mutex::new(());

static POOL: (Mutex<Inner>, Condvar) = (
    Mutex::new(Inner {
        queue: VecDeque::new(),
        workers: 0,
        idle: 0,
        running: [0; 5],
        peak_workers: 0,
    }),
    Condvar::new(),
);

fn lock() -> std::sync::MutexGuard<'static, Inner> {
    POOL.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// Handle to cancel a submitted task that has not started yet.
#[derive(Clone)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Queues `f` to run on the pool under the submitter's caller and context.
pub fn submit(f: impl FnOnce() + Send + 'static) -> Result<Cancel, ErrorBody> {
    submit_task(None, f)
}

/// Like [`submit`], under the ceilings of `class`.
pub fn submit_in(class: Class, f: impl FnOnce() + Send + 'static) -> Result<Cancel, ErrorBody> {
    submit_task(Some(class), f)
}

fn submit_task(
    class: Option<Class>,
    f: impl FnOnce() + Send + 'static,
) -> Result<Cancel, ErrorBody> {
    let cancelled = Arc::new(AtomicBool::new(false));
    // Refused while the submitting runtime shuts down; nothing is queued then.
    let (admission, committed) = match lifecycle::admit_ambient()? {
        Some((a, c)) => (Some(a), c),
        None => (None, false),
    };
    let task = Task {
        run: Box::new(f),
        cancelled: cancelled.clone(),
        caller: access::ambient(),
        ctx: crate::runtime::state::current_ctx(),
        class,
        admission,
        committed,
    };
    let mut g = lock();
    if g.queue.len() >= MAX_QUEUED {
        return Err(err(
            "busy",
            format!("the worker pool is full ({MAX_WORKERS} running, {MAX_QUEUED} queued)"),
        ));
    }
    if let Some(c) = class
        && g.queue.iter().filter(|t| t.class == Some(c)).count() >= c.max_queued()
    {
        return Err(err(
            "busy",
            format!(
                "the {c:?} lane is full ({} running, {} queued at most)",
                c.max_running(),
                c.max_queued()
            ),
        ));
    }
    g.queue.push_back(task);
    if g.idle < g.queue.len() && g.workers < MAX_WORKERS {
        g.workers += 1;
        g.peak_workers = g.peak_workers.max(g.workers);
        let spawned = std::thread::Builder::new()
            .name("seyal-pool".into())
            .spawn(worker);
        if spawned.is_err() {
            g.workers -= 1;
        }
    }
    drop(g);
    POOL.1.notify_one();
    Ok(Cancel(cancelled))
}

/// Removes the oldest queued task whose class is under its running ceiling.
fn next_task(g: &mut Inner) -> Option<Task> {
    let at = g.queue.iter().position(|t| {
        t.class
            .is_none_or(|c| g.running[c.index()] < c.max_running())
    })?;
    let task = g.queue.remove(at)?;
    if let Some(c) = task.class {
        g.running[c.index()] += 1;
    }
    Some(task)
}

fn worker() {
    let mut g = lock();
    loop {
        if let Some(task) = next_task(&mut g) {
            drop(g);
            let class = task.class;
            if !task.cancelled.load(Ordering::SeqCst) {
                let Task {
                    run,
                    caller,
                    ctx,
                    admission,
                    ..
                } = task;
                // A panicking task ends that task only.
                let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    let _scope = admission.as_ref().map(|a| a.enter_committed());
                    access::with_caller(caller, || match ctx {
                        Some(c) => crate::runtime::state::with_ctx(c, run),
                        None => run(),
                    })
                }));
                drop(admission);
            }
            g = lock();
            if let Some(c) = class {
                g.running[c.index()] -= 1;
                // A task of a class that was at its ceiling may be runnable now.
                POOL.1.notify_one();
            }
            continue;
        }
        g.idle += 1;
        let (guard, timeout) = POOL
            .1
            .wait_timeout(g, IDLE_EXIT)
            .unwrap_or_else(|e| e.into_inner());
        g = guard;
        g.idle -= 1;
        if timeout.timed_out() && g.queue.is_empty() {
            g.workers -= 1;
            return;
        }
    }
}

/// Runs `f` on the pool and waits up to `timeout`. `Ok(None)` means it did not finish in time:
/// the task is cancelled if it never started, and its result is dropped if it still runs.
pub fn run_timeout<T: Send + 'static>(
    timeout: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>, ErrorBody> {
    run_timeout_task(None, timeout, f)
}

/// [`run_timeout`] under the ceilings of `class`.
pub fn run_timeout_in<T: Send + 'static>(
    class: Class,
    timeout: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>, ErrorBody> {
    run_timeout_task(Some(class), timeout, f)
}

/// [`run_timeout`] under `class`'s ceilings, or the pool totals only for `None`.
pub fn run_timeout_task_in<T: Send + 'static>(
    class: Option<Class>,
    timeout: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>, ErrorBody> {
    run_timeout_task(class, timeout, f)
}

fn run_timeout_task<T: Send + 'static>(
    class: Option<Class>,
    timeout: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>, ErrorBody> {
    crate::lockrank::assert_none_held("waiting for a pooled call");
    let (tx, rx) = mpsc::channel();
    let cancel = submit_task(class, move || {
        let _ = tx.send(f());
    })?;
    match rx.recv_timeout(timeout.min(Duration::from_millis(MAX_WAIT_MS))) {
        Ok(v) => Ok(Some(v)),
        // The task was dropped unrun by its runtime's shutdown (or it panicked: then this
        // thread is not stopping and the call reports the usual timeout).
        Err(mpsc::RecvTimeoutError::Disconnected) if lifecycle::cancelled() => Err(err(
            "shutting_down",
            "the runtime is shutting down; the queued call was dropped before it started",
        )),
        Err(_) => {
            cancel.cancel();
            Ok(None)
        }
    }
}

/// Flows run on the caller's thread; this caps how many run at once, process-wide.
pub struct Permit;

static FLOWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Permit {
    pub fn acquire() -> Result<Permit, ErrorBody> {
        if FLOWS.fetch_add(1, Ordering::SeqCst) >= MAX_WORKERS {
            FLOWS.fetch_sub(1, Ordering::SeqCst);
            return Err(err(
                "busy",
                format!("{MAX_WORKERS} flows are already running"),
            ));
        }
        Ok(Permit)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        FLOWS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Current (running workers, queued tasks), for diagnostics and tests.
pub fn load() -> (usize, usize) {
    let g = lock();
    (g.workers - g.idle.min(g.workers), g.queue.len())
}

/// Drops every queued task that belongs to runtime `owner` (its lifecycle id) and returns how
/// many. Running tasks are not interrupted here; they see the shutdown through their ambient
/// lifecycle and are waited for by the runtime.
pub(crate) fn cancel_owner(owner: u64) -> usize {
    let dropped: Vec<Task> = {
        let mut g = lock();
        let (mine, rest): (VecDeque<Task>, VecDeque<Task>) =
            std::mem::take(&mut g.queue).into_iter().partition(|t| {
                !t.committed && t.admission.as_ref().is_some_and(|a| a.owner() == owner)
            });
        g.queue = rest;
        mine.into()
    };
    // Dropped outside the pool lock: a task's captured state may take its own locks.
    dropped.len()
}

/// Per-class (running, queued) counts, in [`Class`] declaration order, plus the most workers
/// ever alive at once.
pub fn lanes() -> (Vec<(Class, usize, usize)>, usize) {
    let g = lock();
    let v = CLASSES
        .iter()
        .map(|c| {
            (
                *c,
                g.running[c.index()],
                g.queue.iter().filter(|t| t.class == Some(*c)).count(),
            )
        })
        .collect();
    (v, g.peak_workers)
}
