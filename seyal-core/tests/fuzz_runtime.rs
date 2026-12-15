//! F17 fuzz: the service's state machines. Bulk transfer chunk ordering against a model, the
//! event log with a slow or reconnecting consumer against the shared cursor, and the socket
//! against garbage, truncated and mutated frames and hostile parameters: the service answers or
//! closes within the frame deadline, never panics, and keeps serving afterwards.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use fuzz_support::{Rng, corpus, mutate, run};
use serde_json::{Value, json};
use seyal_core::{bulk, runtime::Runtime, server};
use seyal_protocol::{
    Cursor, Frame, Request, encode_frame, limits::MAX_FRAME_BYTES, read_frame,
    screen_sync::b64_encode,
};

fn runtime(name: &str) -> Arc<Runtime> {
    Runtime::with_state(Some(common::unique_dir(name).join("layout.json")))
}

// ---- bulk transfer ordering -------------------------------------------------------------------

struct Model {
    total: usize,
    next: u64,
    got: usize,
    done: bool,
}

fn code(r: &Result<Value, seyal_protocol::ErrorBody>) -> String {
    r.as_ref()
        .err()
        .map(|e| e.code.clone())
        .unwrap_or_else(|| "ok".into())
}

/// Random begin/chunk/end/cancel sequences, in and out of order, checked against a model of the
/// rules in `bulk.rs`: only the next sequence number is accepted, a repeat is `duplicate_chunk`, a
/// gap `missing_chunk`, overrunning the declared total discards the transfer, `end` needs every
/// byte, and at most four transfers are open.
#[test]
fn bulk_chunks_follow_the_ordering_rules_for_any_sequence() {
    run("runtime_bulk", 400, |c| {
        let rt = runtime("fuzz-bulk");
        let mut open: Vec<(String, Model)> = vec![];
        let mut log = String::new();
        for step in 0..c.rng.range(5, 60) {
            let rng = &mut c.rng;
            let call = |p: Value| rt.call("bulk.transfer", p);
            match rng.below(10) {
                0..=1 => {
                    let total = *rng.pick(&[0usize, 1, 5, 40, 300, bulk::MAX_PASTE_TOTAL + 1]);
                    let r = call(json!({"op": "begin", "kind": "paste", "total": total}));
                    log.push_str(&format!("{step}: begin {total} -> {}\n", code(&r)));
                    let expect = if total == 0 {
                        "invalid_params"
                    } else if total > bulk::MAX_PASTE_TOTAL {
                        "too_large"
                    } else if open.len() >= bulk::MAX_PER_OWNER {
                        "busy"
                    } else {
                        "ok"
                    };
                    assert_eq!(code(&r), expect, "{log}");
                    if let Ok(v) = r {
                        open.push((
                            v["bulk"].as_str().unwrap().to_owned(),
                            Model {
                                total,
                                next: 0,
                                got: 0,
                                done: false,
                            },
                        ));
                    }
                }
                2..=6 => {
                    let known = !open.is_empty() && rng.chance(9, 10);
                    let idx = rng.below(open.len().max(1));
                    let (id, m) = if known {
                        (open[idx].0.clone(), Some(idx))
                    } else {
                        ("b999999".into(), None)
                    };
                    let seq = match (m, rng.below(6)) {
                        (Some(i), 0) => open[i].1.next.saturating_sub(1),
                        (Some(i), 1) => open[i].1.next + 1 + rng.below(3) as u64,
                        (Some(i), _) => open[i].1.next,
                        (None, _) => rng.below(4) as u64,
                    };
                    let n = rng.range(1, 12);
                    let raw = rng.bytes(n);
                    let (data, bad_b64) = if rng.chance(1, 12) {
                        ("!!not base64!!".to_owned(), true)
                    } else {
                        (b64_encode(&raw), false)
                    };
                    let r = call(json!({"op": "chunk", "bulk": id, "seq": seq, "data": data}));
                    log.push_str(&format!(
                        "{step}: chunk {id} seq {seq} n {n} -> {}\n",
                        code(&r)
                    ));
                    let expect = match m {
                        None => "not_found".to_owned(),
                        Some(i) => {
                            let t = &open[i].1;
                            if t.done {
                                "invalid_params"
                            } else if seq < t.next {
                                "duplicate_chunk"
                            } else if seq > t.next {
                                "missing_chunk"
                            } else if bad_b64 {
                                "invalid_params"
                            } else if t.got + n > t.total {
                                "too_large"
                            } else {
                                "ok"
                            }
                            .to_owned()
                        }
                    };
                    assert_eq!(code(&r), expect, "{log}");
                    if let Some(i) = m {
                        match code(&r).as_str() {
                            "ok" => {
                                open[i].1.next += 1;
                                open[i].1.got += n;
                            }
                            "too_large" => {
                                open.remove(i);
                            }
                            _ => {}
                        }
                    }
                }
                7..=8 if !open.is_empty() => {
                    let i = rng.below(open.len());
                    let r = call(json!({"op": "end", "bulk": open[i].0}));
                    let t = &mut open[i].1;
                    let expect = if t.got == t.total { "ok" } else { "incomplete" };
                    assert_eq!(code(&r), expect, "{log}");
                    if expect == "ok" {
                        t.done = true;
                    }
                }
                _ if !open.is_empty() => {
                    let i = rng.below(open.len());
                    let id = open.remove(i).0;
                    assert_eq!(
                        code(&call(json!({"op": "cancel", "bulk": id}))),
                        "ok",
                        "{log}"
                    );
                    assert_eq!(
                        code(&call(
                            json!({"op": "chunk", "bulk": id, "seq": 0, "data": "AA=="})
                        )),
                        "not_found"
                    );
                }
                _ => {}
            }
            assert_eq!(
                bulk::open_count(&rt),
                open.len(),
                "open transfers differ from the model\n{log}"
            );
        }
        c.record(log.as_bytes());
        // The store is process-wide and keyed by the runtime's address, which a later case may
        // reuse: leave nothing open.
        for (id, _) in open.drain(..) {
            rt.call("bulk.transfer", json!({"op": "cancel", "bulk": id}))
                .unwrap();
        }
        assert_eq!(bulk::open_count(&rt), 0);
        // Hostile parameters never panic.
        for p in [
            json!({}),
            json!({"op": 3}),
            json!({"op": "chunk"}),
            json!({"op": "chunk", "bulk": "b1", "seq": -1, "data": 5}),
            json!({"op": "begin", "kind": "x", "total": 1}),
            json!({"op": "begin", "total": u64::MAX}),
        ] {
            assert!(rt.call("bulk.transfer", p).is_err());
        }
    });
}

