//! Strict expected-failure marker for confirmed, not yet fixed safety faults.
//!
//! A test proves a fault by writing the behaviour the design requires *after* the fix inside
//! [`known_fault`]. While the fault exists that closure panics: the marker prints one
//! `SEYAL-KNOWN-FAULT` line and the test passes, so CI stays green and the fault stays visible
//! and tracked. The day the closure stops panicking the marker fails the test, so a fix cannot go
//! unnoticed (a strict expected failure). Setup and every assertion that establishes the
//! precondition belong OUTSIDE the closure, so a setup error still fails the test.
//!
//! Every wrapper has an entry in `docs/design/agent-architecture.md`; removing the wrapper and
//! the entry is part of fixing the fault.

use std::panic::{AssertUnwindSafe, UnwindSafe, catch_unwind};

/// Runs `desired_behaviour` (what must hold once fault `id` is fixed). A panic confirms the fault
/// (reported with `reason` and the panic message); completing is itself a failure.
pub fn known_fault(id: &str, reason: &str, desired_behaviour: impl FnOnce() + UnwindSafe) {
    // The expected panic's own message is captured by the harness and hidden for a passing test.
    let outcome = catch_unwind(AssertUnwindSafe(desired_behaviour));
    match outcome {
        Err(payload) => {
            let observed = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_else(|| "(non-text panic)".into());
            let observed = observed.replace('\n', " | ");
            eprintln!("SEYAL-KNOWN-FAULT {id}: {reason} | observed: {observed}");
        }
        Ok(()) => panic!(
            "known fault {id} now passes: remove the known_fault wrapper and its entry in docs/design/agent-architecture.md"
        ),
    }
}
