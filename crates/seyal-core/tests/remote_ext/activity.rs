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
