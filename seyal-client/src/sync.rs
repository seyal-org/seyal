//! Poison-tolerant locking. A mutex is poisoned when a thread panicked while holding it. The
//! runtime contains such panics per call, so the next caller must not die too: `locked()` hands
//! back the guard anyway and says so on stderr. The poison flag is left set, so
//! `Runtime::repair_poisoned_locks` still finds and reports the lock.

use std::sync::{
    Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU64, Ordering},
};

static RECOVERED: AtomicU64 = AtomicU64::new(0);

/// `lock()` that recovers from poisoning.
pub trait LockExt<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(recover)
    }
}

/// Takes the guard out of a poisoned lock result (also for condvar waits), logging the first
/// recovery and every 1024th after it.
pub fn recover<G>(poisoned: PoisonError<G>) -> G {
    let n = RECOVERED.fetch_add(1, Ordering::Relaxed);
    if n.is_multiple_of(1024) {
        eprintln!(
            "seyal: recovered a poisoned lock ({} so far); state it guards may be inconsistent",
            n + 1
        );
    }
    poisoned.into_inner()
}
