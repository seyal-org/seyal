//! CONN-006 (#451): every call of a remote action writes one record of remote activity, with who
//! asked, the host, the exact command (credentials masked) and the outcome, and never output.
use super::*;
use seyal_core::access::{self, Caller};

fn records(r: &Arc<Runtime>, p: Value) -> Vec<Value> {
    ok(r, "activity.remote_list", p)["entries"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn each_remote_call_writes_one_record_without_output_or_secrets() {
    let (r, d) = rt_in("activity");
    let h = add(&r, "act", "act.example", json!({}));
    let down = add(&r, "act down", "down.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    // Connect and status run no remote command and are not recorded.
    assert!(records(&r, json!({})).is_empty());
    let out = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo out-$((6*7)) TOKEN=hunter2secret", "idempotency_key": "k-1"}),
    );
    assert!(out.to_string().contains("out-42"), "{out}");
    ok(&r, "host.api", json!({"host_id": h, "method": "core.info"}));
    assert_eq!(
        code(&r, "host.exec", json!({"host_id": down, "command": "true"})),
        "network"
    );
    let f = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": 47911, "target_port": 3000}),
    );
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    let all = records(&r, json!({}));
    let actions: Vec<&str> = all.iter().map(|v| v["action"].as_str().unwrap()).collect();
    assert_eq!(
        actions,
        [
            "forward.close",
            "forward.open",
            "host.exec",
            "host.api",
            "host.exec"
        ],
        "newest first, one per call"
    );
    let exec = &all[4];
    assert_eq!(exec["host_id"], h.as_str());
    assert_eq!(exec["host_label"], "act");
    assert_eq!(exec["caller"]["kind"], "person");
    assert_eq!(exec["idempotency_key"], "k-1");
    assert_eq!(exec["outcome"]["status"], 0);
    let cmd = exec["command"].as_str().unwrap();
    assert!(cmd.starts_with("echo out-$((6*7))"), "{cmd}");
    assert!(
        !cmd.contains("hunter2secret"),
        "credentials are masked: {cmd}"
    );
    let text = std::fs::read_to_string(d.join("ext/remote-activity.jsonl")).unwrap();
    assert!(!text.contains("out-42"), "output is never recorded");
    assert!(!text.contains("hunter2secret"));
    assert_eq!(all[3]["command"], "seyalctl 'core.info' '{}'");
    assert_eq!(all[2]["outcome"]["error"], "network");
    assert_eq!(all[2]["host_id"], down.as_str());
    assert_eq!(
        all[0]["host_id"],
        h.as_str(),
        "a forward's host is recorded at close"
    );
    // Filters: host and caller.
    assert_eq!(records(&r, json!({"host_id": down})).len(), 1);
    assert_eq!(records(&r, json!({"caller": "agent"})).len(), 0);
    // An agent's call names its grant.
    let mut agent = Caller::full();
    agent.token = Some("tok-activity".into());
    access::with_caller(Some(agent), || {
        r.call("host.exec", json!({"host_id": h, "command": "true"}))
    })
    .unwrap();
    let mine = records(&r, json!({"caller": "tok-activity"}));
    assert_eq!(mine.len(), 1);
    assert_eq!(
        mine[0]["caller"],
        json!({"kind": "agent", "grant": "tok-activity"})
    );
    // A caller limited to some hosts cannot read a record that spans hosts.
    let mut boxed = Caller::full();
    boxed.hosts = Some(vec![h.clone()]);
    let e =
        access::with_caller(Some(boxed), || r.call("activity.remote_list", json!({}))).unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
}

#[test]
fn a_damaged_tail_is_reported_and_export_pages_cover_every_record() {
    let (r, d) = rt_in("activity-export");
    let h = add(&r, "exp", "exp.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let long = "x".repeat(3000);
    for i in 0..40 {
        ok(
            &r,
            "host.exec",
            json!({"host_id": h, "command": format!("true {i} {long}")}),
        );
    }
    // A crash in the middle of a write leaves a cut line.
    let path = d.join("ext/remote-activity.jsonl");
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut f, b"{\"time_ms\":1,\"acti").unwrap();
    let listed = ok(&r, "activity.remote_list", json!({"limit": 5}));
    assert_eq!(listed["damaged"], 1);
    assert_eq!(listed["total"], 40);
    assert!(
        listed["note"]
            .as_str()
            .unwrap()
            .contains("could not be read")
    );
    // The next record still lands on a line of its own.
    ok(&r, "host.exec", json!({"host_id": h, "command": "true 40"}));
    let mut seen = Vec::new();
    let mut after = 0;
    let mut pages = 0;
    loop {
        let page = ok(&r, "activity.remote_export", json!({"after": after}));
        pages += 1;
        for line in page["jsonl"].as_str().unwrap().lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            seen.push(v["seq"].as_u64().unwrap());
        }
        match page["next"].as_u64() {
            Some(n) => after = n,
            None => break,
        }
    }
    assert!(pages > 1, "a large record is exported in pages");
    assert_eq!(seen, (1..=41).collect::<Vec<u64>>());
}

