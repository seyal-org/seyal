//! The one-writer rule of the `runs/` files in the state directory (`tasks.jsonl`,
//! `approvals.json`): one write at a time, across runtimes in one process, and none in progress
//! while a handoff gives the directory up. It names no pack: the task records are Teamwork's, the
//! approval log is core's, and both write under it.

static RUNS_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `f` while no other `runs/` file is being written. A handoff takes this before it gives up
/// the state-directory claim (lock order: this, then the claim, as in every writer), so a write
/// that passed its ownership check finishes before ownership ends. Nothing `f` does calls back
/// into a handoff, so this cannot deadlock.
pub(crate) fn exclusive<R>(f: impl FnOnce() -> R) -> R {
    let _io = RUNS_IO.lock().unwrap_or_else(|e| e.into_inner());
    f()
}
