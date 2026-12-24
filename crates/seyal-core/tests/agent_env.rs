//! A child never inherits an agent identity (`SEYAL_AGENT_*`) from the daemon's environment
//! (BIN-07). The check runs in a child copy of this test whose environment holds the variable.
mod common;

use std::{
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn a_child_does_not_inherit_an_agent_identity_from_the_daemon_environment() {
    // The daemon's own environment is set for a child copy of this test, which does the check.
    if std::env::var_os("SEYAL_AGENT_INHERITED_PROBE").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_child_does_not_inherit_an_agent_identity_from_the_daemon_environment",
                "--nocapture",
            ])
            .env("SEYAL_AGENT_INHERITED_PROBE", "leak")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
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
