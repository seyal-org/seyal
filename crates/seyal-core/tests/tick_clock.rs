//! `schedule.tick` and `dispatch.tick` keep the daemon's own clock: a `now_ms` from a connection (a
//! token, the shared mcp profile) is refused, so it cannot fire an approved schedule early, expire
//! one, or step over dispatch quiet hours. Only the embedding application, in process, may set it.
mod common;

use serde_json::json;
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

const FAR_FUTURE: u64 = u64::MAX / 2;

#[test]
fn a_connection_cannot_set_the_scheduler_clock() {
    let rt = Runtime::with_state(Some(common::unique_dir("tick-clock").join("layout.json")));
    let id = rt
        .call(
            "schedule.add",
            json!({"name": "hourly", "action": "session.list", "every_ms": 3_600_000}),
        )
        .unwrap()["schedule"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("schedule.approve", json!({"id": id})).unwrap();

    let stopped = || {
        let list = rt.call("schedule.list", json!({})).unwrap();
        list[0]["stopped"].clone()
    };

    // A connection's clock is refused: nothing runs, nothing expires.
    let e = access::with_caller(Some(Caller::full()), || {
        rt.call("schedule.tick", json!({"now_ms": FAR_FUTURE}))
    })
    .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert!(stopped().is_null(), "an expiry was forced: {}", stopped());
    // Without a clock the same caller ticks normally, on the daemon's time.
    let r =
        access::with_caller(Some(Caller::full()), || rt.call("schedule.tick", json!({}))).unwrap();
    assert_eq!(r["ran"].as_array().map_or(0, Vec::len), 0, "{r}");

    // The embedding application can still drive the clock.
    let soon = now() + 3_600_001;
    let r = rt.call("schedule.tick", json!({"now_ms": soon})).unwrap();
    assert_eq!(r["ran"].as_array().map_or(0, Vec::len), 1, "{r}");
}

#[test]
fn a_connection_cannot_step_over_dispatch_quiet_hours() {
    let rt = Runtime::with_state(Some(
        common::unique_dir("tick-clock-dispatch").join("layout.json"),
    ));
    let hour = (now() / 3_600_000) % 24;
    rt.call(
        "dispatch.policy",
        json!({"mode": "auto", "confirm": true, "preset": {"kind": "x", "argv": ["/bin/sh"]},
               "quiet_hours": {"start_hour": hour, "end_hour": (hour + 1) % 24}}),
    )
    .unwrap();
    rt.call("task.create", json!({"title": "t", "prompt": "echo hi"}))
        .unwrap();

    // Quiet hours hold for a connection on the daemon's clock, and its own clock is refused.
    let r =
        access::with_caller(Some(Caller::full()), || rt.call("dispatch.tick", json!({}))).unwrap();
    assert_eq!(r["skipped"], "quiet hours (UTC)", "{r}");
    let e = access::with_caller(Some(Caller::full()), || {
        rt.call("dispatch.tick", json!({"now_ms": now() + 3 * 3_600_000}))
    })
    .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");

    // The embedding application can still drive the clock.
    let r = rt
        .call("dispatch.tick", json!({"now_ms": now() + 3 * 3_600_000}))
        .unwrap();
    assert_ne!(r["skipped"], "quiet hours (UTC)", "{r}");
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
