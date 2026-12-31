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
    // The short hex pid keeps this socket apart from the one the bash test's child process makes
    // and the path well under the 104-byte `sun_path` limit.
    let sock = common::unique_socket(&format!("w{:x}", std::process::id()));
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

    run("claude", "PermissionRequest", json!({"tool_name": "Bash"}));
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
    big.extend(std::iter::repeat_n(b'x', 1_100_000));
    big.extend(br#""}"#);
    assert_eq!(hook(&sock, &pane, "claude", "Stop", &big).0, 2);
}

#[test]
fn reported_waits_are_validated_masked_and_bounded() {
    let (rt, _) = start();
    ok_start(&rt);
    let report = |state: &str, wait: Value| {
        common::report_as(&rt, json!({"agent": "w", "state": state, "wait": wait}))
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
fn screen_text_alone_is_a_low_confidence_observed_approval_never_background() {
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
                (Some("approval"), Some("observed"), Some("low"))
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
    common::report_as(
        rt,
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

/// A pane running the login shell (`$SHELL`): a claim made while it sits at its prompt is gone,
/// stays gone when a program then runs in it, and a claim made while a program runs there stands.
fn login_shell_clears_and_stays_cleared() {
    let (rt, _) = start();
    let ws = rt.call("workspace.create", json!({"name": "sh"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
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
    let idle = rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let (idle_pane, idle_session) = (
        idle["pane"].as_str().unwrap().to_owned(),
        idle["session"].as_str().unwrap().to_owned(),
    );
    let name = claim(&idle_pane);
    until("the shell's prompt ends the claim", 20, || {
        let g = rt.call("agent.get", json!({"agent": name})).unwrap();
        (g["state"] != "blocked" && g["wait"].is_null() && g["report"]["stale"] == true)
            .then_some(())
    });
    // The panel row agrees: no status from a report that no longer holds.
    let row = |pane: &str| {
        let s = rt.call("panel.state", json!({})).unwrap();
        s["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane)
            .unwrap()
            .clone()
    };
    assert!(row(&idle_pane).get("process_status").is_none());
    // A program now runs in that shell (the shell is no longer at its prompt): the dead agent's
    // claim does not come back.
    rt.session(&idle_session)
        .unwrap()
        .write_raw(b"/bin/sleep 61\n".to_vec());
    until("sleep in the foreground", 20, || {
        (row(&idle_pane)["process"] == "sleep").then_some(())
    });
    for _ in 0..8 {
        let g = rt.call("agent.get", json!({"agent": name})).unwrap();
        assert!(
            g["state"] != "blocked" && g["wait"].is_null(),
            "the claim came back: {g}"
        );
        assert!(row(&idle_pane).get("process_status").is_none());
        thread::sleep(std::time::Duration::from_millis(250));
    }

    // A claim made while a program runs in the shell stands.
    let busy = rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let (busy_pane, busy_session) = (
        busy["pane"].as_str().unwrap().to_owned(),
        busy["session"].as_str().unwrap().to_owned(),
    );
    rt.session(&busy_session)
        .unwrap()
        .write_raw(b"/bin/sleep 62\n".to_vec());
    until("sleep in the foreground", 20, || {
        (row(&busy_pane)["process"] == "sleep").then_some(())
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
fn a_login_shell_back_at_its_prompt_ends_a_wait_for_good() {
    login_shell_clears_and_stays_cleared();
}

/// bash: the shell integration turns its empty argv into a command line (`--rcfile`), which
/// must not stop it counting as the login shell. The same test again in a child process whose
/// `SHELL` is bash (no environment is changed in this one).
#[test]
fn the_same_holds_for_bash_whose_command_line_the_shell_integration_rewrites() {
    let bash = std::path::Path::new("/bin/bash");
    if !bash.exists() {
        common::skipped("no /bin/bash");
        return;
    }
    let o = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_login_shell_back_at_its_prompt_ends_a_wait_for_good",
            "--test-threads=1",
        ])
        .env("SHELL", bash)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && out.contains("1 passed"),
        "{out}{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn a_prompt_mark_printed_by_an_agent_does_not_end_its_wait() {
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
}

#[test]
fn a_quick_answer_seen_on_the_screen_ends_the_wait_for_good_and_drops_the_alert_with_no_hook() {
    let (rt, _) = start();
    let dir = std::env::temp_dir();
    let (go, idle) = (
        dir.join(format!("syanswer-{}", std::process::id())),
        dir.join(format!("syidle-{}", std::process::id())),
    );
    for f in [&go, &idle] {
        let _ = common::remove_own(f);
    }
    // The "agent" waits at no prompt, resumes working as it does after an Allow, then finishes
    // (its output goes quiet and reads idle) without ever sending a hook.
    let script = format!(
        "while [ ! -e '{}' ]; do sleep 0.1; done; printf 'Working (esc to interrupt)\\n'; \
         while [ ! -e '{}' ]; do sleep 0.1; done; seq 1 40; printf 'all done\\n> '; sleep 60",
        go.display(),
        idle.display()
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
    // The work finishes and the screen reads idle: the old approval must not come back.
    std::fs::write(&idle, "x").unwrap();
    until("the screen goes idle", 10, || {
        let g = rt.call("agent.get", json!({"agent": "quick"})).unwrap();
        (g["text"].as_str().unwrap().contains("all done") && g["state"] == "idle").then_some(())
    });
    // Time for the supervisor's own looks (and the alert release) to run.
    for _ in 0..8 {
        let g = rt.call("agent.get", json!({"agent": "quick"})).unwrap();
        assert!(
            g["state"] != "blocked" && g["wait"].is_null(),
            "the approval came back: {g}"
        );
        assert!(g["report"]["stale"] == true);
        thread::sleep(std::time::Duration::from_millis(250));
    }
    assert!(alerts(&rt).is_empty(), "{:?}", alerts(&rt));
    let blocked = state_events(&rt)
        .iter()
        .filter(|e| e["agent"] == "quick" && e["state"] == "blocked")
        .count();
    assert_eq!(blocked, 1, "announced blocked again");
    // A report that arrives later is not wiped by the earlier clearing.
    common::report_as(
        &rt,
        json!({"agent": "quick", "state": "blocked", "wait": {"kind": "approval"}}),
    )
    .unwrap();
    assert_eq!(
        rt.call("agent.get", json!({"agent": "quick"})).unwrap()["state"],
        "blocked"
    );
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
    // A daemon that names its channel at once, answers the pane's authentication after 1.9 s and
    // then never answers the report: one 2 s deadline covers all of it, so the hook is done in
    // about 2 s, not 3.9 or 4.
    let stuck = dir.join("stuck.sock");
    let listener = std::os::unix::net::UnixListener::bind(&stuck).unwrap();
    let held = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        // The client checks the channel (`core.info`) before it sends a token.
        if let Some(seyal_protocol::frame::Frame::Request(r)) =
            seyal_protocol::frame::read_frame_typed(&mut conn).unwrap()
        {
            assert_eq!(r.method, "core.info");
            let info = json!({"channel": seyal_client::channel::DIR});
            let reply = seyal_protocol::frame::Response::success(r.id, info);
            seyal_protocol::frame::write_frame(&mut conn, &reply).unwrap();
        }
        let first = seyal_protocol::frame::read_frame_typed(&mut conn).unwrap();
        thread::sleep(std::time::Duration::from_millis(1900));
        if let Some(seyal_protocol::frame::Frame::Request(r)) = first {
            let reply = seyal_protocol::frame::Response::success(r.id, json!({}));
            let _ = seyal_protocol::frame::write_frame(&mut conn, &reply);
        }
        let _ = seyal_protocol::frame::read_frame_typed(&mut conn); // the report: never answered
        thread::sleep(std::time::Duration::from_secs(10));
    });
    let begun = std::time::Instant::now();
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &stuck)
        .env("SEYAL_PANE", "p1")
        .env("SEYAL_PANE_TOKEN", "t")
        .args(["agent", "hook", "claude", "PermissionRequest"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let took = begun.elapsed();
    assert_ne!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty());
    let (low, high) = (
        std::time::Duration::from_millis(1800),
        std::time::Duration::from_millis(3600),
    );
    assert!(took >= low && took < high, "{took:?}");
    drop(held);
    // A daemon slow to name its channel (more than a second, less than the deadline) still gets
    // the report: the channel check may use what is left of the hook's budget.
    let slow = dir.join("slow.sock");
    let listener = std::os::unix::net::UnixListener::bind(&slow).unwrap();
    let answered = thread::spawn(move || {
        use seyal_protocol::frame::{Frame, Response, read_frame_typed, write_frame};
        let (mut conn, _) = listener.accept().unwrap();
        let mut methods = Vec::new();
        while let Ok(Some(Frame::Request(r))) = read_frame_typed(&mut conn) {
            let reply = if r.method == "core.info" {
                thread::sleep(std::time::Duration::from_millis(1300));
                json!({"channel": seyal_client::channel::DIR})
            } else {
                // Answers both report requests: the first asks which fields the event needs.
                json!({"needs": []})
            };
            methods.push(r.method);
            if write_frame(&mut conn, &Response::success(r.id, reply)).is_err() {
                break;
            }
        }
        methods
    });
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &slow)
        .env("SEYAL_PANE", "p1")
        .env("SEYAL_PANE_TOKEN", "t")
        .args(["agent", "hook", "claude", "PermissionRequest"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert_eq!(
        answered.join().unwrap(),
        ["core.info", "core.auth", "pane.report", "pane.report"]
    );
    // The channel check spends the same deadline: a daemon that names its channel late and answers
    // the authentication only after 2 s in all is never sent the report.
    let late = dir.join("late.sock");
    let listener = std::os::unix::net::UnixListener::bind(&late).unwrap();
    let served = thread::spawn(move || {
        use seyal_protocol::frame::{Frame, Response, read_frame_typed, write_frame};
        let (mut conn, _) = listener.accept().unwrap();
        let mut methods = Vec::new();
        while let Ok(Some(Frame::Request(r))) = read_frame_typed(&mut conn) {
            let (wait, reply) = match r.method.as_str() {
                "core.info" => (600, json!({"channel": seyal_client::channel::DIR})),
                _ => (1700, json!({})),
            };
            methods.push(r.method);
            thread::sleep(std::time::Duration::from_millis(wait));
            if write_frame(&mut conn, &Response::success(r.id, reply)).is_err() {
                break;
            }
        }
        methods
    });
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &late)
        .env("SEYAL_PANE", "p1")
        .env("SEYAL_PANE_TOKEN", "t")
        .args(["agent", "hook", "claude", "PermissionRequest"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_ne!(o.status.code(), Some(0));
    assert!(o.stdout.is_empty());
    let methods = served.join().unwrap();
    assert_eq!(methods, ["core.info", "core.auth"]);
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
    let e = common::report_as(&rt, json!({"agent": "w", "state": "idle", "wait": {"kind": "background", "background": {"count": 0, "types": []}}}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

fn panel_row(rt: &Arc<Runtime>, pane: &str) -> Value {
    rt.call("panel.state", json!({})).unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pane"] == pane)
        .unwrap()
        .clone()
}

#[test]
fn a_stop_failure_hook_fails_the_agent_once_alerts_and_a_new_prompt_clears_it() {
    let (rt, sock) = start();
    let pane = new_pane(&rt);
    let (code, text) = hook(
        &sock,
        &pane,
        "claude",
        "StopFailure",
        json!({"error": "rate_limit", "error_details": "429 too many requests"})
            .to_string()
            .as_bytes(),
    );
    assert_eq!(code, 0, "{text}");
    let a = agent(&rt, &pane).unwrap();
    assert_eq!(
        (a["state"].as_str(), a["wait"]["kind"].as_str()),
        (Some("failed"), Some("error")),
        "{a}"
    );
    assert_eq!(a["wait"]["detail"], "429 too many requests");
    assert_eq!(
        (
            a["indicator"]["text"].as_str(),
            a["indicator"]["shape"].as_str()
        ),
        (Some("failed"), Some("cross"))
    );
    let row = panel_row(&rt, &pane);
    assert_eq!(
        (
            row["process_status"].as_str(),
            row["process_status_source"].as_str()
        ),
        (Some("failed"), Some("agent_report")),
        "{row}"
    );
    // Seen again and again, it is announced once and alerted once, not as a decision.
    for _ in 0..3 {
        agent(&rt, &pane).unwrap();
    }
    let failed = |rt: &Arc<Runtime>| {
        state_events(rt)
            .iter()
            .filter(|e| e["state"] == "failed")
            .count()
    };
    assert_eq!(failed(&rt), 1);
    let got = alerts(&rt);
    assert_eq!(
        (got.len(), got[0]["kind"].as_str(), got[0]["line"].as_str()),
        (
            1,
            Some("failed"),
            Some(&*format!("{} failed", a["agent"].as_str().unwrap()))
        ),
        "{got:?}"
    );
    // A settled target for a wait.
    let w = rt
        .call(
            "agent.wait",
            json!({"agents": [a["agent"]], "timeout_ms": 2000}),
        )
        .unwrap();
    assert_eq!(w["satisfied"], true, "{w}");
    // The agent's own hook said the turn failed, so that is a report, not something seen.
    assert_eq!(w["agents"][0]["source"], "reported", "{w}");

    // A new prompt answers it, and it does not come back while the screen reads idle.
    rt.call(
        "agent.prompt",
        json!({"agent": a["agent"], "text": "try again", "force": true}),
    )
    .unwrap();
    for _ in 0..6 {
        let a = agent(&rt, &pane).unwrap();
        assert_ne!(a["state"], "failed", "failed came back: {a}");
        assert!(a["wait"].is_null(), "{a}");
        thread::sleep(std::time::Duration::from_millis(150));
    }
    assert_eq!(failed(&rt), 1);

    // A working hook clears a failure too.
    let (code, text) = hook(&sock, &pane, "claude", "StopFailure", b"{}");
    assert_eq!(code, 0, "{text}");
    assert_eq!(agent(&rt, &pane).unwrap()["state"], "failed");
    rt.call("pane.report", json!({"pane": pane, "state": "working"}))
        .unwrap();
    assert_eq!(agent(&rt, &pane).unwrap()["state"], "working");
}

#[test]
fn wait_entries_say_whether_the_state_was_reported_or_observed() {
    let (rt, _) = start();
    ok_start(&rt);
    let submitted = rt
        .call("agent.prompt", json!({"agent": "w", "text": "work"}))
        .unwrap();
    common::report_as(
        &rt,
        json!({"agent": "w", "state": "idle", "seq": 1, "submission": submitted["submission"]}),
    )
    .unwrap();
    let w = rt
        .call("agent.wait", json!({"agents": ["w"], "timeout_ms": 2000}))
        .unwrap();
    assert_eq!(w["satisfied"], true, "{w}");
    assert_eq!(w["agents"][0]["state"], "idle", "{w}");
    assert_eq!(w["agents"][0]["source"], "reported", "{w}");
    // No reply text rides on a wait entry.
    assert!(w["agents"][0].get("reply").is_none() && w["agents"][0].get("text").is_none());
}

#[test]
fn an_agent_may_report_failed_with_an_error_wait_and_nothing_else_fits() {
    let (rt, _) = start();
    ok_start(&rt);
    let e = common::report_as(
        &rt,
        json!({"agent": "w", "state": "failed", "wait": {"kind": "approval"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let e = common::report_as(
        &rt,
        json!({"agent": "w", "state": "idle", "wait": {"kind": "error"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    common::report_as(&rt, json!({"agent": "w", "state": "failed", "wait": {"kind": "error", "detail": "tests did not run"}}),
    )
    .unwrap();
    let g = rt.call("agent.get", json!({"agent": "w"})).unwrap();
    assert_eq!(
        (g["state"].as_str(), g["wait"]["detail"].as_str()),
        (Some("failed"), Some("tests did not run"))
    );
}

#[test]
fn an_agent_that_exits_non_zero_while_working_failed_and_zero_or_idle_is_done() {
    let (rt, _) = start();
    let run = |name: &str, script: &str, report: Option<&str>| {
        rt.call(
            "agent.start",
            json!({"name": name, "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
        if let Some(state) = report {
            common::report_as(&rt, json!({"agent": name, "state": state})).unwrap();
        }
        // The state is seen while the program runs, as the supervisor does.
        rt.call("agent.get", json!({"agent": name})).unwrap();
        until("the process ends", 20, || {
            let g = rt.call("agent.get", json!({"agent": name})).unwrap();
            (g["process"]["exited"] == true).then_some(g)
        })
    };
    let g = run("bad", "sleep 1; exit 3", Some("working"));
    assert_eq!(g["state"], "failed", "{g}");
    assert_eq!(g["wait"]["detail"], "exit 3");
    assert_eq!(g["wait"]["source"], "observed");
    // Stays failed on later looks.
    assert_eq!(
        rt.call("agent.get", json!({"agent": "bad"})).unwrap()["state"],
        "failed"
    );
    let g = run("blk", "sleep 1; exit 2", Some("blocked"));
    assert_eq!(g["state"], "failed", "{g}");
    let g = run("good", "sleep 1; exit 0", Some("working"));
    assert_eq!(g["state"], "done", "{g}");
    // A person's Ctrl+C (exit 130) is not a failure.
    let g = run("intr", "sleep 1; exit 130", Some("working"));
    assert_eq!(g["state"], "done", "{g}");
    let g = run("idle", "sleep 1; exit 3", Some("idle"));
    assert_eq!(g["state"], "done", "{g}");
    let failed: Vec<String> = state_events(&rt)
        .iter()
        .filter(|e| e["state"] == "failed")
        .map(|e| e["agent"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(failed, ["bad", "blk"]);
}

/// Starts an agent of kind `claude` (it has the queued-reply adapter) running `script`.
fn start_claude(rt: &Arc<Runtime>, name: &str, script: &str) {
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "claude", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
    )
    .unwrap();
}

fn get(rt: &Arc<Runtime>, name: &str) -> Value {
    rt.call("agent.get", json!({"agent": name})).unwrap()
}

fn wait_exited(rt: &Arc<Runtime>, name: &str) -> Value {
    until("the process ends", 20, || {
        let g = get(rt, name);
        (g["process"]["exited"] == true).then_some(g)
    })
}

#[test]
fn a_signalled_agent_is_failed_unless_a_person_stopped_it() {
    let (rt, _) = start();
    for (name, signal, state) in [
        ("sint", "INT", "done"),
        ("sterm", "TERM", "done"),
        ("shup", "HUP", "done"),
        ("skill", "KILL", "failed"),
    ] {
        start_claude(&rt, name, &format!("sleep 1; kill -{signal} $$"));
        common::report_as(&rt, json!({"agent": name, "state": "working"})).unwrap();
        let g = wait_exited(&rt, name);
        assert_eq!(g["state"], state, "{name}: {g}");
        // The wording of a signal differs by system (`Killed: 9`, `Killed`): only its form is fixed.
        match state {
            "failed" => assert!(
                g["wait"]["detail"]
                    .as_str()
                    .is_some_and(|d| d.starts_with("signal")),
                "{name}: {g}"
            ),
            _ => assert!(g["wait"].is_null(), "{name}: {g}"),
        }
    }
}

#[test]
fn a_crash_right_after_a_working_report_is_failed_without_anyone_looking_in_between() {
    let (rt, _) = start();
    start_claude(&rt, "quick", "exit 3");
    common::report_as(&rt, json!({"agent": "quick", "state": "working"})).unwrap();
    // The first look at the agent is after the process is gone.
    thread::sleep(std::time::Duration::from_millis(1500));
    let g = wait_exited(&rt, "quick");
    assert_eq!(
        (g["state"].as_str(), g["wait"]["detail"].as_str()),
        (Some("failed"), Some("exit 3")),
        "{g}"
    );
}

/// An agent that was working and then exited with code 3, left with a prompt on its screen.
fn crashed_with_prompt(rt: &Arc<Runtime>, name: &str) -> Value {
    start_claude(rt, name, "printf 'Allow this? (y/n) '; sleep 2; exit 3");
    common::report_as(rt, json!({"agent": name, "state": "working"})).unwrap();
    wait_exited(rt, name)
}

#[test]
fn screen_detection_does_not_turn_a_dead_failed_agent_into_blocked() {
    let (rt, _) = start();
    let g = crashed_with_prompt(&rt, "dead");
    assert_eq!(g["state"], "failed", "{g}");
}

#[test]
fn a_reply_cannot_be_queued_to_an_exited_failed_agent() {
    let (rt, _) = start();
    crashed_with_prompt(&rt, "dead");
    let e = rt
        .call("agent.queue_reply", json!({"agent": "dead", "text": "x"}))
        .unwrap_err();
    assert_eq!(e.code, "conflict", "{}", e.message);
}

#[test]
fn queued_replies_to_an_agent_that_then_exits_failed_are_dropped() {
    let (rt, _) = start();
    start_claude(
        &rt,
        "later",
        "printf 'thinking (esc to interrupt)\\n'; sleep 2; exit 3",
    );
    common::report_as(&rt, json!({"agent": "later", "state": "working"})).unwrap();
    rt.call("agent.queue_reply", json!({"agent": "later", "text": "x"}))
        .unwrap();
    wait_exited(&rt, "later");
    until("the queue is dropped", 20, || {
        let l = rt
            .call("agent.queue_list", json!({"agent": "later"}))
            .unwrap();
        (l["items"][0]["status"] == "dropped").then_some(())
    });
}

#[test]
fn a_failed_agent_is_listed_as_failed_in_the_background_summary() {
    let (rt, _) = start();
    crashed_with_prompt(&rt, "dead");
    let sum = rt.call("background.summary", json!({})).unwrap();
    assert!(
        sum["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["kind"] == "agent" && i["id"] == "dead" && i["class"] == "failed"),
        "{sum}"
    );
}

#[test]
fn a_delegated_child_that_crashed_is_finished_without_a_result() {
    let (rt, _) = start();
    start_claude(&rt, "boss", "sleep 60");
    let d = rt
        .call(
            "agent.delegate",
            json!({"parent": "boss", "name": "kid", "kind": "claude", "argv": ["sh", "-c", "sleep 1; exit 3"]}),
        )
        .unwrap();
    common::report_as(&rt, json!({"agent": "kid", "state": "working"})).unwrap();
    wait_exited(&rt, "kid");
    let awaited = rt
        .call(
            "agent.await",
            json!({"tasks": [d["task"]], "timeout_ms": 5000}),
        )
        .unwrap();
    assert_eq!(awaited["done"][0]["status"], "orphaned", "{awaited}");
    let t = rt
        .call("agent.delegation", json!({"task": d["task"]}))
        .unwrap();
    assert_eq!(t["status"], "child_finished_without_result", "{t}");
    rt.call("agent.close", json!({"agent": "kid", "confirm": true}))
        .unwrap();
    start_claude(&rt, "kid", "sleep 60");
    let replaced = rt
        .call("agent.delegation", json!({"task": d["task"]}))
        .unwrap();
    assert_ne!(
        replaced["status"], "child_finished_without_result",
        "replacement inherited task: {replaced}"
    );
}

#[test]
fn a_failed_agent_that_is_still_running_is_ready_for_a_queued_reply() {
    let (rt, _) = start();
    rt.call(
        "agent.start",
        json!({"name":"api", "kind":"claude", "placement":"tab", "argv":["/bin/sh","-c",
            "printf '%s' \"$1\"; while read l; do echo GOT:$l; done","fixture",common::claude_composer()]}),
    ).unwrap();
    common::report_as(&rt, json!({"agent": "api", "state": "failed", "wait": {"kind": "error", "detail": "rate limit"}}),
    )
    .unwrap();
    assert_eq!(get(&rt, "api")["state"], "failed");
    rt.call(
        "agent.queue_reply",
        json!({"agent": "api", "text": "retry"}),
    )
    .unwrap();
    until("the queued reply reaches the prompt", 30, || {
        get(&rt, "api")["text"]
            .as_str()
            .unwrap()
            .contains("GOT:retry")
            .then_some(())
    });
    assert_ne!(
        get(&rt, "api")["state"],
        "failed",
        "the next prompt clears it"
    );
}

#[test]
fn a_failed_claim_does_not_make_an_agent_that_shows_work_ready() {
    let (rt, _) = start();
    // The agent has resumed work (its screen says so) but nothing reported it.
    start_claude(
        &rt,
        "busy",
        "printf 'thinking (esc to interrupt)\\n'; while read l; do echo GOT:$l; done",
    );
    common::report_as(
        &rt,
        json!({"agent": "busy", "state": "failed", "wait": {"kind": "error"}}),
    )
    .unwrap();
    rt.call(
        "agent.queue_reply",
        json!({"agent": "busy", "text": "hello"}),
    )
    .unwrap();
    for _ in 0..30 {
        let g = get(&rt, "busy");
        assert!(
            !g["text"].as_str().unwrap().contains("GOT:"),
            "typed into a working agent: {g}"
        );
        thread::sleep(std::time::Duration::from_millis(100));
    }
    let l = rt
        .call("agent.queue_list", json!({"agent": "busy"}))
        .unwrap();
    assert_eq!(l["items"][0]["status"], "queued", "{l}");
}

#[test]
fn a_failed_claim_does_not_make_an_agent_that_shows_a_dialog_ready() {
    let (rt, _) = start();
    rt.call(
        "agent.start",
        json!({"name":"ask", "kind":"claude", "placement":"tab", "argv":["/bin/sh","-c",
            "printf '%s' \"$1\"; while read l; do echo GOT:$l; done","fixture",common::CLAUDE_BASH_APPROVAL]}),
    ).unwrap();
    common::report_as(
        &rt,
        json!({"agent": "ask", "state": "failed", "wait": {"kind": "error"}}),
    )
    .unwrap();
    rt.call(
        "agent.queue_reply",
        json!({"agent": "ask", "text": "hello"}),
    )
    .unwrap();
    for _ in 0..30 {
        let g = get(&rt, "ask");
        assert!(
            !g["text"].as_str().unwrap().contains("GOT:"),
            "typed into a dialog: {g}"
        );
        thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(get(&rt, "ask")["state"], "blocked");
}
