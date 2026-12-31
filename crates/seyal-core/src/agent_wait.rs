//! Core-owned, target-indexed wakeups for `agent.wait`, independent of optional packs.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crate::runtime::lifecycle::{Gone, Lifecycle, WAIT_SLICE, cancelled, gone_probe};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WaitTarget {
    pub(crate) session: String,
    pub(crate) run_id: String,
}

#[derive(Default)]
pub(crate) struct AgentWaitRegistry {
    state: Mutex<RegistryState>,
    subscribers: AtomicUsize,
    next_id: AtomicUsize,
    callers: Mutex<Callers>,
    /// Counts the supervisor's sweeps for changes nobody published.
    pub(crate) sweeps: AtomicU64,
}

/// The waiting callers that can go away (a socket peer, a grant), checked together by one thread
/// so that a wait costs no wakeups of its own. The thread runs only while there are any.
#[derive(Default)]
struct Callers {
    by_id: HashMap<usize, (Gone, Arc<WaitWake>)>,
    watched: bool,
}

#[derive(Default)]
struct RegistryState {
    by_id: HashMap<usize, Registration>,
    by_session: HashMap<String, HashSet<usize>>,
}

struct Registration {
    targets: HashSet<WaitTarget>,
    wake: Arc<WaitWake>,
}

#[derive(Default)]
struct WaitWake {
    generation: Mutex<u64>,
    changed: Condvar,
}

pub(crate) struct WaitSubscription {
    registry: Weak<AgentWaitRegistry>,
    id: usize,
    targets: HashSet<WaitTarget>,
    wake: Arc<WaitWake>,
    /// The registry's thread checks this wait's caller (see [`WaitSubscription::watch_caller`]).
    caller_watched: bool,
}

impl AgentWaitRegistry {
    /// Every target somebody waits for, once each.
    pub(crate) fn targets(&self) -> Vec<WaitTarget> {
        if self.subscribers.load(Ordering::Acquire) == 0 {
            return vec![];
        }
        let state = self.state.lock().unwrap_or_else(crate::sync::recover);
        let distinct: HashSet<&WaitTarget> = state
            .by_id
            .values()
            .flat_map(|entry| &entry.targets)
            .collect();
        distinct.into_iter().cloned().collect()
    }

    /// Wakes the waits whose caller is gone, every [`WAIT_SLICE`], until no caller is left. The
    /// checks read sockets and the token store, so they run with no lock held.
    fn watch_callers(&self, life: &Lifecycle) {
        while life.sleep(WAIT_SLICE) {
            let callers: Vec<_> = {
                let mut callers = self.callers.lock().unwrap_or_else(crate::sync::recover);
                if callers.by_id.is_empty() {
                    callers.watched = false;
                    return;
                }
                callers.by_id.values().cloned().collect()
            };
            for (gone, wake) in callers {
                if gone() {
                    wake.publish();
                }
            }
        }
    }

    pub(crate) fn subscribe(
        self: &Arc<Self>,
        targets: impl IntoIterator<Item = WaitTarget>,
    ) -> WaitSubscription {
        let targets: HashSet<_> = targets.into_iter().collect();
        let id = self
            .next_id
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        let wake = Arc::new(WaitWake::default());
        {
            let mut state = self.state.lock().unwrap_or_else(crate::sync::recover);
            for target in &targets {
                state
                    .by_session
                    .entry(target.session.clone())
                    .or_default()
                    .insert(id);
            }
            state.by_id.insert(
                id,
                Registration {
                    targets: targets.clone(),
                    wake: Arc::clone(&wake),
                },
            );
            self.subscribers.fetch_add(targets.len(), Ordering::Release);
        }
        WaitSubscription {
            registry: Arc::downgrade(self),
            id,
            targets,
            wake,
            caller_watched: false,
        }
    }

