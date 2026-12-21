//! Bounded cleanup of sessions rejected before they were published.

use std::thread::JoinHandle;

use super::Session;

/// Fixed capacity for rejected unpublished sessions. Reserving before fork guarantees that
/// admission never has to join a PTY synchronously and cleanup cannot create an unbounded thread
/// per rejection. The runtime's published-session limit is the same bound.
const REJECTED_CAPACITY: usize = 256;

struct RejectedCleaner {
    tx: std::sync::mpsc::SyncSender<Session>,
    reserved: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

static REJECTED_CLEANER: std::sync::OnceLock<std::sync::Arc<RejectedCleaner>> =
    std::sync::OnceLock::new();

pub(crate) struct RejectedPermit {
    cleaner: std::sync::Arc<RejectedCleaner>,
    handed_off: bool,
}

impl RejectedPermit {
    /// Atomically reserves one bounded cleanup slot before child creation.
    pub(crate) fn reserve() -> Option<Self> {
        let cleaner = REJECTED_CLEANER.get_or_init(|| {
            let (cleaner, _) = RejectedCleaner::spawn("seyal-rejected-pty-cleaner");
            cleaner
        });
        Self::reserve_from(std::sync::Arc::clone(cleaner))
    }

    fn reserve_from(cleaner: std::sync::Arc<RejectedCleaner>) -> Option<Self> {
        let mut count = cleaner.reserved.load(std::sync::atomic::Ordering::Acquire);
        loop {
            if count >= REJECTED_CAPACITY {
                return None;
            }
            match cleaner.reserved.compare_exchange_weak(
                count,
                count + 1,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Self {
                        cleaner: std::sync::Arc::clone(&cleaner),
                        handed_off: false,
                    });
                }
                Err(current) => count = current,
            }
        }
    }

    /// Transfers the already-reserved PTY to the single polling owner after signalling it.
    pub(crate) fn dispose(mut self, session: Session) {
        session.prepare_rejected();
        match self.cleaner.tx.send(session) {
            Ok(()) => self.handed_off = true,
            Err(error) => {
                // The static owner cannot normally disconnect. If it does, avoid running the
                // potentially unbounded Session destructor on the rejecting caller.
                std::mem::forget(error.0);
                self.handed_off = true;
            }
        }
    }
}

impl Drop for RejectedPermit {
    fn drop(&mut self) {
        if !self.handed_off {
            self.cleaner
                .reserved
                .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
pub(crate) struct IsolatedRejectedCleaner {
    cleaner: std::sync::Arc<RejectedCleaner>,
}

#[cfg(test)]
impl IsolatedRejectedCleaner {
    pub(crate) fn new() -> Self {
        let (cleaner, _) = RejectedCleaner::spawn("seyal-test-rejected-pty-cleaner");
        Self { cleaner }
    }

    pub(crate) fn reserve(&self) -> Option<RejectedPermit> {
        RejectedPermit::reserve_from(std::sync::Arc::clone(&self.cleaner))
    }

    pub(crate) fn reserved(&self) -> usize {
        self.cleaner
            .reserved
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

impl RejectedCleaner {
    fn spawn(name: &str) -> (std::sync::Arc<Self>, Option<JoinHandle<()>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(REJECTED_CAPACITY);
        let reserved = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cleaner = std::sync::Arc::new(Self {
            tx,
            reserved: std::sync::Arc::clone(&reserved),
        });
        match std::thread::Builder::new()
            .name(name.into())
            .spawn(move || rejected_cleanup_loop(rx, reserved))
        {
            Ok(thread) => (cleaner, Some(thread)),
            Err(_) => {
                cleaner
                    .reserved
                    .store(REJECTED_CAPACITY, std::sync::atomic::Ordering::Release);
                (cleaner, None)
            }
        }
    }
}

fn rejected_cleanup_loop(
    rx: std::sync::mpsc::Receiver<Session>,
    reserved: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let mut sessions = Vec::<Session>::with_capacity(REJECTED_CAPACITY);
    loop {
        let incoming = if sessions.is_empty() {
            rx.recv().ok()
        } else {
            rx.recv_timeout(std::time::Duration::from_millis(10)).ok()
        };
        if let Some(message) = incoming {
            sessions.push(message);
            while let Ok(message) = rx.try_recv() {
                sessions.push(message);
            }
        } else if sessions.is_empty() {
            return;
        }
        let mut i = 0;
        while i < sessions.len() {
            if sessions[i].rejected_child_reaped() && sessions[i].join_finished_threads() {
                sessions.swap_remove(i);
                reserved.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            } else {
                i += 1;
            }
        }
    }
}
