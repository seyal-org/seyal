//! Contract tests for the wire crate: checked-in fixtures decode, re-encode and fail the way the
//! contract says. The same fixture files drive the service-side suites in seyal-core.

use std::io::Cursor as Bytes;

use serde_json::{Value, json};
use seyal_protocol::{
    ErrorCode, Frame, FrameError, Hello, MAX_FRAME_BYTES, Offer, Request, Unsent, check_request,
    limits::CONTROL_FRAME_BYTES, read_frame, read_frame_max, read_frame_typed, screen_request,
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

/// The params of a `bad_requests.json` case, built as the fixture describes.
fn bad_request_params(c: &Value) -> Value {
    let mut p = c.get("params").cloned().unwrap_or_else(|| json!({}));
    if let Some(n) = c["params_nest"].as_u64() {
        let mut v = Value::Null;
        for _ in 0..n {
            v = Value::Array(vec![v]);
        }
        p["x"] = v;
    }
    if let Some(n) = c["params_text_bytes"].as_u64() {
        p[c["text_key"].as_str().unwrap()] = Value::String("x".repeat(n as usize));
    }
    p
}

/// `check_request` (what an in-process adapter applies) refuses exactly what the request reader
/// (what the socket service applies) refuses, with the same code, for every request fixture.
#[test]
fn check_request_agrees_with_the_request_reader_on_every_fixture() {
    for c in cases("bad_requests.json") {
        let name = c["name"].as_str().unwrap();
        let (method, params) = (c["method"].as_str().unwrap(), bad_request_params(&c));
        let checked = check_request(method, &params);
        let body = serde_json::to_vec(&Request {
            id: 1,
            method: method.into(),
            params,
        })
        .unwrap();
        let read = read_frame_max(&mut Bytes::new(encode(&body, None)), CONTROL_FRAME_BYTES);
        let (a, b) = (
            checked.as_ref().err().and_then(FrameError::code),
            read.as_ref().err().and_then(FrameError::code),
        );
        assert_eq!(a, b, "{name}: {checked:?} / {read:?}");
        // What the sender does: refuse, answer as the service would, or send it for the service
        // to decide.
        let (method, params) = (method, bad_request_params(&c));
        match (screen_request(method, &params), c.get("refused")) {
            (Err(Unsent::TooLarge(FrameError::TooLarge { max, .. })), Some(_)) => {
                assert_eq!(max, CONTROL_FRAME_BYTES, "{name}")
            }
            (Err(Unsent::Refused(e)), None) => {
                assert_eq!(e.code, c["error"].as_str().unwrap(), "{name}");
                let part = c["message_contains"].as_str().unwrap_or("");
                assert!(
                    part.contains("nesting") || part.contains("bulk.transfer"),
                    "{name}: only frame and input limits are refused before sending: {e}"
                );
                assert!(e.message.contains(part), "{name}: {e}");
            }
            (Ok(()), None) => {
                let part = c["message_contains"].as_str().unwrap_or("");
                assert!(
                    !part.contains("nesting") && !part.contains("bulk.transfer"),
                    "{name}"
                );
            }
            (got, _) => panic!("{name}: {got:?}"),
        }
    }
}

#[test]
fn check_request_holds_the_control_frame_and_depth_limits_exactly() {
    // Body of a request is the params plus a fixed envelope; find the largest string that fits.
    let fits = |n: usize| check_request("m", &json!({"s": "x".repeat(n)})).is_ok();
    let edge = (0..CONTROL_FRAME_BYTES).rev().find(|&n| fits(n)).unwrap();
    assert!(
        CONTROL_FRAME_BYTES - edge < 64,
        "only the envelope is outside the limit"
    );
    match check_request("m", &json!({"s": "x".repeat(edge + 1)})) {
        Err(FrameError::TooLarge { len, max }) => assert!(len > max && max == CONTROL_FRAME_BYTES),
        other => panic!("{other:?}"),
    }
    // Depth: envelope and params object are two levels; 62 arrays reach 64 exactly.
    let nest = |n: usize| {
        let mut v = Value::Null;
        for _ in 0..n {
            v = Value::Array(vec![v]);
        }
        json!({ "x": v })
    };
    assert!(check_request("m", &nest(62)).is_ok());
    assert!(matches!(
        check_request("m", &nest(63)),
        Err(FrameError::Malformed(_))
    ));
    // Brackets inside text are not nesting.
    assert!(check_request("m", &json!({"s": "[".repeat(1000)})).is_ok());
}
