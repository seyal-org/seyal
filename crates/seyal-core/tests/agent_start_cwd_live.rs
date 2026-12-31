//! Explicit working directories for agent.start on a fresh, real service.
mod common;

use std::{
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::client::Client;

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

/// A service keeps its state beside `sock` and allows no second one there, so each test, which may
/// run at the same time as another, gives a socket in a directory of its own.
fn fresh_daemon(sock: &Path) -> common::Daemon {
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let daemon = common::Daemon {
        child,
        extra: vec![],
    };
    wait_for("fresh daemon", || Client::connect(sock).is_ok());
    daemon
}

fn read_until_cwd(client: &mut Client, agent: &str, expected: &str) {
    wait_for("agent to print its working directory", || {
        client
            .call("agent.read", json!({"agent": agent, "redact": false}))
            .is_ok_and(|v| {
                v["text"]
                    .as_str()
                    .is_some_and(|s| s.lines().any(|line| line == expected))
            })
    });
}

fn start_and_check(client: &mut Client, name: &str, cwd: &Path, placement: Option<&str>) {
    let mut params = json!({
        "name": name,
        "kind": "cwd-standin",
        "argv": ["/bin/sh", "-c", "pwd; exec sleep 5"],
        "cwd": cwd,
        "focus": false,
    });
    if let Some(placement) = placement {
        params["placement"] = json!(placement);
    }
    let started = client.call("agent.start", params).unwrap();
    assert!(started["session"].as_str().is_some(), "{started}");
    if placement.is_some() {
        assert!(started["pane"].as_str().is_some(), "{started}");
    } else {
        assert!(
            started["pane"].is_null(),
            "detached agent has no pane: {started}"
        );
    }
    read_until_cwd(
        client,
        name,
        &std::fs::canonicalize(cwd).unwrap().display().to_string(),
    );
}

#[test]
fn fresh_service_honours_agent_start_cwd_for_tab_and_detached_placements() {
    let tab_cwd = common::unique_dir("agent-start-cwd-tab");
    let detached_cwd = common::unique_dir("agent-start-cwd-detached");
    let sock = common::unique_dir("cwd-live").join("core.sock");
    let _daemon = fresh_daemon(&sock);
    let mut client = Client::connect(&sock).unwrap();

    start_and_check(&mut client, "cwd-tab", &tab_cwd, Some("tab"));
    start_and_check(&mut client, "cwd-detached", &detached_cwd, None);
}

#[test]
fn fresh_service_rejects_missing_agent_start_cwd_before_creating_a_session() {
    let sock = common::unique_dir("cwd-invalid").join("core.sock");
    let _daemon = fresh_daemon(&sock);
    let mut client = Client::connect(&sock).unwrap();
    let missing = common::root().join("does-not-exist");
    let marker = common::root().join("unexpected-spawn");
    let sessions_before = client
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["session"].clone())
        .collect::<Vec<_>>();
    let error = client
        .call(
            "agent.start",
            json!({
                "name": "cwd-invalid",
                "kind": "cwd-standin",
                "argv": ["/bin/sh", "-c", format!("touch '{}';", marker.display())],
                "cwd": missing,
                "placement": "tab",
            }),
        )
        .unwrap_err();
    assert!(error.to_string().contains("invalid_params"), "{error}");
    assert!(
        client
            .call("agent.get", json!({"agent":"cwd-invalid"}))
            .is_err()
    );
    let sessions_after = client
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["session"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        sessions_after, sessions_before,
        "invalid cwd created a session"
    );
    assert!(!marker.exists(), "invalid cwd spawned its stand-in");
}
