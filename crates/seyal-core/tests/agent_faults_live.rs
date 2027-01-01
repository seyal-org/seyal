//! Fault tests for live updates and restarts, run against the real `seyald` with stand-in agents
//! (plain shell programs; nothing here starts a real agent or model).
//!
//! These tests set up a real service and check update and restart behavior with stand-in agents.
//!
//! | Id | Claim | Verdict |
//! | --- | --- | --- |
//! | F-A | a live update leaves a surviving agent's pane token unknown | FIXED |
//! | F-A2 | after a handoff that fails, the old service no longer honours the token | DISPROVED (guard test) |
//! | F-B | multi-line prompts after a live update are not bracketed | FIXED |
//! | F-C1 | task ids restart at `t1` after a service restart | CONFIRMED (reader confusion too) |
//! | F-C2 | task ids restart at `t1` after a live update | FIXED |
//! | F-C1 stale result | an old receiver's result is accepted for a new task with the same id | DISPROVED (guard) |
mod common;

use std::{
    io::Write,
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
        "saf{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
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

fn seyald(sock: &Path, args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .args(args)
        .arg(sock)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
    )
}

/// A stand-in agent: prints its name and credentials, then echoes each line it is given.
const STANDIN: &str = "printf 'ID=%s\\nPTOK=%s\\nTOK=%s\\nRPT=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\" \"$SEYAL_AGENT_TOKEN\" \"$SEYAL_AGENT_REPORT\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

fn screen(c: &mut Client, agent: &str) -> String {
    // The fixture parses paths from the screen, including paths wrapped by the PTY width.
    c.call(
        "agent.read",
        json!({"agent": agent, "redact": false, "unwrap": true}),
    )
    .map(|v| v["text"].as_str().unwrap_or("").to_string())
    .unwrap_or_default()
}

/// Starts a stand-in agent in its own tab and waits until it is idle. Returns (pane, session).
fn start_standin(c: &mut Client, name: &str) -> (String, String) {
    let a = c
        .call(
            "agent.start",
            json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab"}),
        )
        .unwrap();
    wait_for("the stand-in to be idle", 40, || {
        screen(c, name).contains("standin-ready")
            && c.call("agent.get", json!({"agent": name})).unwrap()["state"] == "idle"
    });
    (
        a["pane"].as_str().unwrap().to_string(),
        a["session"].as_str().unwrap().to_string(),
    )
}

fn printed(c: &mut Client, agent: &str, key: &str) -> String {
    screen(c, agent)
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| panic!("{agent} did not print {key}"))
}

/// A live update with the real binary. Registers the successor and every adopted shell with the
/// guard, waits for the old service to exit and the new one to answer.
fn live_update(sock: &Path, d: &mut common::Daemon) {
    let mut c = Client::connect(sock).unwrap();
    let r = c.call("handoff.live", json!({})).unwrap();
    d.extra.push(r["successor_pid"].as_i64().unwrap());
    for p in r["handed_off"].as_array().unwrap() {
        d.extra.push(p["pid"].as_i64().unwrap());
    }
    drop(c);
    let _ = d.child.wait();
    wait_for("the successor", 30, || Client::connect(sock).is_ok());
}

fn stop(sock: &Path) {
    if let Ok(mut c) = Client::connect(sock) {
        let _ = c.call("core.stop", json!({}));
    }
    wait_for("the service to stop", 20, || Client::connect(sock).is_err());
}

/// What a tool inside the pane does: `seyalctl --json session.read {session}` with the pane's
/// token (the stock CLI presents `SEYAL_PANE_TOKEN` through `core.auth` first). Exit code, output.
fn pane_ctl(sock: &Path, pane: &str, token: &str, session: &str) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env("SEYAL_PANE_TOKEN", token)
        .args([
            "--json",
            "session.read",
            &json!({"session": session}).to_string(),
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
    )
}

