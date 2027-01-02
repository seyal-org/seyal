//! What a person wrote is not lost (D13): messages that wait for an agent survive a restart of
//! the real `seyald` in a throwaway state folder, come back as unsent (never typed by themselves),
//! are never sent twice, and are erased by `privacy.delete`.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::client::Client;

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "swr{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn start_daemon(sock: &Path) -> common::Daemon {
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let d = common::Daemon {
        child,
        extra: vec![],
    };
    wait_for("daemon", 30, || Client::connect(sock).is_ok());
    d
}

fn stop(sock: &Path) {
    if let Ok(mut c) = Client::connect(sock) {
        let _ = c.call("core.stop", json!({}));
    }
    wait_for("the service to stop", 20, || Client::connect(sock).is_err());
}

/// A working agent that reads its input once `go` exists, and then says what it got.
fn agent(c: &mut Client, name: &str, go: &Path) {
    let script = format!(
        r#"printf 'thinking (esc to interrupt)\n'; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\033[2J%s' "$1"; while read l; do echo "GOT:$l"; printf '\0337%s\0338\033[?25l' "$1"; done"#,
        go.display()
    );
    c.call(
        "agent.start",
        json!({"name": name, "kind": "claude", "argv": ["sh", "-c", script, "fixture", common::claude_composer()]}),
    )
    .unwrap();
}

