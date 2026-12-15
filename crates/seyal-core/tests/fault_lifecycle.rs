//! F13 lifecycle failure injection at the socket: authority published by a connection (a token
//! presented over `core.auth`) under failed, cut and abandoned requests; a socket directory
//! that is unsafe, a path that cannot be bound, stale and planted socket files; and shutdown or
//! a vanishing peer while requests are waiting. Each test says its fault point in a comment and
//! asserts the state the fault must (not) leave behind.
mod common;

use std::{
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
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

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn serve(rt: &Arc<Runtime>, name: &str) -> (PathBuf, Arc<Gauges>) {
    server::set_frame_timeout(Duration::from_millis(1000));
    let g = Arc::new(Gauges::new(ServerLimits::default()));
    let sock = common::unique_socket(name);
    let (r, s, gg) = (rt.clone(), sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    until("the readiness probe to disconnect", || g.connections() == 0);
    (sock, g)
}

fn code(e: &ClientError) -> String {
    e.kind()
        .map(|k| k.as_str().to_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

fn framed(method: &str, params: Value) -> Vec<u8> {
    let body = serde_json::to_vec(&Request {
        id: 1,
        method: method.into(),
        params,
    })
    .unwrap();
    let mut w = (body.len() as u32).to_be_bytes().to_vec();
    w.extend_from_slice(&body);
    w
}

fn issue(rt: &Arc<Runtime>, extra: Value) -> Value {
    let mut p = json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    rt.call("token.issue", p).unwrap()
}

fn spent(rt: &Arc<Runtime>) -> bool {
    rt.call("token.list", json!({})).unwrap()[0]["used"] == true
}

// ---- authority: published only by a request that ran, held only by its connection -----------

#[test]
fn a_failed_or_cut_authentication_publishes_no_authority_and_a_fresh_client_recovers() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "auth");
    let t = issue(&rt, json!({"scopes": ["read"], "single_use": true}));
    let secret = t["token"].as_str().unwrap().to_string();

    // Fault point 1: a wrong secret. Refused, the grant is not consumed, the connection gains nothing.
    let mut a = Client::connect(&sock).unwrap();
    let e = a
        .call("core.auth", json!({"token": "not-the-secret"}))
        .unwrap_err();
    assert_eq!(code(&e), "auth_failed");
    assert!(!spent(&rt), "a failed presentation consumed the grant");

    // Fault point 2: the authentication frame is cut at every byte (orderly close, then reset).
    // A request that never fully arrived never runs: the grant stays unspent.
    let full = framed("core.auth", json!({"token": secret}));
    for cut in 1..full.len() {
        let mut c = UnixStream::connect(&sock).unwrap();
        c.write_all(&full[..cut]).unwrap();
        drop(c);
    }
    until("the cut connections to close", || g.connections() == 1); // only `a` is left
    assert!(!spent(&rt), "a truncated core.auth consumed the grant");
    drop(a);

    // A fresh valid client recovers: it authenticates with the same secret, and is narrowed to it.
    let mut b = Client::connect(&sock).unwrap();
    b.call("core.auth", json!({"token": secret})).unwrap();
    assert!(spent(&rt));
    assert_eq!(
        code(
            &b.call("session.create", json!({"argv": ["/bin/sh", "-c", "true"]}))
                .unwrap_err()
        ),
        "denied"
    );
    b.call("session.list", json!({})).unwrap();

    // Disconnect revokes: the narrowing belonged to the connection. A new connection has
    // the ordinary same-user access again, and the spent grant cannot be presented again.
    drop(b);
    let mut c = Client::connect(&sock).unwrap();
    assert!(
        c.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]})
        )
        .is_ok()
    );
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&d.call("core.auth", json!({"token": secret})).unwrap_err()),
        "auth_failed"
    );
    // Nothing is left running: the session made above ends with the runtime.
    drop((c, d));
    rt.shutdown(Duration::from_secs(20));
}

