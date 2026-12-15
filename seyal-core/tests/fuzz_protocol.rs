//! F17 fuzz: the wire contract's decoders (`seyal-protocol`) against hostile bytes and values.
//! Frames (random, mutated, truncated, lying headers, deep nesting, split reads), the event
//! cursor state machine, `events.poll` results, screen frames, images, base64 and `core.hello`.
//! Every case must end in a typed result: no panic, no allocation beyond the limits.
//!
//! Replay and long runs: `docs/fuzzing.md` (`make fuzz`, `FUZZ_SEED`, `FUZZ_ITERS`, `FUZZ_CASE`).
mod common;
mod fuzz_support;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    io::{self, Read},
};

use fuzz_support::{Case, Rng, corpus, mutate, mutate_value, rand_string, rand_value, run};
use serde_json::{Value, json};
use seyal_protocol::{
    Cursor, ErrorBody, Event, EventPoll, Frame, FrameError, Hello, HelloReply, Request, Response,
    encode_frame,
    limits::{CONTROL_FRAME_BYTES, MAX_FRAME_BYTES, MAX_JSON_DEPTH},
    read_frame_gated, read_frame_max,
    screen::{Cell as ScreenCell, Rgb, Screen},
    screen_sync::{self, Mirror},
    version::{Offer, negotiate},
};

// ---- allocation probe -------------------------------------------------------------------------

thread_local! {
    /// The largest single allocation this thread made since the last `reset_probe`.
    static BIGGEST: Cell<usize> = const { Cell::new(0) };
}

struct Probe;

// SAFETY: every call is forwarded unchanged to the system allocator; the only addition is a
// thread-local counter update, which neither allocates nor panics.
unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = BIGGEST.try_with(|b| b.set(b.get().max(l.size())));
        // SAFETY: same layout, forwarded.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` came from `System.alloc` with `l` (every allocation above did).
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let _ = BIGGEST.try_with(|b| b.set(b.get().max(n)));
        // SAFETY: `p`/`l` are the live block, forwarded with the new size.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static PROBE: Probe = Probe;

fn reset_probe() {
    BIGGEST.with(|b| b.set(0));
}
fn biggest() -> usize {
    BIGGEST.with(Cell::get)
}

// ---- generators -------------------------------------------------------------------------------

fn rand_frame(rng: &mut Rng) -> Frame {
    match rng.below(3) {
        0 => Frame::Request(Request {
            id: rng.next() >> rng.below(64),
            method: rand_string(rng),
            params: rand_value(rng, 4),
        }),
        1 => {
            if rng.chance(1, 2) {
                Frame::Response(Response::success(rng.next() >> 20, rand_value(rng, 4)))
            } else {
                Frame::Response(Response::failure(
                    rng.next() >> 20,
                    ErrorBody::new(rand_string(rng), rand_string(rng)),
                ))
            }
        }
        _ => Frame::Event(Event {
            seq: rng.next() >> rng.below(64),
            kind: rand_string(rng),
            data: rand_value(rng, 4),
        }),
    }
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(body);
    v
}

fn nested(rng: &mut Rng, depth: usize) -> Vec<u8> {
    let object = rng.chance(1, 2);
    let (open, close) = if object { ("{\"a\":", "}") } else { ("[", "]") };
    let mut s = open.repeat(depth);
    s.push('1');
    s.push_str(&close.repeat(depth));
    s.into_bytes()
}