/// What the design requires of a surviving agent's credential: `core.auth` accepts it and the
/// stock CLI, run with it, can read the agent's own pane.
fn credential_works(sock: &Path, pane: &str, session: &str, token: &str) {
    let mut c = Client::connect(sock).unwrap();
    if let Err(e) = c.call("core.auth", json!({"token": token})) {
        panic!("core.auth with the agent's own pane token failed: {e:?}");
    }
    let (code, out) = pane_ctl(sock, pane, token, session);
    assert_eq!(code, 0, "seyalctl with the pane token exited {code}: {out}");
}

/// F-A: a live update preserves a safe agent's pane credential with its exact identity.
#[test]
fn f_a_live_update_keeps_a_surviving_agents_pane_credential() {
    let dir = tmp("fa");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let (pane, session) = start_standin(&mut c, "a");
    let token = printed(&mut c, "a", "PTOK=");
    assert!(token.starts_with("syt_"), "the pane token: {token}");
    drop(c);
    // Precondition: the credential works before the update.
    credential_works(&sock, &pane, &session, &token);

    live_update(&sock, &mut d);

    // The agent is still there (same shell, same screen): only its credential is in question.
    let mut c = Client::connect(&sock).unwrap();
    let text = c.call("session.read", json!({"session": session})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("standin-ready"), "the adopted pane: {text}");
    drop(c);

    credential_works(&sock, &pane, &session, &token);
    stop(&sock);
}

/// A successor launcher that runs `before`, then `seyald` (see fr_c.rs `successor_script`).
fn successor_script(dir: &Path, before: &str, log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let wrapper = dir.join("successor.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n{before}\nexec {} \"$@\" 2>{}\n",
            env!("CARGO_BIN_EXE_seyald"),
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    wrapper
}

/// F-A2: tentative successor startup must not prune shared credentials or report paths before
/// handoff commit; a failure after PTY adoption leaves the old service in charge.
///
/// A failed attempt preserves the exact token file and the active report path, and the old
/// service continues to accept the credential. A retry can then complete the handoff and run
/// post-commit cleanup. This is a plain guard test (no known-fault wrapper).
#[test]
fn f_a2_a_failed_handoff_leaves_the_old_service_honouring_the_pane_token() {
    let dir = tmp("fa2");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let (pane, session) = start_standin(&mut c, "a");
    let token = printed(&mut c, "a", "PTOK=");
    let report_path = PathBuf::from(printed(&mut c, "a", "RPT="));
    credential_works(&sock, &pane, &session, &token);
    let token_file = dir.join("ext/tokens.json");
    let tokens_before = std::fs::read(&token_file).expect("pane tokens are persisted");
    let report_before = b"tentative-handoff-report-marker\n";
    std::fs::write(&report_path, report_before).expect("create the live agent report path");
    assert_eq!(std::fs::read(&report_path).unwrap(), report_before);
    let output_session = c
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "printf 'ready-fence\\n'; sleep 0.5; printf 'held-output-marker\\n'; sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for("the handoff fence child", 5, || {
        c.call("session.read", json!({"session": output_session}))
            .is_ok_and(|v| v["text"].as_str().unwrap_or("").contains("ready-fence"))
    });
    let log = dir.join("successor.log");
    let wrapper = successor_script(&dir, "sleep 2; mkdir \"$3.$$\"", &log);
    let e = c.call("handoff.live", json!({"exe": wrapper})).unwrap_err();
    assert!(e.to_string().contains("handoff_failed"), "{e}");
    let said = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(said.contains("handoff adopted"), "{said}");
    assert_eq!(
        std::fs::read(&token_file).expect("token file survives failed tentative startup"),
        tokens_before,
        "a failed successor cannot durably prune the predecessor's credentials"
    );
    assert_eq!(
        std::fs::read(&report_path).expect("live report path survives failed tentative startup"),
        report_before,
        "a failed successor cannot sweep the predecessor's report path"
    );
    wait_for(
        "the held PTY output to resume on the predecessor",
        5,
        || {
            c.call("session.read", json!({"session": output_session}))
                .is_ok_and(|v| {
                    v["text"]
                        .as_str()
                        .unwrap_or("")
                        .contains("held-output-marker")
                })
        },
    );
    drop(c);
    // The old service still answers on the public path (precondition).
    let mut again = Client::connect(&sock).unwrap();
    assert!(again.call("session.list", json!({})).is_ok());
    drop(again);
    credential_works(&sock, &pane, &session, &token);
    // A retry proves the failed tentative start left the service recoverable. The live handoff
    // still does not restore agent identity: its committed startup retires old pane credentials
    // and cold report paths after the socket has been taken over.
    live_update(&sock, &mut d);
    let mut retry = Client::connect(&sock).unwrap();
    assert!(
        retry
            .call("session.read", json!({"session": session}))
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("standin-ready")
    );
    assert_eq!(
        std::fs::read(&report_path).unwrap(),
        report_before,
        "successful adoption retains the exact live report file"
    );
    let report_token = printed(&mut retry, "a", "TOK=");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&report_path)
        .unwrap()
        .write_all(
            format!(
                "{{\"token\":\"{report_token}\",\"seq\":1,\"state\":\"idle\",\"message\":\"fresh after handoff\"}}\n"
            )
            .as_bytes(),
        )
        .unwrap();
    wait_for("the retained agent report channel", 5, || {
        retry
            .call("agent.get", json!({"agent": "a"}))
            .is_ok_and(|view| view["reported_message"] == "fresh after handoff")
    });
    d.extra.clear();
    stop(&sock);
}

