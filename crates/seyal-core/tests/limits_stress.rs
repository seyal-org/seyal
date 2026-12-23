//! F10 stress: 128 clients that ask for large replies and never read them. Its own test binary, so
//! the process RSS it reports is this workload's alone.
//!
//! Reproduce and read the numbers:
//!   cargo test --release -p seyal-core --test limits_stress -- --nocapture
mod common;

use std::{
    io::Read,
    os::unix::net::UnixStream,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::{
    limits::{Gauges, ServerLimits},
    runtime::Runtime,
    server,
};
use seyal_protocol::{Frame, Request, read_frame, write_frame};

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn peak_rss_kib() -> i64 {
    // SAFETY: getrusage fills a zeroed rusage struct we own.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointer for the duration of the call.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    if cfg!(target_os = "macos") {
        u.ru_maxrss / 1024
    } else {
        u.ru_maxrss
    }
}

#[test]
fn many_slow_clients_cannot_make_the_service_buffer_more_than_its_byte_budget() {
    // As a service binary does first in `main` (`seyald`, `seyal-term --service`): on Linux with
    // glibc, cap the malloc arenas, or 128 connection threads keep freed replies resident. The
    // service's own call needs a single thread, and the test harness keeps a second one.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        // SAFETY: a test-only best effort. Nothing of this test has started a thread yet; the
        // only other thread is the harness's main thread, in bookkeeping on its own (main) arena
        // or blocked waiting for this test, so it never reads the arena limit `mallopt` writes.
        unsafe {
            libc::mallopt(
                libc::M_ARENA_MAX,
                seyal_core::platform::SERVICE_MALLOC_ARENAS,
            )
        };
    }
    const CLIENTS: usize = 128;
    let budget = 2 * 1024 * 1024;
    server::set_frame_timeout(Duration::from_secs(60));
    let rt = Runtime::with_state(Some(common::unique_dir("stress").join("layout.json")));
    let g = Arc::new(Gauges::new(ServerLimits {
        max_connections: CLIENTS,
        byte_budget: budget,
        ..Default::default()
    }));
    let sock = common::unique_socket("stress");
    let (r, s, gg) = (rt.clone(), sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    until("the readiness probe to disconnect", || g.connections() == 0);
    let rss_before = peak_rss_kib();

    // The size of one reply, measured, so the saturation margin below follows the registry as it
    // grows and does not depend on a size written here.
    let reply = serde_json::to_vec(&rt.call("actions.list", json!({})).unwrap())
        .unwrap()
        .len();
    assert!(
        reply < 512 * 1024,
        "actions.list is {reply} bytes, past its class"
    );

    // Each client asks for `actions.list` four times and never reads.
    let mut clients: Vec<UnixStream> = vec![];
    for _ in 0..CLIENTS {
        // The listen backlog is finite (a burst of 128 connects can be refused while the accept loop
        // is busy): a refused attempt is retried, as any client would.
        let c = loop {
            match UnixStream::connect(&sock) {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(e) => panic!("{e}"),
            }
        };
        let mut w = c.try_clone().unwrap();
        thread::spawn(move || {
            for id in 1..=4u64 {
                let q = Request {
                    id,
                    method: "actions.list".into(),
                    params: json!({}),
                };
                if write_frame(&mut w, &q).is_err() {
                    break;
                }
            }
        });
        clients.push(c);
    }
    until("all 128 connections to be open", || {
        g.connections() == CLIENTS
    });
    // Saturation, not a count of clients: some reply was refused for want of budget (so the budget
    // was full), and what is queued is within one reply of the whole budget. Both must happen:
    // holders never release (nobody reads), so more than budget / reply-size replies cannot all fit.
    until("the byte budget to be saturated", || {
        g.snapshot()["bytes"]["refused"].as_u64().unwrap() >= 1
            && g.bytes_high_water() + reply + reply / 8 > budget
    });
    let high = g.bytes_high_water();
    assert!(
        high <= budget,
        "queued-bytes high water {high} passed the budget {budget}"
    );
    assert!(g.bytes_in_use() <= budget);
    assert!(high > 0, "the budget was really used");

    // The 129th connection is told it is refused.
    let mut extra = loop {
        match UnixStream::connect(&sock) {
            Ok(c) => break c,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                thread::sleep(Duration::from_millis(2))
            }
            Err(e) => panic!("{e}"),
        }
    };
    // The refusal is observed (the service counts it), not assumed after a delay; the failure
    // deadline of `until` is the only clock.
    until("the 129th connection to be refused", || {
        g.snapshot()["connections"]["refused"].as_u64().unwrap() >= 1
    });
    // The service answers `busy` and closes at once. Where the peer has already closed, setting a
    // timeout on the socket fails with InvalidInput (macOS); the reply is still buffered and
    // readable, so only that one error is tolerated and the frame is read either way.
    match extra.set_read_timeout(Some(Duration::from_secs(120))) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
        Err(e) => panic!("set_read_timeout: {e}"),
    }
    match read_frame(&mut extra) {
        Ok(Some(Frame::Response(r))) => {
            assert_eq!(r.error.map(|e| e.code).as_deref(), Some("busy"))
        }
        other => panic!("{other:?}"),
    }
    let rss_after = peak_rss_kib();
    println!(
        "STRESS 128 slow clients: byte budget {budget}, queued-bytes high water {high}, \
         replies refused for bytes {}, peak RSS {rss_before} -> {rss_after} KiB (+{} KiB)",
        g.snapshot()["bytes"]["refused"],
        rss_after - rss_before
    );
    // What is not counted by the byte budget is the transient result of requests being served
    // (at most `max_inflight` of them, each at most a metadata reply): bounded, not zero.
    assert!(
        rss_after - rss_before < 512 * 1024,
        "RSS grew by {} KiB",
        rss_after - rss_before
    );

    for mut c in clients {
        let _ = c.set_read_timeout(Some(Duration::from_millis(1)));
        let _ = c.read(&mut [0u8; 1]);
    }
    until("every connection to be released", || {
        g.connections() == 0 && g.bytes_in_use() == 0
    });
}
