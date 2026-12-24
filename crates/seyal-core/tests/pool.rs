//! Worker pool bounds, wait clamping and non-blocking scheduler (core-sec items 7 and 8).
//! Its own binary: the pool is process-wide and these tests saturate it.
mod common;

use std::{
    sync::{Arc, Barrier, Mutex, mpsc},
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::{events::sched, platform::now_ms, pool, runtime::Runtime};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Takes the lock and waits for work left by an earlier test (abandoned calls run to their end).
fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    let g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Abandoned calls run to their end, which takes longer on a loaded machine: wait generously
    // and fail loudly rather than start on a pool that is still busy.
    let end = Instant::now() + Duration::from_secs(180);
    while pool::load() != (0, 0) {
        assert!(
            Instant::now() < end,
            "earlier work never drained: {:?}",
            pool::load()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        pool::load(),
        (0, 0),
        "the pool never went idle between tests"
    );
    g
}

/// Every worker has started its task and the queue is empty. (A worker counts as running from
/// the moment it is spawned, before it has taken its task, so the running count alone is not
/// enough; under load the gap is long enough to overfill the queue.)
fn all_workers_hold_a_task() {
    let end = Instant::now() + Duration::from_secs(60);
    while pool::load() != (pool::MAX_WORKERS, 0) {
        assert!(
            Instant::now() < end,
            "workers never started: {:?}",
            pool::load()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn wait_timeouts_are_clamped_in_one_place() {
    assert_eq!(pool::wait_ms(Some(u64::MAX), 1), pool::MAX_WAIT_MS);
    assert_eq!(pool::wait_ms(None, 5_000), 5_000);
    assert_eq!(pool::wait_ms(Some(7), 5_000), 7);
    assert_eq!(pool::MAX_WAIT_MS, 600_000);
}

#[test]
fn the_pool_has_a_worker_cap_and_a_queue_limit() {
    let _g = exclusive();
    let gate = Arc::new(Barrier::new(pool::MAX_WORKERS + 1));
    let (done_tx, done_rx) = mpsc::channel();
    // Fill every worker with a task that holds until released.
    for _ in 0..pool::MAX_WORKERS {
        let (g, d) = (gate.clone(), done_tx.clone());
        pool::submit(move || {
            g.wait();
            let _ = d.send(());
        })
        .unwrap();
    }
    // Wait until they are all running, then fill the queue.
    all_workers_hold_a_task();
    assert_eq!(pool::load().0, pool::MAX_WORKERS);
    let (hold_tx, hold_rx) = mpsc::channel::<()>();
    let hold_rx = Arc::new(Mutex::new(hold_rx));
    for _ in 0..pool::MAX_QUEUED {
        let (h, d) = (hold_rx.clone(), done_tx.clone());
        pool::submit(move || {
            let _ = h.lock().map(|r| r.recv_timeout(Duration::from_secs(10)));
            let _ = d.send(());
        })
        .unwrap();
    }
    let e = pool::submit(|| {}).err().expect("the queue is full");
    assert_eq!(e.code, "busy");
    gate.wait(); // release the running tasks; queued ones now start
    drop(hold_tx); // and unblock the queued ones
    for _ in 0..pool::MAX_WORKERS + pool::MAX_QUEUED {
        done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}

#[test]
fn a_cancelled_queued_task_does_not_run() {
    let _g = exclusive();
    let gate = Arc::new(Barrier::new(pool::MAX_WORKERS + 1));
    for _ in 0..pool::MAX_WORKERS {
        let g = gate.clone();
        pool::submit(move || {
            g.wait();
        })
        .unwrap();
    }
    all_workers_hold_a_task();
    // Every worker is busy: this call queues, times out, and is abandoned before it starts.
    let ran = Arc::new(Mutex::new(false));
    let r2 = ran.clone();
    let out = pool::run_timeout(Duration::from_millis(100), move || {
        *r2.lock().unwrap() = true;
    })
    .unwrap();
    assert!(out.is_none(), "timed out");
    gate.wait();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !*ran.lock().unwrap(),
        "an abandoned queued task must not run"
    );
}

#[test]
fn a_slow_schedule_firing_never_blocks_the_scheduler_thread() {
    let _g = exclusive();
    let rt = Runtime::new();
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // A read action that blocks for 4s: it must run on the pool, not inline in tick. Whether tick
    // blocked is read from state, not from a stopwatch: had it run the action inline, the run would
    // already be recorded when tick returns.
    let runs_of = |rt: &Arc<Runtime>, id: &str| {
        rt.call("schedule.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["schedule"] == id)
            .unwrap()["runs"]
            .clone()
    };
    let at = now_ms() + 600;
    let r = rt
        .call(
            "schedule.add",
            json!({"name":"slow","action":"session.wait","params":{"session": s, "contains": "never-appears", "timeout_ms": 4000},"at_ms": at}),
        )
        .unwrap();
    let id = r["schedule"].as_str().unwrap().to_string();
    let first = sched::tick(&rt, at, false);
    assert_eq!(
        runs_of(&rt, &id),
        0,
        "tick ran the slow action inline: {first}"
    );
    // a second tick while it runs does not start another (per-schedule overlap protection)
    let second = sched::tick(&rt, at, false);
    assert_eq!(
        second["ran"][0]["outcome"]["skipped"], "previous firing still in flight",
        "{second}"
    );
    // it finishes in the background and is recorded once
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let l = rt.call("schedule.list", json!({})).unwrap();
        let row = l
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["schedule"] == id.as_str())
            .unwrap()
            .clone();
        if row["runs"] == 1 {
            break;
        }
        assert!(Instant::now() < end, "never finished: {row}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn script_invoke_times_out_and_abandons_cleanly() {
    let _g = exclusive();
    let rt = Runtime::new();
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // The inner call's own huge timeout is capped to the invoke's: it ends by itself.
    let t0 = Instant::now();
    let r = rt
        .call(
            "script.invoke",
            json!({"action":"session.wait","origin":"t","timeout_ms":150,
                "params":{"session": s, "contains": "never", "timeout_ms": 9_000_000_000u64}}),
        )
        .unwrap();
    // the inner wait and the invoke deadline are the same 150ms: either may report it
    assert!(
        r["value"]["timed_out"] == true || r["error"]["code"] == "timeout",
        "{r}"
    );
    // A failure bound far above the 150 ms deadline and below the 30 s the session would hold.
    assert!(t0.elapsed() < Duration::from_secs(20));
    // With no inner timeout of its own the invoke abandons the call at its deadline.
    let t0 = Instant::now();
    let r = rt
        .call(
            "script.invoke",
            json!({"action":"session.wait","origin":"t","timeout_ms":150,
                "params":{"session": s, "contains": "never"}}),
        )
        .unwrap();
    assert_eq!(r["error"]["code"], "timeout", "{r}");
    // A failure bound far above the 150 ms deadline and below the 30 s the session would hold.
    assert!(t0.elapsed() < Duration::from_secs(20));
}