// ---- events and subscriptions -----------------------------------------------------------------

/// A consumer polls an event log that a producer fills in bursts (some over the retained window),
/// reconnecting with a saved cursor, polling with hostile parameters. Without a gap it sees every
/// event once and in order; with a gap it is told.
#[test]
fn event_subscription_sees_every_event_or_a_gap() {
    run("runtime_events", 12, |c| {
        let rt = runtime("fuzz-events");
        let mut cur = Cursor::default();
        let mut next_expected: Option<u64> = None;
        let mut emitted = 0u64;
        for _ in 0..c.rng.range(3, 12) {
            let rng = &mut c.rng;
            let burst = *rng.pick(&[0usize, 1, 5, 50, 500, 4_200]);
            for i in 0..burst {
                let big = rng.chance(1, 5000);
                rt.emit(
                    "fuzz.tick",
                    if big {
                        json!({"pad": "x".repeat(100_000)})
                    } else {
                        json!({"i": i})
                    },
                );
                emitted += 1;
            }
            // A reconnect: the cursor goes through its wire form.
            if rng.chance(1, 4) {
                cur = serde_json::from_value(serde_json::to_value(&cur).unwrap()).unwrap();
            }
            // Poll until drained (a batch holds at most MAX_EVENTS_PER_POLL).
            for _ in 0..200 {
                let mut p = cur.resume_params(0, rng.chance(1, 3).then(|| rng.range(1, 200)));
                if rng.chance(1, 10) {
                    p["after"] = json!(rng.next() % (emitted + 5));
                }
                let res = rt
                    .call("events.poll", p.clone())
                    .unwrap_or_else(|e| panic!("events.poll {p}: {e:?}"));
                let before = cur.last;
                let a = cur.apply(&res);
                assert!(
                    a.error.is_none(),
                    "an honest service result was refused: {:?} for {res}",
                    a.error
                );
                if a.gap {
                    next_expected = None;
                } else {
                    for e in &a.fresh {
                        if let Some(n) = next_expected {
                            assert_eq!(
                                e.seq, n,
                                "events skipped or repeated without a gap (before {before})"
                            );
                        }
                        next_expected = Some(e.seq + 1);
                    }
                }
                if cur.last >= rt.last_seq() {
                    break;
                }
            }
            assert_eq!(cur.last, rt.last_seq(), "the consumer could not catch up");
        }
        // Hostile poll parameters are typed errors, not panics.
        for p in [
            json!({"after": "x"}),
            json!({"after": -1}),
            json!({"limit": 0}),
            json!({"limit": u64::MAX}),
            json!({"timeout_ms": u64::MAX}),
            json!({"boot": 7}),
            json!([1]),
        ] {
            let _ = rt.call("events.poll", json!(p));
        }
    });
}

// ---- the socket -------------------------------------------------------------------------------