fn total(r: &Arc<Runtime>) -> u64 {
    ok(r, "activity.remote_list", json!({"limit": 1}))["total"]
        .as_u64()
        .unwrap()
}

#[test]
fn every_recorded_action_writes_exactly_one_record_and_the_store_survives_restart() {
    let (r, d) = rt_in("activity-table");
    let h = add(&r, "tbl", "tbl.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let src = d.join("up.txt");
    std::fs::write(&src, b"twelve bytes").unwrap();
    let dst = d.join("remote up.txt");
    let back = d.join("back.txt");
    let pane = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let file = d.join("rf.txt");
    // (action, params, text the recorded command contains, bytes recorded)
    let rows: Vec<(&str, Value, String, Option<u64>)> = vec![
        (
            "host.exec",
            json!({"host_id": h, "command": "true"}),
            "true".into(),
            None,
        ),
        (
            "host.api",
            json!({"host_id": h, "method": "core.info"}),
            "seyalctl 'core.info'".into(),
            None,
        ),
        (
            "host.check",
            json!({"host_id": h}),
            "command -v seyalctl".into(),
            None,
        ),
        ("host.ports", json!({"host_id": h}), "echo @ss".into(), None),
        (
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "remote_path": dst}),
            format!("upload {}", src.display()),
            Some(12),
        ),
        (
            "host.copy_from",
            json!({"host_id": h, "remote_path": dst, "local_path": back}),
            format!("download {}", dst.display()),
            Some(12),
        ),
        (
            "forward.open",
            json!({"host_id": h, "direction": "local", "listen_port": 47912, "target_port": 3000}),
            "-L 47912:127.0.0.1:3000".into(),
            None,
        ),
        (
            "remote.open_session",
            json!({"host_id": h, "pane": pane, "placement": "split"}),
            "tbl.example".into(),
            None,
        ),
        (
            "remote.exec",
            json!({"host": "tbl.example", "command": "true"}),
            "true".into(),
            None,
        ),
        (
            "remote.write_file",
            json!({"host": "tbl.example", "path": file, "text": "abc"}),
            "mktemp".into(),
            Some(3),
        ),
        (
            "remote.read_file",
            json!({"host": "tbl.example", "path": file}),
            "head -c 8388609".into(),
            Some(3),
        ),
        (
            "remote.session",
            json!({"host": "tbl.example"}),
            "-tt".into(),
            None,
        ),
    ];
    let mut fwd = None;
    for (m, p, want, bytes) in rows {
        let before = total(&r);
        let out = r.call(m, p.clone());
        if m == "forward.open" {
            fwd = out.as_ref().ok().map(|v| v["forward_id"].clone());
        }
        let after = ok(&r, "activity.remote_list", json!({"limit": 1}));
        assert_eq!(after["total"].as_u64().unwrap(), before + 1, "{m}: {out:?}");
        let e = &after["entries"][0];
        assert_eq!(e["action"], m);
        assert_eq!(e["caller"]["kind"], "person", "{m}");
        assert!(e["outcome"].is_object(), "{m}: {e}");
        let cmd = e["command"].as_str().unwrap();
        assert!(cmd.contains(&want), "{m}: {cmd:?} lacks {want:?}");
        if m.starts_with("remote.") && m != "remote.open_session" {
            assert_eq!(e["host"], "tbl.example", "{m}");
        } else {
            assert_eq!(e["host_id"], h.as_str(), "{m}");
        }
        if bytes.is_some() {
            assert_eq!(e["bytes"].as_u64(), bytes, "{m}: {e}");
        }
    }
    let before = total(&r);
    ok(&r, "forward.close", json!({"forward_id": fwd.unwrap()}));
    assert_eq!(total(&r), before + 1);
    // A refused call never reached the remote and still leaves its one record.
    let before = total(&r);
    let _ = r.call("host.exec", json!({"host_id": "h404", "command": "true"}));
    assert_eq!(total(&r), before + 1);
    // Restart: a new runtime on the same state reads every record and continues the sequence.
    let n = total(&r);
    drop(r);
    let r2 = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(total(&r2), n);
    let _ = r2.call(
        "remote.exec",
        json!({"host": "tbl.example", "command": "true"}),
    );
    let last = ok(&r2, "activity.remote_list", json!({"limit": 1}));
    assert_eq!(last["entries"][0]["seq"].as_u64().unwrap(), n + 1);
}