/// Wire bytes of some kind: valid, mutated, truncated, lying, deep, random.
fn rand_wire(rng: &mut Rng) -> Vec<u8> {
    match rng.below(8) {
        0 => encode_frame(&rand_frame(rng), MAX_FRAME_BYTES).unwrap_or_default(),
        1 | 2 => {
            let mut w = encode_frame(&rand_frame(rng), MAX_FRAME_BYTES).unwrap_or_default();
            mutate(rng, &mut w);
            w
        }
        3 => {
            let w = encode_frame(&rand_frame(rng), MAX_FRAME_BYTES).unwrap_or_default();
            let at = rng.below(w.len() + 1);
            w[..at].to_vec()
        }
        4 => {
            // A header that lies: any length, a short body.
            let n = [
                0u32,
                1,
                63,
                64 * 1024,
                CONTROL_FRAME_BYTES as u32 + 1,
                MAX_FRAME_BYTES as u32,
                MAX_FRAME_BYTES as u32 + 1,
                u32::MAX,
                rng.next() as u32,
            ][rng.below(9)];
            let mut v = n.to_be_bytes().to_vec();
            v.extend(rng.bytes_upto(199));
            v
        }
        5 => {
            let d = [
                MAX_JSON_DEPTH - 1,
                MAX_JSON_DEPTH,
                MAX_JSON_DEPTH + 1,
                200,
                5_000,
                200_000,
            ][rng.below(6)];
            framed(&nested(rng, d))
        }
        6 => {
            let n = rng.size(&[4, 5, 64]);
            rng.bytes(n)
        }
        _ => {
            // Valid envelope, hostile values: huge numbers, odd strings, wrong types.
            let body = json!({"id": rand_value(rng, 2), "method": rand_value(rng, 2), "params": rand_value(rng, 3), "ok": rand_value(rng, 1), "seq": rand_value(rng, 1), "kind": rand_value(rng, 1)});
            framed(body.to_string().as_bytes())
        }
    }
}

// ---- frames -----------------------------------------------------------------------------------

/// A reader that hands out the bytes in small random pieces, with `Interrupted` in between.
struct Trickle<'a> {
    data: &'a [u8],
    rng: Rng,
}
impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.rng.chance(1, 8) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let top = 1 + self.rng.below(37);
        let n = self.rng.range(1, top).min(buf.len()).min(self.data.len());
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

fn summary(r: &Result<Option<Frame>, FrameError>) -> String {
    match r {
        Ok(f) => format!("{f:?}"),
        // The kind of failure, not the platform text of an I/O error.
        Err(FrameError::Io(e)) => format!("io {:?}", e.kind()),
        Err(e) => format!("{e:?}"),
    }
}

/// The frame decoder's contract for any input and any limit.
fn check_frame(wire: &[u8], max: usize) {
    reset_probe();
    let r = read_frame_max(&mut &wire[..], max);
    let alloc = biggest();
    let declared = wire
        .get(..4)
        .map(|h| u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize);
    let body = wire.len().saturating_sub(4);
    // Nothing is allocated for a frame the header already refuses; otherwise memory follows the
    // bytes that arrived (a header alone reserves at most 64 KiB), and a parsed value is a small
    // multiple of its text.
    match (&r, declared) {
        (Err(FrameError::TooLarge { len, max: m }), Some(d)) => {
            assert_eq!((*len, *m), (d, max.min(MAX_FRAME_BYTES)));
            assert!(alloc <= 4096, "oversize header allocated {alloc} bytes");
        }
        (_, Some(d)) if d > max.min(MAX_FRAME_BYTES) => panic!("oversize header accepted: {r:?}"),
        _ => {
            let cap = 2 * 64 * 1024 + 48 * body.min(max.min(MAX_FRAME_BYTES));
            assert!(
                alloc <= cap,
                "allocated {alloc} bytes for {} wire bytes (cap {cap})",
                wire.len()
            );
        }
    }
    match &r {
        Ok(None) => assert!(wire.is_empty(), "clean end for non-empty input"),
        Ok(Some(f)) => {
            let w = encode_frame(f, MAX_FRAME_BYTES).expect("a decoded frame encodes");
            let back = read_frame_max(&mut &w[..], MAX_FRAME_BYTES)
                .unwrap()
                .unwrap();
            // (Not `==`: serde_json's float parsing is allowed to differ by one ulp.)
            assert_eq!(
                std::mem::discriminant(&back),
                std::mem::discriminant(f),
                "round trip"
            );
        }
        Err(FrameError::Truncated) => assert!(declared.is_none_or(|d| wire.len() < 4 + d)),
        Err(FrameError::Io(e)) => panic!("an in-memory reader failed: {e}"),
        Err(e) => assert!(e.code().is_some(), "{e:?} has no wire code"),
    }
    // The same bytes in dribbles give the same answer.
    let trickled = read_frame_max(
        &mut Trickle {
            data: wire,
            rng: Rng::new(wire.len() as u64),
        },
        max,
    );
    assert_eq!(
        summary(&r),
        summary(&trickled),
        "split reads change the result"
    );
    // The gate sees the declared length once, before the body is read, and can refuse.
    if let Some(d) = declared.filter(|d| *d > 0 && *d <= max.min(MAX_FRAME_BYTES)) {
        reset_probe();
        let mut seen = vec![];
        let g = read_frame_gated(&mut &wire[..], max, |n| {
            seen.push(n);
            Err(FrameError::Busy)
        });
        assert!(matches!(g, Err(FrameError::Busy)) && seen == [d]);
        assert!(biggest() <= 4096, "a refused frame allocated");
    }
}

