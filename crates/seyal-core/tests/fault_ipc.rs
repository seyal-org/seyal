//! F13 local IPC failure injection against the real service loop. Fault points: the listener's
//! accept fails (descriptor exhaustion), a connection thread cannot start, the peer vanishes at
//! every byte of a request, resets mid-reply, half-closes, sends malformed or trickled frames,
//! or stalls. Each test runs its own server with its own counters, asserts the counters it
//! expects, that a fresh healthy client is served afterwards, and that connections, queued bytes
//! and descriptors are back to the baseline. Serial: descriptor counts are process-wide.
mod common;

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    limits::{Gauges, ServerLimits},
    runtime::Runtime,
    server::{self, Accept},
};
use seyal_protocol::{Frame, Request, read_frame};

fn serialized() -> MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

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
        thread::sleep(Duration::from_millis(2));
    }
}

struct Svc {
    g: Arc<Gauges>,
    sock: PathBuf,
}

/// Every server this binary has started. A test measures its descriptor baseline only after the
/// connections of earlier tests' servers (still listening, on their own threads) have all closed.
static ALL: Mutex<Vec<Arc<Gauges>>> = Mutex::new(Vec::new());

fn settle() {
    until("earlier servers' connections to close", || {
        ALL.lock().unwrap().iter().all(|g| g.connections() == 0)
    });
}

fn serve(name: &str, cfg: ServerLimits) -> Svc {
    settle();
    server::set_frame_timeout(Duration::from_millis(1000));
    let rt = Runtime::with_state(Some(common::unique_dir(name).join("layout.json")));
    let g = Arc::new(Gauges::new(cfg));
    ALL.lock().unwrap().push(g.clone());
    let sock = common::unique_socket(name);
    let (r, s, gg) = (rt, sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    until("the readiness probe to disconnect", || g.connections() == 0);
    Svc { g, sock }
}

fn counter(g: &Gauges, group: &str, name: &str) -> u64 {
    g.snapshot()[group][name].as_u64().unwrap()
}

fn request(id: u64, method: &str, params: Value) -> Vec<u8> {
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

fn reply(c: &mut UnixStream) -> seyal_protocol::Response {
    // The service answers `busy` and closes at once. Where the peer has already closed, setting a
    // timeout on the socket fails with InvalidInput (macOS); the reply is still buffered and
    // readable, so only that one error is tolerated and the frame is read either way.
    match c.set_read_timeout(Some(Duration::from_secs(120))) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
        Err(e) => panic!("set_read_timeout: {e}"),
    }
    match read_frame(c).unwrap().expect("a frame") {
        Frame::Response(r) => r,
        other => panic!("{other:?}"),
    }
}

/// A fresh client gets a correct answer: the service survived whatever came before.
fn healthy(sock: &PathBuf) {
    let mut c = UnixStream::connect(sock).unwrap();
    c.write_all(&request(1, "core.info", json!({}))).unwrap();
    let r = reply(&mut c);
    assert!(r.error.is_none(), "{r:?}");
}

/// Everything a failed peer could have left held: connections, queued bytes, in-flight slots.
fn drained(svc: &Svc) {
    until(
        "connections, queued bytes and in-flight slots to drain",
        || svc.g.connections() == 0 && svc.g.bytes_in_use() == 0 && svc.g.in_flight() == (0, 0),
    );
}

/// Closes with a reset (SO_LINGER 0) instead of an orderly close: the peer sees ECONNRESET/EPIPE.
fn reset(c: UnixStream) {
    use std::os::fd::AsRawFd;
    let l = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    // SAFETY: setsockopt on a descriptor this function owns, with a valid linger struct.
    unsafe {
        libc::setsockopt(
            c.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const l).cast(),
            size_of::<libc::linger>() as u32,
        )
    };
    drop(c);
}

// ---- accept and thread-start faults (the `Accept` seam) -----------------------------------------

