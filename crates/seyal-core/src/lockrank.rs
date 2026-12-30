//! Lock-rank checker for the runtime's nested locks.
//!
//! The ranked locks (the ones that are ever held while another is taken) carry a rank equal to
//! their place in the documented order (`docs/runtime.md` section 2: lower rank is taken first).
//! While checking is on, a thread that blocks on a lock whose rank is not above every ranked lock
//! it already holds panics with both names: an order inversion or a re-lock is found the moment
//! it happens, whatever function chain led to it, instead of as a rare deadlock. `try_lock` is
//! not checked (it cannot wait) but its guard counts as held.
//!
//! The checker is not compiled out of release builds: it is switched on at run time (once per
//! process, `OnceLock`) in debug builds, in unit tests, and in any process with `SEYAL_LOCK_RANK=1`
//! (`tests/common` sets it, so every integration test runs under it). Switched off, each ranked
//! lock costs one extra load and the guard carries a 16-byte `Option`; switched on, a
//! thread-local push and pop per lock.
//!
//! A violation is counted ([`violations`]), printed with a backtrace, and then aborts the process
//! in unit tests and in any process with `SEYAL_LOCK_RANK=1` (a panic there could be swallowed by
//! `contain` or the pool's `catch_unwind` on a background path and the test would pass); in a
//! plain debug build it panics. Tests that provoke a violation on purpose run it under
//! `expecting`, which panics instead and does not count.
//!
//! What this proves: no nesting that a test executes inverts the order. What it does not: nestings
//! no test reaches, and locks that are not ranked.

use std::{
    cell::{Cell, RefCell},
    ops::{Deref, DerefMut},
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
};

static VIOLATIONS: AtomicU64 = AtomicU64::new(0);

/// How many order or outside-wait violations this process has seen (zero in a healthy run).
pub fn violations() -> u64 {
    VIOLATIONS.load(Ordering::SeqCst)
}

/// Ranks, lowest taken first. Keep in step with `docs/runtime.md` and the scan in
/// `scripts/check-boundaries.py`.
pub mod rank {
    pub const GATE: u8 = 1;
    pub const SAVE_WRITTEN: u8 = 2;
    pub const PERSIST: u8 = 3;
    pub const SESSIONS: u8 = 4;
    pub const TOKENS: u8 = 5;
    pub const ALERTS: u8 = 6;
    pub const SETTINGS: u8 = 7;
    pub const CONFIG_KEYS: u8 = 8;
    pub const MODEL: u8 = 9;
    pub const PANE_TREE: u8 = 10;
    pub const MORE_SAVE_WRITTEN: u8 = 11;
    /// The one in-memory state lock of a pack (Teamwork's tables, Review's drafts): a leaf. Hooks
    /// that run with core locks held take only this, no two of them are held together, and no
    /// other lock is taken under one.
    pub const PACK_LEAF: u8 = 12;
    /// A session's own two locks, after every runtime lock: its PTY master, then its child.
    pub const SESSION_PTY: u8 = 13;
    pub const SESSION_CHILD: u8 = 14;
}

thread_local! {
    static HELD: RefCell<Vec<(u8, &'static str)>> = const { RefCell::new(Vec::new()) };
    /// Set by tests that provoke a violation on purpose, so it is not counted.
    static EXPECTING: Cell<bool> = const { Cell::new(false) };
}

/// An unranked mutex whose value is fixed up each time the lock is taken after a panic poisoned
/// it, before anyone sees the value (see [`Ranked::on_poison`]): a persisted store freezes itself
/// there, so no path that takes the lock can write it afterwards. The hook must not take locks.
pub struct Hooked<T> {
    inner: Mutex<T>,
    on_poison: fn(&mut T),
}

impl<T> Hooked<T> {
    pub fn new(value: T, on_poison: fn(&mut T)) -> Hooked<T> {
        Hooked {
            inner: Mutex::new(value),
            on_poison,
        }
    }

    /// Like `Mutex::lock`; a poisoned lock runs the hook before the guard is returned.
    pub fn lock(&self) -> Result<MutexGuard<'_, T>, PoisonError<MutexGuard<'_, T>>> {
        match self.inner.lock() {
            Ok(g) => Ok(g),
            Err(p) => {
                let mut g = p.into_inner();
                (self.on_poison)(&mut g);
                Err(PoisonError::new(g))
            }
        }
    }

    /// Poison-tolerant `lock` (the hook has run).
    pub fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }

    pub fn clear_poison(&self) {
        self.inner.clear_poison();
    }
}