    /// PTY events carry a never-reused session identity. A waiter stores and rechecks the paired
    /// run id; this index avoids asking the Teamwork pack or taking the agent registry on the
    /// engine thread.
    pub(crate) fn publish_session(&self, session: &str) {
        if self.subscribers.load(Ordering::Acquire) == 0 {
            return;
        }
        let wakes = {
            let state = self.state.lock().unwrap_or_else(crate::sync::recover);
            state
                .by_session
                .get(session)
                .into_iter()
                .flatten()
                .filter_map(|id| state.by_id.get(id).map(|entry| Arc::clone(&entry.wake)))
                .collect::<Vec<_>>()
        };
        for wake in wakes {
            wake.publish();
        }
    }

    pub(crate) fn publish_target(&self, target: &WaitTarget) {
        if self.subscribers.load(Ordering::Acquire) == 0 {
            return;
        }
        let wakes = {
            let state = self.state.lock().unwrap_or_else(crate::sync::recover);
            state
                .by_session
                .get(&target.session)
                .into_iter()
                .flatten()
                .filter_map(|id| state.by_id.get(id))
                .filter(|entry| entry.targets.contains(target))
                .map(|entry| Arc::clone(&entry.wake))
                .collect::<Vec<_>>()
        };
        for wake in wakes {
            wake.publish();
        }
    }

    pub(crate) fn publish_all(&self) {
        if self.subscribers.load(Ordering::Acquire) == 0 {
            return;
        }
        let wakes = self
            .state
            .lock()
            .unwrap_or_else(crate::sync::recover)
            .by_id
            .values()
            .map(|entry| Arc::clone(&entry.wake))
            .collect::<Vec<_>>();
        for wake in wakes {
            wake.publish();
        }
    }
}

impl WaitWake {
    fn generation(&self) -> u64 {
        *self.generation.lock().unwrap_or_else(crate::sync::recover)
    }

    fn publish(&self) {
        let mut generation = self.generation.lock().unwrap_or_else(crate::sync::recover);
        *generation = generation.saturating_add(1);
        self.changed.notify_all();
    }

    fn wait(&self, observed: u64, timeout: Duration) {
        let generation = self.generation.lock().unwrap_or_else(crate::sync::recover);
        if *generation != observed {
            return;
        }
        let _ = self
            .changed
            .wait_timeout_while(generation, timeout, |current| *current == observed)
            .unwrap_or_else(crate::sync::recover);
    }
}

impl WaitSubscription {
    pub(crate) fn generation(&self) -> u64 {
        self.wake.generation()
    }

    /// Has the registry's thread check whether this request's caller is still there, and wake
    /// the wait once it is gone. Without this (or when that thread cannot start) the wait looks
    /// for itself between slices of its sleep.
    pub(crate) fn watch_caller(&mut self, life: &Arc<Lifecycle>) {
        let (Some(gone), Some(registry)) = (gone_probe(), self.registry.upgrade()) else {
            return;
        };
        let mut callers = registry.callers.lock().unwrap_or_else(crate::sync::recover);
        if !callers.watched {
            let registry = Arc::clone(&registry);
            callers.watched = life.try_spawn("seyal-wait-callers", move |life| {
                registry.watch_callers(&life);
            });
        }
        if callers.watched {
            callers
                .by_id
                .insert(self.id, (gone, Arc::clone(&self.wake)));
            self.caller_watched = true;
        }
    }

    /// Sleeps until a publication after `observed`, or `timeout`. The caller checks `cancelled()`
    /// when it returns.
    pub(crate) fn wait(&self, observed: u64, timeout: Duration) {
        if self.caller_watched || gone_probe().is_none() {
            self.wake.wait(observed, timeout);
            return;
        }
        // Keep the checks inside the sleep, so that a live caller does not cause a fresh sample
        // of every agent.
        let deadline = Instant::now() + timeout;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            self.wake.wait(observed, left.min(WAIT_SLICE));
            if self.generation() != observed || cancelled() {
                break;
            }
        }
    }
}

