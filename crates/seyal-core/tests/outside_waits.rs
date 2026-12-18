//! F07: a slow or blocked outside party never holds a runtime lock.
//!
//! The runtime waits on things it does not control: a subprocess (job, plugin), the network (a
//! stub `ssh`), a PTY, an event long poll. Each wait is a place where a held lock would stall every
//! other caller for as long as the outside party takes. `lockrank::assert_none_held` aborts the
//! process, under `SEYAL_LOCK_RANK=1` (set by `tests/common`), if any of the waits below is entered
//! while a ranked lock is held. This test holds all of them open at once, then proves that actions
//! taking `st.gate`, the layout write lock, `sessions`, `settings` and `model` (five of the ten
//! ranked locks; `alerts`, `sx.config_keys`, `pane_tree`, `st.persist` and `more.save_written` are
//! not shown to be taken here) and the unranked domain locks (the job, plugin, request and agent
//! tables; the waiting session's own mutex) still finish promptly, that nothing was counted as a violation, and that
//! shutdown ends the waits.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    lockrank,
    runtime::{Runtime, SHUTDOWN_BOUND},
};

/// How long an unrelated action may take while the slow operations are in flight. The slow ones
/// last 60 s or more, so an action stuck behind one of them cannot finish inside this.
const PROMPT: Duration = Duration::from_secs(10);

fn wait_for_file(p: &Path) {
    let end = Instant::now() + Duration::from_secs(30);
    while !p.exists() {
        assert!(Instant::now() < end, "{} never appeared", p.display());
        thread::sleep(Duration::from_millis(5));
    }
}

/// A plugin whose action writes a marker and then sleeps; returns its state directory.
fn slow_plugin(r: &Arc<Runtime>, d: &Path) -> PathBuf {
    let dir = d.join("plug");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"name": "slowp", "version": "1", "actions": [
            {"name": "hang", "description": "starts, then sleeps", "argv": ["/bin/sh", "-c", "echo up > started; exec sleep 60"], "scope": "read", "timeout_ms": 120000}]})
        .to_string(),
    )
    .unwrap();
    let link = r.call("plugin.link", json!({"dir": dir})).unwrap();
    r.call(
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    )
    .unwrap();
    r.call("plugin.activate", json!({"name": "slowp"})).unwrap();
    PathBuf::from(link["state_dir"].as_str().unwrap())
}

/// Runs `r.call(method, params)` on its own thread and fails the test, naming the action, if it
/// has not returned within [`PROMPT`]: a stuck action must fail the test, not hang it.
fn prompt(r: &Arc<Runtime>, method: &'static str, params: Value) -> Value {
    let (tx, rx) = mpsc::channel();
    let r = r.clone();
    thread::spawn(move || {
        let _ = tx.send(r.call(method, params));
    });
    match rx.recv_timeout(PROMPT) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => panic!("{method}: {} {}", e.code, e.message),
        Err(_) => panic!("{method} did not return within {PROMPT:?} while slow operations ran"),
    }
}

#[test]
fn slow_outside_operations_hold_no_runtime_lock() {
    common::stub_ssh();
    let d = common::unique_dir("outside-waits");
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let base = lockrank::violations();

    // A PTY with a caller blocked in `session.wait`, a running job, a plugin process and an ssh
    // run: a PTY wait, a subprocess wait, and the network wait of a remote request.
    let s = r
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "echo ready; sleep 60"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    r.call("job.start", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
        .unwrap();
    let state = slow_plugin(&r, &d);
    let blocked: Vec<_> = [
        (
            "session.wait",
            json!({"session": s, "contains": "never-appears", "timeout_ms": 60000}),
        ),
        ("plugin.slowp.hang", json!({})),
        (
            "remote.exec",
            json!({"host": "stubhost-outside", "command": "true", "timeout_ms": 120000}),
        ),
    ]
    .into_iter()
    .map(|(m, p)| {
        let r = r.clone();
        thread::spawn(move || r.call(m, p))
    })
    .collect();
    // An event subscriber in a long poll.
    let after = r.last_seq();
    let poller = {
        let r = r.clone();
        thread::spawn(move || {
            let _ = r.events_after(after, Duration::from_secs(120));
        })
    };
    wait_for_file(&state.join("started"));
    wait_for_file(&common::ssh_started("stubhost-outside"));
    // The PTY wait has had time to block (it has no marker of its own); none of the four waiters
    // may have returned, or the measurements below would not be made beside a wait.
    thread::sleep(Duration::from_millis(200));
    assert!(
        blocked.iter().all(|b| !b.is_finished()) && !poller.is_finished(),
        "a slow operation ended before it was measured against"
    );

    // While all of that is in flight, actions that take five of the ranked locks still finish at once.
    // `workspace.create` takes `st.gate`, `model` and the layout write lock and writes the file;
    // `session.create` takes `sessions`; `settings.list` takes `settings`; `layout.get` reads the
    // model; `task.create` and `work.list` use the work store and its writer.
    let t0 = Instant::now();
    prompt(&r, "workspace.create", json!({"name": "during-waits"}));
    prompt(&r, "layout.get", json!({}));
    prompt(&r, "settings.list", json!({}));
    prompt(&r, "task.create", json!({"title": "during waits"}));
    prompt(&r, "work.list", json!({}));
    prompt(&r, "session.list", json!({}));
    // Domain locks that are not ranked: the job table, the plugin table and the waiting session's
    // own mutex sit beside a wait in flight (a job, a plugin process, a PTY wait); the request and
    // agent tables have no wait in flight and are read to show nothing else holds them.
    prompt(&r, "job.list", json!({}));
    prompt(&r, "plugin.list", json!({}));
    prompt(&r, "request.list", json!({}));
    prompt(&r, "agent.list", json!({}));
    prompt(&r, "session.read", json!({"session": s}));
    let extra = prompt(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    prompt(
        &r,
        "session.close",
        json!({"session": extra["session"].as_str().unwrap()}),
    );
    let took = t0.elapsed();
    assert!(
        took < PROMPT,
        "unrelated actions took {took:?} while slow operations ran"
    );
    assert_eq!(
        lockrank::violations(),
        base,
        "a ranked lock was held across an outside wait"
    );

    // Shutdown ends every outside wait; none of them was holding anything it needed.
    let report = r.shutdown(SHUTDOWN_BOUND);
    assert_eq!(report.abandoned_ops, 0, "{report:?}");
    assert_eq!(report.abandoned_threads, 0, "{report:?}");
    common::join_within(poller, SHUTDOWN_BOUND);
    for b in blocked {
        b.join().unwrap().ok();
    }
    assert_eq!(lockrank::violations(), base, "violation during shutdown");
}
