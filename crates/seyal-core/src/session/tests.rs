use super::*;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

fn text(s: &Screen) -> String {
    s.rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|c| if c.text.is_empty() { " " } else { &c.text })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn wait_for(s: &Session, needle: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    while Instant::now() < end {
        if text(&s.snapshot().screen).contains(needle) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[cfg(unix)]
#[test]
fn explicit_child_working_directory_is_applied() {
    let dir = crate::test_support::root().join(format!("seyal-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let argv = vec!["/bin/pwd".to_owned()];
    let session = Session::spawn_with_env_cwd(&argv, 400, 24, Some(&dir), &[], || {}).unwrap(); // wide: a long path must not wrap
    assert!(
        wait_for(&session, &dir.to_string_lossy()),
        "{}",
        text(&session.snapshot().screen)
    );
    let _ = crate::test_support::remove_own(dir);
}

#[test]
fn runs_a_command_and_publishes_output() {
    let woke = Arc::new(AtomicU64::new(0));
    let w = woke.clone();
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "printf 'héllo \\344\\270\\226\\n'; exit 3".into(),
    ];
    let mut s = Session::spawn(&argv, 40, 5, move || {
        w.fetch_add(1, Ordering::Relaxed);
    })
    .unwrap();
    assert!(wait_for(&s, "héllo 世"));
    // The wake runs just after the snapshot is published, so allow it a moment.
    let wake_by = Instant::now() + Duration::from_secs(2);
    while woke.load(Ordering::Relaxed) == 0 && Instant::now() < wake_by {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(woke.load(Ordering::Relaxed) > 0);
    let end = Instant::now() + Duration::from_secs(5);
    while !s.snapshot().exited && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(s.snapshot().exited);
    assert_eq!(s.exit_status(), Some(3));
}

#[test]
fn resize_reaches_the_program() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "sleep 0.3; stty size; sleep 5".into(),
    ];
    let s = Session::spawn(&argv, 40, 5, || {}).unwrap();
    s.resize(50, 8).unwrap();
    assert!(wait_for(&s, "8 50"));
}

/// With the engine stalled (its wake callback is held) a flooding program fills the output
/// queue, so a `Stop` message cannot be queued: ending the session must still return. It once
/// hung (the stop was lost and the engine waited for a message that never came).
#[test]
fn terminating_and_dropping_a_session_whose_output_queue_is_full_returns() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    for terminate_first in [false, true] {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "yes 0123456789abcdef | head -c 500000000".into(),
        ];
        let released = Arc::new(AtomicBool::new(false));
        let gate = released.clone();
        let s = Session::spawn(&argv, 80, 24, move || {
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        // Declared after `s`, so it drops first: whichever way this iteration ends (a failed
        // assertion included), the engine's gate opens before `s` is dropped. Without it a
        // failing iteration hung forever: dropping `s` joins the engine thread, which was
        // still waiting for a gate only the rest of the test would have opened.
        struct Release(Arc<AtomicBool>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release = Release(released.clone());
        let chunks = Arc::new(AtomicU64::new(0));
        let counter = chunks.clone();
        s.set_tap(Some(Box::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        })));
        // The reader has stopped making progress with the queue full: it has produced at least
        // as many chunks as the queue holds and the count has not moved for 300 ms. (If a slow
        // machine fools this the test ends a session that is not stalled, which also has to
        // work. The bar is the queue's size, not a number above it: how many chunks the
        // engine took before it stalled varies with scheduling, and a bar the count could
        // never reach under load made the loop run to its deadline.)
        let end = Instant::now() + Duration::from_secs(60);
        let (mut last, mut since) = (0, Instant::now());
        loop {
            let now = chunks.load(Ordering::SeqCst);
            if now != last {
                (last, since) = (now, Instant::now());
            }
            if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
                break;
            }
            assert!(
                Instant::now() < end,
                "the output queue never filled (chunks seen: {last})"
            );
            thread::sleep(Duration::from_millis(5));
        }
        // The engine is released only after the stop has been attempted (a pause, not a
        // synchronisation: a slow machine can only make the pause too short, in which case the
        // session is simply ended without a full queue).
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            if terminate_first {
                s.terminate();
            }
            drop(s);
            let _ = tx.send(());
        });
        thread::sleep(Duration::from_millis(300));
        released.store(true, Ordering::SeqCst);
        rx.recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| {
                panic!(
                    "ending a session with a full queue hung (terminate first: {terminate_first})"
                )
            });
    }
}

