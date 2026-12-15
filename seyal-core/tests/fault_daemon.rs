//! F13 daemon crash with live clients. Fault point: the daemon process is killed (SIGKILL: no
//! shutdown path runs) while clients are connected, one of them inside a long request and one
//! mid-frame. Expected: every client ends with a typed link or unknown-outcome error (never a
//! hang, never a claimed success); the shell goes with the terminal; a restart over the stale
//! socket and lock serves a fresh client and restores the layout; no replayed request.
mod common;

use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_client::{Client, ClientError};

fn start(sock: &Path, state: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .env("SEYAL_STATE_DIR", state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only tests for existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_killed_daemon_ends_every_live_client_with_a_typed_error_and_a_restart_serves_a_fresh_one() {
    let d = common::unique_dir("daemon-crash");
    let sock = d.join("core.sock");
    let mut daemon = start(&sock, &d);
    common::wait_ready(&sock);

    let mut setup = Client::connect(&sock).unwrap();
    let ws = setup
        .call("workspace.create", json!({"name": "w"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let pidfile = d.join("shell.pid");
    let tab = setup
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", format!("echo $$ > {}; exec sleep 600", pidfile.display())]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_string();
    until("the shell to start", || {
        pidfile.exists() && !std::fs::read_to_string(&pidfile).unwrap().trim().is_empty()
    });
    let shell: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // Live clients: one inside a 60 s request, one idle, one mid-frame.
    let waiting = {
        let (sock, session) = (sock.clone(), session.clone());
        thread::spawn(move || {
            let mut c = Client::connect(&sock).unwrap();
            let t = Instant::now();
            let r = c.call(
                "session.wait",
                json!({"session": session, "contains": "never-appears", "timeout_ms": 60000}),
            );
            (r, t.elapsed())
        })
    };
    let mut idle = Client::connect(&sock).unwrap();
    idle.call("core.info", json!({})).unwrap();
    let mut mid = UnixStream::connect(&sock).unwrap();
    mid.write_all(&[0, 0, 0, 50, b'{']).unwrap();
    // Wait until the daemon has the request in flight (visible through a fourth, observing client).
    until("the long request to be in flight", || {
        setup
            .call("core.health", json!({}))
            .map(|h| h["limits"]["in_flight"]["waiting_now"] == 1)
            .unwrap_or(false)
    });

    // Fault point: the daemon dies.
    daemon.kill().unwrap();
    daemon.wait().unwrap();

    // The request that was in flight: sent whole, reply lost: unknown outcome, never success.
    let (r, took) = waiting.join().unwrap();
    match r {
        Err(ClientError::OutcomeUnknown(_) | ClientError::Link(_)) => {}
        other => panic!("the in-flight request ended as {other:?}"),
    }
    assert!(
        took < Duration::from_secs(55),
        "held {took:?}, near its own timeout"
    );
    // The idle one: its next call fails with a link error, not a hang or a stale answer.
    let e = idle.call("core.info", json!({})).unwrap_err();
    assert!(
        matches!(e, ClientError::Link(_) | ClientError::OutcomeUnknown(_)),
        "{e:?}"
    );
    // The mid-frame one sees end of stream.
    // (InvalidInput on macOS once the peer is gone; the read still reports the end)
    let _ = mid.set_read_timeout(Some(Duration::from_secs(60)));
    let mut b = [0u8; 8];
    assert!(matches!(
        std::io::Read::read(&mut mid, &mut b),
        Ok(0) | Err(_)
    ));
    // The shell was hung up with its terminal (no orphan).
    until("the shell to end", || !alive(shell));

    // Restart over the stale socket and lock: a fresh client is served, the layout is back, and
    // the killed daemon's request was not replayed (no second session, the one pane returns).
    assert!(
        sock.exists(),
        "the crash left no stale socket to recover from"
    );
    let mut daemon = start(&sock, &d);
    common::wait_ready(&sock);
    let mut fresh = Client::connect(&sock).unwrap();
    let l = fresh.call("layout.get", json!({})).unwrap();
    assert_eq!(l["model"]["panes"].as_array().unwrap().len(), 1, "{l}");
    assert!(fresh.call("core.info", json!({})).is_ok());
    // The old clients stay dead: a connection object is not revived by the restart.
    assert!(idle.call("core.info", json!({})).is_err());
    fresh.call("core.stop", json!({})).ok();
    let _ = daemon.wait();
}
