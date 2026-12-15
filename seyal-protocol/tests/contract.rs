//! Contract tests for the wire crate: checked-in fixtures decode, re-encode and fail the way the
//! contract says. The same fixture files drive the service-side suites in seyal-core.

use std::io::Cursor as Bytes;

use serde_json::{Value, json};
use seyal_protocol::{
    ErrorCode, Frame, FrameError, Hello, MAX_FRAME_BYTES, Offer, read_frame, read_frame_typed,
    version::negotiate, write_frame,
};

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn cases(name: &str) -> Vec<Value> {
    fixture(name)["cases"].as_array().unwrap().clone()
}

fn encode(body: &[u8], len: Option<u64>) -> Vec<u8> {
    let mut v = (len.unwrap_or(body.len() as u64) as u32)
        .to_be_bytes()
        .to_vec();
    v.extend_from_slice(body);
    v
}

#[test]
fn valid_frames_decode_to_their_kind_and_reencode_without_unknown_fields() {
    for c in cases("frames.json") {
        let name = c["name"].as_str().unwrap();
        let wire = encode(c["frame"].to_string().as_bytes(), None);
        let frame = read_frame_typed(&mut Bytes::new(wire)).unwrap().unwrap();
        let kind = match &frame {
            Frame::Request(_) => "request",
            Frame::Response(_) => "response",
            Frame::Event(_) => "event",
        };
        assert_eq!(kind, c["kind"], "{name}");
        let mut out = vec![];
        write_frame(&mut out, &frame).unwrap();
        let back = read_frame(&mut Bytes::new(out)).unwrap().unwrap();
        assert_eq!(back, frame, "{name}: round trip");
        let expected = c.get("reencoded").unwrap_or(&c["frame"]);
        assert_eq!(&serde_json::to_value(&frame).unwrap(), expected, "{name}");
    }
}

#[test]
fn invalid_frames_are_rejected_with_a_typed_reason() {
    for c in cases("bad_frames.json") {
        let name = c["name"].as_str().unwrap();
        let body = c["body"].as_str().unwrap().as_bytes();
        let mut wire = if c["no_header"] == json!(true) {
            vec![]
        } else {
            encode(body, c["len"].as_u64())
        };
        if let Some(n) = c["header_bytes"].as_u64() {
            wire.truncate(n as usize);
        }
        let got = read_frame_typed(&mut Bytes::new(wire.clone()));
        match (c["expect"].as_str().unwrap(), got) {
            ("clean_close", Ok(None)) => {}
            ("too_large", Err(e @ FrameError::TooLarge { .. })) => {
                assert_eq!(e.code(), Some(ErrorCode::TooLarge), "{name}")
            }
            ("truncated", Err(e @ FrameError::Truncated)) => {
                assert_eq!(e.code(), Some(ErrorCode::InvalidParams), "{name}")
            }
            ("malformed", Err(e @ FrameError::Malformed(_))) => {
                assert_eq!(e.code(), Some(ErrorCode::InvalidParams), "{name}")
            }
            (want, got) => panic!("{name}: wanted {want}, got {got:?}"),
        }
        // The io view agrees: only a clean close is `Ok`.
        let io = read_frame(&mut Bytes::new(wire));
        assert_eq!(io.is_ok(), c["expect"] == "clean_close", "{name}");
    }
}

#[test]
fn an_oversized_header_reserves_nothing_and_an_oversized_send_is_refused() {
    // The header alone must fail before any body is read or allocated.
    let wire = encode(b"", Some(MAX_FRAME_BYTES as u64 + 1));
    assert!(matches!(
        read_frame_typed(&mut Bytes::new(wire)),
        Err(FrameError::TooLarge { .. })
    ));
    let big = json!({"id": 1, "ok": true, "result": "x".repeat(MAX_FRAME_BYTES)});
    let mut out = vec![];
    let e = write_frame(&mut out, &big).unwrap_err();
    assert!(
        FrameError::is_too_large(&e),
        "a refused send is distinguishable from a broken link"
    );
    assert!(!FrameError::is_too_large(&std::io::Error::other("x")));
    assert!(out.is_empty(), "nothing is written for a refused frame");
}

#[test]
fn a_frame_stream_is_read_in_order_to_a_clean_close() {
    let mut wire = vec![];
    for id in 1..=3u64 {
        write_frame(&mut wire, &json!({"id": id, "method": "core.info"})).unwrap();
    }
    let mut r = Bytes::new(wire);
    for id in 1..=3u64 {
        match read_frame(&mut r).unwrap().unwrap() {
            Frame::Request(q) => assert_eq!(q.id, id),
            other => panic!("{other:?}"),
        }
    }
    assert!(read_frame(&mut r).unwrap().is_none());
}

#[test]
fn a_response_must_be_exactly_ok_or_an_error() {
    let ok = |v: Value| serde_json::from_value::<seyal_protocol::Response>(v).unwrap();
    assert!(
        ok(json!({"id": 1, "ok": true, "result": 1}))
            .into_result()
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        ok(json!({"id": 1, "ok": false, "error": {"code": "denied", "message": "no"}}))
            .into_result()
            .unwrap()
            .unwrap_err()
            .kind(),
        ErrorCode::Denied
    );
    for bad in [
        json!({"id": 1, "ok": false}),
        json!({"id": 1, "ok": true, "error": {"code": "c", "message": "m"}}),
    ] {
        assert!(matches!(
            ok(bad).into_result(),
            Err(FrameError::Malformed(_))
        ));
    }
}

#[test]
fn negotiation_fixtures_hold_for_the_contract_rules() {
    const FEATURES: &[&str] = &["resume-events", "scoped-tokens"];
    let current = Offer {
        min: 1,
        max: 1,
        features: FEATURES,
    };
    for c in cases("negotiation.json") {
        let name = c["name"].as_str().unwrap();
        let got = Hello::from_params(&c["params"])
            .map_err(|e| e.kind())
            .and_then(|h| negotiate(&current, &h).map_err(|e| e.code));
        match (c.get("error"), got) {
            (Some(code), Err(e)) => assert_eq!(e.as_str(), code.as_str().unwrap(), "{name}"),
            (None, Ok(v)) => assert_eq!(json!(v), c["result_subset"]["negotiated"], "{name}"),
            (want, got) => panic!("{name}: wanted {want:?}, got {got:?}"),
        }
    }
}