/// A quiet descendant can keep the PTY slave open after its parent exits. Closing the session
/// must cancel the reader directly rather than waiting for EOF from that descendant.
#[cfg(unix)]
#[test]
fn closing_a_session_does_not_wait_for_a_quiet_slave_holder() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "sleep 30 & echo session-ready; exit 0".into(),
    ];
    let session = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&session, "session-ready"));

    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        drop(session);
        let _ = tx.send(());
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)),
        Ok(()),
        "session close waited for the descendant to release the PTY slave"
    );
}

/// A child that ignores the initial hangup must be escalated and reaped when its session closes.
#[cfg(unix)]
#[test]
fn closing_a_session_escalates_and_reaps_a_child_that_ignores_hangup() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "trap '' HUP; echo child-ready; while :; do sleep 1; done".into(),
    ];
    let session = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&session, "child-ready"));
    let pid = session.pids().0.unwrap() as i32;
    let cleanup = session.child.cleanup_probe();
    drop(session);
    let end = Instant::now() + Duration::from_secs(5);
    while !cleanup.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        cleanup.is_finished(),
        "cleanup supervisor did not reap PID {pid}"
    );
    assert!(
        !crate::platform::sys::exists(pid),
        "child {pid} was not reaped"
    );
}

/// Setup fails after a real child has started and ignores the first HUP. The reserved supervisor
/// slot owns it through SIGKILL and reap even though no Session is ever returned.
#[cfg(unix)]
#[test]
fn a_post_spawn_setup_failure_is_supervised_and_reaped() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "trap '' HUP; echo child-ready; while :; do sleep 1; done".into(),
    ];
    let spawned = crate::pty::spawn(&argv, 80, 24, None, &[]).unwrap();
    let pid = spawned.child.process_id().unwrap() as i32;
    let mut reader = std::fs::File::from(spawned.pty.duplicate_master().unwrap());
    let mut bytes = [0u8; 1024];
    let mut output = Vec::new();
    let end = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while !ready && Instant::now() < end {
        match reader.read(&mut bytes) {
            Ok(n) => {
                output.extend_from_slice(&bytes[..n]);
                ready = String::from_utf8_lossy(&output).contains("child-ready");
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("could not read child readiness: {error}"),
        }
    }
    assert!(ready, "the child did not reach its HUP handler");
    let cleanup = spawned.child.cleanup_probe();
    super::FAIL_AFTER_CHILD_START.with(|fail| fail.set(true));
    let result = Session::from_spawned(spawned, false, 80, 24, &[], None, || {});
    assert!(result.is_err(), "the setup seam did not fire");

    let end = Instant::now() + Duration::from_secs(5);
    while !cleanup.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        cleanup.is_finished(),
        "the reserved cleanup slot remained pending"
    );
    assert!(
        !crate::platform::sys::exists(pid),
        "child {pid} was not reaped"
    );
}