fn state_of(c: &mut Client, name: &str) -> String {
    c.call("agent.get", json!({"agent": name})).unwrap()["state"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

fn screen(c: &mut Client, name: &str) -> String {
    c.call("agent.read", json!({"agent": name, "redact": false}))
        .map(|v| v["text"].as_str().unwrap_or("").to_owned())
        .unwrap_or_default()
}

fn items(c: &mut Client, name: &str) -> Vec<Value> {
    c.call("agent.queue_messages", json!({"agent": name}))
        .unwrap()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn unsent(c: &mut Client, name: &str) -> Vec<Value> {
    items(c, name)
        .into_iter()
        .filter(|i| i["status"] == "unsent")
        .collect()
}

fn queue_two(c: &mut Client, go: &Path) -> Vec<u64> {
    agent(c, "q", go);
    wait_for("the agent to work", 60, || state_of(c, "q") == "working");
    ["first words", "second words"]
        .iter()
        .map(|t| {
            let r = c
                .call("agent.queue_reply", json!({"agent": "q", "text": t}))
                .unwrap();
            assert_eq!(r["kept_across_restart"], true, "{r}");
            r["id"].as_u64().unwrap()
        })
        .collect()
}

#[test]
fn a_cold_restart_keeps_waiting_messages_as_unsent_and_sends_nothing_by_itself() {
    let dir = tmp("cold");
    let sock = dir.join("core.sock");
    let go = dir.join("go");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    queue_two(&mut c, &go);
    let file = dir.join("waiting.json");
    assert!(file.is_file(), "the messages are on disk");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(c);
    stop(&sock);
    let _ = d.child.wait();

    // The agent may come back (a new process) or not; the messages are not typed either way.
    std::fs::write(&go, b"").unwrap();
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    if c.call("agent.get", json!({"agent": "q"})).is_err() {
        // No agent runs under that name: the messages are listed for the person to deal with.
        let gone = c.call("agent.queue_messages", json!({})).unwrap();
        let gone = gone["items"].as_array().unwrap();
        assert_eq!(gone.len(), 2, "{gone:?}");
        assert!(
            gone.iter()
                .all(|g| g["agent"] == "q" && g["queued_ms"].is_u64())
        );
    }
    let rows = unsent(&mut c, "q");
    let texts: Vec<&str> = rows.iter().filter_map(|r| r["text"].as_str()).collect();
    assert_eq!(texts, vec!["first words", "second words"], "{rows:?}");
    assert!(rows.iter().all(|r| r["maybe_sent"] == false));
    // A new agent under the same name is idle and ready: still nothing is typed by itself.
    if c.call("agent.get", json!({"agent": "q"})).is_err() {
        agent(&mut c, "q", &go);
    }
    wait_for("idle", 60, || state_of(&mut c, "q") == "idle");
    thread::sleep(Duration::from_millis(1500));
    assert!(!screen(&mut c, "q").contains("GOT:"), "nothing was typed");
    assert_eq!(unsent(&mut c, "q").len(), 2);
    // The person sends one now, and removes the other.
    let (a, b) = (
        rows[0]["id"].as_u64().unwrap(),
        rows[1]["id"].as_u64().unwrap(),
    );
    c.call("agent.queue_send_now", json!({"agent": "q", "id": a}))
        .unwrap();
    c.call("agent.queue_remove", json!({"agent": "q", "id": b}))
        .unwrap();
    wait_for("the typed message", 30, || {
        screen(&mut c, "q").contains("GOT:first words")
    });
    assert!(unsent(&mut c, "q").is_empty());
    assert!(!screen(&mut c, "q").contains("second words"));
    stop(&sock);
    let _ = d.child.wait();
    assert!(!file.exists(), "nothing left on disk");
}

#[test]
fn killing_the_service_keeps_the_messages_and_a_message_being_sent_reads_maybe_sent() {
    let dir = tmp("kill");
    let sock = dir.join("core.sock");
    let go = dir.join("go");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    queue_two(&mut c, &go);
    drop(c);
    // A hard stop between the steps: no clean shutdown, the file is what was written so far.
    d.child.kill().unwrap();
    let _ = d.child.wait();
    let file = dir.join("waiting.json");
    // The fault: the service stopped after it wrote "sending" and before it recorded the result.
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["data"]["messages"][0]["status"] = json!("sending");
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    std::fs::write(&go, b"").unwrap();
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let rows = unsent(&mut c, "q");
    assert_eq!(rows.len(), 2, "{rows:?}");
    let maybe: Vec<bool> = rows.iter().map(|r| r["maybe_sent"] == true).collect();
    assert_eq!(maybe, vec![true, false]);
    if c.call("agent.get", json!({"agent": "q"})).is_err() {
        agent(&mut c, "q", &go);
    }
    wait_for("idle", 60, || state_of(&mut c, "q") == "idle");
    thread::sleep(Duration::from_millis(1500));
    assert!(!screen(&mut c, "q").contains("GOT:"), "never sent twice");
    stop(&sock);
    let _ = d.child.wait();
}

#[test]
fn privacy_delete_erases_the_messages_and_a_damaged_or_newer_file_does_not_stop_the_service() {
    let dir = tmp("privacy");
    let sock = dir.join("core.sock");
    let go = dir.join("go");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    queue_two(&mut c, &go);
    let file = dir.join("waiting.json");
    assert!(file.is_file());
    let r = c
        .call(
            "privacy.delete",
            json!({"what": [], "agent_tasks": true, "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], true, "{r}");
    assert!(!file.exists(), "the file is erased");
    assert!(
        items(&mut c, "q")
            .iter()
            .all(|i| i["status"] != "queued" && i["status"] != "unsent")
    );
    drop(c);
    stop(&sock);
    let _ = d.child.wait();
    // Damaged, then from a newer build: the service starts either way.
    for bytes in [
        b"{ not json".to_vec(),
        br#"{"store_schema": 99, "data": {"messages": []}}"#.to_vec(),
    ] {
        std::fs::write(&file, &bytes).unwrap();
        let mut d = start_daemon(&sock);
        let mut c = Client::connect(&sock).unwrap();
        assert!(c.call("agent.list", json!({})).is_ok());
        drop(c);
        stop(&sock);
        let _ = d.child.wait();
    }
    assert_eq!(
        std::fs::read(&file).unwrap_or_default(),
        br#"{"store_schema": 99, "data": {"messages": []}}"#,
        "a newer file is never written over"
    );
}

#[test]
fn a_busy_agent_blocks_a_live_update_and_its_waiting_messages_are_untouched() {
    let dir = tmp("handoff");
    let sock = dir.join("core.sock");
    let go = dir.join("go");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let ids = queue_two(&mut c, &go);
    // A live update needs every agent idle at a prompt: this one works, so the update is refused
    // before anything moves, and the person is told why.
    let refused = c.call("handoff.live", json!({})).unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("message is waiting"), "{said}");
    let list = items(&mut c, "q");
    let waiting: Vec<(u64, &str)> = list
        .iter()
        .map(|i| (i["id"].as_u64().unwrap(), i["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        waiting,
        vec![(ids[0], "first words"), (ids[1], "second words")]
    );
    assert!(list.iter().all(|i| i["status"] == "queued"));
    assert!(dir.join("waiting.json").is_file());
    // The service still works, and the messages arrive once the agent is free, in order.
    std::fs::write(&go, b"").unwrap();
    wait_for("both typed", 60, || {
        let s = screen(&mut c, "q");
        s.contains("GOT:first words") && s.contains("GOT:second words")
    });
    assert!(!dir.join("waiting.json").exists(), "nothing left to keep");
    stop(&sock);
    let _ = d.child.wait();
}
