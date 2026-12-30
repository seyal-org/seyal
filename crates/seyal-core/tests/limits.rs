//! F10: resource limits and fairness at the socket boundary. Every test runs its own server with
//! its own budgets and counters (`serve_new_with`), so counters can be asserted exactly. Waits are
//! polls with deadlines on observable state, never fixed sleeps.
mod common;

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    client::Client,
    limits::{Gauges, ServerLimits},
    runtime::Runtime,
    server,
};
use seyal_protocol::{
    Frame, Request,
    limits::{CONTROL_FRAME_BYTES, EVENT_BATCH_BYTES, INPUT_MESSAGE_BYTES, MAX_EVENTS_PER_POLL},
    read_frame, write_frame,
};

struct Svc {
    rt: Arc<Runtime>,
    g: Arc<Gauges>,
    sock: PathBuf,
}

fn serve(name: &str, cfg: ServerLimits) -> Svc {
    // Short frame deadline for the whole binary: read and write stalls end quickly.
    server::set_frame_timeout(Duration::from_millis(1500));
    let rt = Runtime::with_state(Some(common::unique_dir(name).join("layout.json")));
    let g = Arc::new(Gauges::new(cfg));
    let sock = common::unique_socket(name);
    let (r, s, gg) = (rt.clone(), sock.clone(), g.clone());
    thread::spawn(move || server::serve_new_with(r, &s, gg, || {}).unwrap());
    common::wait_ready(&sock);
    // The readiness probe's own connection is gone before a test counts connections.
    until("the readiness probe to disconnect", || g.connections() == 0);
    Svc { rt, g, sock }
}

fn raw(sock: &PathBuf) -> UnixStream {
    let c = UnixStream::connect(sock).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    c
}

fn send(c: &mut UnixStream, id: u64, method: &str, params: Value) {
    write_frame(
        c,
        &Request {
            id,
            method: method.into(),
            params,
        },
    )
    .unwrap();
}

fn reply(c: &mut UnixStream) -> seyal_protocol::Response {
    match read_frame(c).unwrap().expect("a frame") {
        Frame::Response(r) => r,
        other => panic!("{other:?}"),
    }
}

fn code(r: &seyal_protocol::Response) -> String {
    r.error.as_ref().map(|e| e.code.clone()).unwrap_or_default()
}

