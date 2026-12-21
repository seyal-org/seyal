//! Child reaping after the output side of a PTY has ended.

use crate::sync::LockExt;
use std::{
    sync::{Mutex, mpsc::SyncSender},
    thread,
};

use super::{Msg, REAP_MAX_GAP};
use crate::pty::Child;

/// A signal description from the PTY library, cut to a short bound.
pub(super) fn bounded_signal(s: &str) -> String {
    s.chars().take(40).collect()
}

/// How many non-blocking child checks the post-EOF reap loop has made in this process (a test
/// observes that idle polling stays bounded).
pub static REAP_CHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// After the output ended, tells the engine when the child is reaped. End of output does not mean
/// the child exited (it can close its terminal and run on), so the session is not reported exited
/// until the child is. Polling is bounded: it only runs while a child outlives its output, starts
/// at 2 ms and backs off to `REAP_MAX_GAP`, and ends when the session is dropped (which kills the
/// child). A child that exits first is found on the first check.
pub(super) fn reap_after_eof(
    child: &Mutex<Box<dyn Child + Send + Sync>>,
    closing: &std::sync::atomic::AtomicBool,
    out: &SyncSender<Msg>,
) {
    let mut gap = std::time::Duration::from_millis(2);
    loop {
        REAP_CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(status) = child.locked().try_wait().ok().flatten() {
            let _ = out.send(Msg::ChildExited(
                status.exit_code(),
                status.signal().map(bounded_signal),
            ));
            return;
        }
        if closing.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        thread::sleep(gap);
        gap = (gap * 2).min(REAP_MAX_GAP);
    }
}
