//! Cancelling a `host.connect` that is still waiting. `host.disconnect`, a connection edit and
//! `host.remove` move the host to a new generation; an attempt of an older one stops its ssh,
//! closes what it brought up and answers `cancelled`. Whether an attempt may mark its host
//! connected is decided under the hosts lock, and nothing holds that lock while it waits.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::hosts::{Conn, Hosts, exit_master};
use super::profile::Profile;
use super::ssh::Fail;
use crate::proto::ErrorBody;
use crate::runtime::{Runtime, err};
use crate::sync::LockExt;

/// Per host: its generation, and the generations of the attempts still running.
#[derive(Default)]
pub(crate) struct Connects {
    generation: HashMap<String, u64>,
    pub(crate) running: HashMap<String, Vec<u64>>,
}

impl Hosts {
    fn generation(&self, id: &str) -> u64 {
        self.connects.generation.get(id).copied().unwrap_or(0)
    }

    /// Every connect now waiting for `id` is to stop.
    pub(crate) fn cancel_connects(&mut self, id: &str) {
        *self.connects.generation.entry(id.to_owned()).or_default() += 1;
    }
}

/// One `host.connect` from before it reads the host until it has ended.
pub(crate) struct Attempt<'a> {
    rt: &'a Arc<Runtime>,
    id: String,
    generation: u64,
}

pub(crate) fn cancelled() -> ErrorBody {
    err("cancelled", "the connect was cancelled")
}

impl<'a> Attempt<'a> {
    /// Starts an attempt. A cancelled one of this host is let finish first, so that what it
    /// closes on its way out is never this attempt's. The attempt belongs to the generation it
    /// arrived in: a cancel during that wait cancels it too.
    pub(crate) fn begin(rt: &'a Arc<Runtime>, id: &str) -> Result<Attempt<'a>, ErrorBody> {
        let generation = rt.rx().hosts.locked().generation(id);
        loop {
            {
                let mut h = rt.rx().hosts.locked();
                if h.generation(id) != generation {
                    return Err(cancelled());
                }
                let running = h.connects.running.entry(id.to_owned()).or_default();
                if running.iter().all(|g| *g == generation) {
                    running.push(generation);
                    return Ok(Attempt {
                        rt,
                        id: id.to_owned(),
                        generation,
                    });
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn current(&self, h: &Hosts) -> bool {
        h.generation(&self.id) == self.generation
    }

    pub(crate) fn cancelled(&self) -> bool {
        !self.current(&self.rt.rx().hosts.locked())
    }

    /// Marks the host connected, unless the attempt was cancelled.
    pub(crate) fn mark_up(&self) -> bool {
        {
            let mut h = self.rt.rx().hosts.locked();
            if !self.current(&h) {
                return false;
            }
            h.conns.insert(self.id.clone(), Conn::Up(Instant::now()));
        }
        self.rt.touch_host(&self.id);
        true
    }

    /// Records why the attempt failed, unless it was cancelled.
    pub(crate) fn mark_failed(&self, fail: Fail, message: &str) -> bool {
        self.rt
            .note_fail_if(&self.id, fail, message, |h| self.current(h))
    }

    /// Closes what a cancelled attempt may have brought up and answers for it.
    pub(crate) fn abandon(&self, p: &Profile) -> ErrorBody {
        if p.managed_control {
            self.rt.drop_forwards(&p.id, Some(p));
            if let Ok(Some(ctl)) = self.rt.rx().ctl_path(p)
                && ctl.exists()
            {
                let _ = exit_master(p, &ctl);
                let _ = std::fs::remove_file(ctl);
            }
            // A rule the cancel refused is not a rule that failed.
            self.rt
                .rx()
                .fwd
                .locked()
                .rule_errors
                .retain(|(host, _), _| *host != p.id);
        }
        // Says which host, for a client that was waiting on it (the reply names none).
        self.rt.emit(
            "host.state",
            serde_json::json!({"host_id": p.id, "state": "disconnected", "cancelled": true}),
        );
        cancelled()
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        let mut h = self.rt.rx().hosts.locked();
        if let Some(running) = h.connects.running.get_mut(&self.id)
            && let Some(at) = running.iter().position(|g| *g == self.generation)
        {
            running.swap_remove(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_while_an_older_attempt_ends_is_not_lost() {
        let rt = Runtime::new();
        let first = Attempt::begin(&rt, "h1").ok().unwrap();
        rt.rx().hosts.locked().cancel_connects("h1");
        let waiting = {
            let rt = rt.clone();
            std::thread::spawn(move || Attempt::begin(&rt, "h1").err().map(|e| e.code))
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished(), "it waits for the cancelled one");
        rt.rx().hosts.locked().cancel_connects("h1");
        assert_eq!(waiting.join().unwrap().as_deref(), Some("cancelled"));
        drop(first);
        assert!(Attempt::begin(&rt, "h1").is_ok(), "a later one starts");
    }
}
