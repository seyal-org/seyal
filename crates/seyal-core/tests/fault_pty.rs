//! F13 PTY lifecycle failure injection. Fault points: the PTY's output ends while the primary
//! child lives (EOF before exit); the primary exits while a descendant still holds the terminal
//! (exit before EOF); the program cannot be started (exec, mode; a missing working directory falls back to home by design). Every test
//! asserts what it leaves behind: descriptors back at the baseline, no child, no registered
//! pane. Serial, because descriptor counts are process-wide.
mod common;

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::{
    runtime::Runtime,
    session::{Session, Start},
};

fn serialized() -> MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

/// Open descriptors of this process (the directory listing's own descriptor is the same each time).
fn fds() -> usize {
    std::fs::read_dir("/dev/fd").unwrap().count()
}

/// The descriptor count with transient ones (a periodic background task opens a few for an
/// instant) filtered out: the lowest of many samples. "Restored" then means: back at or below it.
fn settled_fds() -> usize {
    (0..40)
        .map(|_| {
            thread::sleep(Duration::from_millis(3));
            fds()
        })
        .min()
        .unwrap()
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only tests for existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn sh(script: String) -> Session {
    Session::spawn(&["/bin/sh".into(), "-c".into(), script], 80, 24, || {}).unwrap()
}

fn path(p: &Path) -> String {
    p.display().to_string()
}

fn pid_of(s: &Session) -> i32 {
    i32::try_from(s.pids().0.expect("a child pid")).unwrap()
}

/// The seam for "output ended while the child lives": a session over a socket standing in for the
/// terminal master (the live-handoff path, `Session::adopt`) and a real child process. Closing
/// `our_end` is the end of output; the child's own life is separate. (A real PTY cannot show this
/// on macOS: a session leader holding its controlling terminal keeps the master open.)
struct Adopted {
    session: Session,
    our_end: Option<std::os::unix::net::UnixStream>,
    child: std::process::Child,
    fifo: std::path::PathBuf,
}

/// The helper child starts through perl; without it the two adopted-child tests say so and stop.
fn have_perl() -> bool {
    let ok = std::process::Command::new("perl")
        .arg("-v")
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        common::skipped("perl is not installed");
    }
    ok
}