#[test]
fn an_authentication_whose_reply_is_lost_is_spent_not_replayable() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "auth-lost");
    let t = issue(&rt, json!({"scopes": ["read"], "single_use": true}));
    let secret = t["token"].as_str().unwrap().to_string();
    // Fault point: the request arrives whole, the peer vanishes (reset) before it reads the reply.
    let mut c = UnixStream::connect(&sock).unwrap();
    c.write_all(&framed("core.auth", json!({"token": secret})))
        .unwrap();
    {
        use std::os::fd::AsRawFd;
        let l = libc::linger {
            l_onoff: 1,
            l_linger: 0,
        };
        // SAFETY: setsockopt on a descriptor this test owns, with a valid linger struct.
        unsafe {
            libc::setsockopt(
                c.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_LINGER,
                (&raw const l).cast(),
                size_of::<libc::linger>() as u32,
            )
        };
    }
    drop(c);
    until("the connection to end", || g.connections() == 0);
    // Whether the service ran it before or after the reset, a second presentation must not succeed
    // twice: either the grant is spent (the request ran) or this one is the first use.
    let mut d = Client::connect(&sock).unwrap();
    let first = d.call("core.auth", json!({"token": secret}));
    let mut e = Client::connect(&sock).unwrap();
    let second = e.call("core.auth", json!({"token": secret}));
    assert!(second.is_err(), "a single-use grant authenticated twice");
    assert!(first.is_ok() || spent(&rt));
}

// ---- the socket directory and path ---------------------------------------------------------

fn start_in_background(rt: Arc<Runtime>, sock: &Path) {
    let s = sock.to_path_buf();
    thread::spawn(move || {
        let _ = server::serve_with(rt, &s, &[]);
    });
    common::wait_ready(sock);
}

#[test]
fn an_unsafe_socket_directory_is_refused_before_anything_is_created_and_the_next_start_works() {
    let d = common::unique_dir("unsafe-dir");
    let sock = d.join("core.sock");
    // Fault point: the directory is writable by group and others.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777)).unwrap();
    let e = server::serve_with(Runtime::new(), &sock, &[]).unwrap_err();
    assert!(e.to_string().contains("writable by group or others"), "{e}");
    let names = |p: &Path| -> Vec<String> {
        std::fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    };
    assert!(
        names(&d).is_empty(),
        "a refused start left files: {:?}",
        names(&d)
    );
    // The refusal released the start lock: with the directory fixed the same path starts.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    start_in_background(Runtime::new(), &sock);
    assert_eq!(
        std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // A parent that is a file, not a directory: refused, nothing created.
    let file = d.join("a-file");
    std::fs::write(&file, b"x").unwrap();
    assert!(server::serve_with(Runtime::new(), &file.join("core.sock"), &[]).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"x");
}

#[test]
fn a_path_too_long_to_bind_is_a_clean_error_with_no_stray_files() {
    let mut d = common::unique_dir("long");
    // Each component is short enough for the file system; together they pass sun_path (104/108).
    for i in 0..4 {
        d = d.join(format!("{i}-{}", "x".repeat(30)));
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let sock = d.join("core.sock");
    assert!(sock.as_os_str().len() > 108);
    let e = server::serve_with(Runtime::new(), &sock, &[]).unwrap_err();
    assert!(!e.to_string().is_empty());
    let leftovers: Vec<String> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".sock") && !n.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "a failed bind left {leftovers:?}");
    // The failed start did not leave the singleton held: a normal path in this process starts.
    let ok = common::unique_socket("after-long");
    start_in_background(Runtime::new(), &ok);
}

#[test]
fn stale_and_planted_socket_paths_are_replaced_never_followed() {
    // A crashed daemon's socket (nobody listens): replaced.
    let d = common::unique_dir("stale");
    let sock = d.join("core.sock");
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    start_in_background(Runtime::new(), &sock);
    assert!(
        Client::connect(&sock)
            .unwrap()
            .call("core.info", json!({}))
            .is_ok()
    );

    // A planted symlink at the path, pointing at a precious file: the link is replaced, the
    // target is never opened, truncated or removed.
    let d = common::unique_dir("planted");
    let precious = d.join("precious");
    std::fs::write(&precious, b"keep me").unwrap();
    let sock = d.join("core.sock");
    std::os::unix::fs::symlink(&precious, &sock).unwrap();
    start_in_background(Runtime::new(), &sock);
    assert_eq!(std::fs::read(&precious).unwrap(), b"keep me");
    assert!(
        std::fs::symlink_metadata(&sock)
            .unwrap()
            .file_type()
            .is_socket_like()
    );

    // `serve_new_with` never replaces an existing path, stale or not.
    let d = common::unique_dir("kept");
    let sock = d.join("core.sock");
    std::fs::write(&sock, b"not mine").unwrap();
    let e = server::serve_new_with(Runtime::new(), &sock, Arc::new(Gauges::default()), || {})
        .unwrap_err();
    assert!(
        format!("{e:?}").contains("AddrInUse") || e.to_string().to_lowercase().contains("in use"),
        "{e}"
    );
    assert_eq!(std::fs::read(&sock).unwrap(), b"not mine");
}