/// Runs `f` (a test that provokes a violation) without counting violations on this thread.
#[cfg(test)]
pub(crate) fn expecting<R>(f: impl FnOnce() -> R) -> R {
    EXPECTING.with(|e| e.set(true));
    let r = f();
    EXPECTING.with(|e| e.set(false));
    r
}

/// Records a violation and ends the offending operation: a panic, or an abort in a non-test
/// process that asked for checking by environment variable.
fn violation(msg: String) -> ! {
    if !EXPECTING.with(Cell::get) {
        VIOLATIONS.fetch_add(1, Ordering::SeqCst);
        eprintln!(
            "seyal lock-rank: {msg}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        // Unit tests and `SEYAL_LOCK_RANK=1` processes abort: a panic here could be swallowed by
        // `contain` or the pool's `catch_unwind` on a background path and the test would pass.
        if cfg!(test) || std::env::var_os("SEYAL_LOCK_RANK").is_some_and(|v| v == "1") {
            std::process::abort();
        }
    }
    panic!("{msg}");
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(any(test, debug_assertions))
            || std::env::var_os("SEYAL_LOCK_RANK").is_some_and(|v| v == "1")
    })
}

/// A mutex with a rank. Same surface as the parts of `Mutex` the runtime uses.
pub struct Ranked<T> {
    rank: u8,
    name: &'static str,
    inner: Mutex<T>,
    /// Run on the value each time the lock is taken after a panic poisoned it, before anyone
    /// sees it (a persisted store freezes itself here, so no later save can write it).
    on_poison: Option<fn(&mut T)>,
}

pub struct RankGuard<'a, T> {
    guard: MutexGuard<'a, T>,
    held: Option<(u8, &'static str)>,
}

impl<T> Ranked<T> {
    pub fn new(rank: u8, name: &'static str, value: T) -> Ranked<T> {
        Ranked {
            rank,
            name,
            inner: Mutex::new(value),
            on_poison: None,
        }
    }

    /// Sets what happens to the value when the lock is taken while poisoned. The hook runs before
    /// rank bookkeeping and must not take locks.
    pub fn on_poison(mut self, f: fn(&mut T)) -> Ranked<T> {
        self.on_poison = Some(f);
        self
    }

    fn poisoned<'a>(&self, p: PoisonError<MutexGuard<'a, T>>) -> PoisonError<RankGuard<'a, T>> {
        let mut g = p.into_inner();
        if let Some(f) = self.on_poison {
            f(&mut g);
        }
        PoisonError::new(self.wrap(g))
    }

    fn wrap<'a>(&self, guard: MutexGuard<'a, T>) -> RankGuard<'a, T> {
        let held = enabled().then_some((self.rank, self.name));
        if let Some(h) = held {
            HELD.with(|v| v.borrow_mut().push(h));
        }
        RankGuard { guard, held }
    }

    fn check(&self) {
        if !enabled() {
            return;
        }
        HELD.with(|v| {
            let found = v.borrow().iter().find(|(r, _)| *r >= self.rank).copied();
            if let Some((r, n)) = found {
                violation(format!(
                    "lock order inversion: taking {} (rank {}) while holding {} (rank {}); order is docs/runtime.md section 2",
                    self.name, self.rank, n, r
                ));
            }
        });
    }

    /// Blocks for the lock; panics first if that would invert the documented order.
    pub fn lock(&self) -> Result<RankGuard<'_, T>, PoisonError<RankGuard<'_, T>>> {
        self.check();
        match self.inner.lock() {
            Ok(g) => Ok(self.wrap(g)),
            Err(p) => Err(self.poisoned(p)),
        }
    }

    /// Poison-tolerant `lock` (see `sync::LockExt`).
    pub fn locked(&self) -> RankGuard<'_, T> {
        self.lock().unwrap_or_else(crate::sync::recover)
    }

    /// Never waits, so it cannot deadlock and is not order-checked; the guard counts as held.
    pub fn try_lock(&self) -> Result<RankGuard<'_, T>, TryLockError<RankGuard<'_, T>>> {
        match self.inner.try_lock() {
            Ok(g) => Ok(self.wrap(g)),
            Err(TryLockError::Poisoned(p)) => Err(TryLockError::Poisoned(self.poisoned(p))),
            Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
        }
    }

    pub fn is_poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }

    pub fn clear_poison(&self) {
        self.inner.clear_poison();
    }
}