/// Session creation is refused after the live snapshot, then reopens after rollback.
#[test]
fn a_delayed_failed_handoff_pauses_other_clients_then_reopens_admission() {
    let dir = tmp("handoff-admission");
    let sock = dir.join("core.sock");
    let mut daemon = start_daemon(&sock);
    // The production listener is created only after the live snapshot has been captured.
    let snapshot_complete = dir.join(format!("handoff-{}.sock", daemon.id()));
    let wrapper = successor_script(&dir, "sleep 1; mkdir \"$3.$$\"", &dir.join("successor.log"));
    let handoff_sock = sock.clone();
    let handoff = thread::spawn(move || {
        let mut c = Client::connect(&handoff_sock).unwrap();
        c.call("handoff.live", json!({"exe": wrapper}))
    });

    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end && !snapshot_complete.exists() && !handoff.is_finished() {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        snapshot_complete.exists(),
        "handoff never reached its captured snapshot"
    );
    let mut during = Client::connect(&sock).unwrap();
    let error = during
        .call("session.create", json!({"argv": ["/bin/cat"]}))
        .unwrap_err();
    assert!(error.to_string().contains("busy"), "{error}");

    assert!(
        handoff.join().unwrap().is_err(),
        "successor should roll back"
    );
    let mut after = Client::connect(&sock).unwrap();
    assert_eq!(after.call("session.list", json!({})).unwrap(), json!([]));
    assert!(
        after
            .call("session.create", json!({"argv": ["/bin/cat"]}))
            .is_ok(),
        "session creation should reopen after rollback"
    );
    stop(&sock);
    daemon.extra.clear();
}

