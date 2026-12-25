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
