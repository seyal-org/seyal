//! Server-side resource budgets (F10): connections, in-flight requests and buffered bytes, with
//! counters for every refusal. One [`Gauges`] belongs to one listener; the process-wide default
//! is what `core.health` reports. All numbers are named in [`ServerLimits`] and documented in
//! `docs/limits.md`.

use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

use serde_json::{Value, json};

/// The budgets of one listener.
#[derive(Debug, Clone, Copy)]
pub struct ServerLimits {
    /// Open connections (one thread each). F07 owns the worker budget; this is its connection cap.
    pub max_connections: usize,
    /// Requests being served at once that do not wait (the pool a control request needs).
    pub max_inflight: usize,
    /// Requests being served at once that wait for an event, a screen change or a timeout
    /// (`timeout_ms`/`wait_ms` > 0). Separate, so waiters can never take every slot.
    pub max_waiting: usize,
    /// Bytes of request bodies being read plus reply bodies being written, over all connections.
    pub byte_budget: usize,
}

impl Default for ServerLimits {
    fn default() -> Self {
        ServerLimits {
            max_connections: 128,
            max_inflight: 32,
            max_waiting: 96,
            byte_budget: 64 * 1024 * 1024,
        }
    }
}

/// Live usage and refusal counters. Cheap atomics; nothing here holds request data.
#[derive(Default)]
pub struct Gauges {
    pub cfg: ServerLimits,
    /// Caps a person set (`core.max_connections`, `core.max_waiting`); 0 means `cfg` applies.
    conns_cap: AtomicUsize,
    waiting_cap: AtomicUsize,
    conns: AtomicUsize,
    inflight: AtomicUsize,
    waiting: AtomicUsize,
    bytes: AtomicUsize,
    bytes_high: AtomicUsize,
    pub refused_connections: AtomicU64,
    /// Failed `accept` calls (descriptor or memory exhaustion, not a peer that left).
    pub accept_errors: AtomicU64,
    pub refused_busy: AtomicU64,
    pub refused_bytes: AtomicU64,
    pub frames_too_large: AtomicU64,
    pub frames_malformed: AtomicU64,
    pub frames_truncated: AtomicU64,
    pub frame_timeouts: AtomicU64,
    pub write_timeouts: AtomicU64,
    pub inputs_too_large: AtomicU64,
    pub replies_too_large: AtomicU64,
}

static GLOBAL: LazyLock<Arc<Gauges>> =
    LazyLock::new(|| Arc::new(Gauges::new(ServerLimits::default())));

/// The process-wide default gauges (what `serve` uses and `core.health` reports).
pub fn global() -> Arc<Gauges> {
    GLOBAL.clone()
}

/// Releases a reservation when dropped.
pub struct Reserved {
    g: Arc<Gauges>,
    n: usize,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.g.bytes.fetch_sub(self.n, Relaxed);
    }
}

/// An in-flight request slot.
pub struct Slot {
    g: Arc<Gauges>,
    waiting: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let c = if self.waiting {
            &self.g.waiting
        } else {
            &self.g.inflight
        };
        c.fetch_sub(1, Relaxed);
    }
}

/// An open connection.
pub struct ConnPermit(Arc<Gauges>);

impl Drop for ConnPermit {
    fn drop(&mut self) {
        self.0.conns.fetch_sub(1, Relaxed);
    }
}

/// Takes one unit of `counter` if it is below `cap`; never exceeds it, even concurrently.
fn take(counter: &AtomicUsize, cap: usize, n: usize) -> bool {
    counter
        .try_update(Relaxed, Relaxed, |v| {
            (v.checked_add(n)? <= cap).then_some(v + n)
        })
        .is_ok()
}

impl Gauges {
    pub fn new(cfg: ServerLimits) -> Gauges {
        Gauges {
            cfg,
            ..Default::default()
        }
    }

    /// The connection cap now in force.
    pub fn max_connections(&self) -> usize {
        match self.conns_cap.load(Relaxed) {
            0 => self.cfg.max_connections,
            n => n,
        }
    }

