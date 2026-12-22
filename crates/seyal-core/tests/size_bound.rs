//! A terminal size is bounded in the service, not only by the client: an oversized grid is refused
//! by `session.create` and `session.resize` before any PTY or engine is touched.
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::sync::Arc;

fn read_size(rt: &Arc<Runtime>, sid: &str) -> (u64, u64) {
    let r = rt.call("session.read", json!({"session": sid})).unwrap();
    (r["cols"].as_u64().unwrap(), r["rows"].as_u64().unwrap())
}

fn wait_size(rt: &Arc<Runtime>, sid: &str, want: (u64, u64)) {
    for _ in 0..200 {
        if read_size(rt, sid) == want {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("size is {:?}, wanted {want:?}", read_size(rt, sid));
}

fn code(r: Result<Value, seyal_protocol::ErrorBody>) -> String {
    r.expect_err("must be refused").code
}

#[test]
fn oversized_grid_is_refused_and_the_session_is_unharmed() {
    let rt = Runtime::with_state(Some(common::unique_dir("size-bound").join("layout.json")));
    let argv = json!(["/bin/sh"]);
    let new = rt
        .call(
            "session.create",
            json!({"argv": argv, "cols": 80, "rows": 24}),
        )
        .unwrap();
    let sid = new["session"].as_str().unwrap().to_owned();
    wait_size(&rt, &sid, (80, 24));

    for (cols, rows) in [(65535, 65535), (2001, 2001)] {
        let p = json!({"session": sid, "cols": cols, "rows": rows});
        assert_eq!(code(rt.call("session.resize", p)), "invalid_params");
        let p = json!({"argv": argv, "cols": cols, "rows": rows});
        assert_eq!(code(rt.call("session.create", p)), "invalid_params");
    }
    assert_eq!(read_size(&rt, &sid), (80, 24), "the screen is unchanged");

    // A normal size still works.
    let p = json!({"session": sid, "cols": 100, "rows": 30});
    rt.call("session.resize", p).unwrap();
    wait_size(&rt, &sid, (100, 30));
}