fn request(rng: &mut Rng) -> Request {
    // Read-only, harmless methods with hostile parameters, and made-up ones.
    const METHODS: &[&str] = &[
        "core.info",
        "events.poll",
        "settings.get",
        "session.list",
        "layout.get",
        "session.read",
        "session.screen",
        "screen.sync",
        "history.get",
        "bulk.transfer",
        "fuzz.nothing",
        "",
        "core.hello",
    ];
    let m = *rng.pick(METHODS);
    let params = match rng.below(5) {
        0 => json!({}),
        1 => {
            json!({"session": "s9999", "after": rng.next(), "limit": rng.next() as i64, "op": "chunk"})
        }
        2 => Value::Array(vec![json!(rng.next()); rng.below(3)]),
        3 => Value::String(rng.string_upto(&['a', '\u{0}', '\u{e9}'], 10)),
        _ => {
            json!({"pad": "x".repeat(rng.below(5000)), "after": rng.next() % 10, "min": 1, "max": 1})
        }
    };
    Request {
        id: rng.next() >> 40,
        method: m.into(),
        params,
    }
}

fn wire(rng: &mut Rng) -> Vec<u8> {
    match rng.below(7) {
        0 | 1 => encode_frame(&Frame::Request(request(rng)), MAX_FRAME_BYTES).unwrap(),
        2 | 3 => {
            let mut w = encode_frame(&Frame::Request(request(rng)), MAX_FRAME_BYTES).unwrap();
            mutate(rng, &mut w);
            w
        }
        4 => {
            let w = encode_frame(&Frame::Request(request(rng)), MAX_FRAME_BYTES).unwrap();
            w[..rng.below(w.len() + 1)].to_vec()
        }
        5 => {
            let n = *rng.pick(&[
                1u32 << 16,
                (1 << 16) + 1,
                u32::MAX,
                5,
                MAX_FRAME_BYTES as u32 + 1,
                0,
            ]);
            let mut v = n.to_be_bytes().to_vec();
            v.extend(rng.bytes_upto(64));
            v
        }
        _ => {
            let depth = *rng.pick(&[63usize, 64, 65, 100_000]);
            let body = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
            let mut v = (body.len() as u32).to_be_bytes().to_vec();
            v.extend_from_slice(body.as_bytes());
            v
        }
    }
}

/// Sends `bytes`, closes the write side, and reads until the service closes: it must (answer and)
/// close within the deadline.
fn garbage(sock: &std::path::Path, bytes: &[u8]) {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    // The service may close first (an oversize header): a failed write is fine.
    let _ = s.write_all(bytes);
    let _ = s.shutdown(std::net::Shutdown::Write);
    let start = Instant::now();
    let mut buf = [0u8; 8192];
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(e) => panic!(
                "the service did not close within 20 s of end of input ({e}); sent {} bytes",
                bytes.len()
            ),
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the service kept talking"
        );
    }
}

#[test]
fn the_service_survives_garbage_and_keeps_serving() {
    server::set_frame_timeout(Duration::from_millis(1500));
    let rt = runtime("fuzz-sock");
    let sock = common::unique_socket("fuzz-sock");
    {
        let (r, s) = (rt.clone(), sock.clone());
        thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    }
    common::wait_ready(&sock);
    for (name, bytes) in corpus("runtime_wire") {
        garbage(&sock, &bytes);
        eprintln!("corpus {name}: ok");
    }
    run("runtime_wire", 250, |c| {
        let bytes = wire(&mut c.rng);
        c.record(&bytes);
        garbage(&sock, &bytes);
        // A well-formed request on a fresh link is still answered with its own id.
        if c.index % 25 == 0 {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let req = Request {
                id: 77,
                method: "core.info".into(),
                params: json!({}),
            };
            s.write_all(&encode_frame(&Frame::Request(req), MAX_FRAME_BYTES).unwrap())
                .unwrap();
            match read_frame(&mut s).unwrap() {
                Some(Frame::Response(r)) => assert!(r.id == 77 && r.ok, "{r:?}"),
                other => panic!("{other:?}"),
            }
        }
    });
}

