//! Mutex access that survives a poisoned lock. A panic on another thread must not turn every
//! later call into a second panic: the windows' state maps and frame slots hold plain values
//! that stay consistent after any single update, so the guard is taken regardless.

use std::sync::{Mutex, MutexGuard, PoisonError};

pub(crate) trait LockExt<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
