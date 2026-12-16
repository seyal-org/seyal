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

#[test]
fn hooks_that_end_a_wait_clear_it_and_an_idle_row_keeps_background_in_wait() {
    let (rt, sock) = start();
    let pane = new_pane(&rt);
    let run = |kind: &str, event: &str, payload: Value| {
        let (code, text) = hook(&sock, &pane, kind, event, payload.to_string().as_bytes());
        assert_eq!(code, 0, "{kind} {event}: {text}");
    };
    let blocked = |rt: &Arc<Runtime>| agent(rt, &pane).unwrap()["state"] == "blocked";
    for (kind, event, payload) in [
        ("claude", "Interrupt", json!({})),
        ("claude", "SessionEnd", json!({})),
        ("codex", "Interrupt", json!({})),
        ("codex", "SessionEnd", json!({})),
        (
            "claude",
            "Notification",
            json!({"notification_type": "elicitation_response"}),
        ),
        (
            "claude",
            "Notification",
            json!({"notification_type": "elicitation_complete"}),
        ),
    ] {
        run("claude", "PermissionRequest", json!({"tool_name": "Bash"}));
        assert!(blocked(&rt), "{kind} {event}");
        run(kind, event, payload);
        let a = agent(&rt, &pane).unwrap();
        assert_ne!(a["state"], "blocked", "{kind} {event} did not end the wait");
        assert!(a["wait"].is_null(), "{kind} {event}: {a}");
    }
    // Elicitation answers mean the agent is working again.
    assert_eq!(agent(&rt, &pane).unwrap()["state"], "working");

    // Background work: the old `process_status` field stays idle; the new information is in `wait`.
    run(
        "claude",
        "Stop",
        json!({"background_tasks": [{"type": "bash", "status": "running"}]}),
    );
    let s = rt.call("panel.state", json!({})).unwrap();
    let row = s["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == pane.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["process_status"], "idle");
    assert_eq!(row["agent"]["wait"]["kind"], "background");
}

/// Starts an agent whose program is `script`, reports a hook-style approval for it and returns
/// once the report is in.
fn start_waiting(rt: &Arc<Runtime>, name: &str, script: &str) {
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
    )
    .unwrap();
    rt.call(
        "agent.report",
        json!({"agent": name, "state": "blocked", "wait": {"kind": "approval", "detail": "Bash"}}),
    )
    .unwrap();
}

fn alerts(rt: &Arc<Runtime>) -> Vec<Value> {
    rt.call("alert.list", json!({})).unwrap()["alerts"]
        .as_array()
        .unwrap()
        .clone()
}

fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn a_prompt_mark_printed_by_an_agent_does_not_end_its_wait_but_a_login_shell_at_its_prompt_does() {
    let (rt, _) = start();
    // The session's child is the agent itself; its own prompt mark proves nothing about a shell.
    start_waiting(&rt, "prog", "printf '\\033]133;A\\007READY\\n'; sleep 60");
    let g = until("the program's screen", 10, || {
        let g = rt.call("agent.get", json!({"agent": "prog"})).unwrap();
        g["text"].as_str().unwrap().contains("READY").then_some(g)
    });
    assert_eq!(
        (g["state"].as_str(), g["wait"]["kind"].as_str()),
        (Some("blocked"), Some("approval")),
        "{g}"
    );

    // A real login shell: its marks are its own. At its prompt a claim from before is gone ...
    let ws = rt.call("workspace.create", json!({"name": "sh"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let idle = rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let idle_pane = idle["pane"].as_str().unwrap().to_owned();
    let claim = |pane: &str| {
        rt.call(
            "pane.report",
            json!({"pane": pane, "state": "blocked", "wait": {"kind": "approval", "detail": "Bash"}}),
        )
        .unwrap()["agent"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let name = claim(&idle_pane);
    until("the shell's prompt ends the claim", 20, || {
        let g = rt.call("agent.get", json!({"agent": name})).unwrap();
        (g["state"] != "blocked" && g["wait"].is_null() && g["report"]["stale"] == true)
            .then_some(())
    });
    // ... and the panel row agrees: no status from a report that no longer holds.
    let s = rt.call("panel.state", json!({})).unwrap();
    let row = s["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == idle_pane.as_str())
        .unwrap()
        .clone();
    assert!(row.get("process_status").is_none(), "{row}");

    // ... while a program running in the shell keeps its claim.
    let busy = rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let (busy_pane, busy_session) = (
        busy["pane"].as_str().unwrap().to_owned(),
        busy["session"].as_str().unwrap().to_owned(),
    );
    rt.session(&busy_session)
        .unwrap()
        .write_raw(b"/bin/sleep 61\n".to_vec());
    until("sleep in the foreground", 20, || {
        let s = rt.call("panel.state", json!({})).unwrap();
        s["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["pane"] == busy_pane.as_str() && r["process"] == "sleep")
            .then_some(())
    });
    let name = claim(&busy_pane);
    let g = rt.call("agent.get", json!({"agent": name})).unwrap();
    assert_eq!(
        (g["state"].as_str(), g["wait"]["kind"].as_str()),
        (Some("blocked"), Some("approval")),
        "{g}"
    );
}

#[test]
fn a_quick_answer_seen_on_the_screen_ends_the_wait_and_drops_the_alert_with_no_hook() {
    let (rt, _) = start();
    let go = std::env::temp_dir().join(format!("syanswer-{}", std::process::id()));
    let _ = common::remove_own(&go);
    // The "agent" waits at no prompt, then its output resumes as it does after an Allow.
    let script = format!(
        "while [ ! -e '{}' ]; do sleep 0.1; done; printf 'Working (esc to interrupt)\\n'; sleep 60",
        go.display()
    );
    start_waiting(&rt, "quick", &script);
    assert_eq!(
        rt.call("agent.get", json!({"agent": "quick"})).unwrap()["state"],
        "blocked"
    );
    std::fs::write(&go, "x").unwrap();
    let g = until("the resumed output", 10, || {
        let g = rt.call("agent.get", json!({"agent": "quick"})).unwrap();
        g["text"]
            .as_str()
            .unwrap()
            .contains("esc to interrupt")
            .then_some(g)
    });
    // Within the grace the report still stands (a lower bound, not a deadline).
    if g["report"]["age_secs"].as_u64().unwrap() < 5 {
        assert_eq!(g["state"], "blocked", "{g}");
    }
    let g = until("the wait ends", 30, || {
        let g = rt.call("agent.get", json!({"agent": "quick"})).unwrap();
        (g["state"] != "blocked").then_some(g)
    });
    assert_eq!(
        (g["state"].as_str(), g["source"].as_str()),
        (Some("working"), Some("observed")),
        "{g}"
    );
    assert!(g["wait"].is_null() && g["report"]["stale"] == true, "{g}");
    // The supervisor's next looks would have released the alert; it was dropped instead.
    thread::sleep(std::time::Duration::from_millis(1500));
    assert!(alerts(&rt).is_empty(), "{:?}", alerts(&rt));
}

#[test]
fn an_approval_still_on_the_screen_alerts_after_the_grace_and_is_not_cleared() {
    let (rt, _) = start();
    start_waiting(
        &rt,
        "pending",
        "printf 'Do you want to proceed?\\n 1. Yes\\n 2. No\\n'; sleep 60",
    );
    let begun = std::time::Instant::now();
    assert!(alerts(&rt).is_empty(), "alerted with no grace");
    let got = until("the alert", 30, || {
        Some(alerts(&rt)).filter(|a| !a.is_empty())
    });
    assert!(
        begun.elapsed() >= std::time::Duration::from_secs(5),
        "{:?}",
        begun.elapsed()
    );
    assert_eq!((got.len(), got[0]["kind"].as_str()), (1, Some("request")));
    let g = rt.call("agent.get", json!({"agent": "pending"})).unwrap();
    assert_eq!(
        (g["state"].as_str(), g["wait"]["kind"].as_str()),
        (Some("blocked"), Some("approval")),
        "{g}"
    );
    assert_eq!(g["report"]["stale"], false);
}

#[test]
fn a_hook_reported_approval_on_a_quiet_pane_alerts_after_the_grace() {
    let (rt, sock) = start();
    let pane = new_pane(&rt);
    let begun = std::time::Instant::now();
    let (code, text) = hook(
        &sock,
        &pane,
        "claude",
        "PermissionRequest",
        br#"{"tool_name":"Bash"}"#,
    );
    assert_eq!(code, 0, "{text}");
    assert_eq!(agent(&rt, &pane).unwrap()["state"], "blocked");
    assert!(alerts(&rt).is_empty(), "alerted with no grace");
    let got = until("the alert", 30, || {
        Some(alerts(&rt)).filter(|a| !a.is_empty())
    });
    assert!(begun.elapsed() >= std::time::Duration::from_secs(5));
    assert_eq!(got.len(), 1);
    // Nothing on the screen says it was answered: it stays until a hook or the ceiling ends it.
    assert_eq!(agent(&rt, &pane).unwrap()["wait"]["kind"], "approval");
}

#[test]
fn a_hook_with_no_daemon_or_a_stuck_one_fails_fast_and_prints_nothing() {
    let dir = std::env::temp_dir().join(format!("syhook-fail-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ctl = |sock: &std::path::Path| {
        let begun = std::time::Instant::now();
        let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", sock)
            .env("SEYAL_PANE", "p1")
            .env_remove("SEYAL_PANE_TOKEN")
            .args(["agent", "hook", "claude", "PermissionRequest"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (o, begun.elapsed())
    };
    // No daemon: an error on stderr, nothing on stdout, and the installed command still exits 0.
    let absent = dir.join("none.sock");
    let (o, _) = ctl(&absent);
    assert_ne!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty());
    let installed = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "SEYAL_CLI='{}' SEYAL_SOCKET='{}' SEYAL_PANE=p1 sh -c '[ -z \"$SEYAL_CLI\" ] || \"$SEYAL_CLI\" agent hook claude PermissionRequest >/dev/null 2>&1 || true'",
            env!("CARGO_BIN_EXE_seyalctl"),
            absent.display()
        ))
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(installed.code(), Some(0));
    // A daemon that accepts and never answers: the hook gives up in seconds, not two minutes.
    let stuck = dir.join("stuck.sock");
    let listener = std::os::unix::net::UnixListener::bind(&stuck).unwrap();
    let held = thread::spawn(move || {
        let conns: Vec<_> = listener.incoming().take(1).collect();
        thread::sleep(std::time::Duration::from_secs(20));
        drop(conns);
    });
    let (o, took) = ctl(&stuck);
    assert_ne!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty());
    assert!(took < std::time::Duration::from_secs(15), "{took:?}");
    drop(held);
}

#[test]
fn the_ceiling_is_a_validated_setting_and_a_zero_background_count_is_refused() {
    let (rt, _) = start();
    assert_eq!(
        rt.call("settings.get", json!({"key": "agent.wait_max_secs"}))
            .unwrap()["value"],
        900
    );
    for bad in [json!(59), json!(86_401), json!("long")] {
        assert!(
            rt.call(
                "settings.set",
                json!({"key": "agent.wait_max_secs", "value": bad})
            )
            .is_err()
        );
    }
    rt.call(
        "settings.set",
        json!({"key": "agent.wait_max_secs", "value": 600}),
    )
    .unwrap();
    ok_start(&rt);
    let e = rt
        .call("agent.report", json!({"agent": "w", "state": "idle", "wait": {"kind": "background", "background": {"count": 0, "types": []}}}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}
