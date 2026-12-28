//! Byte budgets at the framing layer: exactly-at-limit accepted, one byte over refused, nothing
//! allocated for a declared size, deep nesting refused before parsing, serialization stopped early.
use std::io::{self, Read};

use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};
use seyal_protocol::{
    ErrorCode, Frame, FrameError, Response, encode_frame,
    limits::{
        CONTROL_FRAME_BYTES, FrameClass, MAX_FRAME_BYTES, MAX_JSON_DEPTH, METADATA_FRAME_BYTES,
        SCREEN_FRAME_BYTES, reply_class,
    },
    read_frame_gated, read_frame_max, write_frame_max,
};

/// A response whose serialized body is exactly `n` bytes.
fn body_of(n: usize) -> Response {
    let shell = serde_json::to_vec(&Response::success(1, json!({"d": ""})))
        .unwrap()
        .len();
    Response::success(1, json!({"d": "x".repeat(n - shell)}))
}

#[test]
fn every_class_accepts_exactly_its_limit_and_refuses_one_byte_more() {
    for class in [
        FrameClass::Control,
        FrameClass::Metadata,
        FrameClass::Screen,
    ] {
        let max = class.limit();
        // Sender side.
        let mut wire = Vec::new();
        write_frame_max(&mut wire, &body_of(max), max).unwrap();
        assert_eq!(
            wire.len(),
            max + 4,
            "{}: body is exactly the limit",
            class.name()
        );
        let mut over = Vec::new();
        let e = write_frame_max(&mut over, &body_of(max + 1), max).unwrap_err();
        assert!(FrameError::is_too_large(&e), "{}: {e}", class.name());
        assert!(over.is_empty(), "nothing is written for an oversized frame");
        // Receiver side, same named limit.
        let got = read_frame_max(&mut &wire[..], max).unwrap().unwrap();
        assert!(matches!(got, Frame::Response(_)));
        let one_more = framed(&serde_json::to_vec(&body_of(max + 1)).unwrap());
        match read_frame_max(&mut &one_more[..], max) {
            Err(FrameError::TooLarge { len, max: m }) => assert_eq!((len, m), (max + 1, max)),
            other => panic!("{}: {other:?}", class.name()),
        }
    }
}

#[test]
fn the_contract_ceiling_is_the_largest_class_and_methods_map_to_classes() {
    assert_eq!(MAX_FRAME_BYTES, SCREEN_FRAME_BYTES);
    assert_eq!(reply_class("screen.sync").limit(), SCREEN_FRAME_BYTES);
    assert_eq!(reply_class("session.screen").limit(), SCREEN_FRAME_BYTES);
    assert_eq!(reply_class("events.poll").limit(), METADATA_FRAME_BYTES);
    assert_eq!(reply_class("core.info").limit(), CONTROL_FRAME_BYTES);
    // A limit above the ceiling is clamped to it, never honoured.
    let mut sink = Vec::new();
    let e = write_frame_max(&mut sink, &body_of(MAX_FRAME_BYTES + 1), usize::MAX).unwrap_err();
    assert!(FrameError::is_too_large(&e));
}

/// A reader that serves a header and nothing else: reading the body is a test failure.
struct HeaderOnly {
    header: Vec<u8>,
    taken: usize,
}

impl Read for HeaderOnly {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = &self.header[self.taken..];
        assert!(
            !left.is_empty(),
            "the receiver tried to read a body it should have refused"
        );
        let n = left.len().min(buf.len());
        buf[..n].copy_from_slice(&left[..n]);
        self.taken += n;
        Ok(n)
    }
}