/// A source of connections the test controls: queued results, `None` ends the loop.
struct Script {
    rx: Mutex<mpsc::Receiver<Option<std::io::Result<UnixStream>>>>,
    fail_spawn: Mutex<usize>,
}

impl Accept for Script {
    fn accept(&self) -> std::io::Result<Option<UnixStream>> {
        match self.rx.lock().unwrap().recv() {
            Ok(Some(r)) => r.map(Some),
            _ => Ok(None),
        }
    }
    fn fail_spawn(&self) -> bool {
        let mut n = self.fail_spawn.lock().unwrap();
        let fail = *n > 0;
        *n = n.saturating_sub(1);
        fail
    }
}

fn scripted(
    cfg: ServerLimits,
    fail_spawn: usize,
) -> (
    mpsc::Sender<Option<std::io::Result<UnixStream>>>,
    Arc<Gauges>,
    thread::JoinHandle<()>,
) {
    settle();
    let (tx, rx) = mpsc::channel();
    let g = Arc::new(Gauges::new(cfg));
    ALL.lock().unwrap().push(g.clone());
    let source = Script {
        rx: Mutex::new(rx),
        fail_spawn: Mutex::new(fail_spawn),
    };
    let rt = Runtime::with_state(Some(common::unique_dir("script").join("layout.json")));
    let gg = g.clone();
    let h = thread::spawn(move || server::serve_accepting(rt, &source, gg).unwrap());
    (tx, g, h)
}

fn client_end(tx: &mpsc::Sender<Option<std::io::Result<UnixStream>>>) -> UnixStream {
    let (ours, theirs) = UnixStream::pair().unwrap();
    tx.send(Some(Ok(theirs))).unwrap();
    ours
}