/// F-B: bracketed paste is carried across handoff from the same engine snapshot as the screen.
#[test]
fn f_b_multi_line_prompts_stay_bracketed_after_a_live_update() {
    let dir = tmp("fb");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let a = c
        .call(
            "agent.start",
            json!({"name": "bp", "kind": "shell", "placement": "tab",
                "argv": ["sh", "-c", "printf '\\033[?2004h'; echo READY; printf '> '; cat -v"]}),
        )
        .unwrap();
    let pane = a["pane"].as_str().unwrap().to_string();
    let session = a["session"].as_str().unwrap().to_string();
    wait_for("the bracketed agent idle prompt", 30, || {
        screen(&mut c, "bp").contains("READY")
            && c.call("agent.get", json!({"agent": "bp"}))
                .is_ok_and(|v| v["state"] == "idle" && v["source"] == "observed")
    });
    let off = c
        .call(
            "agent.start",
            json!({"name": "bp-off", "kind": "shell", "placement": "tab",
                "argv": ["sh", "-c", "echo READY; printf '> '; cat -v"]}),
        )
        .unwrap();
    let off_pane = off["pane"].as_str().unwrap().to_string();
    let off_session = off["session"].as_str().unwrap().to_string();
    wait_for("the unbracketed agent idle prompt", 30, || {
        screen(&mut c, "bp-off").contains("READY")
            && c.call("agent.get", json!({"agent": "bp-off"}))
                .is_ok_and(|v| v["state"] == "idle" && v["source"] == "observed")
    });
    drop(c);

    live_update(&sock, &mut d);

    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(
        c.call("agent.get", json!({"agent": "bp"})).unwrap()["pane"],
        pane
    );
    assert_eq!(
        c.call("agent.get", json!({"agent": "bp-off"})).unwrap()["pane"],
        off_pane
    );
    c.call("agent.prompt", json!({"agent": "bp", "text": "n1\nn2\nn3"}))
        .unwrap();
    c.call(
        "agent.prompt",
        json!({"agent": "bp-off", "text": "u1\nu2\nu3"}),
    )
    .unwrap();
    wait_for("the prompt to arrive", 30, || {
        let on = c.call("session.read", json!({"session": session})).unwrap();
        let off = c
            .call("session.read", json!({"session": off_session}))
            .unwrap();
        on["text"]
            .as_str()
            .unwrap_or("")
            .contains("^[[200~n1\nn2\nn3^[[201~")
            && off["text"].as_str().unwrap_or("").contains("u1\nu2\nu3")
    });
    let after = c.call("session.read", json!({"session": session})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    let off_after = c
        .call("session.read", json!({"session": off_session}))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    drop(c);
    assert!(
        after.contains("^[[200~n1\nn2\nn3^[[201~"),
        "the bracketed prompt arrived unbracketed: {after:?}"
    );
    assert!(
        !off_after.contains("^[[200~"),
        "the off-mode prompt became bracketed: {off_after:?}"
    );
    stop(&sock);
}

fn hand(c: &mut Client, from: &str, to: &str, task: &str) -> String {
    let h = c
        .call(
            "agent.handover",
            json!({"from": from, "to": to, "task": task, "access": "read"}),
        )
        .unwrap();
    let id = h["task"].as_str().unwrap().to_string();
    wait_for("delivery", 40, || {
        c.call("agent.handovers", json!({"task": id})).unwrap()["delivery"] == "delivered"
    });
    id
}

/// The old id must never answer with the NEW task: not found, or the original task, passes.
fn assert_not_new_task(row: &Result<Value, impl std::fmt::Debug>, new_summary: &str, new_to: &str) {
    if let Ok(v) = row {
        assert!(
            v["to"] != new_to && !v["summary"].as_str().unwrap_or("").contains(new_summary),
            "the old id answered with the new task: {v}"
        );
    }
}

/// F-C1: task ids repeat after a service restart.
///
/// Claim: `next_task` lives in memory (agents/mod.rs:375; handover.rs:186, orch.rs:108), so a
/// restarted service issues `t1` again. Verdict: CONFIRMED, and so is the reader-side confusion:
/// a lead holding the old `t1` reads, and `agent.await`s, the NEW task (`summary: beta`, other
/// receiver) instead of getting `not_found`. NOT reproduced: a stale result accepted for the new
/// task. `agent.result` also needs the receiver's own current token and session, and a restart
/// ends the old receiver and its token, so that part is a plain guard below.
#[test]
fn f_c1_a_task_id_that_was_issued_is_not_issued_again_after_a_restart() {
    let dir = tmp("fc1");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    start_standin(&mut c, "lead");
    start_standin(&mut c, "w1");
    let old_token = printed(&mut c, "w1", "TOK=");
    let first = hand(&mut c, "lead", "w1", "alpha job");
    assert_eq!(first, "t1", "the first task of a fresh service");
    drop(c);

    let (code, out) = seyald(&sock, &["--stop", "--restart"]);
    assert_eq!(code, 0, "{out}");
    let _ = d.child.wait();
    wait_for("the restarted service", 30, || {
        seyald(&sock, &["--status"]).0 == 0
            && Client::connect(&sock)
                .ok()
                .and_then(|mut c| c.call("agent.list", json!({})).ok())
                .is_some()
    });
    let st: Value = serde_json::from_str(seyald(&sock, &["--status"]).1.trim()).unwrap();
    d.extra.push(st["pid"].as_i64().unwrap());
    let mut c = Client::connect(&sock).unwrap();
    // A cold restart keeps the old task identity without its text under the default settings.
    let restored = c.call("agent.handovers", json!({"task": first})).unwrap();
    assert_eq!(restored["from"], "lead");
    assert_eq!(restored["to"], "w1");
    assert_eq!(restored["status"], "orphaned");
    assert_eq!(restored["summary"], "");

    start_standin(&mut c, "lead");
    start_standin(&mut c, "w2");
    let second = hand(&mut c, "lead", "w2", "beta job");

    // Guard (disproved claim): the old receiver's token cannot report the new task, even when a
    // new agent of the same name receives it.
    start_standin(&mut c, "w1");
    let third = hand(&mut c, "lead", "w1", "gamma job");
    let e = c
        .call(
            "agent.result",
            json!({"task": third, "result": "stale", "token": old_token}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("bad_token"), "{e}");

    let (second_id, first_id) = (second.clone(), first.clone());
    // Fixed on main by #612 (this was a known fault, F-C1, before the merge): ids are not reused.
    assert_ne!(second_id, first_id, "the new task reuses the old id");
    // The old holder asks about its task: it must not get another task's record. Not found, or
    // the original task if a fix carries tasks over, both pass; the NEW task must never answer.
    let row = c.call("agent.handovers", json!({"task": first}));
    assert_not_new_task(&row, "beta job", "w2");
    drop(c);
    stop(&sock);
}

/// F-C2: active work blocks handoff; completed and acknowledged task history keeps its id floor.
#[test]
fn f_c2_a_task_id_that_was_issued_is_not_issued_again_after_a_live_update() {
    let dir = tmp("fc2");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    start_standin(&mut c, "lead");
    start_standin(&mut c, "w1");
    let worker_token = printed(&mut c, "w1", "TOK=");
    let first = hand(&mut c, "lead", "w1", "alpha job");
    assert_eq!(first, "t1");
    let refused = c.call("handoff.live", json!({})).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert!(c.call("agent.get", json!({"agent": "w1"})).is_ok());
    c.call(
        "agent.result",
        json!({"task": first, "result": "alpha done", "token": worker_token}),
    )
    .unwrap();
    let mail = c.call("agent.mail_read", json!({"agent": "lead"})).unwrap();
    let ids = mail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["id"].as_u64())
        .collect::<Vec<_>>();
    assert!(!ids.is_empty(), "the completed task result arrived as mail");
    c.call("agent.mail_ack", json!({"agent": "lead", "ids": ids}))
        .unwrap();
    c.call("agent.prompt", json!({"agent": "w1", "text": "ready"}))
        .unwrap();
    wait_for(
        "the worker to return to its observed idle prompt",
        10,
        || {
            c.call("agent.get", json!({"agent": "w1"}))
                .is_ok_and(|view| view["state"] == "idle" && view["source"] == "observed")
        },
    );
    drop(c);

    live_update(&sock, &mut d);

    let mut c = Client::connect(&sock).unwrap();
    assert!(c.call("agent.get", json!({"agent": "w1"})).is_ok());
    let retained = c.call("agent.handovers", json!({"task": first})).unwrap();
    assert_eq!(retained["summary"], "alpha job");
    assert_eq!(retained["result"]["text"], "alpha done");
    start_standin(&mut c, "lead2");
    start_standin(&mut c, "w2");
    let second = hand(&mut c, "lead2", "w2", "beta job");
    let row = c.call("agent.handovers", json!({"task": first}));
    let first_id = first.clone();
    // Fixed on main by #612 (known faults F-C2 and F-C2-reader before the merge).
    assert_ne!(second, first_id, "the new task reuses the old id");
    assert_not_new_task(&row, "beta job", "w2");
    drop(c);
    stop(&sock);
}

#[test]
fn p04b_a_live_update_with_a_waiting_task_leaves_delivery_with_the_incumbent() {
    const TEXT: &str = "Check the synthetic cobalt telescope";
    let dir = tmp("p04b");
    let sock = dir.join("core.sock");
    let _daemon = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    start_standin(&mut c, "lead");
    start_standin(&mut c, "w1");
    let token = printed(&mut c, "w1", "TOK=");
    let prerequisite = hand(&mut c, "lead", "w1", "Prepare the fixture");
    let waiting = c.call("agent.task", json!({
        "task":TEXT, "after":[prerequisite], "access":"read",
        "new":{"name":"w2","kind":"standin","argv":["/bin/sh","-c",STANDIN],"placement":"tab"}
    })).unwrap();
    let id = waiting["task"].as_str().unwrap();
    assert_eq!(waiting["status"], "waiting");
    let refusal = c.call("handoff.live", json!({})).unwrap_err();
    assert!(refusal.to_string().contains("busy"), "{refusal}");
    assert_eq!(
        c.call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
            .unwrap()["pending"][0]["status"],
        "waiting"
    );
    assert!(!screen(&mut c, "w2").contains(TEXT));
    assert!(
        std::fs::read_to_string(dir.join("runs/tasks.jsonl"))
            .unwrap()
            .lines()
            .all(|line| !line.contains(TEXT))
    );

    let result = c
        .call(
            "agent.result",
            json!({
                "task":prerequisite,"result":"Fixture ready","token":token
            }),
        )
        .unwrap();
    assert_eq!(result["accepted"], true);
    wait_for("the old daemon's waiting task delivery", 30, || {
        screen(&mut c, "w2").contains(&format!("got: {TEXT}"))
    });
    assert_eq!(
        c.call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
            .unwrap()["pending"][0]["delivery"],
        "delivered"
    );
    // The stand-in echoes receipt separately from the PTY's own input echo.
    assert_eq!(
        screen(&mut c, "w2")
            .matches(&format!("got: {TEXT}"))
            .count(),
        1
    );
    drop(c);
    stop(&sock);
    common::remove_own(dir).unwrap();
}

#[test]
fn p04d_live_update_keeps_reply_access_with_the_same_pane_token() {
    let dir = tmp("live-reply");
    let sock = dir.join("core.sock");
    let mut daemon = start_daemon(&sock);
    let mut owner = Client::connect(&sock).unwrap();
    for name in ["lead", "worker", "sibling"] {
        start_standin(&mut owner, name);
    }
    let token = |owner: &mut Client, agent| printed(owner, agent, "PTOK=");
    let lead = token(&mut owner, "lead");
    let worker = token(&mut owner, "worker");
    let sibling = token(&mut owner, "sibling");
    let result_token = printed(&mut owner, "worker", "TOK=");
    let task = owner
        .call(
            "agent.task",
            json!({
                "from":"lead","to":"worker","task":"Check the synthetic fixture","access":"read"
            }),
        )
        .unwrap();
    let id = &task["task"];
    wait_for("the task to be delivered", 30, || {
        screen(&mut owner, "worker").contains("got: Check the synthetic fixture")
    });
    let accepted = owner
        .call(
            "agent.result",
            json!({
                "task":id,"result":"Fixture checked","token":result_token
            }),
        )
        .unwrap();
    assert_eq!(accepted["accepted"], true);
    let reply = |token: &str| {
        let mut pane = Client::connect(&sock).unwrap();
        pane.call("core.auth", json!({"token":token})).unwrap();
        pane.call("agent.reply", json!({"task":id}))
    };
    wait_for("the task reply to settle", 30, || {
        owner
            .call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
            .is_ok_and(|row| row["done"][0]["result"]["text"] == "Fixture checked")
    });
    assert_eq!(reply(&lead).unwrap()["text"], "Fixture checked");
    let mail = owner
        .call("agent.mail_read", json!({"agent":"lead"}))
        .unwrap();
    let ids: Vec<_> = mail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["id"].as_u64())
        .collect();
    owner
        .call("agent.mail_ack", json!({"agent":"lead","ids":ids}))
        .unwrap();
    live_update(&sock, &mut daemon);
    assert_eq!(reply(&lead).unwrap()["text"], "Fixture checked");
    for token in [&worker, &sibling] {
        assert!(reply(token).unwrap_err().to_string().starts_with("denied"));
    }
    stop(&sock);
    common::remove_own(dir).unwrap();
}