    /// The waiting-request cap now in force.
    pub fn max_waiting(&self) -> usize {
        match self.waiting_cap.load(Relaxed) {
            0 => self.cfg.max_waiting,
            n => n,
        }
    }

    /// Applies the caps a person set; `None` leaves what the listener was built with.
    pub fn set_caps(&self, connections: Option<usize>, waiting: Option<usize>) {
        self.conns_cap.store(connections.unwrap_or(0), Relaxed);
        self.waiting_cap.store(waiting.unwrap_or(0), Relaxed);
    }

    pub fn open_connection(self: &Arc<Self>) -> Option<ConnPermit> {
        if take(&self.conns, self.max_connections(), 1) {
            Some(ConnPermit(self.clone()))
        } else {
            self.refused_connections.fetch_add(1, Relaxed);
            None
        }
    }

    /// A slot to serve one request; `waiting` requests have their own pool.
    pub fn slot(self: &Arc<Self>, waiting: bool) -> Option<Slot> {
        let (c, cap) = if waiting {
            (&self.waiting, self.max_waiting())
        } else {
            (&self.inflight, self.cfg.max_inflight)
        };
        if take(c, cap, 1) {
            Some(Slot {
                g: self.clone(),
                waiting,
            })
        } else {
            self.refused_busy.fetch_add(1, Relaxed);
            None
        }
    }

    /// Reserves `n` bytes of the shared buffer budget, or counts a refusal.
    pub fn reserve(self: &Arc<Self>, n: usize) -> Option<Reserved> {
        if take(&self.bytes, self.cfg.byte_budget, n) {
            self.bytes_high.fetch_max(self.bytes.load(Relaxed), Relaxed);
            Some(Reserved { g: self.clone(), n })
        } else {
            self.refused_bytes.fetch_add(1, Relaxed);
            None
        }
    }

    pub fn connections(&self) -> usize {
        self.conns.load(Relaxed)
    }
    pub fn bytes_in_use(&self) -> usize {
        self.bytes.load(Relaxed)
    }
    pub fn bytes_high_water(&self) -> usize {
        self.bytes_high.load(Relaxed)
    }
    pub fn in_flight(&self) -> (usize, usize) {
        (self.inflight.load(Relaxed), self.waiting.load(Relaxed))
    }

    /// Budgets and counters for `core.health`. Counts and sizes only.
    pub fn snapshot(&self) -> Value {
        let c = |a: &AtomicU64| a.load(Relaxed);
        json!({
            "connections": {"open": self.connections(), "max": self.max_connections(), "refused": c(&self.refused_connections), "accept_errors": c(&self.accept_errors)},
            "in_flight": {"now": self.in_flight().0, "max": self.cfg.max_inflight,
                "waiting_now": self.in_flight().1, "waiting_max": self.max_waiting(), "refused_busy": c(&self.refused_busy)},
            "bytes": {"in_use": self.bytes_in_use(), "high_water": self.bytes_high_water(), "budget": self.cfg.byte_budget, "refused": c(&self.refused_bytes)},
            "frames": {"too_large": c(&self.frames_too_large), "malformed": c(&self.frames_malformed),
                "truncated": c(&self.frames_truncated), "read_timeouts": c(&self.frame_timeouts),
                "write_timeouts": c(&self.write_timeouts), "replies_too_large": c(&self.replies_too_large)},
            "inputs_too_large": c(&self.inputs_too_large),
            "frame_bytes": {"control": seyal_protocol::limits::CONTROL_FRAME_BYTES, "metadata": seyal_protocol::limits::METADATA_FRAME_BYTES,
                "screen": seyal_protocol::limits::SCREEN_FRAME_BYTES, "input_message": seyal_protocol::limits::INPUT_MESSAGE_BYTES},
        })
    }
}