fn adopted_child(dir: &Path, code: i32) -> Adopted {
    let fifo = dir.join("go");
    let cs = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path in this test's own directory.
    assert_eq!(unsafe { libc::mkfifo(cs.as_ptr(), 0o600) }, 0);
    // perl restores the default SIGHUP action before it execs the shell: `terminate` sends
    // SIGHUP, and under `nohup` the child would inherit an ignored one that no shell can undo.
    let child = std::process::Command::new("perl")
        .args(["-e", "$SIG{HUP} = 'DEFAULT'; exec @ARGV", "/bin/sh", "-c"])
        .arg(format!("read x < '{}'; exit {code}", path(&fifo)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (theirs, ours) = std::os::unix::net::UnixStream::pair().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let session = Session::adopt(theirs.into(), pid, 80, 24, b"", Start::default(), || {}).unwrap();
    Adopted {
        session,
        our_end: Some(ours),
        child,
        fifo,
    }
}

#[test]
fn eof_before_exit_is_not_reported_as_exit_and_the_child_stays_terminable() {
    if !have_perl() {
        return;
    }
    let _g = serialized();
    let baseline = settled_fds();
    let dir = common::unique_dir("eof-live");
    {
        let mut a = adopted_child(&dir, 0);
        let pid = i32::try_from(a.child.id()).unwrap();
        // Fault point: the output ends (the terminal's far end closes) while the child lives.
        drop(a.our_end.take());
        let s = &a.session;
        until("the output to end", || s.snapshot().output_ended);
        assert!(
            !s.snapshot().exited,
            "EOF alone was reported as the child exiting"
        );
        assert!(s.exit_code().is_none());
        assert!(alive(pid), "the child died on its own");
        // Idle polling is bounded: the reap loop backs off from 2 ms to 200 ms, so about a second
        // allows the doubling steps plus one check per 200 ms. (An upper bound: load only lowers it.)
        let before = seyal_core::session::REAP_CHECKS.load(Ordering::Relaxed);
        let window = Instant::now() + Duration::from_millis(1000);
        while Instant::now() < window {
            thread::sleep(Duration::from_millis(20));
        }
        let checks = seyal_core::session::REAP_CHECKS.load(Ordering::Relaxed) - before;
        assert!(
            checks <= 14,
            "{checks} reap checks in a second: not bounded"
        );
        assert!(!s.snapshot().exited && alive(pid));
        // Still terminable: terminate signals the child; once the test reaps it, the session
        // reports the exit (and only then).
        s.terminate();
        // A failure deadline only: this must be `terminate` ending the child, never the test.
        let end = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(st) = a.child.try_wait().unwrap() {
                break st;
            }
            assert!(
                Instant::now() < end,
                "terminate did not end the child within 60 s"
            );
            thread::sleep(Duration::from_millis(5));
        };
        assert!(
            !status.success(),
            "the child was not ended by terminate: {status:?}"
        );
        until("the exit to be known", || s.exit_code().is_some());
        assert!(!alive(pid));
    }
    until("descriptors leaked after EOF-before-exit", || {
        fds() <= baseline
    });
}

#[test]
fn a_later_natural_exit_after_eof_is_reaped_and_then_reported() {
    if !have_perl() {
        return;
    }
    let _g = serialized();
    let baseline = settled_fds();
    let dir = common::unique_dir("eof-later");
    {
        let mut a = adopted_child(&dir, 7);
        drop(a.our_end.take());
        until("the output to end", || a.session.snapshot().output_ended);
        assert!(!a.session.snapshot().exited);
        // The child exits by itself later: open the FIFO for writing.
        std::fs::write(&a.fifo, b"go\n").unwrap();
        assert_eq!(a.child.wait().unwrap().code(), Some(7));
        until("the natural exit to be reported", || {
            a.session.snapshot().exited
        });
        assert!(a.session.exit_code().is_some());
    }
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn exit_before_eof_with_a_descendant_on_the_terminal_ends_clean_and_never_reports_exit_early() {
    let _g = serialized();
    let baseline = settled_fds();
    let dir = common::unique_dir("exit-first");
    let pidfile = dir.join("grand");
    {
        // The shell starts a background sleep (it inherits the terminal and ignores hangup, which
        // the tty would otherwise send it) and exits with 3.
        let s = sh(format!(
            "trap '' HUP; sleep 300 & echo $! > '{}'; exit 3",
            path(&pidfile)
        ));
        until("the primary child to be reaped", || {
            s.exit_code() == Some(3)
        });
        let grand: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Fault point: the primary exited while a descendant is still alive. Whether the output
        // has ended by now depends on the platform's hangup rules (it has on macOS, not always on
        // Linux). What must hold at every observation: "exited" implies the output ended AND the
        // child was reaped; and the exit code is the primary's, not the descendant's.
        let holds = |s: &Session| {
            let snap = s.snapshot();
            assert!(
                !snap.exited || (snap.output_ended && s.exit_code() == Some(3)),
                "exited before the output ended or the child was reaped"
            );
            snap.exited
        };
        holds(&s);
        // The descendant is ended by this test, which releases the terminal.
        // SAFETY: a pid this test started; signalling it only ends the sleep.
        unsafe { libc::kill(grand, libc::SIGKILL) };
        until("the session to be exited", || holds(&s));
        assert_eq!(s.exit_code(), Some(3));
        // SAFETY: as above; the descendant must not outlive the test.
        unsafe { libc::kill(grand, libc::SIGKILL) };
        until("the descendant to be gone", || !alive(grand));
    }
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn a_program_that_cannot_be_started_is_an_error_and_leaves_nothing_behind() {
    let _g = serialized();
    let dir = common::unique_dir("spawn-fail");
    let not_exec = dir.join("plain");
    std::fs::write(&not_exec, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(
        &not_exec,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let cases: Vec<(&str, Vec<String>)> = vec![
        ("missing program", vec!["/nonexistent/prog".into()]),
        ("not executable", vec![path(&not_exec)]),
    ];
    let baseline = settled_fds();
    for _ in 0..3 {
        for (name, argv) in &cases {
            let r = Session::spawn(argv, 80, 24, || {});
            assert!(r.is_err(), "{name}: started");
        }
    }
    until("a failed start leaked descriptors", || fds() <= baseline);

    // Through the runtime: a refused start registers no session, no pane and no tab.
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let panes = |rt: &Arc<Runtime>| {
        rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
            .as_array()
            .unwrap()
            .len()
    };
    let sessions = |rt: &Arc<Runtime>| rt.call("session.list", json!({})).unwrap().to_string();
    let (p0, s0) = (panes(&rt), sessions(&rt));
    for argv in [json!(["/nonexistent/prog"]), json!([path(&not_exec)])] {
        for method in ["session.create", "tab.create"] {
            let e = rt.call(method, json!({"argv": argv}));
            assert!(e.is_err(), "{method} {argv} started");
        }
    }
    assert_eq!(
        (panes(&rt), sessions(&rt)),
        (p0, s0),
        "a refused start left state behind"
    );
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn repeated_start_and_stop_cycles_restore_the_descriptor_baseline() {
    let _g = serialized();
    let baseline = settled_fds();
    for _ in 0..20 {
        let s = sh("exec cat".into());
        let pid = pid_of(&s);
        s.type_text("x\n".into());
        drop(s);
        until("the child to be gone", || !alive(pid));
    }
    until("start/stop cycling leaked descriptors", || {
        fds() <= baseline
    });
}
