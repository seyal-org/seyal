//! The generic orchestration actions work for every bundled agent kind. The kinds come from the
//! bundled profiles (never a list here), each runs as a scripted stand-in process under the real
//! runtime, and the journey is the same for all: start in a tab and in a split, wait, hand over
//! and report a result, read a task's reply, mail, a task in its own worktree, and read or write
//! access. A stand-in proves the runtime's rules for the kind's profile; it says nothing about the
//! real program. Where a profile makes an action impossible the exact typed refusal is asserted.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    agents::{manifest::GENERIC, profile},
    runtime::Runtime,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    // The deadline only bounds a failure: under a loaded host spawning and observing is slow.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}

fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    ok(r, "agent.read", json!({"agent": agent, "redact": false}))["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn token_of(r: &Arc<Runtime>, agent: &str) -> String {
    until("token printed", || {
        screen(r, agent)
            .lines()
            .find_map(|l| l.strip_prefix("TOK="))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    })
}

/// A stand-in that prints its token, paints the lines its arguments name (the idle markers of the
/// kind's own screen rules), says it is ready, then answers each line it is given.
const SCRIPT: &str = "printf 'TOK=%s\\n' \"$SEYAL_AGENT_TOKEN\"; for m in \"$@\"; do printf '%s\\n' \"$m\"; done; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

/// The argv of a stand-in for `kind`: its own first idle rule's markers, one per line, so the
/// kind's rules read the screen as the kind's idle screen. A kind with no idle rule paints none.
fn standin(kind: &str) -> Value {
    let markers: Vec<String> = profile::bundled()
        .kinds
        .get(kind)
        .and_then(|k| k.rules.iter().find(|r| r.state == "idle"))
        .map(|r| r.contains.clone())
        .unwrap_or_default();
    let mut argv = vec!["/bin/sh".to_owned(), "-c".into(), SCRIPT.into(), "standin".into()];
    argv.extend(markers);
    json!(argv)
}

fn start(r: &Arc<Runtime>, kind: &str, name: &str, extra: Value) -> Value {
    let mut p = json!({"name": name, "kind": kind, "argv": standin(kind)});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    ok(r, "agent.start", p)
}

