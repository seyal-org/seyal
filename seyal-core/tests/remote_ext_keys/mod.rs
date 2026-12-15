//! F09 residual: remote.exec, remote.write_file and forwarded-socket calls are once per key.
//! Shares the fake ssh and helpers of `remote_ext.rs`.
#![allow(
    unused_imports,
    reason = "the glob brings the parent's helpers; each use is by name"
)]

use super::*;

#[test]
fn remote_exec_is_once_per_key_and_a_dropped_link_is_uncertain() {
    let (r, d) = rt_in("rexec");
    let side = d.join("side");
    let cmd = format!("echo ran >> {}", side.display());
    let runs = || std::fs::read_to_string(&side).map_or(0, |s| s.lines().count());
    let call = |host: &str, c: &str, extra: Value| {
        let mut p = json!({"host": host, "command": c});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        r.call("remote.exec", p)
    };
    // The command ran remotely; the link died before the answer.
    let e = call("dropc.example", &cmd, json!({"idempotency_key": "r1"})).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    assert!(e.message.contains("r1"), "{}", e.message);
    assert_eq!(runs(), 1);
    // The same key is not run again until the caller says it looked.
    let e = call("dropc.example", &cmd, json!({"idempotency_key": "r1"})).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain");
    assert_eq!(runs(), 1, "repeated blindly");
    // The same key for another command is a conflict, never a second run.
    let e = call(
        "dropc.example",
        "echo other",
        json!({"idempotency_key": "r1"}),
    )
    .unwrap_err();
    assert_eq!(e.code, "conflict");
    let _ = call(
        "dropc.example",
        &cmd,
        json!({"idempotency_key": "r1", "retry_uncertain": true}),
    );
    assert_eq!(runs(), 2);
    // Without a key one is made up and reported.
    let e = call("dropc.example", &cmd, json!({})).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain");
    assert!(e.message.contains("op-"), "{}", e.message);
    // A completed key is not run again, and carries its key in the reply.
    let ok1 = call("once.ok", &cmd, json!({"idempotency_key": "r2"})).unwrap();
    assert_eq!(ok1["operation_key"], "r2");
    let n = runs();
    assert_eq!(
        call("once.ok", &cmd, json!({"idempotency_key": "r2"}))
            .unwrap_err()
            .code,
        "already_done"
    );
    assert_eq!(runs(), n);
    // Refused before anything was sent: the key is forgotten, the caller may try again.
    for _ in 0..2 {
        let e = call("denied.example", &cmd, json!({"idempotency_key": "r3"})).unwrap_err();
        assert_eq!(e.code, "auth_failed", "{e:?}");
    }
    // A host that is not an ssh destination records nothing.
    assert_eq!(
        call("-oProxyCommand=x", &cmd, json!({"idempotency_key": "r4"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
}

#[test]
fn remote_write_file_is_once_per_key_and_bound_to_its_content() {
    let (r, d) = rt_in("rwrite");
    let target = d.join("out.txt");
    let w = |text: &str, extra: Value| {
        let mut p =
            json!({"host": "dropd.example", "path": target.display().to_string(), "text": text});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        r.call("remote.write_file", p)
    };
    // The write reached the far side; the link died before the answer.
    let e = w("one", json!({"idempotency_key": "w1"})).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "one");
    let runs = log_lines("dropd.example").len();
    // Not repeated blindly: other content under the same key is refused as a conflict, the same
    // content as uncertain; the file keeps what the first request wrote.
    assert_eq!(
        w("two", json!({"idempotency_key": "w1"})).unwrap_err().code,
        "conflict"
    );
    assert_eq!(
        w("one", json!({"idempotency_key": "w1"})).unwrap_err().code,
        "outcome_uncertain"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "one");
    assert_eq!(
        log_lines("dropd.example").len(),
        runs,
        "ssh was started for a refused repeat"
    );
    // The caller reconciles on purpose.
    let _ = w(
        "one",
        json!({"idempotency_key": "w1", "retry_uncertain": true}),
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "one");
}

#[test]
fn a_state_changing_call_over_a_forwarded_socket_is_once_per_key() {
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (r, d) = rt_in("fsockkey");
    // A remote daemon that takes a request and drops the link before it answers.
    let remote = d.join("lossy.sock");
    let _ = std::fs::remove_file(&remote);
    let seen = narrowing_peer(&remote, "session.close");
    let h = add(&r, "s", "ok.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote.display().to_string()}),
    );
    let api = |extra: Value| {
        let mut p = json!({"host_id": h, "method": "session.close", "params": {"session": "s1"}, "forward_id": f["forward_id"]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        r.call("host.api", p)
    };
    let e = api(json!({"idempotency_key": "a1"})).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    assert!(e.message.contains("a1"), "{}", e.message);
    let delivered = || {
        // Delivery is counted by the listener thread; wait for the first one deterministically.
        let mut n = seen.load(Ordering::SeqCst);
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while n == 0 && std::time::Instant::now() < end {
            thread::yield_now();
            n = seen.load(Ordering::SeqCst);
        }
        n
    };
    assert_eq!(delivered(), 1);
    // Repeating the key does not send the request again.
    assert_eq!(
        api(json!({"idempotency_key": "a1"})).unwrap_err().code,
        "outcome_uncertain"
    );
    assert_eq!(
        seen.load(Ordering::SeqCst),
        1,
        "sent again without retry_uncertain"
    );
    // A different request under the key is a conflict.
    assert_eq!(
        r.call(
            "host.api",
            json!({"host_id": h, "method": "session.close", "params": {"session": "s2"}, "forward_id": f["forward_id"], "idempotency_key": "a1"})
        )
        .unwrap_err()
        .code,
        "conflict"
    );
    // Reconciling is explicit.
    let _ = api(json!({"idempotency_key": "a1", "retry_uncertain": true}));
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while seen.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < end {
        thread::yield_now();
    }
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    // A read-only call is not tracked: it fails as a plain link error, not as an uncertain outcome.
    let e = r
        .call(
            "host.api",
            json!({"host_id": h, "method": "session.list", "forward_id": f["forward_id"]}),
        )
        .unwrap_err();
    assert_ne!(e.code, "outcome_uncertain", "{e:?}");
}

#[test]
fn a_write_that_failed_for_certain_or_never_left_is_not_uncertain_and_cannot_fill_the_store() {
    let (r, d) = rt_in("wfail");
    let w = |host: &str, path: &str, key: &str| {
        r.call(
            "remote.write_file",
            json!({"host": host, "path": path, "text": "x", "idempotency_key": key}),
        )
    };
    // ssh could not authenticate: nothing was sent, so the key is forgotten, twice over.
    for _ in 0..2 {
        let e = w("denied.example", "/tmp/never", "k1").unwrap_err();
        assert_eq!(e.code, "auth_failed", "{e:?}");
    }
    // The remote shell answered with a failure (the directory is missing): the target was not
    // replaced, a definite failure the caller may simply retry.
    let nope = d.join("nope/dir/f").display().to_string();
    for _ in 0..2 {
        let e = w("once.ok", &nope, "k2").unwrap_err();
        assert_eq!(e.code, "remote_failed", "{e:?}");
    }
    // None of those left a record: 70 of them do not make the owner `busy` for keyed operations.
    for i in 0..70 {
        let e = w("once.ok", &nope, &format!("many{i}")).unwrap_err();
        assert_eq!(e.code, "remote_failed", "{e:?}");
    }
    let ok1 = r
        .call(
            "remote.exec",
            json!({"host": "once.ok", "command": "true", "idempotency_key": "after"}),
        )
        .unwrap();
    assert_eq!(ok1["operation_key"], "after");
}

#[test]
fn a_remote_command_that_exits_255_with_output_is_its_result_not_an_ssh_failure() {
    let (r, _d) = rt_in("exit255");
    let o = r
        .call(
            "remote.exec",
            json!({"host": "once.ok", "command": "echo hello; exit 255"}),
        )
        .unwrap();
    assert_eq!(
        (o["status"].as_i64(), o["stdout"].as_str()),
        (Some(255), Some("hello\n")),
        "{o}"
    );
    // A remote exit code that is not 255 is unchanged.
    let o = r
        .call(
            "remote.exec",
            json!({"host": "once.ok", "command": "echo hi; exit 3"}),
        )
        .unwrap();
    assert_eq!(o["status"], 3);
}

#[test]
fn a_refusal_that_ran_nothing_over_a_forwarded_socket_forgets_the_key() {
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (r, d) = rt_in("fsockrefuse");
    let remote = d.join("count.sock");
    let _ = std::fs::remove_file(&remote);
    let seen = narrowing_peer(&remote, "");
    let h = add(&r, "s", "ok.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote.display().to_string()}),
    );
    // Over the 16 KiB input limit: the client refuses before a byte is sent.
    let big = "x".repeat(20 * 1024);
    for _ in 0..2 {
        let e = r
            .call(
                "host.api",
                json!({"host_id": h, "method": "session.send_text", "params": {"session": "s1", "text": big}, "forward_id": f["forward_id"], "idempotency_key": "big"}),
            )
            .unwrap_err();
        assert_eq!(e.code, "too_large", "{e:?}");
    }
    assert_eq!(seen.load(Ordering::SeqCst), 0, "something was sent");
}

/// A remote daemon stand-in that narrows as asked (`core.restrict`), counts the other requests
/// whose body contains `needle`, and drops the link without answering any of them.
fn narrowing_peer(path: &Path, needle: &'static str) -> Arc<std::sync::atomic::AtomicUsize> {
    use seyal_protocol::{Response, frame::write_frame};
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path).unwrap();
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s2 = seen.clone();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            loop {
                let mut len = [0u8; 4];
                if c.read_exact(&mut len).is_err() {
                    break;
                }
                let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
                if c.read_exact(&mut body).is_err() {
                    break;
                }
                let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                if v["method"] == "core.restrict" {
                    let r = Response::success(
                        v["id"].as_u64().unwrap_or(0),
                        json!({"scopes": v["params"]["scopes"], "actions": v["params"]["actions"]}),
                    );
                    if write_frame(&mut c, &r).is_err() {
                        break;
                    }
                    continue;
                }
                if String::from_utf8_lossy(&body).contains(needle) {
                    s2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                break; // dropped without a reply
            }
        }
    });
    seen
}
