//! Runtime shutdown and admission (F07): ordered, bounded, repeatable, and clean on every path.
//! Real PTYs, jobs, plugin processes, pool tasks and a stub `ssh` process.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Once,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    pool::{self, Class},
    runtime::{Runtime, SHUTDOWN_BOUND},
};

/// The pool's lanes are process-global, so two tests that fill the `Script` lane and then wait on
/// its running/queued counts would count each other's calls. They hold this for their whole body.
static SCRIPT_LANE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn script_lane() -> std::sync::MutexGuard<'static, ()> {
    SCRIPT_LANE.lock().unwrap_or_else(|p| p.into_inner())
}

fn rt_dir(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = common::unique_dir(name);
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}

fn session(r: &Arc<Runtime>, script: &str) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Puts a stub `ssh` first on PATH once for this binary (the tests are hermetic: nothing real is
/// contacted). It records that it started, then sleeps far longer than any test.
fn stub_ssh() -> PathBuf {
    static ONCE: Once = Once::new();
    let dir = common::root().join("stubbin");
    ONCE.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        let sh = dir.join("ssh");
        std::fs::write(
            &sh,
            format!(
                "#!/bin/sh\ntouch '{}'\nexec sleep 60\n",
                dir.join("ssh-started").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        // SAFETY: runs once, before any test thread of this binary reads PATH for ssh; the
        // process environment is only read afterwards.
        unsafe { std::env::set_var("PATH", path) };
    });
    dir
}

fn wait_for_file(p: &Path) {
    let end = Instant::now() + Duration::from_secs(30);
    while !p.exists() {
        assert!(Instant::now() < end, "{} never appeared", p.display());
        thread::sleep(Duration::from_millis(5));
    }
}

/// A plugin whose action starts a marker file and then sleeps; returns its state directory.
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
    let link = ok(r, "plugin.link", json!({"dir": dir}));
    ok(
        r,
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    );
    ok(r, "plugin.activate", json!({"name": "slowp"}));
    PathBuf::from(link["state_dir"].as_str().unwrap())
}

