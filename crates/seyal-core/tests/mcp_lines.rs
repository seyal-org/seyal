//! MCP stdio line limits, independent of the Unix-socket framing: an endless or oversized line is
//! skipped without being buffered, a missing final newline is still a line, and many small lines
//! are served one after another.
use std::io::{BufRead, BufReader, Cursor, Read};

use serde_json::{Value, json};
use seyal_core::mcp::{Line, MAX_LINE_BYTES, MAX_REPLY_LINE_BYTES, read_line_bounded, serve_lines};

fn run(input: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut call = |_: &str, _: Value| -> Result<Value, String> { Ok(json!({})) };
    serve_lines(&mut Cursor::new(input.to_vec()), &mut out, &mut call).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// A ping whose line (without newline) is exactly `n` bytes.
fn ping_of(n: usize) -> String {
    let shell = json!({"jsonrpc":"2.0","id":1,"method":"ping","pad":""})
        .to_string()
        .len();
    json!({"jsonrpc":"2.0","id":1,"method":"ping","pad":"x".repeat(n - shell)}).to_string()
}

#[test]
fn a_line_exactly_at_the_limit_is_served_and_one_byte_over_is_refused_then_reading_goes_on() {
    let mut input = ping_of(MAX_LINE_BYTES).into_bytes();
    input.push(b'\n');
    let at = run(&input);
    assert_eq!(at.len(), 1);
    assert_eq!(at[0]["result"], json!({}));

    let mut input = ping_of(MAX_LINE_BYTES + 1).into_bytes();
    input.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
    let r = run(&input);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[0]["error"]["code"], -32600);
    assert!(
        r[0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains(&(MAX_LINE_BYTES + 1).to_string())
    );
    assert_eq!(r[0]["id"], Value::Null);
    assert_eq!(r[1]["id"], 2, "the next line is read normally");
}

#[test]
fn a_missing_final_newline_is_still_a_line_and_an_oversized_one_is_refused() {
    let r = run(br#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["id"], 3);
    // CRLF line ends are accepted.
    assert_eq!(
        run(b"{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"ping\"}\r\n")[0]["id"],
        4
    );
    // Oversized and never terminated.
    let r = run(&vec![b'a'; MAX_LINE_BYTES + 10]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["error"]["code"], -32600);
}

#[test]
fn an_endless_line_is_discarded_as_it_streams_and_never_held() {
    // 256 MiB with no newline: read through a small buffer, so the reader must be discarding.
    let total = 256 * 1024 * 1024u64;
    let mut input = BufReader::with_capacity(8192, std::io::repeat(b'a').take(total));
    match read_line_bounded(&mut input, MAX_LINE_BYTES).unwrap() {
        Some(Line::TooLong { skipped }) => assert_eq!(skipped as u64, total),
        other => panic!("{other:?}"),
    }
    assert!(
        read_line_bounded(&mut input, MAX_LINE_BYTES)
            .unwrap()
            .is_none()
    );
}

#[test]
fn many_small_lines_and_blank_and_garbage_lines_are_served_in_order() {
    let mut input = Vec::new();
    for id in 0..50_000u32 {
        input.extend_from_slice(
            format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n").as_bytes(),
        );
        if id % 1000 == 0 {
            input.extend_from_slice(b"\n   \nnot json\n\xff\xfe\n");
        }
    }
    let r = run(&input);
    assert_eq!(
        r.len(),
        50_000,
        "garbage lines are skipped, every ping answered"
    );
    assert!(r.iter().enumerate().all(|(i, v)| v["id"] == i as u64));
}

#[test]
fn the_reader_never_holds_more_than_the_limit() {
    // A reader that records the most it was ever asked to supply at once through fill_buf.
    struct Spy<R>(R, usize);
    impl<R: BufRead> Read for Spy<R> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl<R: BufRead> BufRead for Spy<R> {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            let b = self.0.fill_buf()?;
            self.1 = self.1.max(b.len());
            Ok(b)
        }
        fn consume(&mut self, n: usize) {
            self.0.consume(n)
        }
    }
    let mut data = vec![b'z'; 1_000_000];
    data.push(b'\n');
    data.extend_from_slice(b"ok\n");
    let mut spy = Spy(BufReader::with_capacity(4096, Cursor::new(data)), 0);
    assert!(matches!(
        read_line_bounded(&mut spy, 100).unwrap(),
        Some(Line::TooLong { skipped: 1_000_000 })
    ));
    assert_eq!(
        read_line_bounded(&mut spy, 100).unwrap(),
        Some(Line::Text("ok".into()))
    );
    assert!(
        spy.1 <= 4096,
        "the source was only ever read a buffer at a time"
    );
}

#[test]
fn a_reply_over_the_reply_limit_becomes_an_error_the_agent_can_act_on() {
    let mut out = Vec::new();
    let big = "q".repeat(MAX_REPLY_LINE_BYTES);
    let mut call = |_: &str, _: Value| -> Result<Value, String> { Ok(json!({"big": big})) };
    let msg = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"seyal_session_list","arguments":{}}});
    let mut input = Cursor::new(format!("{msg}\n").into_bytes());
    serve_lines(&mut input, &mut out, &mut call).unwrap();
    let r: Value = serde_json::from_slice(out.trim_ascii()).unwrap();
    assert_eq!(r["id"], 9);
    assert_eq!(r["error"]["code"], -32603);
    assert!(out.len() < 1024);
}