trait SocketLike {
    fn is_socket_like(&self) -> bool;
}
impl SocketLike for std::fs::FileType {
    fn is_socket_like(&self) -> bool {
        use std::os::unix::fs::FileTypeExt;
        self.is_socket()
    }
}

// ---- requests that are waiting when the service shuts down or the peer leaves ---------------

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

#[test]
fn shutdown_while_requests_wait_ends_them_with_a_typed_outcome_and_twice_is_safe() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "shutdown");
    let s = sleeper(&rt);
    // Three clients waiting in a long request (60 s), one idle, one mid-frame.
    let mut waiters = vec![];
    for _ in 0..3 {
        let (sock, s) = (sock.clone(), s.clone());
        waiters.push(thread::spawn(move || {
            let mut c = Client::connect(&sock).unwrap();
            let t = Instant::now();
            let r = c.call(
                "session.wait",
                json!({"session": s, "contains": "never-appears", "timeout_ms": 60000}),
            );
            (r, t.elapsed())
        }));
    }
    let mut idle = Client::connect(&sock).unwrap();
    let mut mid = UnixStream::connect(&sock).unwrap();
    let wire = framed("core.info", json!({}));
    mid.write_all(&wire[..wire.len() - 2]).unwrap();
    until("the waiters to be in flight", || g.in_flight().1 == 3);

    // Fault point: shutdown arrives now.
    let report = rt.shutdown(Duration::from_secs(20));
    let again = rt.shutdown(Duration::from_secs(20)); // twice is safe
    assert_eq!(report.abandoned_ops, again.abandoned_ops);
    for w in waiters {
        let (r, took) = w.join().unwrap();
        // Typed: either the wait ended reporting it did not match, or the service refused with
        // shutting_down. Never a hang, never a success claiming a match.
        match r {
            Ok(v) => assert_ne!(v["matched"], true, "{v}"),
            Err(e) => assert!(
                matches!(code(&e).as_str(), "shutting_down")
                    || matches!(e, ClientError::Link(_) | ClientError::OutcomeUnknown(_)),
                "{e:?}"
            ),
        }
        assert!(
            took < Duration::from_secs(50),
            "a waiter was held {took:?}, close to its own 60 s timeout"
        );
    }
    // Admission is closed: new work is refused with the typed code.
    let e = idle.call("session.list", json!({})).unwrap_err();
    assert_eq!(code(&e), "shutting_down", "{e:?}");
    drop((mid, idle));
    until("every connection to end", || g.connections() == 0);
}

#[test]
fn a_waiting_request_whose_client_leaves_releases_its_slot() {
    let rt = Runtime::new();
    let (sock, g) = serve(&rt, "leave");
    let s = sleeper(&rt);
    let mut c = UnixStream::connect(&sock).unwrap();
    // The wait is cancelled when the client leaves (F10, #66); `waits_cancel.rs` asks for 60 s and
    // measures the release. The short wait here only bounds this older test.
    c.write_all(&framed(
        "session.wait",
        json!({"session": s, "contains": "never", "timeout_ms": 1500}),
    ))
    .unwrap();
    until("the wait to be in flight", || g.in_flight().1 == 1);
    // Fault point: the client leaves while the request runs; its reply will have no reader.
    drop(c);
    until(
        "the waiting slot, connection and queued bytes to be released",
        || g.in_flight() == (0, 0) && g.connections() == 0 && g.bytes_in_use() == 0,
    );
    // The pool is not poisoned: a fresh client waits and is answered.
    let mut d = Client::connect(&sock).unwrap();
    let r = d
        .call(
            "session.wait",
            json!({"session": s, "contains": "never", "timeout_ms": 200}),
        )
        .unwrap();
    assert_eq!(r["timed_out"], true);
    drop(d);
    rt.shutdown(Duration::from_secs(20)); // the sleeping session ends with the runtime
}