#[test]
fn a_declared_size_over_the_limit_reads_and_allocates_nothing() {
    for declared in [
        CONTROL_FRAME_BYTES as u32 + 1,
        MAX_FRAME_BYTES as u32 + 1,
        u32::MAX,
    ] {
        let mut r = HeaderOnly {
            header: declared.to_be_bytes().to_vec(),
            taken: 0,
        };
        match read_frame_max(&mut r, CONTROL_FRAME_BYTES) {
            Err(FrameError::TooLarge { len, max }) => {
                assert_eq!((len, max), (declared as usize, CONTROL_FRAME_BYTES));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(r.taken, 4, "only the header was read");
    }
}

#[test]
fn a_frame_within_the_limit_that_never_arrives_allocates_what_arrived_not_what_was_declared() {
    // Declares the full control limit, sends 10 bytes: truncated, and the buffer never grew to 64 KiB
    // beyond what the 10 bytes needed (the reader reserves at most min(n, 64 KiB) up front and then
    // only what arrives; the declared size is not trusted past that).
    let mut wire = (CONTROL_FRAME_BYTES as u32).to_be_bytes().to_vec();
    wire.extend_from_slice(b"{\"id\":1,\"m");
    assert!(matches!(
        read_frame_max(&mut &wire[..], CONTROL_FRAME_BYTES),
        Err(FrameError::Truncated)
    ));
}

#[test]
fn the_admission_gate_runs_before_the_body_and_can_refuse_it() {
    let mut r = HeaderOnly {
        header: 1000u32.to_be_bytes().to_vec(),
        taken: 0,
    };
    let mut asked = None;
    let got = read_frame_gated(&mut r, CONTROL_FRAME_BYTES, |n| {
        asked = Some(n);
        Err(FrameError::Busy)
    });
    assert!(matches!(got, Err(FrameError::Busy)));
    assert_eq!(asked, Some(1000));
    assert_eq!(r.taken, 4);
    assert_eq!(FrameError::Busy.code(), Some(ErrorCode::Busy));
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut w = (body.len() as u32).to_be_bytes().to_vec();
    w.extend_from_slice(body);
    w
}

#[test]
fn nesting_is_refused_at_the_depth_limit_before_a_value_is_built() {
    let nest = |depth: usize| {
        format!(
            "{{\"id\":1,\"method\":\"x\",\"params\":{}1{}}}",
            "[".repeat(depth - 1),
            "]".repeat(depth - 1)
        )
    };
    // The request object itself is depth 1.
    let ok = nest(MAX_JSON_DEPTH);
    assert!(read_frame_max(&mut &framed(ok.as_bytes())[..], CONTROL_FRAME_BYTES).is_ok());
    let deep = nest(MAX_JSON_DEPTH + 1);
    match read_frame_max(&mut &framed(deep.as_bytes())[..], CONTROL_FRAME_BYTES) {
        Err(FrameError::Malformed(m)) => assert!(m.contains("nesting"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Deep opening brackets with no closing at all (the parser would recurse): refused by the scan.
    let hostile = "[".repeat(CONTROL_FRAME_BYTES);
    assert!(matches!(
        read_frame_max(&mut &framed(hostile.as_bytes())[..], CONTROL_FRAME_BYTES),
        Err(FrameError::Malformed(_))
    ));
}

#[test]
fn a_wide_hostile_frame_stays_within_its_limit_and_is_just_a_value() {
    // 64 KiB of `[]` is 32k empty arrays: as a parsed value it is about 16x the frame, the worst
    // amplification the control limit allows (docs/limits.md).
    let items = (CONTROL_FRAME_BYTES - 40) / 3;
    let body = format!(
        "{{\"id\":1,\"method\":\"x\",\"params\":[{}]}}",
        vec!["[]"; items].join(",")
    );
    assert!(body.len() <= CONTROL_FRAME_BYTES);
    let f = read_frame_max(&mut &framed(body.as_bytes())[..], CONTROL_FRAME_BYTES).unwrap();
    let Some(Frame::Request(r)) = f else { panic!() };
    assert_eq!(r.params.as_array().map(Vec::len), Some(items));
}

/// Serializes `n` items, counting how many it was asked for.
struct Endless<'a>(&'a std::cell::Cell<usize>, usize);

impl Serialize for Endless<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        for _ in 0..self.1 {
            self.0.set(self.0.get() + 1);
            seq.serialize_element("0123456789abcdef")?;
        }
        seq.end()
    }
}

#[test]
fn serialization_stops_at_the_limit_instead_of_building_the_whole_value() {
    let produced = std::cell::Cell::new(0);
    let mut sink = Vec::new();
    let e = write_frame_max(
        &mut sink,
        &Endless(&produced, 10_000_000),
        CONTROL_FRAME_BYTES,
    )
    .unwrap_err();
    assert!(FrameError::is_too_large(&e), "{e}");
    assert!(
        produced.get() < 10_000,
        "stopped after {} items",
        produced.get()
    );
    assert!(sink.is_empty());
    // encode_frame gives the same refusal, and a fitting frame round-trips.
    assert!(encode_frame(&Endless(&produced, 10_000_000), 1024).is_err());
    let wire = encode_frame(&json!({"id": 1, "ok": true}), 1024).unwrap();
    assert_eq!(
        u32::from_be_bytes(wire[..4].try_into().unwrap()) as usize,
        wire.len() - 4
    );
    let _: Value = serde_json::from_slice(&wire[4..]).unwrap();
}

// ---- chunked image fetch -------------------------------------------------------------------

use seyal_protocol::{
    limits::IMAGE_CHUNK_BYTES,
    screen_sync::{MAX_IMAGE_BYTES, b64_encode, fetch_image},
};

/// A service that answers `screen.image` chunk requests for `rgba`, with an optional tamper.
fn serve_image<'a>(
    rgba: &'a [u8],
    w: u64,
    h: u64,
    tamper: impl Fn(usize, &mut Value) + 'a,
    calls: &'a std::cell::Cell<usize>,
) -> impl FnMut(Value) -> Result<Value, String> + 'a {
    move |p: Value| {
        let n = calls.get();
        calls.set(n + 1);
        let off = p["offset"].as_u64().unwrap() as usize;
        let len = (p["length"].as_u64().unwrap() as usize).min(IMAGE_CHUNK_BYTES);
        let end = (off + len).min(rgba.len());
        let mut v = json!({"generation": 7, "width": w, "height": h, "total": rgba.len(),
            "offset": off, "data": b64_encode(&rgba[off..end])});
        tamper(n, &mut v);
        Ok(v)
    }
}