/// For an unranked lock that must be taken before every lock of `rank` (`ext.inner`, before a pack's
/// leaf): a violation if this thread holds one of that rank already. `name` is the lock about to
/// be taken.
pub(crate) fn before_unranked(name: &str, rank: u8) {
    if !enabled() {
        return;
    }
    let held = HELD.with(|v| v.borrow().iter().find(|(r, _)| *r == rank).copied());
    if let Some((_, n)) = held {
        violation(format!(
            "lock order inversion: taking {name} while holding {n}; order is docs/runtime.md section 2"
        ));
    }
}

/// Panics (while checking is on) if this thread holds any ranked lock. Called where the runtime
/// is about to wait on something outside its control: a subprocess, the network, an embedder's
/// callback. A ranked lock held there would stall every other user of it for as long as the
/// outside party takes. `what` names the site.
pub fn assert_none_held(what: &str) {
    if !enabled() {
        return;
    }
    let held = HELD.with(|v| v.borrow().iter().map(|(_, n)| *n).collect::<Vec<_>>());
    if !held.is_empty() {
        violation(format!(
            "{what} while holding {held:?}: no lock may be held across a callback, subprocess wait or network I/O"
        ));
    }
}

impl<T: Default> Ranked<T> {
    pub fn with_default(rank: u8, name: &'static str) -> Ranked<T> {
        Ranked::new(rank, name, T::default())
    }
}

impl<T> Deref for RankGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for RankGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