impl Drop for WaitSubscription {
    fn drop(&mut self) {
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        if self.caller_watched {
            let mut callers = registry.callers.lock().unwrap_or_else(crate::sync::recover);
            callers.by_id.remove(&self.id);
        }
        let mut state = registry.state.lock().unwrap_or_else(crate::sync::recover);
        if state.by_id.remove(&self.id).is_some() {
            for target in &self.targets {
                if let Some(ids) = state.by_session.get_mut(&target.session) {
                    ids.remove(&self.id);
                    if ids.is_empty() {
                        state.by_session.remove(&target.session);
                    }
                }
            }
            registry
                .subscribers
                .fetch_sub(self.targets.len(), Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentWaitRegistry, WaitTarget};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    fn target(session: &str, run_id: &str) -> WaitTarget {
        WaitTarget {
            session: session.into(),
            run_id: run_id.into(),
        }
    }

    #[test]
    fn only_exact_targets_wake_and_drop_unsubscribes() {
        let registry = Arc::new(AgentWaitRegistry::default());
        let subscription = registry.subscribe([target("session-a", "run-a")]);
        let observed = subscription.generation();
        registry.publish_target(&target("session-b", "run-b"));
        registry.publish_target(&target("session-a", "run-b"));
        assert_eq!(subscription.generation(), observed);
        let start = Instant::now();
        subscription.wait(observed, Duration::from_millis(8));
        assert!(start.elapsed() >= Duration::from_millis(6));

        registry.publish_target(&target("session-a", "run-a"));
        assert_ne!(subscription.generation(), observed);
        drop(subscription);
        assert_eq!(
            registry
                .subscribers
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );
    }

    #[test]
    fn session_output_wakes_exact_session_and_any_target_can_wake_a_multi_wait() {
        let registry = Arc::new(AgentWaitRegistry::default());
        let subscription =
            registry.subscribe([target("session-a", "run-a"), target("session-b", "run-b")]);
        let observed = subscription.generation();
        registry.publish_session("unrelated");
        assert_eq!(subscription.generation(), observed);
        registry.publish_session("session-b");
        assert_ne!(subscription.generation(), observed);
    }

    #[test]
    fn one_thread_wakes_the_waits_whose_caller_is_gone_and_ends_with_the_last() {
        use crate::runtime::lifecycle::{Lifecycle, with_gone_probe};
        use std::sync::atomic::{AtomicBool, Ordering};

        let life = Lifecycle::new();
        let registry = Arc::new(AgentWaitRegistry::default());
        let gone = Arc::new(AtomicBool::new(false));
        let probe = gone.clone();
        let leaving = with_gone_probe(
            move || probe.load(Ordering::SeqCst),
            || {
                let mut subscription = registry.subscribe([target("s", "r")]);
                subscription.watch_caller(&life);
                subscription
            },
        );
        let staying = with_gone_probe(
            || false,
            || {
                let mut subscription = registry.subscribe([target("s", "r")]);
                subscription.watch_caller(&life);
                subscription
            },
        );
        assert!(leaving.caller_watched && staying.caller_watched);
        assert_eq!(life.threads_kept(), 1);
        let (observed, other) = (leaving.generation(), staying.generation());
        gone.store(true, Ordering::SeqCst);
        leaving.wait(observed, Duration::from_secs(5));
        assert_ne!(leaving.generation(), observed, "the wait was not woken");
        assert_eq!(staying.generation(), other, "a live caller was woken");

        drop((leaving, staying));
        let end = Instant::now() + Duration::from_secs(5);
        while registry.callers.lock().unwrap().watched {
            assert!(Instant::now() < end, "the thread outlived its callers");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn publication_before_wait_is_not_lost() {
        let registry = Arc::new(AgentWaitRegistry::default());
        let subscription = registry.subscribe([target("s", "r")]);
        let observed = subscription.generation();
        registry.publish_session("s");
        let start = Instant::now();
        subscription.wait(observed, Duration::from_secs(1));
        assert!(start.elapsed() < Duration::from_millis(100));
    }
}