/// A competing reader consumes PTY readiness after the session reader has polled but before it
/// reads. The session reader must see WouldBlock, poll again, and still cancel while a daemonised
/// helper outside the session's process group keeps the slave open. Close signals only the direct
/// child, so both worker descriptors and that child are released before the helper is killed.
#[cfg(unix)]
#[test]
fn competing_reader_steals_readiness_without_pinning_cleanup() {
    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);
    let fixture = crate::test_support::unique_dir(&format!(
        "pty-reader-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    struct RemoveFixture(std::path::PathBuf);
    impl Drop for RemoveFixture {
        fn drop(&mut self) {
            let _ = crate::test_support::remove_own(&self.0);
        }
    }
    let _remove_fixture = RemoveFixture(fixture.clone());
    let gate_path = fixture.join("go");
    let helper_pid_path = fixture.join("helper-pid");
    let shell_quote =
        |path: &std::path::Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        format!(
            "trap '' HUP; perl -MPOSIX -e 'POSIX::setsid() or die \"setsid failed\"; exec @ARGV or die \"exec failed\"' /bin/sleep 30 & echo $! > {}; while [ ! -e {} ]; do sleep 0.01; done; printf readiness; exec sleep 30",
            shell_quote(&helper_pid_path),
            shell_quote(&gate_path)
        ),
    ];
    let rt = crate::runtime::Runtime::new();
    let id = rt
        .call("session.create", serde_json::json!({"argv": argv}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let session = rt.session(&id).unwrap();
    let child_pid = session.pids().0.unwrap() as i32;
    let cleanup = session.child.cleanup_probe();
    let pause = crate::pty::ReaderReadyPause::install(session.reader_fd);
    let mut competitor = std::fs::File::from(session.handoff_parts().unwrap().0);
    struct Unpause(Arc<crate::pty::ReaderReadyPause>);
    impl Drop for Unpause {
        fn drop(&mut self) {
            self.0.release();
        }
    }
    let _unpause = Unpause(pause.clone());

    let end = Instant::now() + Duration::from_secs(5);
    let helper_pid = loop {
        if let Ok(text) = std::fs::read_to_string(&helper_pid_path)
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            break pid;
        }
        assert!(Instant::now() < end, "the quiet helper did not start");
        thread::sleep(Duration::from_millis(1));
    };
    struct KillHelper(i32);
    impl Drop for KillHelper {
        fn drop(&mut self) {
            let _ = crate::platform::sys::signal(self.0, rustix::process::Signal::KILL);
        }
    }
    let _kill_helper = KillHelper(helper_pid);
    std::fs::write(&gate_path, b"go").unwrap();
    assert!(
        pause.wait_until_ready(Instant::now() + Duration::from_secs(5)),
        "the session reader never observed PTY readiness"
    );

    let mut stolen = Vec::new();
    let end = Instant::now() + Duration::from_secs(2);
    while !String::from_utf8_lossy(&stolen).contains("readiness") && Instant::now() < end {
        let mut buf = [0u8; 1024];
        match competitor.read(&mut buf) {
            Ok(n) if n > 0 => stolen.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1));
            }
            _ => thread::yield_now(),
        }
    }
    let stolen = String::from_utf8_lossy(&stolen).into_owned();
    assert!(
        stolen.contains("readiness"),
        "competing reader got {stolen:?}"
    );
    pause.release();
    let closed = rt.call("session.close", serde_json::json!({"session": id}));
    assert!(closed.is_ok(), "session.close failed: {closed:?}");

    let end = Instant::now() + Duration::from_secs(5);
    while !cleanup.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        cleanup.is_finished(),
        "reader or writer retained its cleanup slot"
    );
    assert!(
        !crate::platform::sys::exists(child_pid),
        "first child was not reaped"
    );
    let mut quiet = [0u8; 1];
    match competitor.read(&mut quiet) {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        other => panic!("the helper no longer holds the slave open: {other:?}"),
    }

    let second_id = rt
        .call(
            "session.create",
            serde_json::json!({"argv": ["/bin/sh", "-c", "exit 0"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let second = rt.session(&second_id).unwrap();
    let second_pid = second.pids().0.unwrap() as i32;
    let second_cleanup = second.child.cleanup_probe();
    let second_closed = rt.call("session.close", serde_json::json!({"session": second_id}));
    assert!(
        second_closed.is_ok(),
        "second session.close failed: {second_closed:?}"
    );
    let end = Instant::now() + Duration::from_secs(5);
    while !second_cleanup.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(second_cleanup.is_finished(), "second child was not reaped");
    assert!(!crate::platform::sys::exists(second_pid));
    assert!(
        crate::platform::sys::exists(helper_pid),
        "helper was released too early"
    );
    match competitor.read(&mut quiet) {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        other => panic!("the quiet helper released the slave: {other:?}"),
    }
}

/// A handoff descriptor is duplicated atomically with close-on-exec, so an unrelated exec cannot
/// inherit the live terminal master.
#[cfg(target_os = "linux")]
#[test]
fn unrelated_child_does_not_inherit_a_live_pty_master() {
    let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 30".into()];
    let session = Session::spawn(&argv, 80, 24, || {}).unwrap();
    let original = session.pty.lock().unwrap().raw_fd().unwrap();
    let (master, _, _, _) = session.handoff_parts().unwrap();
    for (label, fd) in [
        ("original portable-pty master", original),
        (
            "handoff duplicate",
            std::os::fd::AsRawFd::as_raw_fd(&master),
        ),
    ] {
        let status = std::process::Command::new("/usr/bin/readlink")
            .arg(format!("/proc/self/fd/{fd}"))
            .status()
            .unwrap();
        assert!(
            !status.success(),
            "the unrelated exec inherited the {label}"
        );
    }
}

/// A stalled engine (held in its wake callback) cannot hang `click_move` or `hyperlink_at`:
/// each reports `EngineTimeout`. Before, both waited on `rx.recv()` with no bound.
#[test]
fn click_move_and_hyperlink_at_time_out_when_the_engine_is_stalled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "echo hi; sleep 30".into(),
    ];
    let released = Arc::new(AtomicBool::new(false));
    let (gate, entered) = (released.clone(), Arc::new(AtomicBool::new(false)));
    let inside = entered.clone();
    let s = Session::spawn(&argv, 40, 5, move || {
        inside.store(true, Ordering::SeqCst);
        while !gate.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
    })
    .unwrap();
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    let end = Instant::now() + Duration::from_secs(60);
    while !entered.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < end,
            "the engine never reached its wake callback"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let wait = Duration::from_millis(100);
    assert_eq!(s.click_move_within(1, 1, wait), Err(EngineTimeout));
    assert_eq!(s.hyperlink_at_within(1, 1, wait), Err(EngineTimeout));
    // Released, the engine answers again.
    released.store(true, Ordering::SeqCst);
    assert!(s.click_move_within(1, 1, Duration::from_secs(30)).is_ok());
    assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
}

/// F04/#58: unread child input (raw mode, no echo) once stalled the engine thread and hung
/// `drop`. The session lives on a worker so a regression fails on the timeouts, not a hang.
#[cfg(unix)]
#[test]
fn child_that_never_reads_input_does_not_stall_the_engine_or_the_drop() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "stty raw -echo; echo ready; exec sleep 60".into(),
    ];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&s, "ready"));
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for _ in 0..(crate::pty_input::INPUT_QUEUE * 4) {
            s.write_raw(vec![b'x'; 16 * 1024]);
        }
        let answered = s.hyperlink_at_within(1, 1, Duration::from_secs(10)).is_ok()
            && s.resize(100, 30).is_ok();
        let _ = tx.send(answered);
        drop(s);
        let _ = tx.send(true);
    });
    let wait = |secs| rx.recv_timeout(Duration::from_secs(secs));
    assert_eq!(wait(120), Ok(true), "the engine stopped answering");
    assert_eq!(wait(60), Ok(true), "dropping the session hung");
}