#[test]
fn frames_never_panic_and_stay_within_limits() {
    for (name, bytes) in corpus("protocol_frame") {
        check_frame(&bytes, MAX_FRAME_BYTES);
        check_frame(&bytes, CONTROL_FRAME_BYTES);
        eprintln!("corpus {name}: ok");
    }
    run("protocol_frame", 3_000, |c| {
        let wire = rand_wire(&mut c.rng);
        c.record(&wire);
        let max = *c
            .rng
            .pick(&[CONTROL_FRAME_BYTES, MAX_FRAME_BYTES, 64, 1 << 20]);
        check_frame(&wire, max);
    });
}

#[test]
fn every_prefix_of_a_valid_frame_is_truncated_not_a_panic() {
    run("protocol_prefix", 60, |c| {
        let w = encode_frame(&rand_frame(&mut c.rng), MAX_FRAME_BYTES).unwrap();
        c.record(&w);
        for at in 0..w.len() {
            match read_frame_max(&mut &w[..at], MAX_FRAME_BYTES) {
                Ok(None) => assert_eq!(at, 0),
                Err(FrameError::Truncated) => {}
                other => panic!("prefix {at}/{}: {other:?}", w.len()),
            }
        }
        assert!(
            read_frame_max(&mut &w[..], MAX_FRAME_BYTES)
                .unwrap()
                .is_some()
        );
    });
}

/// The extreme cases are built here, not stored (a 1 MB fixture would be a cost for nothing).
#[test]
fn extreme_nesting_is_refused_without_recursing() {
    for depth in [MAX_JSON_DEPTH + 1, 5_000, 200_000, 1_000_000] {
        let mut rng = Rng::new(depth as u64);
        let w = framed(&nested(&mut rng, depth));
        check_frame(&w, MAX_FRAME_BYTES);
        let r = read_frame_max(&mut &w[..], MAX_FRAME_BYTES);
        assert!(
            matches!(r, Err(FrameError::Malformed(_))),
            "depth {depth}: {r:?}"
        );
    }
}

#[test]
fn nesting_over_the_limit_is_refused_before_parsing() {
    run("protocol_nesting", 200, |c| {
        let d = c.rng.range(1, 3 * MAX_JSON_DEPTH);
        let w = framed(&nested(&mut c.rng, d));
        c.record(&w);
        let r = read_frame_max(&mut &w[..], MAX_FRAME_BYTES);
        // Deeper than the limit is malformed; within it the body is just not a frame (a bare
        // number inside containers), also malformed. Never a panic, never a success.
        assert!(
            matches!(r, Err(FrameError::Malformed(_))),
            "depth {d}: {r:?}"
        );
        if d > MAX_JSON_DEPTH {
            assert!(
                matches!(r, Err(FrameError::Malformed(ref m)) if m.contains("nesting")),
                "{r:?}"
            );
        }
    });
}

// ---- event cursor and subscription state machine ----------------------------------------------

fn ev(seq: u64) -> Event {
    Event {
        seq,
        kind: "k".into(),
        data: Value::Null,
    }
}

