//! Pane tokens can read their own results and their descendants’ results.
mod common;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const STANDIN: &str = "printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; echo standin-ready; while IFS= read -r l; do echo \"got: $l\"; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sal{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}
fn token_of(r: &Arc<Runtime>, agent: &str) -> String {
    until("token printed", || {
        let t = ok(r, "agent.read", json!({"agent": agent, "redact": false}))["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        t.split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    })
}
fn connect(sock: &std::path::Path, token: &str) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}
fn denied(c: &mut Client, m: &str, p: Value) {
    let e = c.call(m, p.clone()).expect_err(m).to_string();
    assert!(e.starts_with("denied"), "{m} {p}: {e}");
}

#[test]
fn a_child_cannot_read_its_parents_reply_and_a_parent_reads_down() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    ok(
        &rt,
        "agent.start",
        json!({"name": "root", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    // An unrelated agent started by the embedding app: no spawn link to anything.
    ok(
        &rt,
        "agent.start",
        json!({"name": "loner", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    let root_tok = token_of(&rt, "root");
    let mut root = connect(&sock, &root_tok);
    root.call("agent.start", json!({"name": "kid", "kind": "standin", "argv": standin, "placement": "tab", "parent": "root", "focus": false}))
        .unwrap();
    root.call("agent.start", json!({"name": "sib", "kind": "standin", "argv": standin, "placement": "tab", "parent": "root", "focus": false}))
        .unwrap();
    let kid_tok = token_of(&rt, "kid");
    let mut kid = connect(&sock, &kid_tok);
    kid.call("agent.start", json!({"name": "grand", "kind": "standin", "argv": standin, "placement": "tab", "parent": "kid", "focus": false}))
        .unwrap();
    let grand_tok = token_of(&rt, "grand");
    let mut grand = connect(&sock, &grand_tok);
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent": "kid"}))["parent"],
        "root"
    );

    // The parent's thread: a long reply holding a configured secret, then a typed prompt.
    let secret = "api_key=sk-abcdefghijklmnopqrstuvwxyz0123456789";
    let sent = ok(
        &rt,
        "agent.prompt",
        json!({"agent": "root", "text": "produce a reply"}),
    );
    ok(
        &rt,
        "agent.report",
        json!({"agent": "root", "state": "idle", "submission": sent["submission"], "seq": 1, "reply": format!("final: {secret} {}", "y".repeat(20_000))}),
    );
    ok(
        &rt,
        "thread.append",
        json!({"agent": "root", "source": "typed", "role": "prompt", "text": "private prompt text"}),
    );

    // The root may read its own last reply.
    let got = root
        .call(
            "thread.get",
            json!({"agent": "root", "role": "reply", "limit": 1}),
        )
        .unwrap();
    let entries = got["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{got}");
    assert_eq!(entries[0]["role"], "reply");
    let text = entries[0]["text"].as_str().unwrap();
    assert!(text.len() <= 8192 + 64, "bounded: {}", text.len());
    assert!(!text.contains("abcdefghijklmnopqrstuvwxyz0123"), "masked");
    assert!(!got.to_string().contains("private prompt text"));

    // The parent’s results are private to the child.
    for (m, p) in [
        ("thread.get", json!({"agent": "root"})),
        (
            "thread.get",
            json!({"agent": "root", "role": "reply", "limit": 1}),
        ),
        (
            "thread.get",
            json!({"agent": "root", "role": "reply", "limit": 2}),
        ),
        (
            "thread.get",
            json!({"agent": "root", "role": "prompt", "limit": 1}),
        ),
        ("agent.read", json!({"agent": "root"})),
        ("agent.get", json!({"agent": "root"})),
        ("agent.prompt", json!({"agent": "root", "text": "x"})),
        (
            "thread.get",
            json!({"agent": "sib", "role": "reply", "limit": 1}),
        ),
        (
            "thread.get",
            json!({"agent": "loner", "role": "reply", "limit": 1}),
        ),
    ] {
        denied(&mut kid, m, p);
    }
    denied(
        &mut grand,
        "thread.get",
        json!({"agent": "kid", "role": "reply", "limit": 1}),
    );
    denied(
        &mut grand,
        "thread.get",
        json!({"agent": "root", "role": "reply", "limit": 1}),
    );
    ok(
        &rt,
        "thread.append",
        json!({"agent": "kid", "source": "typed", "role": "reply", "text": "child result"}),
    );
    let reply = root
        .call("thread.get", json!({"agent": "kid", "role": "reply"}))
        .unwrap();
    assert_eq!(reply["entries"][0]["text"], "child result");
    let mut sibling = connect(&sock, &token_of(&rt, "sib"));
    for agent in ["root", "kid"] {
        denied(
            &mut sibling,
            "thread.get",
            json!({"agent": agent, "role": "reply", "limit": 1}),
        );
    }
    // The parent reads down, to the child and to the grandchild.
    for who in ["kid", "grand"] {
        assert!(
            root.call("thread.get", json!({"agent": who})).is_ok(),
            "{who}"
        );
    }
    // The child may read its own thread; the parent is not readable from a sibling's token.
    assert!(kid.call("thread.get", json!({"agent": "kid"})).is_ok());
}

#[test]
fn a_closed_parents_name_taken_by_another_agent_gives_no_read() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    ok(
        &rt,
        "agent.start",
        json!({"name": "root", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    let mut root = connect(&sock, &token_of(&rt, "root"));
    root.call("agent.start", json!({"name": "kid", "kind": "standin", "argv": standin, "placement": "tab", "parent": "root", "focus": false}))
        .unwrap();
    let mut kid = connect(&sock, &token_of(&rt, "kid"));
    ok(
        &rt,
        "agent.report",
        json!({"agent": "root", "state": "idle", "reply": "one"}),
    );
    // A child never reads its parent's reply (finding 1): only its own and its descendants' results.
    denied(
        &mut kid,
        "thread.get",
        json!({"agent": "root", "role": "reply", "limit": 1}),
    );
    ok(
        &rt,
        "agent.close",
        json!({"agent": "root", "confirm": true}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name": "root", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    ok(
        &rt,
        "agent.report",
        json!({"agent": "root", "state": "idle", "reply": "two"}),
    );
    denied(
        &mut kid,
        "thread.get",
        json!({"agent": "root", "role": "reply", "limit": 1}),
    );
}

#[test]
fn a_renamed_agent_keeps_its_thread_and_the_freed_name_starts_empty() {
    let rt = Runtime::new();
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    ok(
        &rt,
        "agent.start",
        json!({"name": "old", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    ok(
        &rt,
        "thread.append",
        json!({"agent": "old", "source": "reported", "role": "reply", "text": "private"}),
    );
    ok(&rt, "agent.rename", json!({"agent": "old", "to": "new"}));
    ok(
        &rt,
        "agent.start",
        json!({"name": "old", "kind": "standin", "argv": standin, "placement": "tab"}),
    );
    let reused = ok(&rt, "thread.get", json!({"agent": "old", "role": "reply"}));
    assert_eq!(reused["entries"].as_array().unwrap().len(), 0, "{reused}");
    let moved = ok(&rt, "thread.get", json!({"agent": "new", "role": "reply"}));
    assert_eq!(moved["entries"][0]["text"], "private", "{moved}");
}

/// A claude-like transcript of two assistant messages, `<name> one` and `<name> two`, under the
/// test HOME's `~/.claude/projects` (a root of the built-in claude profile).
fn write_transcript(name: &str) -> String {
    let home = PathBuf::from(std::env::var_os("HOME").expect("tests/common sets HOME"));
    let dir = home.join(".claude/projects/lineage");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.jsonl"));
    let line = |t: String| {
        json!({"type": "assistant", "message": {"role": "assistant",
            "content": [{"type": "text", "text": t}]}})
        .to_string()
    };
    let body = format!(
        "{}\n{}\n",
        line(format!("{name} one")),
        line(format!("{name} two"))
    );
    std::fs::write(&path, body).unwrap();
    path.to_str().unwrap().to_owned()
}

/// The agent's own hook (a claude `Stop`) names its transcript, as it would from its pane.
fn name_transcript(rt: &Arc<Runtime>, agent: &str, path: &str) {
    let pane = ok(rt, "agent.get", json!({"agent": agent}))["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        rt,
        "agent.report",
        json!({"agent": agent, "state": "working", "provider_session": agent}),
    );
    ok(
        rt,
        "pane.report",
        json!({"pane": pane, "hook": {"kind": "claude", "event": "Stop",
            "fields": {"transcript_path": path}}}),
    );
}

#[test]
fn transcript_reads_follow_lineage_downward() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    for n in ["root", "loner"] {
        ok(
            &rt,
            "agent.start",
            json!({"name": n, "kind": "claude", "argv": standin, "placement": "tab"}),
        );
    }
    let mut root = connect(&sock, &token_of(&rt, "root"));
    for n in ["kid", "sib"] {
        root.call("agent.start", json!({"name": n, "kind": "claude", "argv": standin, "placement": "tab", "parent": "root", "focus": false}))
            .unwrap();
    }
    let mut kid = connect(&sock, &token_of(&rt, "kid"));
    kid.call("agent.start", json!({"name": "grand", "kind": "claude", "argv": standin, "placement": "tab", "parent": "kid", "focus": false}))
        .unwrap();
    let mut grand = connect(&sock, &token_of(&rt, "grand"));
    for n in ["root", "kid", "sib", "grand", "loner"] {
        name_transcript(&rt, n, &write_transcript(n));
    }
    let texts = |v: &Value| -> Vec<String> {
        v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["text"].as_str().unwrap().to_owned())
            .collect()
    };

    // The parent reads its child and grandchild, and itself.
    let got = root
        .call("thread.transcript", json!({"agent": "kid", "limit": 2}))
        .unwrap();
    assert_eq!(texts(&got), ["kid one", "kid two"], "{got}");
    assert_eq!(got["source"], "transcript");
    assert_eq!(got["available"], true);
    let got = root
        .call("thread.transcript", json!({"agent": "grand"}))
        .unwrap();
    assert_eq!(texts(&got), ["grand two"], "{got}");
    assert!(
        root.call("thread.transcript", json!({"agent": "root"}))
            .is_ok()
    );
    // The path is never in a reply.
    assert!(!got.to_string().contains(".jsonl"), "{got}");

    let mut sibling = connect(&sock, &token_of(&rt, "sib"));
    for agent in ["root", "kid"] {
        denied(&mut sibling, "thread.transcript", json!({"agent": agent}));
    }

    // The child cannot read the parent’s transcript at either default or explicit limit.
    for p in [
        json!({"agent": "root", "limit": 1}),
        json!({"agent": "root"}),
    ] {
        denied(&mut kid, "thread.transcript", p);
    }
    // Nothing more of the parent, and nobody else: two messages, a sibling, the unlinked agent.
    denied(
        &mut kid,
        "thread.transcript",
        json!({"agent": "root", "limit": 2}),
    );
    denied(
        &mut kid,
        "thread.transcript",
        json!({"agent": "root", "limit": 20}),
    );
    denied(
        &mut kid,
        "thread.transcript",
        json!({"agent": "sib", "limit": 1}),
    );
    denied(
        &mut kid,
        "thread.transcript",
        json!({"agent": "loner", "limit": 1}),
    );
    // The child reads itself and its own child.
    assert!(
        kid.call("thread.transcript", json!({"agent": "kid", "limit": 2}))
            .is_ok()
    );
    assert!(
        kid.call("thread.transcript", json!({"agent": "grand"}))
            .is_ok()
    );
    denied(
        &mut grand,
        "thread.transcript",
        json!({"agent": "kid", "limit": 1}),
    );
    denied(
        &mut grand,
        "thread.transcript",
        json!({"agent": "root", "limit": 1}),
    );
    denied(
        &mut grand,
        "thread.transcript",
        json!({"agent": "sib", "limit": 1}),
    );
}

#[test]
fn reads_follow_the_agent_record_through_concurrent_renames_and_reuse() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    for n in ["root", "loner"] {
        ok(
            &rt,
            "agent.start",
            json!({"name": n, "kind": "claude", "argv": standin, "placement": "tab"}),
        );
    }
    let mut root = connect(&sock, &token_of(&rt, "root"));
    root.call("agent.start", json!({"name": "kid", "kind": "claude", "argv": standin, "placement": "tab", "parent": "root", "focus": false}))
        .unwrap();
    for n in ["kid", "loner"] {
        name_transcript(&rt, n, &write_transcript(n));
        ok(
            &rt,
            "thread.append",
            json!({"agent": n, "source": "reported", "role": "reply", "text": format!("{n}-private")}),
        );
    }
    let stop = Arc::new(AtomicBool::new(false));
    let renamer = {
        let (rt, stop) = (rt.clone(), stop.clone());
        thread::spawn(move || {
            let mv = |from: &str, to: &str| {
                ok(&rt, "agent.rename", json!({"agent": from, "to": to}));
            };
            let mut cycles = 0u64;
            while !stop.load(Ordering::SeqCst) {
                // Between the second and third step, `kid` names the unrelated agent.
                mv("kid", "kid-away");
                mv("loner", "kid");
                mv("kid", "loner");
                mv("kid-away", "kid");
                cycles += 1;
            }
            cycles
        })
    };
    let (mut reads, mut answered) = (0u32, 0u32);
    let end = Instant::now() + Duration::from_secs(20);
    while (reads < 400 || answered < 20) && Instant::now() < end {
        reads += 1;
        for (m, p) in [
            ("thread.get", json!({"agent": "kid", "role": "reply"})),
            ("thread.transcript", json!({"agent": "kid", "limit": 2})),
        ] {
            match root.call(m, p) {
                Ok(v) => {
                    assert!(
                        !v.to_string().contains("loner"),
                        "{m} returned the unrelated agent's data: {v}"
                    );
                    answered += 1;
                }
                Err(e) => {
                    let e = e.to_string();
                    assert!(
                        ["denied", "agent_replaced", "not_found"]
                            .iter()
                            .any(|code| e.starts_with(code)),
                        "{m}: {e}"
                    );
                }
            }
        }
    }
    stop.store(true, Ordering::SeqCst);
    let cycles = renamer.join().unwrap();
    assert!(cycles > 0, "the renames never ran");
    assert!(answered > 0, "no read was answered in {reads} rounds");
}

#[test]
fn reported_context_names_the_agent_that_holds_it_now() {
    let rt = Runtime::new();
    let standin = json!(["/bin/sh", "-c", STANDIN]);
    for n in ["first", "second"] {
        ok(
            &rt,
            "agent.start",
            json!({"name": n, "kind": "claude", "argv": standin, "placement": "tab"}),
        );
    }
    let reported = ok(
        &rt,
        "context.report",
        json!({"agent": "first", "used": 3, "limit": 9}),
    );
    assert_eq!(reported["agent"], "first");
    ok(
        &rt,
        "agent.rename",
        json!({"agent": "first", "to": "moved"}),
    );
    // The old name now belongs to another agent, which has reported nothing.
    ok(
        &rt,
        "agent.rename",
        json!({"agent": "second", "to": "first"}),
    );
    let moved = ok(&rt, "context.get", json!({"agent": "moved"}));
    assert_eq!(
        (
            moved["agent"].as_str(),
            moved["known"].as_bool(),
            moved["used"].as_u64()
        ),
        (Some("moved"), Some(true), Some(3)),
        "{moved}"
    );
    let reused = ok(&rt, "context.get", json!({"agent": "first"}));
    assert_eq!(
        (reused["agent"].as_str(), reused["known"].as_bool()),
        (Some("first"), Some(false)),
        "{reused}"
    );
    ok(
        &rt,
        "context.report",
        json!({"agent": "first", "used": 5, "limit": 9}),
    );
    let reused = ok(&rt, "context.get", json!({"agent": "first"}));
    assert_eq!(
        (reused["agent"].as_str(), reused["used"].as_u64()),
        (Some("first"), Some(5)),
        "{reused}"
    );
    ok(
        &rt,
        "agent.rename",
        json!({"agent": "moved", "to": "third"}),
    );
    let third = ok(&rt, "context.get", json!({"agent": "third"}));
    assert_eq!(
        (third["agent"].as_str(), third["used"].as_u64()),
        (Some("third"), Some(3)),
        "{third}"
    );
}