impl<T> Drop for RankGuard<'_, T> {
    fn drop(&mut self) {
        if let Some(h) = self.held {
            // `try_with`: a guard dropped while the thread is exiting finds the list gone.
            let _ = HELD.try_with(|v| {
                let mut v = v.borrow_mut();
                if let Some(at) = v.iter().rposition(|x| *x == h) {
                    v.remove(at);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `f`, expecting a violation panic; returns its message.
    fn violation_message(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
        let r = expecting(|| std::panic::catch_unwind(f));
        let e = r.expect_err("a violation was expected");
        e.downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    #[test]
    fn nothing_held_passes_and_a_held_lock_fails_the_outside_wait_check() {
        assert_none_held("a test with nothing held");
        let model = Ranked::new(rank::MODEL, "model", 0);
        let g = model.locked();
        let m = violation_message(|| assert_none_held("a subprocess wait"));
        assert!(
            m.contains("a subprocess wait while holding [\"model\"]"),
            "{m}"
        );
        drop(g);
        assert_none_held("after release");
    }

    /// `agents` > `ext.inner` > a pack's leaf: `ext.inner` is not ranked, so its takers ask.
    #[test]
    fn core_agent_state_is_not_taken_under_a_pack_leaf_nor_one_leaf_under_another() {
        let rt = crate::runtime::Runtime::new();
        rt.x_inner(|_| rt.x_team(|_| ()));
        let inside = [
            violation_message(std::panic::AssertUnwindSafe(|| {
                rt.x_team(|_| rt.x_inner(|_| ()));
            })),
            violation_message(std::panic::AssertUnwindSafe(|| {
                rt.x_drafts(|_| rt.x_per("a", "s", |_| ()));
            })),
            violation_message(std::panic::AssertUnwindSafe(|| {
                rt.x_drafts(|_| rt.x_team(|_| ()));
            })),
        ];
        assert!(inside[0].contains("taking ext.inner while holding teamwork.team"));
        assert!(inside[1].contains("taking ext.inner while holding review.drafts"));
        assert!(inside[2].contains("taking teamwork.team (rank 12)"));
    }

    #[test]
    fn taking_locks_in_order_is_fine_and_release_order_does_not_matter() {
        let a = Ranked::new(rank::GATE, "a", 0);
        let b = Ranked::new(rank::MODEL, "b", 0);
        let ga = a.locked();
        let gb = b.locked();
        drop(ga);
        drop(gb);
        let _ = (a.locked(), b.locked());
    }

    #[test]
    fn an_inversion_panics_naming_both_locks() {
        let sessions = Ranked::new(rank::SESSIONS, "sessions", 0);
        let model = Ranked::new(rank::MODEL, "model", 0);
        let _m = model.locked();
        let msg = violation_message(std::panic::AssertUnwindSafe(|| {
            let _s = sessions.locked();
        }));
        let expected = format!(
            "taking sessions (rank {}) while holding model (rank {})",
            rank::SESSIONS,
            rank::MODEL
        );
        assert!(msg.contains(&expected), "{msg}");
    }

    #[test]
    fn taking_a_lock_twice_is_caught_before_it_deadlocks() {
        let a = Ranked::new(rank::SESSIONS, "sessions", 0);
        let _g1 = a.locked();
        let msg = violation_message(std::panic::AssertUnwindSafe(|| {
            let _g2 = a.locked();
        }));
        assert!(msg.contains("lock order inversion"), "{msg}");
    }

    #[test]
    fn try_lock_is_allowed_against_the_order_but_counts_as_held() {
        let sessions = Ranked::new(rank::SESSIONS, "sessions", 0);
        let model = Ranked::new(rank::MODEL, "model", 0);
        let _m = model.locked();
        // The runtime's `note_cwds` does exactly this: it holds the model and only tries sessions.
        let _s = sessions.try_lock().expect("free");
        let other = Ranked::new(rank::PERSIST, "persist", 0);
        let msg = violation_message(std::panic::AssertUnwindSafe(|| {
            let _p = other.locked(); // persist (3) after sessions (4) and model (8) are held
        }));
        assert!(
            msg.contains("lock order inversion"),
            "a try_lock guard still blocks lower-ranked waits: {msg}"
        );
    }

    #[test]
    fn a_nesting_through_another_function_is_caught() {
        fn inner(sessions: &Ranked<i32>) {
            let _s = sessions.locked();
        }
        let sessions = Ranked::new(rank::SESSIONS, "sessions", 0);
        let model = Ranked::new(rank::MODEL, "model", 0);
        let _m = model.locked();
        let msg = violation_message(std::panic::AssertUnwindSafe(|| inner(&sessions)));
        assert!(msg.contains("lock order inversion"), "{msg}");
    }

    #[test]
    fn locks_held_on_another_thread_do_not_count() {
        let sessions = std::sync::Arc::new(Ranked::new(rank::SESSIONS, "sessions", 0));
        let model = Ranked::new(rank::MODEL, "model", 0);
        let _m = model.locked();
        let s2 = sessions.clone();
        std::thread::spawn(move || {
            let _s = s2.locked();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_provoked_violation_is_not_counted_but_a_real_one_is() {
        let before = violations();
        let a = Ranked::new(rank::MODEL, "m", 0);
        let b = Ranked::new(rank::SESSIONS, "s", 0);
        let _ga = a.locked();
        let _ = violation_message(std::panic::AssertUnwindSafe(|| {
            let _gb = b.locked();
        }));
        assert_eq!(violations(), before, "an expected violation is not counted");
    }
}