/// True for a request that waits (`seyal_protocol::limits::request_waits`): classified by method
/// (`WAITING_METHODS`) plus the few parameters that start or skip a wait (`agent.start
/// wait_ready`, `agent.delegate prompt`, `agent.cancel wait_ms: 0`), so neither a default wait
/// hides in the control pool nor a `timeout_ms` on any other method opens the waiting pool. The
/// MCP adapter uses the same function.
pub fn waits(method: &str, params: &serde_json::Value) -> bool {
    seyal_protocol::limits::request_waits(method, params)
}

/// Waits that only observe (they change nothing when they end early) and so end when their caller
/// is gone or its token is revoked. Every other waiting method runs to completion or to its own
/// timeout whatever the caller does: a remote execution or copy, a script, a prompt send must not
/// be killed half way because a client left.
pub const CANCELLED_WITH_CALLER: &[&str] = &[
    "events.poll",
    "screen.sync",
    "session.wait",
    "job.wait",
    "job.match",
    "request.wait",
    "agent.wait",
    "agent.await",
    "agent.wait_regex",
    "agent.prompt",
];

/// True when `method`'s wait ends with its caller (see [`CANCELLED_WITH_CALLER`]).
pub fn ends_with_caller(method: &str) -> bool {
    CANCELLED_WITH_CALLER.contains(&method)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> Arc<Gauges> {
        Arc::new(Gauges::new(ServerLimits {
            max_connections: 2,
            max_inflight: 1,
            max_waiting: 1,
            byte_budget: 100,
        }))
    }

    #[test]
    fn caps_a_person_set_replace_the_built_in_ones_and_none_restores_them() {
        let g = small();
        g.set_caps(Some(1), Some(2));
        let first = g.open_connection().expect("first");
        assert!(g.open_connection().is_none(), "cap of 1");
        let w = (g.slot(true).unwrap(), g.slot(true).unwrap());
        assert!(g.slot(true).is_none(), "waiting cap of 2");
        drop((first, w));
        g.set_caps(None, None);
        assert_eq!((g.max_connections(), g.max_waiting()), (2, 1));
        assert_eq!(g.snapshot()["connections"]["max"], 2);
    }

    #[test]
    fn only_waiting_methods_end_with_their_caller() {
        for m in CANCELLED_WITH_CALLER {
            assert!(waits(m, &json!({})), "{m} is not a waiting method");
        }
        // Mutations and external work never end with the caller.
        for m in [
            "remote.exec",
            "remote.write_file",
            "host.exec",
            "host.api",
            "host.copy_to",
            "host.copy_from",
            "script.invoke",
            "gate.run",
            "tool.call",
        ] {
            assert!(!ends_with_caller(m), "{m} must run to completion");
        }
    }

    #[test]
    fn every_budget_is_exact_and_released() {
        let g = small();
        let (a, b) = (g.open_connection(), g.open_connection());
        assert!(a.is_some() && b.is_some() && g.open_connection().is_none());
        drop(a);
        assert!(g.open_connection().is_some());
        let s = g.slot(false);
        assert!(s.is_some() && g.slot(false).is_none());
        assert!(g.slot(true).is_some(), "waiters have their own pool");
        let r = g.reserve(100);
        assert!(r.is_some(), "exactly at the budget is accepted");
        assert!(g.reserve(1).is_none(), "one byte over is refused");
        assert_eq!(g.bytes_high_water(), 100);
        drop(r);
        assert_eq!(g.bytes_in_use(), 0);
        assert!(g.reserve(101).is_none());
        assert_eq!(g.snapshot()["bytes"]["refused"], 2);
    }

    #[test]
    fn waiting_requests_are_those_the_contract_names() {
        for m in ["events.poll", "screen.sync", "agent.prompt", "job.wait"] {
            assert!(waits(m, &json!({})), "{m}");
        }
        // Not by its parameters: a short timeout does not make a control call a waiter.
        assert!(!waits("core.info", &json!({})));
        assert!(!waits("session.send_text", &json!({})));
    }
}