#[test]
fn seeded_fake_secrets_are_masked_and_export_works_over_mcp() {
    let (r, d) = rt_in("activity-redact");
    let h = add(&r, "red", "red.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let seeds = [
        "password=Fake-Pa55word-01",
        "sk-FAKEfakeFAKEfake0123456789",
        "ghp_FAKEfakeFAKEfake0123456789abcd",
        "AKIAFAKEFAKEFAKE0123",
        "api_key: fake-api-key-value",
    ];
    for s in seeds {
        ok(
            &r,
            "host.exec",
            json!({"host_id": h, "command": format!("echo {s}")}),
        );
    }
    let text = std::fs::read_to_string(d.join("ext/remote-activity.jsonl")).unwrap();
    for (s, secret) in seeds.iter().zip([
        "Fake-Pa55word-01",
        "FAKEfakeFAKEfake0123456789",
        "FAKEfakeFAKEfake0123456789abcd",
        "AKIAFAKEFAKEFAKE0123",
        "fake-api-key-value",
    ]) {
        assert!(!text.contains(secret), "{s} leaked: {text}");
    }
    assert_eq!(text.matches("[redacted]").count(), seeds.len(), "{text}");
    // MCP: the default profile reaches the export through seyal_call.
    let mut caller = access::Caller::full();
    seyal_core::profiles::find("mcp")
        .unwrap()
        .narrow(&mut caller);
    let mut call = |a: &str, p: Value| {
        access::with_caller(Some(caller.clone()), || r.call(a, p))
            .map_err(|e| format!("{}: {}", e.code, e.message))
    };
    let reply = seyal_core::mcp::handle(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "seyal_call",
            "arguments": {"action": "activity.remote_export", "params": {}}}}),
        &mut call,
    )
    .unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let body = reply["result"]["content"][0]["text"].as_str().unwrap();
    let v: Value = serde_json::from_str(body).unwrap();
    assert_eq!(v["count"], seeds.len());
    assert_eq!(v["jsonl"].as_str().unwrap().lines().count(), seeds.len());
}

#[test]
fn quote_heavy_records_export_over_the_socket_and_long_fields_are_cut() {
    let (r, sock, d) = start_daemon("activity-socket");
    let h = add(&r, "sock", "sock.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let quotes = "\"\\".repeat(2500);
    for _ in 0..30 {
        let _ = r.call(
            "host.api",
            json!({"host_id": h, "method": "core.info", "params": {"q": quotes}}),
        );
    }
    // A refused call with an oversized key is still recorded, with the key cut.
    let _ = r.call(
        "host.exec",
        json!({"host_id": h, "command": "true", "idempotency_key": "k".repeat(60_000)}),
    );
    let text = std::fs::read_to_string(d.join("ext/remote-activity.jsonl")).unwrap();
    let longest = text.lines().map(str::len).max().unwrap();
    assert!(longest < 32 * 1024, "{longest}");
    let mut c = Client::connect(&sock).unwrap();
    let (mut after, mut seen, mut pages) = (0, 0, 0);
    loop {
        let page = c
            .call("activity.remote_export", json!({"after": after}))
            .unwrap();
        pages += 1;
        seen += page["jsonl"].as_str().unwrap().lines().count();
        match page["next"].as_u64() {
            Some(n) => after = n,
            None => break,
        }
    }
    assert_eq!(seen, 31);
    assert!(pages > 1);
    let last = c.call("activity.remote_list", json!({"limit": 1})).unwrap();
    let key = last["entries"][0]["idempotency_key"].as_str().unwrap();
    assert!(key.ends_with(" [cut]") && key.len() < 300, "{}", key.len());
}
