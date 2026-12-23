//! The entry points of the activity claims, end to end: the hook command reading stdin and a
//! pane-scoped connection, both against a real daemon socket.
mod common;

use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn start() -> (Arc<Runtime>, PathBuf) {
    let sock = common::unique_socket("activity-entry");
    let rt = Runtime::new();
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    common::wait_ready(&sock);
    (rt, sock)
}

fn new_pane(rt: &Arc<Runtime>, name: &str) -> String {
    let ws = rt.call("workspace.create", json!({"name": name})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 337"]}),
    )
    .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// `seyalctl agent subagent <event>` with `stdin`, as a hook in `pane` would run it.
fn hook(sock: &PathBuf, pane: &str, event: &str, stdin: &[u8]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_TOKEN")
        .args(["agent", "subagent", event])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.to_vec();
    // The reader may stop early (rejecting the payload); a closed pipe is fine.
    let writer = thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let out = child.wait_with_output().unwrap();
    let _ = writer.join();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn claims(rt: &Arc<Runtime>) -> u64 {
    rt.call("activity.state", json!({"processes": false}))
        .unwrap()["counts"]["subagents"]
        .as_u64()
        .unwrap()
}

#[test]
fn hook_stdin_is_bounded_typed_and_a_bad_payload_changes_nothing() {
    let (rt, sock) = start();
    let pane = new_pane(&rt, "w");
    let agents_before = rt.call("agent.list", json!({})).unwrap();

    for (what, input) in [
        ("not json", b"{nope".to_vec()),
        ("empty", vec![]),
        ("wrong type", br#"{"agent_id": 7}"#.to_vec()),
        ("no id", br#"{"agent_type":"x"}"#.to_vec()),
    ] {
        let (code, text) = hook(&sock, &pane, "start", &input);
        assert_eq!(code, 2, "{what}: {text}");
    }
    // Valid JSON padded past the 1 MiB cap is refused whole, not accepted as a prefix.
    let mut big = br#"{"agent_id":"padded","pad":""#.to_vec();
    big.extend(std::iter::repeat_n(b'x', 1_100_000));
    big.extend(br#""}"#);
    let (code, text) = hook(&sock, &pane, "start", &big);
    assert_eq!(code, 2, "{text}");
    assert_eq!(rt.call("agent.list", json!({})).unwrap(), agents_before);
    assert_eq!(claims(&rt), 0);

    // A well-formed payload registers a claim; a stop with an unknown id changes nothing.
    let (code, text) = hook(
        &sock,
        &pane,
        "start",
        br#"{"agent_id":"one","agent_type":"t"}"#,
    );
    assert_eq!(code, 0, "{text}");
    assert_eq!(claims(&rt), 1);
    let (code, _) = hook(&sock, &pane, "stop", br#"{"agent_id":"other"}"#);
    assert_eq!(code, 0);
    assert_eq!(claims(&rt), 1);
    // An event that is neither start nor stop is rejected and leaves the claim alone.
    let (code, _) = hook(&sock, &pane, "bogus", br#"{"agent_id":"one"}"#);
    assert_ne!(code, 0);
    assert_eq!(claims(&rt), 1);
}

#[test]
fn a_pane_scoped_connection_claims_only_in_its_own_pane() {
    let (rt, sock) = start();
    let (mine, other) = (new_pane(&rt, "a"), new_pane(&rt, "b"));
    let mut human = Client::connect(&sock).unwrap();
    let t = human
        .call(
            "token.issue",
            json!({"label":"p","kind":"agent","subject":"pane","scopes":["read","input"],
                "panes":[mine],"ttl_secs":60}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": t["token"]})).unwrap();
    let denied = c
        .call(
            "pane.subagent",
            json!({"pane":other,"event":"start","id":"x"}),
        )
        .unwrap_err()
        .to_string();
    assert!(denied.contains("denied"), "{denied}");
    assert_eq!(claims(&rt), 0, "a foreign pane records nothing");
    let r: Value = c
        .call(
            "pane.subagent",
            json!({"pane":mine,"event":"start","id":"x"}),
        )
        .unwrap();
    assert_eq!(r["subagents"], 1, "{r}");
    // The same connection may not clear another pane's unseen mark either.
    let e = c
        .call("activity.seen", json!({"pane": mine}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("denied"), "{e}");
}