/// The same with a child that keeps writing: the engine queue is full, so queuing the request
/// itself must be bounded too (it once blocked in `send` forever).
#[test]
fn engine_requests_time_out_when_the_queue_is_full_and_the_engine_stalled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "yes 0123456789abcdef | head -c 8000000; sleep 30".into(),
    ];
    let released = Arc::new(AtomicBool::new(false));
    let gate = released.clone();
    let s = Arc::new(
        Session::spawn(&argv, 80, 24, move || {
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap(),
    );
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    let chunks = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = chunks.clone();
    s.set_tap(Some(Box::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        true
    })));
    // Wait until the reader has filled the queue and stopped.
    let end = Instant::now() + Duration::from_secs(60);
    let (mut last, mut since) = (0, Instant::now());
    loop {
        let now = chunks.load(Ordering::SeqCst);
        if now != last {
            (last, since) = (now, Instant::now());
        }
        if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
            break;
        }
        assert!(Instant::now() < end, "the output queue never filled");
        thread::sleep(Duration::from_millis(5));
    }
    // Run the requests off-thread: the failure deadline is the receive timeout, not a stopwatch
    // around the call.
    let (tx, rx) = std::sync::mpsc::channel();
    let me = s.clone();
    thread::spawn(move || {
        let wait = Duration::from_millis(100);
        // The same bounded path serves all seven callers; the timed variants take `wait`, the
        // public ones their 5 s default, so run those through the shared `ask` directly.
        let r = vec![
            me.click_move_within(1, 1, wait).is_err(),
            me.hyperlink_at_within(1, 1, wait).is_err(),
            me.ask(wait, |r| Msg::Search("x".into(), false, 1, r))
                .is_err(),
            me.ask(wait, |r| Msg::JumpPrompt(1, r)).is_err(),
            me.ask(wait, Msg::Copy).is_err(),
            me.ask(wait, |r| Msg::Image(1, r)).is_err(),
            me.ask(wait, |r| Msg::History(0, 10, false, false, r))
                .is_err(),
        ];
        let _ = tx.send(r);
    });
    let r = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("a request to a full, stalled engine hung");
    assert_eq!(r, vec![true; 7], "every kind of request times out: {r:?}");
    released.store(true, Ordering::SeqCst);
}

