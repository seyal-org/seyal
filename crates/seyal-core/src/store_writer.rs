//! Off-lock, ordered, group-committed writes of one whole-file store (settings, work;
//! ARCH-F19-07). Lives beside `store_schema`, whose envelope it writes.
//!
//! A mutation changes the store under its data lock and takes the next number from `dirty` (a
//! counter shared with the store). It then calls [`Writer::flush`] with that number, with no lock
//! held, and the call returns only when a write that covers it has finished: **a reply still
//! means the change is on disk** (or, if the disk refused, that `write_error` says so and the
//! retry timer keeps trying).
//!
//! 1. the write lock (`gate`: it serialises writes of this one file) is taken first and waited
//!    for, with no data lock held;
//! 2. if an earlier holder's write already covers this change, the call returns (group commit:
//!    callers that arrive while a write is in progress share the next one, one `fsync` for all);
//! 3. otherwise the data lock is taken for the copy only (the store is encoded to bytes, and the
//!    counter is read, under it) and released;
//! 4. the bytes are written and synced with no data lock held;
//! 5. the outcome is recorded under the data lock again (`write_error`, `core.health`).
//!
//! Order: `gate` > the store's data lock. Nothing takes `gate` while holding the data lock. The
//! snapshot is taken under `gate`, so a later write always carries newer data than an earlier
//! one: an older snapshot can never replace a newer file. Rollback takes `gate`, then freezes the
//! store, then restores the file; the copy step checks `frozen` under `gate`, so a freeze always
//! wins. A failed write leaves the counter ahead of the file, so the next flush writes again.

use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
};

/// What the copy step found, produced under the store's data lock.
pub(crate) enum Snap {
    /// Nothing is written: the store has no file, or is frozen (the dropped change was noted
    /// by the copy step). `seq` is the counter read under the lock.
    Skip { seq: u64 },
    /// The store could not be encoded: nothing is written, the failure is recorded, the change
    /// stays pending.
    Fail(io::Error),
    Write {
        seq: u64,
        file: PathBuf,
        bytes: Vec<u8>,
    },
}

pub(crate) struct Gate {
    /// The counter value dealt with: written, or dropped because the store is frozen.
    settled: u64,
}

pub(crate) struct Writer {
    /// Bumped under the store's data lock by every change (see `Store::save`).
    dirty: Arc<AtomicU64>,
    /// The counter value the file on disk really covers (a dropped change does not count).
    covered: AtomicU64,
    /// Mirrors `Gate::settled` for the lock-free checks.
    settled: AtomicU64,
    gate: Mutex<Gate>,
    #[cfg(test)]
    inject: Mutex<Option<Arc<dyn crate::private::Inject + Send + Sync>>>,
}

impl Writer {
    pub(crate) fn new(dirty: Arc<AtomicU64>) -> Writer {
        Writer {
            dirty,
            covered: AtomicU64::new(0),
            settled: AtomicU64::new(0),
            gate: Mutex::new(Gate { settled: 0 }),
            #[cfg(test)]
            inject: Mutex::new(None),
        }
    }

    /// Counts a change made outside `Store::save` (a freeze lifted over unwritten memory).
    pub(crate) fn mark(&self) {
        self.dirty.fetch_add(1, SeqCst);
    }

    /// Some change is not yet on disk.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> bool {
        self.dirty.load(SeqCst) > self.settled.load(SeqCst)
    }

    /// The change number the file on disk covers: everything up to it is written (a change
    /// dropped by a freeze is not).
    pub(crate) fn covered(&self) -> u64 {
        self.covered.load(SeqCst)
    }

    /// The number every change so far has, for [`Writer::flush`] ("everything pending").
    pub(crate) fn upto_now(&self) -> u64 {
        self.dirty.load(SeqCst)
    }

    /// The write lock, for a rollback that must freeze the store and restore the file with no
    /// write in between. Take it before the data lock.
    pub(crate) fn hold(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(crate::sync::recover)
    }

    #[cfg(test)]
    pub(crate) fn set_inject(&self, i: Option<Arc<dyn crate::private::Inject + Send + Sync>>) {
        *self.inject.lock().unwrap() = i;
    }

    /// Returns when a write that covers change number `upto` has finished (or the store has
    /// nothing to write, or the write failed: `commit` has then recorded it). `snap` copies the
    /// store under its data lock; `commit` records the outcome under it. Neither runs when an
    /// earlier write already covers `upto`.
    pub(crate) fn flush(
        &self,
        upto: u64,
        snap: impl FnOnce() -> Snap,
        commit: impl FnOnce(&io::Result<()>),
    ) {
        if self.settled.load(SeqCst) >= upto {
            return;
        }
        let mut g = self.gate.lock().unwrap_or_else(crate::sync::recover);
        if g.settled >= upto {
            return;
        }
        let (seq, file, bytes) = match snap() {
            Snap::Skip { seq } => {
                g.settled = g.settled.max(seq);
                self.settled.store(g.settled, SeqCst);
                return;
            }
            Snap::Fail(e) => {
                commit(&Err(e));
                return;
            }
            Snap::Write { seq, file, bytes } => (seq, file, bytes),
        };
        // Only `gate` is held here (no data lock, no runtime lock) across the disk.
        crate::lockrank::assert_none_held("store write");
        #[cfg(test)]
        let r = match &*self.inject.lock().unwrap_or_else(crate::sync::recover) {
            Some(i) => crate::private::write_injected(&file, &bytes, true, &**i),
            None => crate::private::write_durable(&file, &bytes),
        };
        #[cfg(not(test))]
        let r = crate::private::write_durable(&file, &bytes);
        if r.is_ok() {
            g.settled = g.settled.max(seq);
            self.settled.store(g.settled, SeqCst);
            self.covered.fetch_max(seq, SeqCst);
        }
        commit(&r);
    }
}
