//! A small, hermetic form of the #134 scale check: many agents each have a caller waiting for
//! them, and one completion must reach its own waiter promptly while the runtime stays
//! responsive. The full gate (100–300 sessions, real harnesses) is run separately.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const AGENTS: usize = 20;
/// The screen shows work the whole time, so only a report can end a wait.
const WORKING: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn twenty_waiters_each_return_on_their_own_completion_and_the_runtime_stays_responsive() {
    let r = Runtime::new();
    for i in 0..AGENTS {
        ok(
            &r,
            "agent.start",
            json!({"name": format!("a{i}"), "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
        );
    }
    let begun = Instant::now();
    let waiters: Vec<_> = (0..AGENTS)
        .map(|i| {
            let r = r.clone();
            thread::spawn(move || {
                let v = ok(
                    &r,
                    "agent.wait",
                    json!({"agents": [format!("a{i}")], "until": ["idle"], "timeout_ms": 60_000}),
                );
                (Instant::now(), v)
            })
        })
        .collect();
    thread::sleep(Duration::from_millis(800));
    // With every wait outstanding, ordinary calls stay quick.
    let mut slowest = Duration::ZERO;
    let mut reported_at = vec![];
    for i in 0..AGENTS {
        let t = Instant::now();
        ok(&r, "agent.list", json!({}));
        slowest = slowest.max(t.elapsed());
        thread::sleep(Duration::from_millis(40));
        // Which agents have finished is known, so a waiter returning early is visible.
        ok(
            &r,
            "agent.report",
            json!({"agent": format!("a{i}"), "state": "working"}),
        );
        // Taken before the report, so no waiter can return earlier than this and be right.
        reported_at.push(Instant::now());
        ok(
            &r,
            "agent.report",
            json!({"agent": format!("a{i}"), "state": "idle", "reply": format!("done {i}")}),
        );
    }
    let mut worst = Duration::ZERO;
    for (i, w) in waiters.into_iter().enumerate() {
        let (returned, v) = w.join().unwrap();
        assert_eq!(v["satisfied"], true, "a{i}: {v}");
        assert_eq!(v["agents"][0]["state"], "idle", "a{i}: {v}");
        assert!(
            returned >= reported_at[i],
            "a{i} returned before its own completion"
        );
        worst = worst.max(returned - reported_at[i]);
    }
    eprintln!(
        "scale smoke: {AGENTS} agents, {:?} total, slowest agent.list {slowest:?}, worst completion-to-return {worst:?}",
        begun.elapsed()
    );
    assert!(
        slowest < Duration::from_millis(500),
        "agent.list took {slowest:?}"
    );
    assert!(
        worst < Duration::from_millis(1500),
        "a waiter lagged {worst:?}"
    );
}
