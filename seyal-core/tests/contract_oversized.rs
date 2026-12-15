//! An oversized reply is a typed error, not a dropped connection. Its own test binary: the reply
//! limit is process-global, so no other test may run while it is lowered.
mod common;

use std::thread;

use serde_json::json;
use seyal_core::{client::Client, runtime::Runtime, server};
use seyal_protocol::ErrorCode;

#[test]
fn an_oversized_reply_is_a_typed_error_and_the_connection_keeps_serving() {
    let rt = Runtime::with_state(Some(common::unique_dir("big").join("layout.json")));
    let sock = common::unique_socket("big");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    // core.info is a few KiB; with the limit below that, its reply cannot be sent.
    server::set_reply_limit(400);
    let e = c.call_checked("core.info", json!({})).unwrap().unwrap_err();
    server::set_reply_limit(seyal_protocol::MAX_FRAME_BYTES);
    assert_eq!(e.kind(), ErrorCode::TooLarge, "{e}");
    assert!(e.message.contains("core.info"));
    assert_eq!(
        c.call("core.info", json!({})).unwrap()["protocol"],
        1,
        "same connection still serves"
    );
}