/// A model service (boot id, numbered events, a bounded window) and a consumer that polls it with
/// duplicates, replays, reordering, drops, restarts and garbage. The cursor must never move
/// backwards without a gap, never deliver a sequence twice, and a refused result changes nothing.
fn check_cursor(c: &mut Case) {
    let rng = &mut c.rng;
    let mut boot = format!("boot{}", rng.below(3));
    let mut next_seq = 1u64;
    let mut oldest = 1u64;
    let mut cur = Cursor::default();
    let mut delivered = std::collections::HashSet::<(String, u64)>::new();
    for _ in 0..rng.range(5, 80) {
        match rng.below(10) {
            0 => {
                boot = format!("boot{}", rng.next() % 1000);
                next_seq = 1;
                oldest = 1;
            }
            1 => oldest = (oldest + rng.below(5) as u64).min(next_seq),
            _ => next_seq += rng.below(6) as u64,
        }
        let last = next_seq.saturating_sub(1);
        let after = if rng.chance(1, 4) {
            rng.next() % (last + 3)
        } else {
            cur.last
        };
        let gap =
            seyal_protocol::GapReason::detect(cur.boot.as_deref(), &boot, after, oldest, last);
        let poll = match gap {
            Some(r) => EventPoll::gap(r, last, &boot, false),
            None => {
                let from = after.max(oldest.saturating_sub(1)) + 1;
                let mut evs: Vec<Event> = (from..=last).take(rng.range(0, 12)).map(ev).collect();
                // Hostile delivery.
                match rng.below(8) {
                    0 if !evs.is_empty() => evs.push(evs[0].clone()),
                    1 if evs.len() > 1 => evs.swap(0, 1),
                    2 if !evs.is_empty() => evs.insert(0, ev(cur.last)),
                    3 => evs.push(ev(last + 1 + rng.below(3) as u64)),
                    _ => {}
                }
                let reported = if rng.chance(1, 10) {
                    last.saturating_sub(rng.below(5) as u64)
                } else {
                    last
                };
                EventPoll::events(evs, reported, &boot, false)
            }
        };
        let wire = if rng.chance(1, 3) {
            poll.to_value()
        } else {
            Value::Array(
                poll.events
                    .iter()
                    .map(|e| serde_json::to_value(e).unwrap())
                    .collect(),
            )
        };
        let before = cur.clone();
        let a = cur.apply(&wire);
        if let Some(e) = &a.error {
            assert_eq!(cur, before, "a refused result ({e}) moved the cursor");
            assert!(a.fresh.is_empty() && !a.gap);
            continue;
        }
        if a.gap {
            // A gap is the one way the position may move back; the consumer resnapshots, so what
            // follows is not a duplicate of what came before.
            delivered.clear();
        }
        let mut prev = before.last;
        for e in &a.fresh {
            assert!(e.seq > prev, "delivered {} after {prev}", e.seq);
            prev = e.seq;
            let key = (boot.clone(), e.seq);
            if !a.gap {
                assert!(
                    delivered.insert(key),
                    "event {} delivered twice: before {before:?} after {cur:?} gap {} poll {wire}",
                    e.seq,
                    a.gap
                );
            }
        }
        assert!(
            a.gap || cur.last >= before.last,
            "cursor moved back without a gap: {before:?} -> {cur:?}"
        );
        // The saved cursor survives a reconnect.
        let again: Cursor = serde_json::from_value(serde_json::to_value(&cur).unwrap()).unwrap();
        assert_eq!(again, cur);
        assert!(cur.resume_params(0, Some(5)).is_object());
    }
}

#[test]
fn event_cursor_state_machine_holds_its_invariants() {
    run("protocol_cursor", 2_000, check_cursor);
}

#[test]
fn arbitrary_poll_results_are_refused_or_applied_never_panic() {
    run("protocol_poll_value", 3_000, |c| {
        let mut cur = Cursor {
            last: c.rng.next() % 20,
            boot: c.rng.chance(1, 2).then(|| "b".into()),
        };
        let v = if c.rng.chance(1, 2) {
            let mut v = json!({"events": (0..c.rng.below(5)).map(|_| serde_json::to_value(ev(c.rng.next() % 30)).unwrap()).collect::<Vec<_>>(), "last_seq": c.rng.next() % 40, "boot": "b", "gap": c.rng.chance(1, 4)});
            if c.rng.chance(1, 2) {
                v["events"] = rand_value(&mut c.rng, 3);
            }
            v
        } else {
            rand_value(&mut c.rng, 4)
        };
        c.record(v.to_string().as_bytes());
        let before = cur.clone();
        let a = cur.apply(&v);
        if a.error.is_some() {
            assert_eq!(cur, before);
        }
    });
}

// ---- screen frames, images, base64, hello -----------------------------------------------------

fn rand_screen_frame(rng: &mut Rng, generation: u64) -> Value {
    let (cols, nrows) = (rng.range(1, 30), rng.range(1, 8));
    let mut data = Vec::new();
    let alphabet = ["a", "b", " ", "\u{65e5}", "e\u{301}", "\u{1f600}", ""];
    let idx: Vec<usize> = (0..nrows).collect();
    for _ in &idx {
        let row: Vec<ScreenCell> = (0..cols)
            .map(|_| ScreenCell {
                text: (*rng.pick(&alphabet)).into(),
                fg: Rgb(rng.next() as u8, 0, 1),
                bg: Rgb(0, 0, rng.next() as u8),
                flags: rng.next() as u8,
            })
            .collect();
        screen_sync::encode_row(&mut data, &row, rng.chance(1, 4));
    }
    let meta = serde_json::to_value(screen_sync::Meta::of(&Screen::default())).unwrap();
    json!({"generation": generation, "base": 0, "cols": cols, "nrows": nrows, "rows": idx, "data": screen_sync::b64_encode(&data), "meta": meta, "exited": rng.chance(1, 10)})
}