#[test]
fn p04c_live_update_preserves_a_persons_rename_of_a_generated_pane() {
    let dir = tmp("rename-live");
    let sock = dir.join("core.sock");
    let mut daemon = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let started = c
        .call(
            "agent.start",
            json!({
                "kind":"standin","placement":"tab","argv":["/bin/sh","-c",STANDIN]
            }),
        )
        .unwrap();
    let generated = started["agent"].as_str().unwrap();
    wait_for("the generated pane to be ready", 30, || {
        c.call("agent.get", json!({"agent":generated}))
            .is_ok_and(|row| row["state"] == "idle" && row["source"] == "observed")
    });
    let title = |c: &mut Client| {
        c.call("panel.state", json!({"processes":false})).unwrap()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == started["pane"])
            .unwrap()
            .clone()
    };
    assert_eq!(title(&mut c)["agent_title_source"], "generated");
    c.call("agent.rename", json!({"agent":generated,"to":"reviewer"}))
        .unwrap();
    let report_path = printed(&mut c, "reviewer", "RPT=");
    assert_eq!(title(&mut c)["agent_title_source"], "manual");
    drop(c);
    live_update(&sock, &mut daemon);
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(title(&mut c)["agent_title"], "reviewer");
    assert_eq!(title(&mut c)["agent_title_source"], "manual");
    assert_eq!(printed(&mut c, "reviewer", "RPT="), report_path);
    drop(c);
    stop(&sock);
    common::remove_own(dir).unwrap();
}

