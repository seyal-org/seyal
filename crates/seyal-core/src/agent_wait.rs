//! Core-owned, target-indexed wakeups for `agent.wait`, independent of optional packs.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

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
}

impl AgentWaitRegistry {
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

    pub(crate) fn wait(&self, observed: u64, timeout: Duration) {
        use crate::runtime::lifecycle::{WAIT_SLICE, cancelled, has_gone_probe};

        if !has_gone_probe() {
            self.wake.wait(observed, timeout);
            return;
        }
        // Socket disconnect and grant expiry still need a probe. Keep those ticks inside
        // the sleep so a live caller does not cause a fresh sample of every agent.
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