#[test]
fn shutdown_stops_every_kind_of_work_within_the_bound_and_twice_is_safe() {
    let _lane = script_lane();
    let bin = stub_ssh();
    let (r, d) = rt_dir("all");
    let layout = d.join("layout.json");

    // An active PTY, and a job that is running.
    let s = session(&r, "echo ready; sleep 60");
    let job = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    );
    assert!(job["job"].is_string(), "{job}");

    // Pool work, made deterministic: fill the Script lane (its running ceiling, all waiting on
    // the PTY), then add two more calls, which must queue.
    let invoke = |r: &Arc<Runtime>, s: &str| {
        let (r, s) = (r.clone(), s.to_string());
        thread::spawn(move || {
            r.call(
                "script.invoke",
                json!({"origin": "shutdown-test", "action": "session.wait", "params": {"session": s, "contains": "never-appears", "timeout_ms": 60000}, "timeout_ms": 60000}),
            )
        })
    };
    let lane = || {
        pool::lanes()
            .0
            .into_iter()
            .find(|(c, _, _)| *c == Class::Script)
            .map(|(_, running, queued)| (running, queued))
            .unwrap()
    };
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !f() {
            assert!(Instant::now() < end, "never happened: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let mut running_calls: Vec<_> = (0..Class::Script.max_running())
        .map(|_| invoke(&r, &s))
        .collect();
    until("lane running", &|| lane().0 == Class::Script.max_running());
    let queued_calls: Vec<_> = (0..2).map(|_| invoke(&r, &s)).collect();
    until("two queued", &|| lane().1 == 2);

    // A plugin operation and a remote request, both in flight.
    let state = slow_plugin(&r, &d);
    let (r2, r3) = (r.clone(), r.clone());
    let plugin = thread::spawn(move || r2.call("plugin.slowp.hang", json!({})));
    let remote = thread::spawn(move || {
        r3.call(
            "remote.exec",
            json!({"host": "stub-host", "command": "true", "timeout_ms": 120000}),
        )
    });
    wait_for_file(&state.join("started"));
    wait_for_file(&bin.join("ssh-started"));

    // An event subscriber blocked in a long poll.
    let after = r.last_seq();
    let (r4, polled) = (r.clone(), Arc::new(AtomicBool::new(false)));
    let p2 = polled.clone();
    let subscriber = thread::spawn(move || {
        let _ = r4.events_after(after, Duration::from_secs(120));
        p2.store(true, Ordering::SeqCst);
    });
    assert!(!polled.load(Ordering::SeqCst));

    let t0 = Instant::now();
    let report = r.shutdown(SHUTDOWN_BOUND);
    let took = t0.elapsed();
    assert!(took < SHUTDOWN_BOUND, "shutdown took {took:?}");
    assert_eq!(report.tasks_cancelled, 2, "two queued calls: {report:?}");
    assert_eq!(report.sessions_closed, 1, "{report:?}");
    assert_eq!(report.jobs_stopped, 1, "{report:?}");
    assert_eq!(report.abandoned_ops, 0, "{report:?}");
    assert_eq!(report.abandoned_threads, 0, "{report:?}");
    assert!(report.elapsed_ms < SHUTDOWN_BOUND.as_millis() as u64);

    // Every blocked caller came back.
    subscriber.join().unwrap();
    assert!(polled.load(Ordering::SeqCst));
    // The two queued calls were dropped before they started and say why; the four running ones
    // were released when their session closed.
    for q in queued_calls {
        let e = q.join().unwrap().expect_err("a queued call never ran");
        assert_eq!(e.code, "shutting_down", "{e:?}");
    }
    for c in running_calls.drain(..) {
        c.join().unwrap().ok();
    }
    let plugin_out = plugin.join().unwrap();
    let remote_out = remote.join().unwrap();
    // Cancelled, not completed: neither reports success.
    assert!(
        plugin_out
            .as_ref()
            .map_or(true, |v| v["status"] != json!(0)),
        "{plugin_out:?}"
    );
    assert!(remote_out.is_err(), "{remote_out:?}");

    // The layout was flushed while shutting down.
    assert!(layout.exists(), "layout flushed");

    // Closed: new work is refused with a typed code and changes nothing.
    let seq = r.last_seq();
    let before = std::fs::read(&layout).unwrap();
    assert_eq!(code(&r, "session.create", json!({})), "shutting_down");
    assert_eq!(code(&r, "layout.get", json!({})), "shutting_down");
    assert_eq!(
        code(&r, "job.start", json!({"argv": ["/bin/true"]})),
        "shutting_down"
    );
    assert_eq!(r.last_seq(), seq, "a refused call emits no event");
    assert_eq!(std::fs::read(&layout).unwrap(), before, "nothing persisted");
    assert!(r.session(&s).is_none(), "the PTY session is gone");

    // Twice is safe and returns the same report at once.
    // (No stopwatch: a second shutdown returns the stored report; a regression that hung would hang
    // this test, which the CI job timeout then ends.)
    assert_eq!(r.shutdown(SHUTDOWN_BOUND), report);
}

#[test]
fn a_failed_call_releases_admission_so_shutdown_finishes_clean() {
    let (r, _d) = rt_dir("fail");
    let seq = r.last_seq();
    // Parameter errors, unknown targets and unknown actions all unwind through the gate.
    assert_eq!(
        code(&r, "session.close", json!({"session": "s999"})),
        "not_found"
    );
    assert_eq!(code(&r, "session.close", json!({})), "invalid_params");
    assert_eq!(code(&r, "no.such.action", json!({})), "unknown_method");
    assert_eq!(r.last_seq(), seq, "failures emit no success event");
    let report = r.shutdown(SHUTDOWN_BOUND);
    assert_eq!(report.abandoned_ops, 0, "{report:?}");
    assert_eq!(code(&r, "session.list", json!({})), "shutting_down");
}

#[test]
fn concurrent_reads_writes_and_shutdown_never_deadlock() {
    let (r, _d) = rt_dir("stress");
    let first = session(&r, "sleep 60");
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel();
    let mut workers = vec![];
    for i in 0..8 {
        let (r, stop, done, tx) = (r.clone(), stop.clone(), done.clone(), tx.clone());
        let first = first.clone();
        workers.push(thread::spawn(move || {
            let mut refused = 0;
            while !stop.load(Ordering::SeqCst) {
                let calls: [(&str, Value); 4] = [
                    ("session.list", json!({})),
                    ("layout.get", json!({})),
                    ("session.read", json!({"session": first})),
                    ("work.list", json!({})),
                ];
                for (m, p) in calls {
                    match r.call(m, p) {
                        Ok(_) => {}
                        Err(e) if e.code == "shutting_down" => refused += 1,
                        Err(e) => panic!("{m}: {} {}", e.code, e.message),
                    }
                }
                if i % 2 == 0 {
                    // Writers: create and close a session.
                    match r.call(
                        "session.create",
                        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
                    ) {
                        Ok(v) => {
                            let id = v["session"].as_str().unwrap().to_string();
                            let _ = r.call("session.close", json!({"session": id}));
                        }
                        Err(e) if e.code == "shutting_down" => refused += 1,
                        Err(e) => panic!("create: {} {}", e.code, e.message),
                    }
                }
                done.fetch_add(1, Ordering::SeqCst);
            }
            let _ = tx.send(refused);
        }));
    }
    // Let real work happen first, then shut down in the middle of it.
    let end = Instant::now() + Duration::from_secs(30);
    while done.load(Ordering::SeqCst) < 16 {
        assert!(Instant::now() < end, "no progress");
        thread::sleep(Duration::from_millis(5));
    }
    let report = r.shutdown(SHUTDOWN_BOUND);
    assert_eq!(report.abandoned_ops, 0, "{report:?}");
    stop.store(true, Ordering::SeqCst);
    let mut refused = 0;
    for _ in 0..8 {
        refused += rx
            .recv_timeout(Duration::from_secs(30))
            .expect("a worker is stuck: deadlock");
    }
    assert!(refused > 0, "calls after shutdown are refused");
    for w in workers {
        w.join().unwrap();
    }
}

/// Measured behaviour (not a hope): a grandchild that escaped the job's group and environment and
/// keeps the job's output pipe open holds the job's reader threads. Shutdown still ends at its
/// bound, names them in `abandoned_threads`, and the process they belong to stays the owner's
/// business (the test kills it).
#[test]
fn a_grandchild_holding_a_jobs_pipe_open_holds_shutdown_only_to_its_bound() {
    let (r, d) = rt_dir("grandchild");
    let pidfile = d.join("grandchild.pid");
    let script = format!(
        "( perl -MPOSIX -e 'POSIX::setsid(); %ENV=(); open(F,\">\",q({})); print F $$; close F; exec q(/bin/sleep),q(120)' & ) ; sleep 30",
        pidfile.display()
    );
    ok(&r, "job.start", json!({"argv": ["/bin/sh", "-c", script]}));
    wait_for_file(&pidfile);
    let end = Instant::now() + Duration::from_secs(30);
    let pid: i32 = loop {
        if let Ok(t) = std::fs::read_to_string(&pidfile)
            && let Ok(p) = t.trim().parse()
        {
            break p;
        }
        assert!(Instant::now() < end, "no pid");
        thread::sleep(Duration::from_millis(5));
    };
    let bound = Duration::from_secs(2);
    let t0 = Instant::now();
    let report = r.shutdown(bound);
    let took = t0.elapsed();
    // SAFETY: signals the sleep process this test started; a stale pid fails with ESRCH.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    eprintln!("grandchild-held pipe: shutdown took {took:?}, {report:?}");
    assert!(report.abandoned_threads >= 1, "{report:?}");
    assert!(
        took < bound + Duration::from_secs(5),
        "shutdown took {took:?} for a {bound:?} bound"
    );
}

// ---- One kind of work at a time (F07) -------------------------------------------------------
//
// The combined test above proves the kinds shut down together. These prove each one stands on its
// own: with nothing else to release it, the work still ends inside the bound, is counted under its
// own report field only, leaves admission closed and changes nothing afterwards, and a second
// shutdown returns the stored report.

/// Shuts `r` down and checks what every kind of work must satisfy; returns the report.
fn shutdown_alone(r: &Arc<Runtime>, layout: &Path) -> seyal_core::runtime::ShutdownReport {
    let t0 = Instant::now();
    let report = r.shutdown(SHUTDOWN_BOUND);
    assert!(t0.elapsed() < SHUTDOWN_BOUND, "took {:?}", t0.elapsed());
    assert_eq!(report.abandoned_ops, 0, "{report:?}");
    assert_eq!(report.abandoned_threads, 0, "{report:?}");
    let (seq, before) = (r.last_seq(), std::fs::read(layout).ok());
    assert_eq!(code(r, "session.create", json!({})), "shutting_down");
    assert_eq!(
        code(r, "job.start", json!({"argv": ["/bin/true"]})),
        "shutting_down"
    );
    assert_eq!(r.last_seq(), seq, "a refused call emits no event");
    assert_eq!(std::fs::read(layout).ok(), before, "nothing persisted");
    assert_eq!(
        r.shutdown(SHUTDOWN_BOUND),
        report,
        "twice returns the same report"
    );
    report
}

#[test]
fn shutdown_alone_closes_an_active_pty() {
    let (r, d) = rt_dir("alone-pty");
    let s = session(&r, "echo ready; sleep 60");
    let report = shutdown_alone(&r, &d.join("layout.json"));
    assert_eq!(report.sessions_closed, 1, "{report:?}");
    assert_eq!(report.jobs_stopped, 0, "{report:?}");
    assert_eq!(report.tasks_cancelled, 0, "{report:?}");
    assert!(r.session(&s).is_none(), "the PTY session is gone");
}

#[test]
fn shutdown_alone_stops_a_running_job() {
    let (r, d) = rt_dir("alone-job");
    let job = ok(
        &r,
        "job.start",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    );
    assert!(job["job"].is_string(), "{job}");
    let report = shutdown_alone(&r, &d.join("layout.json"));
    assert_eq!(report.jobs_stopped, 1, "{report:?}");
    assert_eq!(report.sessions_closed, 0, "{report:?}");
    assert_eq!(report.tasks_cancelled, 0, "{report:?}");
}

#[test]
fn shutdown_alone_drops_a_queued_task_and_says_why() {
    let _lane = script_lane();
    let (r, d) = rt_dir("alone-queue");
    let s = session(&r, "sleep 60");
    let invoke = |r: &Arc<Runtime>, s: &str| {
        let (r, s) = (r.clone(), s.to_string());
        thread::spawn(move || {
            r.call(
                "script.invoke",
                json!({"origin": "shutdown-alone", "action": "session.wait", "params": {"session": s, "contains": "never-appears", "timeout_ms": 60000}, "timeout_ms": 60000}),
            )
        })
    };
    let lane = || {
        pool::lanes()
            .0
            .into_iter()
            .find(|(c, _, _)| *c == Class::Script)
            .map(|(_, running, queued)| (running, queued))
            .unwrap()
    };
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !f() {
            assert!(Instant::now() < end, "never happened: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let running: Vec<_> = (0..Class::Script.max_running())
        .map(|_| invoke(&r, &s))
        .collect();
    until("lane running", &|| lane().0 == Class::Script.max_running());
    let queued = invoke(&r, &s);
    until("one queued", &|| lane().1 == 1);
    let report = shutdown_alone(&r, &d.join("layout.json"));
    assert_eq!(report.tasks_cancelled, 1, "{report:?}");
    let e = queued.join().unwrap().expect_err("a queued call never ran");
    assert_eq!(e.code, "shutting_down", "{e:?}");
    for c in running {
        c.join().unwrap().ok();
    }
}

#[test]
fn shutdown_alone_releases_an_event_subscriber() {
    let (r, d) = rt_dir("alone-sub");
    let after = r.last_seq();
    let r2 = r.clone();
    let subscriber = thread::spawn(move || {
        let _ = r2.events_after(after, Duration::from_secs(120));
    });
    // Let the poll block before shutdown (a poll that has not started is refused, not woken).
    thread::sleep(Duration::from_millis(200));
    let report = shutdown_alone(&r, &d.join("layout.json"));
    subscriber.join().unwrap();
    assert_eq!(
        (
            report.sessions_closed,
            report.jobs_stopped,
            report.tasks_cancelled
        ),
        (0, 0, 0),
        "{report:?}"
    );
}

#[test]
fn shutdown_alone_cancels_a_plugin_operation() {
    let (r, d) = rt_dir("alone-plugin");
    let state = slow_plugin(&r, &d);
    let r2 = r.clone();
    let plugin = thread::spawn(move || r2.call("plugin.slowp.hang", json!({})));
    wait_for_file(&state.join("started"));
    let report = shutdown_alone(&r, &d.join("layout.json"));
    let out = plugin.join().unwrap();
    assert!(
        out.as_ref().map_or(true, |v| v["status"] != json!(0)),
        "cancelled, not completed: {out:?}"
    );
    assert_eq!(report.sessions_closed, 0, "{report:?}");
}

#[test]
fn shutdown_alone_cancels_a_remote_request() {
    let bin = stub_ssh();
    let (r, d) = rt_dir("alone-remote");
    let r2 = r.clone();
    let remote = thread::spawn(move || {
        r2.call(
            "remote.exec",
            json!({"host": "stub-host", "command": "true", "timeout_ms": 120000}),
        )
    });
    wait_for_file(&bin.join("ssh-started"));
    let report = shutdown_alone(&r, &d.join("layout.json"));
    assert!(remote.join().unwrap().is_err(), "cancelled, not completed");
    assert_eq!(report.jobs_stopped, 0, "{report:?}");
}