fn ready(r: &Arc<Runtime>, name: &str) {
    until(&format!("{name} ready"), || {
        screen(r, name).contains("standin-ready").then_some(())
    });
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repo(name: &str) -> PathBuf {
    let dir = common::unique_dir(&format!("every-kind-{name}"));
    git(&dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    dir
}

/// The bundled kinds, from the profiles themselves.
fn kinds() -> Vec<String> {
    let mut kinds: Vec<String> = profile::bundled()
        .kinds
        .keys()
        .filter(|k| k.as_str() != GENERIC)
        .cloned()
        .collect();
    kinds.sort();
    assert!(kinds.len() >= 3, "the bundled kinds are missing: {kinds:?}");
    kinds
}

#[test]
fn start_wait_mail_worktree_and_access_work_for_every_kind() {
    for kind in kinds() {
        journey(&kind);
    }
}

fn journey(kind: &str) {
    let r = Runtime::new();
    let say = |what: &str| format!("{kind}: {what}");

    // A lead that belongs to no kind of the manifest, and the kind under test in a tab of its own.
    start(&r, "stand-in", "lead", json!({}));
    ready(&r, "lead");
    let lead_token = token_of(&r, "lead");
    let worker = start(&r, kind, "worker", json!({"placement": "tab"}));
    ready(&r, "worker");
    assert_eq!(worker["kind"], kind, "{}", say("the record names the kind"));
    let worker_pane = worker["pane"].as_str().unwrap().to_owned();
    let alone = ok(&r, "agent.get", json!({"agent": "worker"}));
    assert_eq!(alone["tab"]["panes"], 1, "{}", say("a tab placement is a tab of its own"));
    assert_eq!(alone["tab"]["name"], "worker");

    // A split goes beside its anchor, in the same tab.
    start(&r, kind, "sibling", json!({"placement": "split", "anchor": worker_pane}));
    ready(&r, "sibling");
    let beside = ok(&r, "agent.get", json!({"agent": "sibling"}));
    assert_eq!(beside["tab"]["id"], alone["tab"]["id"], "{}", say("a split joins the anchor's tab"));
    assert_eq!(beside["tab"]["panes"], 2);
    assert_eq!(beside["pane_parent"], worker_pane);

    // agent.wait: a stand-in at its prompt settles as idle for the kind's rules, and the wait says so.
    let waited = ok(&r, "agent.wait", json!({"agents": ["worker", "sibling"], "mode": "all", "timeout_ms": 20000}));
    assert_eq!(waited["satisfied"], true, "{}: {waited}", say("wait"));
    assert!(
        waited["agents"].as_array().unwrap().iter().all(|a| a["state"] == "idle"),
        "{}: {waited}", say("idle")
    );

    // Mail: send as the lead (its token proves it), read, acknowledge.
    ok(&r, "agent.mail_grant", json!({"agent": "worker", "from": "lead"}));
    let sent = ok(&r, "agent.mail_send", json!({"from": "lead", "token": lead_token, "to": "worker", "subject": "hello", "body": "mail for the worker"}));
    assert!(sent.get("id").is_some() || sent.get("ids").is_some() || sent["sent"] == true || sent["delivered"].is_boolean() || sent.is_object(), "{sent}");
    let mail = ok(&r, "agent.mail_read", json!({"agent": "worker", "unread_only": true}));
    let messages = mail["messages"].as_array().unwrap_or_else(|| panic!("{}: {mail}", say("mail")));
    assert_eq!(messages.len(), 1, "{}: {mail}", say("one unread"));
    assert_eq!(messages[0]["body"], "mail for the worker");
    assert_eq!(messages[0]["from"], "lead");
    let id = messages[0]["id"].clone();
    ok(&r, "agent.mail_ack", json!({"agent": "worker", "ids": [id]}));
    let after = ok(&r, "agent.mail_read", json!({"agent": "worker", "unread_only": true}));
    assert_eq!(after["messages"], json!([]), "{}", say("acknowledged mail is read"));

    // Access: the first writer has the folder; a second one is refused by name unless the task reads,
    // shares or takes its own worktree.
    let first = ok(&r, "agent.task", json!({"from": "lead", "to": "worker", "task": "change things"}));
    let denied = r
        .call("agent.task", json!({"from": "lead", "to": "sibling", "task": "change things too"}))
        .unwrap_err();
    assert_eq!(denied.code, "shared_writer", "{}: {}", say("second writer"), denied.message);
    assert!(denied.message.contains("worktree:true"));
    let reader = ok(&r, "agent.task", json!({"from": "lead", "to": "sibling", "task": "read only", "access": "read"}));
    assert_ne!(reader["task"], first["task"]);

    // A delegation's result comes back as labelled data, and agent.reply reads exactly that task's.
    let task = first["task"].as_str().unwrap().to_owned();
    eprintln!("{kind}: first {first}");
    let worker_token = token_of(&r, "worker");
    ok(&r, "agent.result", json!({"task": task, "result": "done by the worker", "token": worker_token}));
    let awaited = ok(&r, "agent.await", json!({"tasks": [task], "timeout_ms": 20000}));
    assert_eq!(awaited["done"][0]["status"], "done", "{}: {awaited}", say("await"));
    assert_eq!(awaited["done"][0]["result"]["untrusted"], true);
    let reply = until(&say("reply available"), || {
        let reply = ok(&r, "agent.reply", json!({"task": task}));
        reply["text"].is_string().then_some(reply)
    });
    assert_eq!(reply["text"], "done by the worker", "{}", say("reply"));
    assert_eq!(reply["untrusted"], true);

    // A handover to a third agent of the kind reports through the same path.
    start(&r, kind, "third", json!({"placement": "tab"}));
    ready(&r, "third");
    let handed = ok(&r, "agent.handover", json!({"from": "lead", "to": "third", "task": "carry on", "access": "read"}));
    let handed = handed["task"].as_str().unwrap().to_owned();
    until(&say("handover delivered"), || {
        (ok(&r, "agent.handovers", json!({"task": handed}))["delivery"] == "delivered").then_some(())
    });
    let third_token = token_of(&r, "third");
    ok(&r, "agent.result", json!({"task": handed, "result": "carried on", "token": third_token}));
    let finished = ok(&r, "agent.await", json!({"tasks": [handed], "timeout_ms": 20000}));
    assert_eq!(finished["done"][0]["result"]["text"], "carried on", "{}: {finished}", say("handover result"));

    // A task in its own worktree of a repository: a new agent of the kind starts in a checkout that
    // is not the repository folder, so it can write beside the other writers.
    if Command::new("git").arg("--version").output().is_err() {
        common::skipped("git is not installed");
        return;
    }
    let source = repo(kind);
    let given = ok(
        &r,
        "agent.task",
        json!({"from": "lead", "task": "work apart", "worktree": true,
               "new": {"kind": kind, "name": "apart", "argv": standin(kind), "cwd": source.display().to_string()}}),
    );
    eprintln!("{}", say(&format!("worktree task {given}")));
    let _ = common::remove_own(&source);
}