#[test]
fn screen_frames_apply_or_are_refused_and_a_refusal_changes_nothing() {
    run("protocol_screen_frame", 1_500, |c| {
        let mut m = Mirror::default();
        let first = rand_screen_frame(&mut c.rng, 1);
        m.apply(&first).expect("a valid full frame applies");
        for g in 2..6 {
            let mut f = rand_screen_frame(&mut c.rng, g);
            if c.rng.chance(2, 3) {
                for _ in 0..c.rng.range(1, 3) {
                    mutate_value(&mut c.rng, &mut f);
                }
            }
            c.record(f.to_string().as_bytes());
            let (gen_before, rows_before, cols_before) =
                (m.generation, m.screen.rows.clone(), m.screen.cols);
            reset_probe();
            if m.apply(&f).is_err() {
                assert_eq!(
                    (m.generation, &m.screen.rows, m.screen.cols),
                    (gen_before, &rows_before, cols_before),
                    "a refused frame changed the mirror"
                );
            } else {
                assert_eq!(m.screen.rows.len(), m.screen.wrapped.len());
                assert!(
                    m.screen
                        .rows
                        .iter()
                        .all(|r| r.len() <= usize::from(u16::MAX))
                );
            }
        }
    });
}

#[test]
fn base64_and_images_are_checked_not_trusted() {
    run("protocol_base64", 3_000, |c| {
        let data = c.rng.bytes_upto(39);
        let text = screen_sync::b64_encode(&data);
        assert_eq!(screen_sync::b64_decode(&text).unwrap(), data);
        // Anything else: an error or some bytes, never a panic; accepted text re-encodes to itself
        // (canonical padding aside).
        let mut t = text.into_bytes();
        mutate(&mut c.rng, &mut t);
        let t = String::from_utf8_lossy(&t).into_owned();
        c.record(t.as_bytes());
        if let Ok(b) = screen_sync::b64_decode(&t) {
            assert!(b.len() <= t.len());
        }
        // `screen.image` answers with sizes that lie.
        let w = *c
            .rng
            .pick(&[0u64, 1, 2, 4096, 65_535, u64::MAX, u64::MAX / 2]);
        let h = *c.rng.pick(&[0u64, 1, 2, 4096, u64::MAX]);
        let answer = json!({"generation": c.rng.below(3), "width": w, "height": h, "total": w.wrapping_mul(h).wrapping_mul(4), "offset": c.rng.below(3), "data": t});
        let _ = screen_sync::decode_image(&answer);
        let mut calls = 0;
        let r = screen_sync::fetch_image(
            &mut |_| {
                calls += 1;
                // At most a few chunks, then the stream ends; a misbehaving service cannot make
                // the client loop or allocate a lying total.
                if calls > 4 {
                    Err("end of script".into())
                } else {
                    Ok(answer.clone())
                }
            },
            "s",
            1,
        );
        assert!(calls <= 5 || r.is_err());
    });
}

#[test]
fn hello_and_negotiation_take_any_value() {
    run("protocol_hello", 3_000, |c| {
        let mut params = rand_value(&mut c.rng, 3);
        if c.rng.chance(1, 2) {
            params = json!({"min": rand_value(&mut c.rng, 1), "max": rand_value(&mut c.rng, 1), "require": rand_value(&mut c.rng, 2), "features": rand_value(&mut c.rng, 2)});
        }
        c.record(params.to_string().as_bytes());
        if let Ok(h) = Hello::from_params(&params) {
            let offer = Offer {
                min: c.rng.below(4) as u32,
                max: c.rng.below(4) as u32,
                features: &["a"],
            };
            let _ = negotiate(&offer, &h);
        }
        if let Ok(r) = HelloReply::from_result(&params) {
            let _ = r.selected_for(c.rng.below(4) as u32, c.rng.below(4) as u32);
        }
    });
}