fn closed(c: &mut UnixStream) -> bool {
    let mut b = [0u8; 1];
    matches!(c.read(&mut b), Ok(0) | Err(_))
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A request whose serialized body is exactly `n` bytes (a pad inside `core.info`'s params).
fn request_of(n: usize) -> Vec<u8> {
    let at = |pad: usize| {
        serde_json::to_vec(
            &json!({"id": 1, "method": "core.info", "params": {"client": "x".repeat(pad)}}),
        )
        .unwrap()
    };
    let shell = at(0).len();
    at(n - shell)
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut w = (body.len() as u32).to_be_bytes().to_vec();
    w.extend_from_slice(body);
    w
}

fn cat_session(rt: &Arc<Runtime>) -> String {
    rt.call("session.create", json!({"argv": ["cat"]})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn screen_has(rt: &Arc<Runtime>, s: &str, text: &str) -> bool {
    rt.call("session.read", json!({"session": s})).unwrap()["text"]
        .as_str()
        .is_some_and(|t| t.contains(text))
}

// ---- request limits ---------------------------------------------------------------------------

#[test]
fn a_request_exactly_at_the_control_limit_is_served_and_one_byte_over_is_refused_and_counted() {
    let svc = serve("lim-req", ServerLimits::default());
    let mut c = raw(&svc.sock);
    c.write_all(&framed(&request_of(CONTROL_FRAME_BYTES)))
        .unwrap();
    assert!(reply(&mut c).ok, "exactly at the limit");
    assert_eq!(svc.g.snapshot()["frames"]["too_large"], 0);

    // One byte over: the header alone says so, and the body is never read (so none is sent).
    let mut o = raw(&svc.sock);
    o.write_all(&((CONTROL_FRAME_BYTES + 1) as u32).to_be_bytes())
        .unwrap();
    let r = reply(&mut o);
    assert_eq!((r.id, code(&r).as_str()), (0, "too_large"));
    assert!(closed(&mut o));
    until("the refusal to be counted", || {
        svc.g.snapshot()["frames"]["too_large"] == 1
    });
}

#[test]
fn an_oversized_request_cannot_dispatch_create_approve_emit_or_mutate() {
    let svc = serve("lim-noside", ServerLimits::default());
    let seq = svc.rt.last_seq();
    let sessions = svc.rt.call("session.list", json!({})).unwrap();
    // A well-formed session.create one byte past the limit: the header already refuses it. The
    // body follows on a thread (the service never reads it, and closes).
    let pad = |n: usize| {
        let at = |p: usize| {
            serde_json::to_vec(&json!({"id": 3, "method": "session.create", "params": {"argv": ["cat"], "pad": "x".repeat(p)}}))
                .unwrap()
        };
        let shell = at(0).len();
        at(n - shell)
    };
    let mut c = raw(&svc.sock);
    let wire = framed(&pad(CONTROL_FRAME_BYTES + 1));
    c.write_all(&wire[..4]).unwrap();
    assert_eq!(code(&reply(&mut c)), "too_large");
    assert_eq!(wire.len(), CONTROL_FRAME_BYTES + 5);
    // A header declaring 4 GiB and no body is refused without reading one.
    let mut h = raw(&svc.sock);
    h.write_all(&u32::MAX.to_be_bytes()).unwrap();
    assert_eq!(code(&reply(&mut h)), "too_large");
    assert!(closed(&mut h));
    until("both refusals", || {
        svc.g.snapshot()["frames"]["too_large"] == 2
    });
    assert_eq!(svc.rt.last_seq(), seq, "no event was emitted");
    assert_eq!(
        svc.rt.call("session.list", json!({})).unwrap(),
        sessions,
        "nothing was created"
    );
    assert_eq!(
        svc.rt.call("request.list", json!({})).unwrap(),
        json!([]),
        "no approval request"
    );
}

#[test]
fn hostile_nesting_and_truncation_are_rejected_before_dispatch() {
    let svc = serve("lim-deep", ServerLimits::default());
    let seq = svc.rt.last_seq();
    let deep = format!(
        "{{\"id\":1,\"method\":\"session.create\",\"params\":{}{}}}",
        "[".repeat(5000),
        "]".repeat(5000)
    );
    let mut c = raw(&svc.sock);
    c.write_all(&framed(deep.as_bytes())).unwrap();
    assert_eq!(code(&reply(&mut c)), "invalid_params");
    assert!(closed(&mut c));
    until("the malformed frame to be counted", || {
        svc.g.snapshot()["frames"]["malformed"] == 1
    });

    // Truncated: the body ends before its declared length (the peer closes).
    let mut t = raw(&svc.sock);
    t.write_all(&1000u32.to_be_bytes()).unwrap();
    t.write_all(b"{\"id\":1,\"method\":\"session.create\"")
        .unwrap();
    t.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(code(&reply(&mut t)), "invalid_params");
    until("the truncation to be counted", || {
        svc.g.snapshot()["frames"]["truncated"] == 1
    });

    // Slow partial frame: header and half a body, then silence. Dropped at the frame deadline.
    let mut s = raw(&svc.sock);
    s.write_all(&1000u32.to_be_bytes()).unwrap();
    s.write_all(b"{\"id\":1,\"method\":\"session.create\"")
        .unwrap();
    assert!(closed(&mut s));
    until("the stall to be counted", || {
        svc.g.snapshot()["frames"]["read_timeouts"] == 1
    });
    assert_eq!(svc.rt.last_seq(), seq);
    assert_eq!(svc.rt.call("session.list", json!({})).unwrap(), json!([]));
}

#[test]
fn input_over_one_message_is_refused_after_authorization_and_before_any_effect() {
    let svc = serve("lim-input", ServerLimits::default());
    let s = cat_session(&svc.rt);
    let mut c = Client::connect(&svc.sock).unwrap();
    let seq = svc.rt.last_seq();
    let at = "a".repeat(INPUT_MESSAGE_BYTES);
    let over = "b".repeat(INPUT_MESSAGE_BYTES + 1);
    for method in ["session.send_text", "session.type_text"] {
        c.call(method, json!({"session": s, "text": at})).unwrap();
    }
    c.call(
        "session.paste",
        json!({"session": s, "text": at, "confirm": true}),
    )
    .unwrap();
    until("the exact-size input to arrive", || {
        screen_has(&svc.rt, &s, "aaaa")
    });
    let e = c
        .call_checked("session.paste", json!({"session": s, "text": over}))
        .unwrap();
    // The client refuses it before sending: the same typed error the service gives.
    assert_eq!(e.unwrap_err().code, "too_large");
    // The service refuses the same bytes on the wire (a raw peer skips the client check).
    let mut w = raw(&svc.sock);
    for method in ["session.send_text", "session.type_text", "session.paste"] {
        send(&mut w, 1, method, json!({"session": s, "text": over}));
        let r = reply(&mut w);
        assert_eq!(code(&r), "too_large", "{method}");
        assert!(r.error.unwrap().message.contains("bulk.transfer"));
    }
    // The embedded boundary answers the same.
    for method in ["session.send_text", "session.type_text", "session.paste"] {
        let e = svc
            .rt
            .call(method, json!({"session": s, "text": over}))
            .unwrap_err();
        assert_eq!(e.code, "too_large", "embedded {method}");
    }
    assert!(
        !screen_has(&svc.rt, &s, "bbbb"),
        "nothing of the oversized input reached the terminal"
    );
    let events_for_over = svc.rt.events_after(seq, Duration::ZERO);
    assert!(
        !events_for_over
            .iter()
            .any(|e| e.data.to_string().contains("bbbb")),
        "and no event carries it"
    );
    // Authorization comes first: a connection that narrowed itself to no scopes is told `denied`
    // for the same oversized request, never anything about the size.
    let mut n = raw(&svc.sock);
    send(&mut n, 1, "core.restrict", json!({"scopes": []}));
    assert!(reply(&mut n).ok);
    send(
        &mut n,
        2,
        "session.paste",
        json!({"session": s, "text": over}),
    );
    assert_eq!(code(&reply(&mut n)), "denied");
    assert!(
        svc.rt.call("core.health", json!({})).unwrap()["limits"]["inputs_too_large"]
            .as_u64()
            .unwrap()
            >= 3
    );
}

// ---- connections, in-flight requests, fairness -----------------------------------------------

#[test]
fn connections_over_the_cap_are_told_busy_and_the_slot_frees_when_one_closes() {
    let svc = serve(
        "lim-conns",
        ServerLimits {
            max_connections: 3,
            ..Default::default()
        },
    );
    // The readiness probe may still be counted for an instant: a refused attempt is retried.
    let served = || -> UnixStream {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let mut c = raw(&svc.sock);
            let _ = write_frame(
                &mut c,
                &Request {
                    id: 1,
                    method: "core.info".into(),
                    params: json!({}),
                },
            );
            if matches!(read_frame(&mut c), Ok(Some(Frame::Response(r))) if r.ok) {
                return c;
            }
            assert!(Instant::now() < end, "no connection slot ever freed");
        }
    };
    let mut held: Vec<UnixStream> = (0..3).map(|_| served()).collect();
    assert_eq!(svc.g.connections(), 3);
    let refused_before = svc.g.snapshot()["connections"]["refused"].as_u64().unwrap();
    let mut extra = raw(&svc.sock);
    let r = reply(&mut extra);
    assert_eq!((r.id, code(&r).as_str()), (0, "busy"));
    assert!(closed(&mut extra));
    assert_eq!(
        svc.g.snapshot()["connections"]["refused"].as_u64().unwrap(),
        refused_before + 1
    );
    drop(held.pop());
    until("a freed connection slot", || {
        let mut c = raw(&svc.sock);
        send(&mut c, 1, "core.info", json!({}));
        matches!(read_frame(&mut c), Ok(Some(Frame::Response(r))) if r.ok)
    });
}

#[test]
fn waiting_requests_cannot_take_every_slot_and_control_requests_stay_served() {
    let svc = serve(
        "lim-waiting",
        ServerLimits {
            max_waiting: 2,
            max_inflight: 4,
            ..Default::default()
        },
    );
    let last = svc.rt.last_seq();
    let poll = json!({"after": last, "timeout_ms": 20000});
    let mut waiters: Vec<UnixStream> = (0..2).map(|_| raw(&svc.sock)).collect();
    for (i, w) in waiters.iter_mut().enumerate() {
        send(w, i as u64 + 1, "events.poll", poll.clone());
    }
    until("both pollers to wait", || svc.g.in_flight().1 == 2);
    // A third waiter finds the waiting pool full: typed busy, not a hang.
    let mut third = raw(&svc.sock);
    send(&mut third, 9, "events.poll", poll);
    let r = reply(&mut third);
    assert_eq!((r.id, code(&r).as_str()), (9, "busy"));
    // And a control request on another connection is served at once while both wait.
    let mut other = raw(&svc.sock);
    send(&mut other, 1, "core.info", json!({}));
    assert!(reply(&mut other).ok);
    assert_eq!(svc.g.snapshot()["in_flight"]["refused_busy"], 1);
    // An event releases the waiters; their slots free.
    svc.rt.emit("limits.test", json!({}));
    for w in &mut waiters {
        assert!(reply(w).ok);
    }
    until("slots to free", || svc.g.in_flight() == (0, 0));
}

#[test]
fn an_idle_subscription_and_a_long_wait_are_not_cut_by_the_frame_deadline() {
    let svc = serve("lim-idle", ServerLimits::default()); // frame deadline: 1.5 s
    let mut c = raw(&svc.sock);
    send(
        &mut c,
        1,
        "events.poll",
        json!({"after": svc.rt.last_seq(), "timeout_ms": 3000}),
    );
    let r = reply(&mut c); // returns when its own wait ends (3 s), twice the frame deadline
    assert!(r.ok);
    assert_eq!(r.result["events"], json!([]));
    send(&mut c, 2, "core.info", json!({}));
    assert!(reply(&mut c).ok, "the connection is still there");
}

#[test]
fn a_reader_that_stops_reading_neither_starves_others_nor_stalls_pty_progress() {
    let svc = serve("lim-slow", ServerLimits::default());
    // The slow client pipelines many requests and never reads a reply. Its writer thread blocks
    // when the server stops reading; the socket is closed at the end.
    let slow = raw(&svc.sock);
    let writer = slow.try_clone().unwrap();
    thread::spawn(move || {
        let mut w = writer;
        for id in 0..20_000u64 {
            if write_frame(
                &mut w,
                &Request {
                    id,
                    method: "core.info".into(),
                    params: json!({}),
                },
            )
            .is_err()
            {
                break;
            }
        }
    });
    // The server ends up holding one unsent reply for it: not just one on its way out.
    let mut held_since = None;
    until("the server to hold a reply for the slow reader", || {
        if svc.g.bytes_in_use() == 0 {
            held_since = None;
            return false;
        }
        held_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(100)
    });
    // Meanwhile: a control request on another connection is answered...
    let mut c = Client::connect(&svc.sock).unwrap();
    assert_eq!(c.call("core.info", json!({})).unwrap()["protocol"], 1);
    // ...and a terminal keeps making progress through it.
    let s = cat_session(&svc.rt);
    c.call(
        "session.send_text",
        json!({"session": s, "text": "progress-while-stalled\n"}),
    )
    .unwrap();
    until("terminal output", || {
        screen_has(&svc.rt, &s, "progress-while-stalled")
    });
    // Read in this order: on a busy machine the write deadline can already have ended it.
    let held = svc.g.bytes_in_use() > 0;
    assert!(
        held || svc.g.snapshot()["frames"]["write_timeouts"] == 1,
        "the slow reader holds its reply until its deadline: nothing was dropped to make room"
    );
    // Its write deadline ends it; the reservation is released and counted.
    until("the stalled write to time out", || {
        svc.g.snapshot()["frames"]["write_timeouts"] == 1
    });
    until("the reply budget to be released", || {
        svc.g.bytes_in_use() == 0
    });
    drop(slow);
}

#[test]
fn pipelined_requests_are_served_one_at_a_time_in_order_per_connection() {
    let svc = serve("lim-serial", ServerLimits::default());
    let mut c = raw(&svc.sock);
    let n = 200u64;
    let mut w = c.try_clone().unwrap();
    let t = thread::spawn(move || {
        for id in 1..=n {
            write_frame(
                &mut w,
                &Request {
                    id,
                    method: "core.info".into(),
                    params: json!({}),
                },
            )
            .unwrap();
        }
    });
    for id in 1..=n {
        assert_eq!(reply(&mut c).id, id);
        assert!(svc.g.in_flight().0 <= 1 || svc.g.connections() > 1);
    }
    t.join().unwrap();
    assert!(
        svc.g.bytes_high_water() <= CONTROL_FRAME_BYTES * 4,
        "one request and one reply at a time"
    );
}

// ---- events -----------------------------------------------------------------------------------

#[test]
fn an_event_burst_is_delivered_in_bounded_batches_with_no_loss_or_gap() {
    let svc = serve("lim-events", ServerLimits::default());
    let start = svc.rt.last_seq();
    for i in 0..1000 {
        svc.rt.emit("burst", json!({"n": i}));
    }
    let mut c = Client::connect(&svc.sock).unwrap();
    let mut after = start;
    let mut got = 0;
    let mut batches = 0;
    while got < 1000 {
        let v = c
            .call("events.poll", json!({"after": after, "timeout_ms": 0}))
            .unwrap();
        let events = v["events"].as_array().unwrap();
        assert!(
            !events.is_empty() && events.len() <= MAX_EVENTS_PER_POLL,
            "{} events",
            events.len()
        );
        assert_eq!(v["gap"], false);
        for e in events {
            assert_eq!(
                e["seq"].as_u64().unwrap(),
                after + 1,
                "in order, nothing skipped"
            );
            after += 1;
            got += 1;
        }
        batches += 1;
    }
    assert!(batches >= 1000 / MAX_EVENTS_PER_POLL);
}

#[test]
fn event_batches_and_single_events_stay_within_their_byte_budgets() {
    let svc = serve("lim-eventbytes", ServerLimits::default());
    let start = svc.rt.last_seq();
    for _ in 0..20 {
        svc.rt.emit("fat", json!({"pad": "y".repeat(40 * 1024)}));
    }
    svc.rt.emit(
        "huge",
        json!({"session": "s9", "pad": "z".repeat(10 * 1024 * 1024)}),
    );
    let mut c = raw(&svc.sock);
    let mut after = start;
    let mut seen = vec![];
    while seen.len() < 21 {
        send(
            &mut c,
            1,
            "events.poll",
            json!({"after": after, "timeout_ms": 0}),
        );
        let r = reply(&mut c);
        assert!(r.ok, "{r:?}");
        let events = r.result["events"].as_array().unwrap().clone();
        assert!(!events.is_empty());
        let bytes: usize = events.iter().map(|e| e.to_string().len()).sum();
        assert!(
            bytes <= EVENT_BATCH_BYTES + 64 * 1024,
            "batch of {bytes} bytes"
        );
        assert!(events.len() < 20, "a byte-heavy burst is split");
        for e in events {
            after = e["seq"].as_u64().unwrap();
            seen.push(e);
        }
    }
    let huge = seen.last().unwrap();
    assert_eq!(
        huge["data"]["truncated"], true,
        "an event over its budget is replaced by a marker"
    );
    assert!(huge["data"]["bytes"].as_u64().unwrap() > 10 * 1024 * 1024);
    // What names the event's target survives, so a restricted caller sees it as it would have.
    // (the value may be masked by redaction; the key is what visibility filtering reads)
    assert!(huge["data"]["session"].is_string(), "{huge}");
}

// ---- health counters --------------------------------------------------------------------------

#[test]
fn core_health_reports_budgets_and_refusal_counters() {
    let svc = serve("lim-health", ServerLimits::default());
    let h = svc.rt.call("core.health", json!({})).unwrap();
    for key in ["connections", "in_flight", "bytes", "frames", "frame_bytes"] {
        assert!(h["limits"][key].is_object(), "{key} missing: {h}");
    }
    assert_eq!(h["limits"]["frame_bytes"]["control"], CONTROL_FRAME_BYTES);
    assert_eq!(
        h["limits"]["frame_bytes"]["input_message"],
        INPUT_MESSAGE_BYTES
    );
}

#[test]
fn a_job_log_reply_stops_at_its_byte_budget_and_resumes_without_loss() {
    let svc = serve("lim-joblog", ServerLimits::default());
    let mut c = Client::connect(&svc.sock).unwrap();
    let job = c
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", "head -c 400000 /dev/zero | tr '\\0' x"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call("job.wait", json!({"job": job, "timeout_ms": 20000}))
        .unwrap();
    let (mut after, mut text, mut replies) = (0u64, 0usize, 0);
    loop {
        let r = c
            .call("job.log", json!({"job": job, "after_seq": after}))
            .unwrap();
        assert!(
            r.to_string().len() <= CONTROL_FRAME_BYTES,
            "reply of {} bytes",
            r.to_string().len()
        );
        let chunks = r["chunks"].as_array().unwrap();
        for ch in chunks {
            assert_eq!(
                ch["seq"].as_u64().unwrap(),
                after + 1,
                "in order, none skipped"
            );
            after += 1;
            text += ch["text"].as_str().unwrap().len();
        }
        replies += 1;
        if r["more"] == false {
            break;
        }
        assert!(!chunks.is_empty());
    }
    assert_eq!(text, 400_000);
    assert!(replies >= 8, "{replies} replies");
}
