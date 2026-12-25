//! OSC 52 clipboard writes at the engine: an over-limit, malformed or fragmented request is
//! rejected whole, whatever way the output is split into reads (#538).
mod common;

use seyal_core::engine::{
    api::{Engine, MAX_CLIPBOARD_BYTES},
    vt::VtEngine,
};
use seyal_protocol::screen_sync::b64_encode;

fn engine() -> VtEngine {
    VtEngine::new(40, 4).expect("engine")
}

fn feed_split(e: &mut VtEngine, bytes: &[u8], chunk: usize) -> Vec<String> {
    let mut got = Vec::new();
    for part in bytes.chunks(chunk.max(1)) {
        e.feed(part);
        got.extend(e.take_clipboard());
    }
    got
}

fn osc52(text: &[u8], end: &[u8]) -> Vec<u8> {
    let mut seq = b"\x1b]52;c;".to_vec();
    seq.extend_from_slice(b64_encode(text).as_bytes());
    seq.extend_from_slice(end);
    seq
}

#[test]
fn an_over_limit_write_is_dropped_whole_in_every_split() {
    for over in [1usize, 1000, 60_000, 300_000, 600_000] {
        let text = vec![b'A'; MAX_CLIPBOARD_BYTES + over];
        for end in [b"\x07".as_slice(), b"\x1b\\".as_slice()] {
            let seq = osc52(&text, end);
            for chunk in [1usize << 20, 65_536, 4096, 1000, 77] {
                let mut e = engine();
                let got = feed_split(&mut e, &seq, chunk);
                assert!(
                    got.is_empty(),
                    "over {over}, chunk {chunk}: a partial write of {:?} bytes was queued",
                    got.iter().map(String::len).collect::<Vec<_>>()
                );
                // The next request still works.
                let got = feed_split(&mut e, &osc52(b"marker", b"\x07"), chunk);
                assert_eq!(got, ["marker"]);
            }
        }
    }
}

#[test]
fn a_write_at_the_limit_arrives_whole_in_every_split() {
    let text = vec![b'B'; MAX_CLIPBOARD_BYTES];
    let seq = osc52(&text, b"\x07");
    for chunk in [1usize << 21, 65_536, 4096, 77] {
        let mut e = engine();
        let got = feed_split(&mut e, &seq, chunk);
        assert_eq!(got.len(), 1, "chunk {chunk}");
        assert_eq!(got[0].len(), MAX_CLIPBOARD_BYTES);
    }
}

#[test]
fn a_write_split_at_every_byte_arrives_whole_and_exactly_once() {
    let seq = osc52("h\u{e9}llo \u{65e5}\u{672c}\n".as_bytes(), b"\x1b\\");
    for split in 0..=seq.len() {
        let mut e = engine();
        e.feed(&seq[..split]);
        let mut got = e.take_clipboard();
        e.feed(&seq[split..]);
        got.extend(e.take_clipboard());
        assert_eq!(got, ["h\u{e9}llo \u{65e5}\u{672c}\n"], "split at {split}");
    }
}

#[test]
fn malformed_requests_are_rejected_whole() {
    let valid = b64_encode(b"payload");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "garbage after valid base64",
            format!("\x1b]52;c;{valid}%%%%\x07").into_bytes(),
        ),
        (
            "garbage inside",
            format!("\x1b]52;c;{}!!{}\x07", &valid[..4], &valid[4..]).into_bytes(),
        ),
        ("not base64", b"\x1b]52;c;%%notbase64\x07".to_vec()),
        (
            "invalid UTF-8",
            format!("\x1b]52;c;{}\x07", b64_encode(&[0xff, 0xfe, 0x41])).into_bytes(),
        ),
        ("empty", b"\x1b]52;c;\x07".to_vec()),
        ("a read request", b"\x1b]52;c;?\x07".to_vec()),
        (
            "primary selection",
            format!("\x1b]52;p;{valid}\x07").into_bytes(),
        ),
        (
            "no selection field",
            format!("\x1b]52;{valid}\x07").into_bytes(),
        ),
    ];
    for (what, bytes) in cases {
        for chunk in [bytes.len().max(1), 3, 1] {
            let mut e = engine();
            let got = feed_split(&mut e, &bytes, chunk);
            assert!(got.is_empty(), "{what} (chunk {chunk}) queued {got:?}");
            // The engine still serves the next, valid request.
            assert_eq!(
                feed_split(&mut e, &osc52(b"next", b"\x07"), chunk),
                ["next"],
                "{what}"
            );
        }
    }
}

#[test]
fn a_flood_of_requests_queues_at_most_the_bound_and_keeps_the_oldest() {
    use seyal_core::engine::api::MAX_CLIPBOARD_QUEUE;
    let mut e = engine();
    let mut all = Vec::new();
    for i in 0..MAX_CLIPBOARD_QUEUE + 20 {
        all.extend(osc52(format!("w{i}").as_bytes(), b"\x07"));
    }
    e.feed(&all);
    let got = e.take_clipboard();
    assert_eq!(got.len(), MAX_CLIPBOARD_QUEUE);
    assert_eq!(got[0], "w0");
}

#[test]
fn an_unterminated_write_waits_and_queues_nothing_until_it_ends() {
    let mut e = engine();
    e.feed(format!("\x1b]52;c;{}", b64_encode(b"later")).as_bytes());
    assert!(e.take_clipboard().is_empty());
    e.feed(b"\x07");
    assert_eq!(e.take_clipboard(), ["later"]);
}
