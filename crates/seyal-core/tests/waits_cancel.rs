//! F10 follow-up (#66, #89): a waiting request ends promptly when its caller is gone (the
//! connection closed, or its token was revoked), and a cursor ahead of the service is answered at
//! once. Waits ask for 60 s; every bound here is a failure deadline, never an expected duration.
mod common;

use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_client::{Client, ClientError};
use seyal_core::{
    limits::{Gauges, ServerLimits},
    runtime::Runtime,
    server,
};
use seyal_protocol::Request;

/// Far below the 60 s the waits ask for, far above any loaded machine's scheduling delay.
const PROMPT: Duration = Duration::from_secs(20);

fn until(what: &str, mut f: impl FnMut() -> bool) -> Duration {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < PROMPT,
            "timed out waiting for {what} (a 60 s wait was still holding it)"
        );
        thread::sleep(Duration::from_millis(5));
    }
    start.elapsed()
}

fn serve(rt: &Arc<Runtime>, name: &str) -> (PathBuf, Arc<Gauges>) {
    let g = Arc::new(Gauges::new(ServerLimits::default()));
    let sock = common::unique_socket(name);
    let (r, s, gg) = (rt.clone(), sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    until("the readiness probe to disconnect", || g.connections() == 0);
    (sock, g)
}

fn framed(id: u64, method: &str, params: Value) -> Vec<u8> {
    let body = serde_json::to_vec(&Request {
        id,
        method: method.into(),
        params,
    })
    .unwrap();
    let mut w = (body.len() as u32).to_be_bytes().to_vec();
    w.extend_from_slice(&body);
    w
}

fn sleeper(rt: &Arc<Runtime>) -> String {
    rt.call(
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 300"]}),
    )
    .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Connects, retrying while the listen queue is full (a burst of clients).
fn connect(sock: &std::path::Path) -> UnixStream {
    let start = Instant::now();
    loop {
        match UnixStream::connect(sock) {
            Ok(c) => return c,
            Err(e) => {
                assert!(start.elapsed() < PROMPT, "cannot connect: {e}");
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

fn at_baseline(g: &Gauges) -> bool {
    g.in_flight() == (0, 0) && g.connections() == 0 && g.bytes_in_use() == 0
}

/// The waiting calls the service makes cancellable, each asked to wait 60 s for nothing.
fn long_waits(rt: &Arc<Runtime>) -> Vec<(&'static str, Value)> {
    let s = sleeper(rt);
    let job = rt
        .call("job.start", json!({"argv": ["/bin/sh", "-c", "sleep 300"]}))
        .unwrap();
    let job = job["job"].as_str().unwrap().to_string();
    vec![
        (
            "events.poll",
            json!({"after": rt.last_seq(), "timeout_ms": 60_000}),
        ),
        ("screen.sync", json!({"sessions": [], "wait_ms": 60_000})),
        (
            "session.wait",
            json!({"session": s, "contains": "never", "timeout_ms": 60_000}),
        ),
        (
            "job.wait",
            json!({"job": job, "contains": "never", "timeout_ms": 60_000}),
        ),
    ]
}

#[test]
fn a_client_that_leaves_mid_wait_releases_slot_connection_and_bytes_promptly() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "leave");
    for (method, params) in long_waits(&rt) {
        let mut c = connect(&sock);
        c.write_all(&framed(1, method, params)).unwrap();
        until(&format!("{method} to be in flight"), || {
            g.in_flight().1 == 1
        });
        drop(c);
        let took = until(&format!("{method} to release its slot"), || at_baseline(&g));
        eprintln!("{method}: released {took:?} after the client closed");
    }
    // The pool is not poisoned: a fresh client waits and is answered.
    let mut d = Client::connect(&sock).unwrap();
    let r = d.call("events.poll", json!({"after": 0, "timeout_ms": 50}));
    assert!(r.is_ok());
    drop(d);
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn many_abandoned_waits_cannot_exhaust_the_waiting_slots() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "many");
    let limits = ServerLimits::default();
    // Fill every waiting slot with a client, then have all of them leave at once.
    let mut held = Vec::new();
    let head = rt.last_seq();
    for _ in 0..limits.max_waiting {
        let mut c = connect(&sock);
        c.write_all(&framed(
            1,
            "events.poll",
            json!({"after": head, "timeout_ms": 60_000}),
        ))
        .unwrap();
        held.push(c);
    }
    until("every waiting slot to be held", || {
        g.in_flight().1 == limits.max_waiting
    });
    drop(held);
    until("every slot, connection and byte to come back", || {
        at_baseline(&g)
    });
    // Churn: clients that connect, ask for a 60 s wait and leave, in a loop from several threads.
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let sock = sock.clone();
            thread::spawn(move || {
                for _ in 0..40 {
                    let mut c = connect(&sock);
                    let _ = c.write_all(&framed(
                        1,
                        "events.poll",
                        json!({"after": head, "timeout_ms": 60_000}),
                    ));
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    // Connections are taken in order, so once a later one is answered none of the churn is still
    // queued, where the gauges cannot see it.
    until("the service to reach the end of the queue", || {
        Client::connect(&sock).is_ok_and(|mut c| c.call("core.info", json!({})).is_ok())
    });
    until("the churn to leave nothing behind", || at_baseline(&g));
    // A legitimate wait is answered, not refused `busy`.
    let mut d = Client::connect(&sock).unwrap();
    d.call("events.poll", json!({"after": 0, "timeout_ms": 50}))
        .unwrap();
    drop(d);
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn a_cursor_ahead_of_the_service_gets_the_gap_answer_at_once() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "ahead");
    let mut c = Client::connect(&sock).unwrap();
    let start = Instant::now();
    let r = c
        .call(
            "events.poll",
            json!({"after": 1u64 << 40, "timeout_ms": 60_000}),
        )
        .unwrap();
    assert!(
        start.elapsed() < PROMPT,
        "an ahead cursor waited {:?}",
        start.elapsed()
    );
    assert_eq!(r["gap"], true);
    assert_eq!(r["gap_reason"], "ahead");
    assert_eq!(
        r["resync"]["actions"],
        json!(["layout.get", "session.list"])
    );
    assert_eq!(r["events"], json!([]));
    drop(c);
    until("the connection to end", || at_baseline(&g));
    // A cursor at the head still waits for the next event (and is woken by one).
    let last = rt.last_seq();
    let waiter = {
        let sock = sock.clone();
        thread::spawn(move || {
            Client::connect(&sock)
                .unwrap()
                .call("events.poll", json!({"after": last, "timeout_ms": 60_000}))
                .unwrap()
        })
    };
    until("the head-cursor poll to wait", || g.in_flight().1 == 1);
    rt.call("session.create", json!({"argv": ["/bin/sh", "-c", "true"]}))
        .unwrap();
    let r = waiter.join().unwrap();
    assert_eq!(r["gap"], false);
    assert!(!r["events"].as_array().unwrap().is_empty());
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn revoking_a_token_ends_its_in_flight_wait() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "revoke");
    // A wait that no event wakes (`token.revoke` emits one, which would end an `events.poll` by
    // itself): only the probe's token check can end it.
    let s = sleeper(&rt);
    let t = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "scopes": ["read"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    let a = c.call("core.auth", json!({"token": t["token"]})).unwrap();
    let waiter = thread::spawn(move || {
        let r = c.call(
            "session.wait",
            json!({"session": s, "contains": "never", "timeout_ms": 60_000}),
        );
        let next = c.call("core.info", json!({}));
        (r, next)
    });
    until("the wait to be in flight", || g.in_flight().1 == 1);
    rt.call("token.revoke", json!({"token_id": a["token_id"]}))
        .unwrap();
    let start = Instant::now();
    let (r, next) = waiter.join().unwrap();
    assert!(start.elapsed() < PROMPT, "the revoked wait kept running");
    match r {
        Err(ClientError::Service(e)) => assert_eq!(e.code, "auth_failed"),
        other => panic!("expected auth_failed, got {other:?}"),
    }
    // The connection stays closed to further requests, as for any revoked token.
    assert!(matches!(next, Err(ClientError::Service(e)) if e.code == "auth_failed"));
    until("the slot to come back", || g.in_flight() == (0, 0));
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn a_request_pipelined_behind_a_wait_is_not_mistaken_for_a_hang_up() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "pipelined");
    let mut c = UnixStream::connect(&sock).unwrap();
    // The poll waits at the head of the log: it can only end by its timeout.
    let mut both = framed(
        1,
        "events.poll",
        json!({"after": rt.last_seq(), "timeout_ms": 1500}),
    );
    both.extend(framed(2, "core.info", json!({})));
    let start = Instant::now();
    c.write_all(&both).unwrap();
    let first = seyal_protocol::read_frame(&mut c)
        .unwrap()
        .expect("a reply");
    // Only a lower bound: a wait cancelled by the queued request would answer in about 200 ms.
    assert!(
        start.elapsed() >= Duration::from_millis(1200),
        "the wait ended early ({:?}): the pipelined request was taken for a hang-up",
        start.elapsed()
    );
    assert!(matches!(first, seyal_protocol::Frame::Response(ref r) if r.id == 1 && r.ok));
    let second = seyal_protocol::read_frame(&mut c)
        .unwrap()
        .expect("a reply");
    assert!(matches!(second, seyal_protocol::Frame::Response(ref r) if r.id == 2 && r.ok));
    drop(c);
    until("the connection to end", || at_baseline(&g));
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn a_client_that_half_closes_after_sending_still_gets_the_answer_to_its_wait() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "half");
    let s = sleeper(&rt);
    for (method, params) in [
        (
            "events.poll",
            json!({"after": rt.last_seq(), "timeout_ms": 1000}),
        ),
        (
            "session.wait",
            json!({"session": s, "contains": "never", "timeout_ms": 1000}),
        ),
    ] {
        let mut c = UnixStream::connect(&sock).unwrap();
        let start = Instant::now();
        c.write_all(&framed(1, method, params)).unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        let f = seyal_protocol::read_frame(&mut c)
            .unwrap()
            .expect("a reply");
        assert!(
            start.elapsed() >= Duration::from_millis(800),
            "{method}: a half-closed client was treated as gone ({:?})",
            start.elapsed()
        );
        let seyal_protocol::Frame::Response(r) = f else {
            panic!("{method}: not a response");
        };
        assert!(r.ok, "{method}: {:?}", r.error);
    }
    until("the connections to end", || at_baseline(&g));
    rt.shutdown(Duration::from_secs(20));
}

const FAKE_SSH: &str = "#!/bin/sh\nfor last; do :; done\nexec sh -c \"$last\"\n";

#[test]
fn a_remote_mutation_runs_to_completion_when_its_caller_leaves() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("sywaits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ssh = dir.join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: set before this test starts any thread that reads it; no other test here runs ssh.
    unsafe { std::env::set_var("SEYAL_SSH", &ssh) };
    let rt = Runtime::new();
    let probe = json!({"host": "ok.example", "command": "true", "timeout_ms": 60_000});
    rt.call("remote.exec", probe).expect("the fake ssh answers");
    let (sock, g) = serve(&rt, "mutation");
    for (i, how) in ["close", "half-close"].into_iter().enumerate() {
        let marker = dir.join(format!("marker-{i}"));
        let mut c = connect(&sock);
        c.write_all(&framed(
            1,
            "remote.exec",
            json!({"host": "ok.example", "command": format!("sleep 1; touch {}", marker.display()), "timeout_ms": 60_000}),
        ))
        .unwrap();
        until("the remote call to be in flight", || g.in_flight().1 == 1);
        if how == "close" {
            drop(c);
        } else {
            c.shutdown(std::net::Shutdown::Write).unwrap();
            let f = seyal_protocol::read_frame(&mut c)
                .unwrap()
                .expect("a reply");
            let seyal_protocol::Frame::Response(r) = f else {
                panic!("not a response");
            };
            assert!(r.ok, "{how}: {:?}", r.error);
        }
        until(&format!("the marker after a {how}"), || marker.exists());
        until("the slot to come back", || at_baseline(&g));
    }
    rt.shutdown(Duration::from_secs(20));
    let _ = common::remove_own(&dir);
}

/// #470: with every wait slot held by agent readiness waits, a routine list or read and an
/// immediate `agent.cancel {wait_ms: 0}` are still served, and the cancel reaches the agent. The
/// cancel is its own request, not the cancellation of a JSON-RPC wait. Parameters decide the pool:
/// `agent.start` that waits for readiness takes a wait slot, never a control slot.
#[test]
fn routine_reads_and_an_immediate_cancel_are_served_while_readiness_waits_hold_every_wait_slot() {
    let rt = Runtime::new();
    let g = Arc::new(Gauges::new(ServerLimits {
        max_waiting: 2,
        max_inflight: 4,
        ..Default::default()
    }));
    let sock = common::unique_socket("adm");
    let (r, s, gg) = (rt.clone(), sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    until("the readiness probe to disconnect", || g.connections() == 0);

    let ws = rt.call("workspace.create", json!({"name": "adm"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    // An agent that says so when it is interrupted (a hard cancel is Ctrl-C); it never finishes.
    let script = "trap 'echo cancel-reached-agent' INT; while :; do sleep 1; done";
    rt.call(
        "agent.start",
        json!({"name": "worker", "argv": ["/bin/sh", "-c", script], "placement": "tab", "workspace": ws}),
    )
    .unwrap();
    // Every wait slot: callers waiting for the agent to finish.
    let mut waiters: Vec<UnixStream> = (0..2).map(|_| connect(&sock)).collect();
    for (i, w) in waiters.iter_mut().enumerate() {
        w.write_all(&framed(
            i as u64 + 1,
            "agent.wait",
            json!({"agents": ["worker"], "until": ["done"], "timeout_ms": 60_000}),
        ))
        .unwrap();
    }
    until("both waits to hold the wait slots", || g.in_flight().1 == 2);

    let mut c = Client::connect(&sock).unwrap();
    assert!(c.call("agent.list", json!({})).is_ok());
    assert!(c.call("agent.read", json!({"agent": "worker"})).is_ok());
    // Waiting for the cancel to take effect is a wait, and the wait pool is full.
    match c.call("agent.cancel", json!({"agent": "worker"})) {
        Err(ClientError::Service(e)) => assert_eq!(e.code, "busy"),
        other => panic!("a waiting cancel should find the wait pool full: {other:?}"),
    }
    // An immediate cancel is a control request: served, and the agent is interrupted.
    let r = c
        .call(
            "agent.cancel",
            json!({"agent": "worker", "wait_ms": 0, "hard": true}),
        )
        .unwrap();
    assert_eq!(r["method"], "interrupt", "{r}");
    let read_has = |text: &str| {
        rt.call("agent.read", json!({"agent": "worker"}))
            .is_ok_and(|v| v.to_string().contains(text))
    };
    until("the interrupt to reach the agent", || {
        read_has("cancel-reached-agent")
    });
    // A start that waits for readiness asks for a wait slot; without the wait it is control.
    match c.call(
        "agent.start",
        json!({"name": "second", "argv": ["/bin/sh", "-c", "sleep 300"], "placement": "tab", "workspace": ws, "wait_ready": true}),
    ) {
        Err(ClientError::Service(e)) => assert_eq!(e.code, "busy"),
        other => panic!("a readiness wait should not take a control slot: {other:?}"),
    }
    assert!(
        c.call(
            "agent.start",
            json!({"name": "third", "argv": ["/bin/sh", "-c", "sleep 300"], "placement": "tab", "workspace": ws}),
        )
        .is_ok()
    );
    // All of that happened while both waits were still outstanding.
    assert_eq!(
        g.in_flight().1,
        2,
        "the waits were still holding their slots"
    );
    drop(c);
    drop(waiters);
    until("the abandoned waits to release", || at_baseline(&g));
    rt.shutdown(Duration::from_secs(20));
}