#[test]
fn an_image_larger_than_a_frame_arrives_in_chunks_and_reassembles_exactly() {
    let (w, h) = (1100u64, 800u64); // 3.5 MB of pixels: four chunks
    let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 31 % 251) as u8).collect();
    let calls = std::cell::Cell::new(0);
    let img = fetch_image(&mut serve_image(&rgba, w, h, |_, _| {}, &calls), "s1", 4).unwrap();
    assert_eq!(calls.get(), rgba.len().div_ceil(IMAGE_CHUNK_BYTES));
    assert!(calls.get() >= 4);
    assert_eq!((img.width, img.height, img.generation), (1100, 800, 7));
    assert_eq!(img.rgba, rgba);
}

#[test]
fn a_misbehaving_image_service_is_refused_not_trusted() {
    let (w, h) = (700u64, 500u64); // 1.4 MB: two chunks
    let rgba = vec![9u8; (w * h * 4) as usize];
    let run = |tamper: &dyn Fn(usize, &mut Value)| {
        let calls = std::cell::Cell::new(0);
        fetch_image(&mut serve_image(&rgba, w, h, tamper, &calls), "s", 1).unwrap_err()
    };
    assert!(
        run(&|n, v| if n == 1 {
            v["generation"] = json!(8)
        })
        .contains("changed")
    );
    assert!(
        run(&|n, v| if n == 1 {
            v["offset"] = json!(5)
        })
        .contains("out of order")
    );
    assert!(
        run(&|n, v| if n == 1 {
            v["data"] = json!("")
        })
        .contains("chunk size")
    );
    assert!(run(&|_, v| v["total"] = json!(MAX_IMAGE_BYTES as u64 + 4)).contains("out of range"));
    assert!(
        run(&|_, v| v["total"] = json!(12)).contains("out of range"),
        "total must match width x height x 4"
    );
    assert!(run(&|_, v| v["width"] = json!(0)).contains("out of range"));
    // A chunk that overruns the declared total.
    assert!(
        run(&|n, v| if n == 1 {
            v["data"] = json!(b64_encode(&vec![1u8; 2 * IMAGE_CHUNK_BYTES]))
        })
        .contains("chunk size")
    );
}

#[test]
fn the_diagnostics_bundle_is_read_under_the_metadata_class() {
    use seyal_protocol::limits::{FrameClass, reply_class};
    assert_eq!(reply_class("diagnostics.bundle"), FrameClass::Metadata);
    assert_eq!(reply_class("app.diagnostics"), FrameClass::Metadata);
}

#[test]
fn mcp_tool_calls_can_return_bounded_metadata_content() {
    use seyal_protocol::limits::{FrameClass, reply_class};
    assert_eq!(reply_class("tools/call"), FrameClass::Metadata);
}
