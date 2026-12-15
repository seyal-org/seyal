//! Status precedence with evidence kept apart (AGT-013): a report decides the state while fresh,
//! then goes stale and the screen decides; process exit outranks both. Own binary: it sets the
//! report TTL for the process.
mod common;

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

#[test]
fn report_goes_stale_and_the_screen_and_process_decide() {
    // SAFETY: the only test in this binary; set before anything reads it.
    unsafe { std::env::set_var("SEYAL_AGENT_REPORT_TTL_SECS", "1") };
    let r = Runtime::new();
    let call = |m: &str, p: Value| r.call(m, p).unwrap_or_else(|e| panic!("{m}: {}", e.code));
    call(
        "agent.start",
        json!({"name": "s", "kind": "x", "argv": ["sh", "-c", "echo calm; sleep 3; exit 0"]}),
    );
    // unknown before any evidence: nothing on screen yet or just a banner, no report
    let g0 = call("agent.get", json!({"agent": "s"}));
    assert!(g0["report"].is_null());
    assert_eq!(g0["process"]["exited"], false);
    call(
        "agent.report",
        json!({"agent": "s", "state": "working", "seq": 1}),
    );
    let g = call("agent.get", json!({"agent": "s"}));
    assert_eq!(
        (g["state"].clone(), g["source"].clone()),
        (json!("working"), json!("reported"))
    );
    assert_eq!(g["report"]["stale"], false);
    // after the TTL the report no longer decides: the screen does, and the report says stale
    let end = Instant::now() + Duration::from_secs(5);
    let g = loop {
        let g = call("agent.get", json!({"agent": "s"}));
        if g["report"]["stale"] == true || Instant::now() > end {
            break g;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(g["report"]["stale"], true);
    assert_eq!(g["source"], "observed");
    assert_ne!(g["state"], "working");
    // the process ending is its own fact and wins over any report
    call(
        "agent.report",
        json!({"agent": "s", "state": "working", "seq": 2}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    let g = loop {
        let g = call("agent.get", json!({"agent": "s"}));
        if g["process"]["exited"] == true || Instant::now() > end {
            break g;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(g["process"]["exited"], true);
    assert_eq!(
        (g["state"].clone(), g["source"].clone()),
        (json!("done"), json!("observed"))
    );
}