#[test]
fn p04c_live_downgrade_refuses_before_legacy_adoption_and_cold_restart_works() {
    let Some(older) = std::env::var_os("SEYAL_TEST_OLDER_SEYAL") else {
        common::skipped("set SEYAL_TEST_OLDER_SEYAL to a directory with the 1.0.0 binaries");
        return;
    };
    let legacy = PathBuf::from(older).join("seyald");
    let dir = tmp("legacy-refusal");
    let sock = dir.join("core.sock");
    let daemon = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let (pane, session) = start_standin(&mut c, "worker");
    let pane_token = printed(&mut c, "worker", "PTOK=");
    let agent_token = printed(&mut c, "worker", "TOK=");
    let receipt = c
        .call(
            "agent.task",
            json!({
                "to":"worker","task":"Check the reply fixture","access":"read"
            }),
        )
        .unwrap();
    let id = &receipt["task"];
    wait_for("the task to be delivered", 30, || {
        screen(&mut c, "worker").contains("got: Check the reply fixture")
    });
    let result = c
        .call(
            "agent.result",
            json!({"task":id,"result":"Memory-only reply","token":agent_token}),
        )
        .unwrap();
    assert_eq!(result["accepted"], true);
    wait_for("the result to settle", 30, || {
        c.call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
            .is_ok_and(|row| row.to_string().contains("Memory-only reply"))
    });
    let refusal = c
        .call("handoff.live", json!({"exe":legacy}))
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("current service is still running") && refusal.contains("cold restart"),
        "{refusal}"
    );
    credential_works(&sock, &pane, &session, &pane_token);
    assert!(
        c.call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
            .unwrap()
            .to_string()
            .contains("Memory-only reply")
    );
    drop(c);
    stop(&sock);
    drop(daemon);
    let old = common::Daemon {
        child: Command::new(&legacy)
            .arg(&sock)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        extra: vec![],
    };
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let recovered = c
        .call("agent.await", json!({"tasks":[id],"timeout_ms":0}))
        .unwrap();
    assert!(recovered.to_string().contains("\"done\""), "{recovered}");
    assert!(!recovered.to_string().contains("Memory-only reply"));
    drop(c);
    stop(&sock);
    drop(old);
    common::remove_own(dir).unwrap();
}