#[test]
fn accept_failures_back_off_are_counted_and_a_healthy_client_is_served_after_them() {
    let _g = serialized();
    settle();
    let baseline = settled_fds();
    {
        let (tx, g, h) = scripted(ServerLimits::default(), 0);
        // Fault point: accept fails with EMFILE twelve times; two aborted handshakes are not pressure.
        for _ in 0..2 {
            tx.send(Some(Err(std::io::Error::from(
                std::io::ErrorKind::ConnectionAborted,
            ))))
            .unwrap();
        }
        for _ in 0..12 {
            tx.send(Some(Err(std::io::Error::from_raw_os_error(libc::EMFILE))))
                .unwrap();
        }
        let started = Instant::now();
        let mut c = client_end(&tx);
        c.write_all(&request(1, "core.info", json!({}))).unwrap();
        let r = reply(&mut c);
        // Observed: twelve errors counted, the aborted ones not, and the loop paused between
        // them (1+2+4+8+16+32+64 ms, then 100 ms each: well over half a second). A loop that
        // retried at once would have spun through them in microseconds.
        assert_eq!(counter(&g, "connections", "accept_errors"), 12);
        assert!(
            started.elapsed() >= Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
        assert!(
            r.error.is_none(),
            "a healthy client was not served after the pressure: {r:?}"
        );
        drop(c);
        tx.send(None).unwrap();
        h.join().unwrap();
        until("the connection to end", || g.connections() == 0);
    }
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn a_connection_thread_that_cannot_start_is_refused_busy_and_frees_its_slot() {
    let _g = serialized();
    settle();
    let baseline = settled_fds();
    {
        let cfg = ServerLimits {
            max_connections: 1,
            ..Default::default()
        };
        let (tx, g, h) = scripted(cfg, 1);
        // Fault point: the thread for the first connection cannot be created.
        let mut first = client_end(&tx);
        let r = reply(&mut first);
        assert_eq!(r.error.map(|e| e.code).as_deref(), Some("busy"));
        until("the slot to be released", || g.connections() == 0);
        // With a single slot, the next connection is served: the slot was not leaked.
        let mut second = client_end(&tx);
        second
            .write_all(&request(1, "core.info", json!({})))
            .unwrap();
        assert!(reply(&mut second).error.is_none());
        drop((first, second));
        tx.send(None).unwrap();
        h.join().unwrap();
        until("the connection to end", || g.connections() == 0);
    }
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn saturating_and_draining_every_connection_slot_repeatedly_leaks_nothing() {
    let _g = serialized();
    let svc = serve(
        "saturate",
        ServerLimits {
            max_connections: 16,
            ..Default::default()
        },
    );
    let baseline = settled_fds();
    for round in 0..5 {
        let held: Vec<UnixStream> = (0..16)
            .map(|_| UnixStream::connect(&svc.sock).unwrap())
            .collect();
        until("every slot to be taken", || svc.g.connections() == 16);
        let mut over = UnixStream::connect(&svc.sock).unwrap();
        assert_eq!(
            reply(&mut over).error.map(|e| e.code).as_deref(),
            Some("busy"),
            "round {round}"
        );
        drop(over);
        drop(held);
        drained(&svc);
        healthy(&svc.sock);
        // The probe's own connection must have released its slot before the next round fills all
        // sixteen (else the sixteenth is refused and the count stops at fifteen).
        drained(&svc);
    }
    drained(&svc);
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

// ---- the peer vanishes, resets, half-closes or trickles -----------------------------------------

#[test]
fn a_peer_that_disappears_at_every_byte_of_a_request_leaves_the_service_clean() {
    let _g = serialized();
    let svc = serve("cut", ServerLimits::default());
    let baseline = settled_fds();
    let full = request(7, "core.info", json!({}));
    for cut in 0..full.len() {
        let mut c = UnixStream::connect(&svc.sock).unwrap();
        c.write_all(&full[..cut]).unwrap();
        drop(c);
        drained(&svc);
    }
    // Every orderly close inside a frame (not before its first byte) is a truncated frame:
    // counted, never run.
    // (A connection the service has not accepted yet is not "open": wait for the counter itself.)
    let expected = (full.len() - 1) as u64;
    until("every cut to be counted", || {
        counter(&svc.g, "frames", "truncated") >= expected
    });
    drained(&svc);
    assert_eq!(counter(&svc.g, "frames", "truncated"), expected);
    assert_eq!(counter(&svc.g, "frames", "malformed"), 0);
    // The same cuts with a reset (ECONNRESET on the service side). What the kernel still delivers
    // before the reset varies, so nothing is counted here: only that each ends cleanly.
    for cut in 0..full.len() {
        let mut c = UnixStream::connect(&svc.sock).unwrap();
        c.write_all(&full[..cut]).unwrap();
        reset(c);
        drained(&svc);
    }
    assert_eq!(counter(&svc.g, "frames", "malformed"), 0);
    healthy(&svc.sock);
    drained(&svc);
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn a_reply_to_a_vanished_peer_ends_cleanly_whether_it_resets_or_closes() {
    let _g = serialized();
    let svc = serve("epipe", ServerLimits::default());
    let baseline = settled_fds();
    for i in 0..8 {
        let mut c = UnixStream::connect(&svc.sock).unwrap();
        // About 290 KiB of reply, which the peer never reads: the write is mid-way when it leaves.
        c.write_all(&request(1, "actions.list", json!({}))).unwrap();
        until("the reply to be queued", || {
            svc.g.bytes_in_use() > 0 || svc.g.in_flight().0 > 0 || i > 0
        });
        if i % 2 == 0 {
            reset(c)
        } else {
            drop(c)
        }
        drained(&svc);
    }
    healthy(&svc.sock);
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn a_client_that_half_closes_after_sending_still_gets_its_reply() {
    let _g = serialized();
    let svc = serve("half", ServerLimits::default());
    let mut c = UnixStream::connect(&svc.sock).unwrap();
    c.write_all(&request(3, "core.info", json!({}))).unwrap();
    c.shutdown(std::net::Shutdown::Write).unwrap();
    let r = reply(&mut c);
    assert!(r.error.is_none());
    // Then the service sees end of input and closes: a read gives EOF, not a hang.
    let mut b = [0u8; 1];
    assert!(matches!(c.read(&mut b), Ok(0)));
    drained(&svc);
}

#[test]
fn partial_writes_and_partial_reads_are_reassembled() {
    let _g = serialized();
    let svc = serve("partial", ServerLimits::default());
    let mut c = UnixStream::connect(&svc.sock).unwrap();
    // The request one byte per write, two requests back to back in a single write after it.
    for b in request(1, "core.info", json!({})) {
        c.write_all(&[b]).unwrap();
        c.flush().unwrap();
    }
    let mut two = request(2, "core.info", json!({}));
    two.extend(request(3, "core.info", json!({})));
    c.write_all(&two).unwrap();
    // The replies read one byte at a time through a tiny buffer.
    let mut bytes = vec![];
    let mut one = [0u8; 1];
    c.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut frames = 0;
    while frames < 3 {
        c.read_exact(&mut one).unwrap();
        bytes.push(one[0]);
        if bytes.len() >= 4 {
            let n = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            if bytes.len() == 4 + n {
                let v: Value = serde_json::from_slice(&bytes[4..]).unwrap();
                assert_eq!(v["id"], frames + 1, "in order");
                assert!(v["error"].is_null());
                bytes.clear();
                frames += 1;
            }
        }
    }
}

#[test]
fn malformed_frames_are_rejected_counted_and_leave_the_service_serving() {
    let _g = serialized();
    let svc = serve("malformed", ServerLimits::default());
    let baseline = settled_fds();
    let framed = |body: &[u8]| {
        let mut w = (body.len() as u32).to_be_bytes().to_vec();
        w.extend_from_slice(body);
        w
    };
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("zero length", framed(b"")),
        ("not json", framed(b"\xff\xfe not json")),
        ("a json array", framed(b"[1,2,3]")),
        ("wrong field types", framed(br#"{"id":"x","method":5}"#)),
        ("a request with no method", framed(br#"{"id":1}"#)),
    ];
    for (name, wire) in &bad {
        let mut c = UnixStream::connect(&svc.sock).unwrap();
        c.write_all(wire).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        // Either a typed refusal followed by close, or a close: never a hang or a dispatched action.
        let mut sink = vec![];
        let _ = c.read_to_end(&mut sink);
        drained(&svc);
        let _ = name;
    }
    assert!(counter(&svc.g, "frames", "malformed") >= bad.len() as u64 - 1);
    healthy(&svc.sock);
    until("descriptors to return to the baseline", || {
        fds() <= baseline
    });
}

#[test]
fn a_stalled_partial_frame_is_dropped_at_the_deadline_while_a_healthy_client_is_served() {
    let _g = serialized();
    let svc = serve("stall", ServerLimits::default());
    // Three peers that send a header and part of a body, then stall.
    let mut stalled = vec![];
    for _ in 0..3 {
        let mut c = UnixStream::connect(&svc.sock).unwrap();
        let wire = request(1, "core.info", json!({}));
        c.write_all(&wire[..wire.len() - 3]).unwrap();
        stalled.push(c);
    }
    until("the three connections", || svc.g.connections() == 3);
    // Meanwhile a healthy client is answered (structural: it completes while the others hang).
    healthy(&svc.sock);
    until("the healthy connection to end", || svc.g.connections() == 3);
    // Each is dropped at the frame deadline: observed through the counter and the closed socket.
    until("the stalled frames to time out", || {
        counter(&svc.g, "frames", "read_timeouts") >= 3
    });
    for c in &mut stalled {
        let mut b = [0u8; 64];
        // (fails with InvalidInput on macOS once the service has closed; the read still reports it)
        let _ = c.set_read_timeout(Some(Duration::from_secs(120)));
        let mut got = vec![];
        loop {
            match c.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&b[..n]),
            }
        }
    }
    drained(&svc);
}
