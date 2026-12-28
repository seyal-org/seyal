//! Core-owned wakeups for `agent.wait`, independent of optional packs.
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct AgentWaitSignal {
    generation: Mutex<u64>,
    changed: Condvar,
}

impl AgentWaitSignal {
    pub(crate) fn generation(&self) -> u64 {
        *self.generation.lock().unwrap_or_else(crate::sync::recover)
    }

    pub(crate) fn publish(&self) {
        let mut generation = self.generation.lock().unwrap_or_else(crate::sync::recover);
        *generation = generation.saturating_add(1);
        self.changed.notify_all();
    }

    pub(crate) fn wait(&self, observed: u64, timeout: Duration) {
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

#[cfg(test)]
mod tests {
    use super::AgentWaitSignal;
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn publication_before_wait_is_not_lost() {
        let signal = Arc::new(AgentWaitSignal::default());
        let observed = signal.generation();
        signal.publish();
        let start = Instant::now();
        signal.wait(observed, Duration::from_secs(1));
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn any_session_publication_wakes_a_multi_target_waiter() {
        let signal = Arc::new(AgentWaitSignal::default());
        let observed = signal.generation();
        let publisher = Arc::clone(&signal);
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            publisher.publish();
        });
        let start = Instant::now();
        signal.wait(observed, Duration::from_secs(1));
        assert!(start.elapsed() < Duration::from_millis(250));
        thread.join().expect("wait signal publisher");
    }
}