#[test]
fn hostile_parameters_get_typed_answers_on_one_connection() {
    let rt = runtime("fuzz-params");
    let sock = common::unique_socket("fuzz-params");
    {
        let (r, s) = (rt.clone(), sock.clone());
        thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    }
    common::wait_ready(&sock);
    let mut s = UnixStream::connect(&sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut last = String::new();
    run("runtime_params", 400, |c| {
        let mut req = request(&mut c.rng);
        req.id = c.index + 1;
        c.record(&serde_json::to_vec(&req).unwrap());
        s.write_all(&encode_frame(&req, MAX_FRAME_BYTES).unwrap())
            .unwrap_or_else(|e| panic!("the link closed ({e}) after the previous request: {last}"));
        last = format!("{} {}", req.method, req.params);
        match read_frame(&mut s).unwrap_or_else(|e| panic!("{} {:?}: {e}", req.method, req.params))
        {
            Some(Frame::Response(r)) => {
                assert_eq!(r.id, req.id);
                assert!(
                    r.ok || r.error.as_ref().is_some_and(|e| !e.code.is_empty()),
                    "{r:?}"
                );
                // A failed negotiation ends the link by design; the next case starts a new one.
                if req.method == "core.hello" {
                    s = UnixStream::connect(&sock).unwrap();
                    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
                }
            }
            other => panic!("{}: {other:?}", req.method),
        }
    });
}

// ---- layout operations ------------------------------------------------------------------------

fn pane_ids(rt: &Arc<Runtime>) -> Vec<String> {
    let l = rt.call("layout.get", json!({})).unwrap();
    l["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect()
}

/// After any operation the layout is consistent: pane ids are unique, every tiled pane exists,
/// every rectangle is inside the tab and has an area.
fn check_layout(rt: &Arc<Runtime>, log: &str) {
    let l = rt.call("layout.get", json!({})).unwrap();
    let ids = pane_ids(rt);
    let mut seen = std::collections::BTreeSet::new();
    assert!(
        ids.iter().all(|i| seen.insert(i.clone())),
        "duplicate pane ids\n{log}"
    );
    for (tab, rects) in l["rects"].as_object().unwrap() {
        for r in rects.as_array().unwrap() {
            let id = r["pane"].as_str().unwrap();
            assert!(
                ids.iter().any(|i| i == id),
                "tab {tab} tiles unknown pane {id}\n{log}"
            );
            let v: Vec<f64> = r["rect"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            let eps = 1e-6;
            assert!(
                v[0] >= -eps
                    && v[1] >= -eps
                    && v[2] > 0.0
                    && v[3] > 0.0
                    && v[0] + v[2] <= 1.0 + eps
                    && v[1] + v[3] <= 1.0 + eps,
                "rect {v:?} of {id} leaves its tab\n{log}"
            );
        }
    }
}

/// Random create/split/close/move/swap/zoom/resize sequences, including invalid targets.
#[test]
fn layout_operations_keep_the_tree_consistent() {
    run("runtime_layout", 3, |c| {
        let rt = runtime("fuzz-layout");
        let mut log = String::new();
        let sleeper = json!(["/bin/sh", "-c", "sleep 600"]);
        let first = rt.call("pane.new", json!({"argv": sleeper})).unwrap();
        let _ = first;
        for step in 0..c.rng.range(8, 24) {
            let rng = &mut c.rng;
            let ids = pane_ids(&rt);
            let pick = |rng: &mut Rng| -> String {
                if ids.is_empty() || rng.chance(1, 12) {
                    "p99999".into()
                } else {
                    rng.pick(&ids).clone()
                }
            };
            let (method, params) = match rng.below(10) {
                0 | 1 if ids.len() < 12 => (
                    "pane.split",
                    json!({"pane": pick(rng), "dir": *rng.pick(&["right", "down", "left", "up", "sideways"]), "argv": sleeper}),
                ),
                2 => ("pane.new", json!({"argv": sleeper})),
                3 => ("pane.close", json!({"pane": pick(rng), "confirm": true})),
                4 => ("pane.swap", json!({"a": pick(rng), "b": pick(rng)})),
                5 => (
                    "pane.zoom",
                    json!({"pane": pick(rng), "on": rng.chance(1, 2)}),
                ),
                6 => (
                    "pane.resize",
                    json!({"pane": pick(rng), "ratio": *rng.pick(&[0.0, 0.1, 0.5, 0.99, 1.0, -1.0, 7.0])}),
                ),
                7 => ("pane.focus", json!({"pane": pick(rng)})),
                8 => (
                    "pane.split_auto",
                    json!({"pane": pick(rng), "argv": sleeper}),
                ),
                _ => ("tab.create", json!({"workspace": "w1", "argv": sleeper})),
            };
            let r = rt.call(method, params.clone());
            log.push_str(&format!(
                "{step}: {method} {params} -> {}\n",
                r.as_ref()
                    .map(|_| "ok".to_owned())
                    .unwrap_or_else(|e| e.code.clone())
            ));
            if let Err(e) = &r {
                assert!(!e.code.is_empty() && e.code != "internal", "{log}");
            }
            check_layout(&rt, &log);
        }
        c.record(log.as_bytes());
        for id in pane_ids(&rt) {
            let _ = rt.call("pane.close", json!({"pane": id, "confirm": true}));
        }
        check_layout(&rt, &log);
    });
}
