//! Why an agent waits, end to end: the `seyalctl agent hook` command against a real daemon
//! socket, the `wait` on `agent.get`, the `agent.state` event and the panel row.
mod common;

use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

fn start() -> (Arc<Runtime>, PathBuf) {
    let sock = common::unique_socket("agent-wait");
    let rt = Runtime::new();
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    common::wait_ready(&sock);
    (rt, sock)
}

fn new_pane(rt: &Arc<Runtime>) -> String {
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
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

/// `seyalctl agent hook <kind> <event>` with `stdin`, as the agent's hook in `pane` runs it.
fn hook(sock: &PathBuf, pane: &str, kind: &str, event: &str, stdin: &[u8]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_TOKEN")
        .args(["agent", "hook", kind, event])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.to_vec();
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

/// The one agent of a pane, as `agent.get` shows it.
fn agent(rt: &Arc<Runtime>, pane: &str) -> Option<Value> {
    let list = rt.call("agent.list", json!({})).unwrap();
    let a = list["items"]
        .as_array()
        .or_else(|| list.as_array())?
        .iter()
        .find(|a| a["pane"] == pane)?
        .clone();
    rt.call("agent.get", json!({"agent": a["agent"]})).ok()
}

fn state_events(rt: &Arc<Runtime>) -> Vec<Value> {
    rt.call("events.poll", json!({"after": 0}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "agent.state")
        .map(|e| e["data"].clone())
        .collect()
}

#[test]
fn hooks_report_why_the_agent_waits_and_events_follow_the_pair() {
    let (rt, sock) = start();
    let pane = new_pane(&rt);
    let run = |kind: &str, event: &str, payload: Value| {
        let (code, text) = hook(&sock, &pane, kind, event, payload.to_string().as_bytes());
        assert_eq!(code, 0, "{kind} {event}: {text}");
    };

    run(
        "claude",
        "Notification",
        json!({"notification_type": "permission_prompt"}),
    );
    let a = agent(&rt, &pane).unwrap();
    assert_eq!(a["state"], "blocked");
    assert_eq!(a["wait"]["kind"], "approval");
    assert_eq!(
        (&a["wait"]["source"], &a["wait"]["confidence"]),
        (&json!("reported"), &json!("high"))
    );
    assert!(a["wait"]["since_ms"].is_u64());
    assert_eq!(a["indicator"]["wait_text"], "needs approval");
    // The plain fields keep their old values for clients that predate waits.
    assert_eq!(
        (
            a["indicator"]["text"].as_str(),
            a["indicator"]["shape"].as_str()
        ),
        (Some("needs you"), Some("diamond"))
    );

    // Same state, other reason: still announced.
    run(
        "claude",
        "Notification",
        json!({"notification_type": "elicitation_dialog"}),
    );
    let a = agent(&rt, &pane).unwrap();
    assert_eq!(
        (a["state"].as_str(), a["wait"]["kind"].as_str()),
        (Some("blocked"), Some("input"))
    );
    assert_ne!(a["indicator"]["wait_shape"], json!("diamond-fill"));

    // A notification that says nothing about state changes nothing.
    run(
        "claude",
        "Notification",
        json!({"notification_type": "auth_success"}),
    );
    assert_eq!(agent(&rt, &pane).unwrap()["wait"]["kind"], "input");

    // A permission request names the tool; a Stop with live background work is idle + background.
    run("claude", "PermissionRequest", json!({"tool_name": "Bash"}));
    assert_eq!(agent(&rt, &pane).unwrap()["wait"]["detail"], "Bash");
    run(
        "claude",
        "Stop",
        json!({"background_tasks": [{"type": "bash", "status": "running", "description": "dev server"}]}),
    );
    let a = agent(&rt, &pane).unwrap();
    assert_eq!(
        (a["state"].as_str(), a["wait"]["kind"].as_str()),
        (Some("idle"), Some("background"))
    );
    assert_eq!(
        a["wait"]["background"],
        json!({"count": 1, "types": ["bash"]})
    );
    assert_eq!(a["indicator"]["wait_text"], "idle, background work");

    // idle_prompt (turn over) and a plain Stop are idle with no wait.
    run(
        "claude",
        "Notification",
        json!({"notification_type": "idle_prompt"}),
    );
    let a = agent(&rt, &pane).unwrap();
    assert_eq!(
        (a["state"].as_str(), a["wait"].is_null()),
        (Some("idle"), true)
    );

    let seen: Vec<(String, String)> = state_events(&rt)
        .iter()
        .map(|d| {
            (
                d["state"].as_str().unwrap().into(),
                d["wait"]["kind"].as_str().unwrap_or("-").into(),
            )
        })
        .collect();
    let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    assert_eq!(
        seen,
        pairs(&[
            ("blocked", "approval"),
            ("blocked", "input"),
            ("blocked", "approval"),
            ("idle", "background"),
            ("idle", "-")
        ])
    );
}

#[test]
fn a_pending_approval_survives_the_report_ttl_in_the_header_and_codex_gets_no_background() {
    let (rt, sock) = start();
    let pane = new_pane(&rt);
    let (code, text) = hook(
        &sock,
        &pane,
        "codex",
        "PermissionRequest",
        br#"{"tool_name":"apply_patch"}"#,
    );
    assert_eq!(code, 0, "{text}");
    let row = |rt: &Arc<Runtime>| {
        let s = rt.call("panel.state", json!({})).unwrap();
        s["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane.as_str())
            .unwrap()
            .clone()
    };
    let r = row(&rt);
    assert_eq!(
        (
            r["process_status"].as_str(),
            r["process_status_source"].as_str()
        ),
        (Some("approval"), Some("agent_report"))
    );
    assert_eq!(r["agent"]["wait"]["detail"], "apply_patch");
    let (code, _) = hook(
        &sock,
        &pane,
        "codex",
        "Stop",
        br#"{"background_tasks":[{"type":"bash","status":"running"}]}"#,
    );
    assert_eq!(code, 0);
    let r = row(&rt);
    assert_eq!(r["process_status"], "idle");
    assert!(r["agent"]["wait"].is_null(), "{r}");
    // An unknown kind is a usage error and changes nothing.
    assert_eq!(hook(&sock, &pane, "vim", "Stop", b"{}").0, 2);
    // Oversize stdin is refused whole.
    let mut big = br#"{"pad":""#.to_vec();
    big.extend(std::iter::repeat_n(b'x', 70_000));
    big.extend(br#""}"#);
    assert_eq!(hook(&sock, &pane, "claude", "Stop", &big).0, 2);
}

#[test]
fn reported_waits_are_validated_masked_and_bounded() {
    let (rt, _) = start();
    ok_start(&rt);
    let report = |state: &str, wait: Value| {
        rt.call(
            "agent.report",
            json!({"agent": "w", "state": state, "wait": wait}),
        )
    };
    // Background belongs to idle; approvals and questions to blocked; nothing to other states.
    assert_eq!(
        report("blocked", json!({"kind": "background"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        report("idle", json!({"kind": "approval"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        report("working", json!({"kind": "input"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        report("blocked", json!({"kind": "nap"})).unwrap_err().code,
        "invalid_params"
    );
    assert_eq!(
        report("blocked", json!({"kind": "input", "color": "red"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    // A rejected report leaves no trace.
    assert!(rt.call("agent.get", json!({"agent": "w"})).unwrap()["report"].is_null());

    let sentinel = "sk-SENTINEL0123456789abcdefghij";
    let detail = format!("token={sentinel} {}", "z".repeat(500));
    report("blocked", json!({"kind": "approval", "detail": detail})).unwrap();
    let got = rt.call("agent.get", json!({"agent": "w"})).unwrap();
    let d = got["wait"]["detail"].as_str().unwrap();
    assert!(
        d.len() <= 120 && !d.contains(sentinel) && !d.contains("SENTINEL"),
        "{d}"
    );
    assert!(!got.to_string().contains("SENTINEL"), "{got}");
    assert!(
        !rt.call("events.poll", json!({"after": 0}))
            .unwrap()
            .to_string()
            .contains("SENTINEL")
    );
    // The panel never shows what the report said beyond the same bounded, masked detail.
    let types: Vec<String> = (0..30).map(|i| format!("t{i}")).collect();
    report(
        "idle",
        json!({"kind": "background", "background": {"count": 99999999, "types": types}}),
    )
    .unwrap();
    let b = &rt.call("agent.get", json!({"agent": "w"})).unwrap()["wait"]["background"];
    assert_eq!(
        (b["count"].as_u64(), b["types"].as_array().map(Vec::len)),
        (Some(10_000), Some(8))
    );
}

#[test]
fn screen_text_alone_is_a_low_confidence_observed_question_never_background() {
    let (rt, _) = start();
    rt.call(
        "agent.start",
        json!({"name": "s", "kind": "standin", "placement": "tab",
            "argv": ["/bin/sh", "-c", "printf '%s\\n' 'allow this'; sleep 60"]}),
    )
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let a = rt.call("agent.get", json!({"agent": "s"})).unwrap();
        if a["state"] == "blocked" {
            assert_eq!(a["source"], "observed");
            let w = &a["wait"];
            assert_eq!(
                (
                    w["kind"].as_str(),
                    w["source"].as_str(),
                    w["confidence"].as_str()
                ),
                (Some("input"), Some("observed"), Some("low"))
            );
            assert!(w.get("background").is_none() && w.get("detail").is_none());
            return;
        }
        assert!(std::time::Instant::now() < deadline, "never blocked: {a}");
        thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn ok_start(rt: &Arc<Runtime>) {
    rt.call(
        "agent.start",
        json!({"name": "w", "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", "sleep 60"]}),
    )
    .unwrap();
}