/// The shell side of the click tests: a prompt with its OSC 133 marks, some typed text, then
/// raw bytes copied into `file` (so the arrow keys the engine writes can be counted).
fn click_argv(file: &std::path::Path) -> [String; 3] {
    [
        "/bin/sh".to_string(),
        "-c".into(),
        format!(
            "printf '\\033]133;A\\007$ \\033]133;B\\007abcdef'; stty raw -echo; dd of={} bs=1 count=15 2>/dev/null; sleep 30",
            file.display()
        ),
    ]
}

/// A click that timed out must not move the cursor later (a retry would move it twice), and a
/// normal click does: five Left keys (15 bytes) for five cells.
#[test]
fn a_click_that_timed_out_writes_nothing_and_a_normal_click_moves_the_cursor() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = crate::test_support::unique_dir("click-cancel");
    // 1. Stalled engine: the click times out, then the engine is released.
    let stalled = dir.join("stalled");
    let released = Arc::new(AtomicBool::new(false));
    let gate = released.clone();
    let s = Session::spawn(&click_argv(&stalled), 40, 5, move || {
        while !gate.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
    })
    .unwrap();
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    thread::sleep(Duration::from_millis(300)); // the shell's output reaches the stalled engine
    assert_eq!(
        s.click_move_within(3, 0, Duration::from_millis(100)),
        Err(EngineTimeout)
    );
    released.store(true, Ordering::SeqCst);
    // Ordered after the abandoned click: once this answers, the click was handled (skipped).
    assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        std::fs::metadata(&stalled).map(|m| m.len()).unwrap_or(0),
        0,
        "an abandoned click wrote keys"
    );
    // 2. Normal engine: the same click moves the cursor.
    let normal = dir.join("normal");
    let t = Session::spawn(&click_argv(&normal), 40, 5, || {}).unwrap();
    assert!(wait_for(&t, "abcdef"));
    assert_eq!(t.click_move_within(3, 0, Duration::from_secs(30)), Ok(-5));
    let end = Instant::now() + Duration::from_secs(30);
    while std::fs::metadata(&normal).map(|m| m.len()).unwrap_or(0) < 15 {
        assert!(Instant::now() < end, "the arrow keys never arrived");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(&normal).unwrap(), b"\x1b[D".repeat(5));
}

#[test]
fn heavy_output_is_bounded_and_drop_cleans_up() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "yes 0123456789abcdef | head -c 50000000; echo DONE".into(),
    ];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&s, "DONE"));
    drop(s); // must return: threads joined, child gone
}

#[cfg(test)]
mod throughput {
    use super::*;
    use std::time::{Duration, Instant};

    /// Not an assertion of speed; prints the rate so regressions are visible. Run with --nocapture.
    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn output_throughput() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000; echo FINISHED".into()];
        let t = Instant::now();
        let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end
            && !s.snapshot().screen.rows.iter().any(|r| {
                r.iter()
                    .map(|c| c.text.as_str())
                    .collect::<String>()
                    .contains("FINISHED")
            })
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "throughput: {:.1} MiB/s ({:.2}s)",
            200_000_000.0 / 1048576.0 / secs,
            secs
        );
    }
}

#[cfg(test)]
mod feed_rate {
    use crate::engine::{api::Engine, vt::VtEngine};

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn engine_feed_rate() {
        let mut e = VtEngine::new(80, 24).unwrap();
        let line =
            b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678\n";
        let chunk: Vec<u8> = line
            .iter()
            .copied()
            .cycle()
            .take(16 * 1024 / line.len() * line.len())
            .collect();
        let t = std::time::Instant::now();
        let mut n = 0usize;
        while n < 200_000_000 {
            e.feed(&chunk);
            n += chunk.len();
        }
        eprintln!(
            "engine feed: {:.1} MiB/s",
            n as f64 / 1048576.0 / t.elapsed().as_secs_f64()
        );
    }
}

#[cfg(test)]
mod pty_rate {
    use std::io::Read;

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn raw_pty_read_rate() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000".into()];
        let mut sp = crate::pty::spawn(&argv, 80, 24, None, &[]).unwrap();
        let mut buf = vec![0u8; 1 << 20];
        let (mut total, mut reads) = (0usize, 0usize);
        let t = std::time::Instant::now();
        while let Ok(n) = sp.reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            total += n;
            reads += 1;
        }
        eprintln!(
            "raw pty: {:.1} MiB/s, avg read {} bytes",
            total as f64 / 1048576.0 / t.elapsed().as_secs_f64(),
            total / reads.max(1)
        );
    }
}
