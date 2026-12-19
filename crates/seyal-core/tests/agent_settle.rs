//! #134: a screen that matches no known text is not taken for an idle agent while it is still
//! changing. The stand-in redraws a timer made of words Seyal does not know (no "esc to
//! interrupt", no prompt text), which the old rule read as idle after 400 ms of quiet between
//! ticks. Such a screen reads `unknown` until it has stood still for `agent.settle_ms`; an agent
//! that reports its own state is not delayed.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn state(r: &Arc<Runtime>, agent: &str) -> String {
    ok(r, "agent.get", json!({"agent": agent}))["state"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

/// Redraws `tick N` ten times a second for 8 seconds, then stops at a plain prompt.
const TICKING: &str = "i=0; while [ $i -lt 80 ]; do i=$((i+1)); printf '\\rtick %s' $i; sleep 0.1; done; printf '\\n> '; sleep 300";

#[test]
fn a_changing_screen_with_no_known_text_never_reads_idle_then_settles() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "ticker", "kind": "generic", "argv": ["/bin/sh", "-c", TICKING]}),
    );
    // While the timer advances every 100 ms (far inside the 1500 ms window) the state is never
    // idle. It is unknown at least once: the screen has text, but nothing says what it means.
    let end = Instant::now() + Duration::from_secs(4);
    let mut unknown = false;
    while Instant::now() < end {
        let s = state(&r, "ticker");
        assert_ne!(s, "idle", "a screen that is still changing read idle");
        unknown |= s == "unknown";
        thread::sleep(Duration::from_millis(50));
    }
    assert!(unknown, "the state was never reported as unknown");
    // Once the timer stops, the same screen settles to idle, observed.
    until("the stopped screen to settle", || {
        (state(&r, "ticker") == "idle").then_some(())
    });
    let v = ok(&r, "agent.get", json!({"agent": "ticker"}));
    assert_eq!(v["source"], "observed", "{v}");
}

#[test]
fn a_waiter_is_not_released_by_a_changing_screen_and_is_by_a_settled_one() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "ticker", "kind": "generic", "argv": ["/bin/sh", "-c", TICKING]}),
    );
    // A short wait with the default targets times out: unknown is not a target.
    let t = ok(
        &r,
        "agent.wait",
        json!({"agents": ["ticker"], "timeout_ms": 2500}),
    );
    assert_eq!(t["satisfied"], false, "{t}");
    assert_eq!(t["timed_out"], true, "{t}");
    // A wait that is allowed to outlast the timer returns idle after it stops.
    let w = ok(
        &r,
        "agent.wait",
        json!({"agents": ["ticker"], "timeout_ms": 30_000}),
    );
    assert_eq!(w["satisfied"], true, "{w}");
    assert_eq!(w["agents"][0]["state"], "idle", "{w}");
}

#[test]
fn the_settle_window_is_a_setting_with_a_bounded_range() {
    let r = Runtime::new();
    let all = ok(&r, "settings.list", json!({}));
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "agent.settle_ms")
        .expect("agent.settle_ms is a setting");
    assert_eq!(row["default"], 1500);
    for bad in [199, 30_001] {
        assert!(
            r.call(
                "settings.set",
                json!({"key": "agent.settle_ms", "value": bad})
            )
            .is_err(),
            "{bad} is outside the range"
        );
    }
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 300}),
    );
}
