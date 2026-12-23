//! A child never inherits an agent identity (`SEYAL_AGENT_*`) from the daemon's environment
//! (BIN-07). Own binary: it sets a variable in this process before anything starts.
mod common;

use std::{
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn a_child_does_not_inherit_an_agent_identity_from_the_daemon_environment() {
    // `SEYAL_AGENT_*` in the daemon's own environment must not reach a child (BIN-07). The
    // variable is set before the runtime starts a child, in this process only.
    // SAFETY: this binary has this one test, and it sets the variable before any thread starts.
    unsafe { std::env::set_var("SEYAL_AGENT_INHERITED_PROBE", "leak") };
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name": "inh", "kind": "generic", "argv": ["/bin/sh", "-c",
            "echo probe=${SEYAL_AGENT_INHERITED_PROBE-unset}; sleep 120"]}),
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while !rt
        .call("agent.read", json!({"agent": "inh", "redact": false}))
        .unwrap()["text"]
        .as_str()
        .unwrap_or("")
        .contains("probe=")
    {
        assert!(Instant::now() < end, "no probe line");
        thread::sleep(Duration::from_millis(40));
    }
    let text = rt
        .call("agent.read", json!({"agent": "inh", "redact": false}))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("probe=unset"), "{text}");
}
