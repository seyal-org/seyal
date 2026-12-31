//! The generic orchestration actions work for every bundled agent kind. The kinds come from the
//! bundled profiles (never a list here), each runs as a scripted stand-in process under the real
//! runtime, and the journey is the same for all: start in a tab and in a split, wait, hand over
//! and report a result, read a task's reply, mail, a task in its own worktree, and read or write
//! access. A stand-in proves the runtime's rules for the kind's profile; it says nothing about the
//! real program. Where a profile makes an action impossible the exact typed refusal is asserted.
#[path = "common/approval_replay.rs"]
mod approval_replay;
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

/// The same synthetic conversation for each kind. The mark is chosen by the active profile
/// so a ready report can be corroborated by an empty input line.
const SCRIPT: &str = "printf 'TOK=%s\\n' \"$SEYAL_AGENT_TOKEN\"; echo standin-ready; printf '%s ' \"$1\"; while IFS= read -r line; do echo \"got: $line\"; printf '%s ' \"$1\"; done";

fn standin(kind: &str) -> Value {
    let input = profile::bundled().input_for(kind);
    let mark = input
        .marks
        .first()
        .expect("the profile inherits a prompt mark");
    json!(["/bin/sh", "-c", SCRIPT, "standin", mark])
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
    let worker_token = token_of(&r, "worker");
    assert_eq!(worker["kind"], kind, "{}", say("the record names the kind"));
    let worker_pane = worker["pane"].as_str().unwrap().to_owned();
    let alone = ok(&r, "agent.get", json!({"agent": "worker"}));
    assert_eq!(
        alone["tab"]["panes"],
        1,
        "{}",
        say("a tab placement is a tab of its own")
    );
    assert_eq!(alone["tab"]["name"], "worker");

    // A split goes beside its anchor, in the same tab.
    start(
        &r,
        kind,
        "sibling",
        json!({"placement": "split", "anchor": worker_pane}),
    );
    ready(&r, "sibling");
    let beside = ok(&r, "agent.get", json!({"agent": "sibling"}));
    assert_eq!(
        beside["tab"]["id"],
        alone["tab"]["id"],
        "{}",
        say("a split joins the anchor's tab")
    );
    assert_eq!(beside["tab"]["panes"], 2);
    assert_eq!(beside["pane_parent"], worker_pane);

    // Missing screen evidence cannot settle a wait for a kind that has no idle rule.
    if !profile::bundled()
        .rules_for(kind)
        .any(|(_, rule)| rule.state == "idle")
    {
        let unknown = ok(
            &r,
            "agent.wait",
            json!({"agents":["worker"],"timeout_ms":150}),
        );
        assert_eq!(unknown["satisfied"], false, "{kind}: {unknown}");
        assert_eq!(
            unknown["agents"][0]["state"], "unknown",
            "{kind}: {unknown}"
        );
    }
    // Give this stand-in a local composer rule. Real screen readiness and approvals are
    // exercised separately with the bundled rules against the recorded CLI screens.
    let bundled = profile::bundled();
    let mut entry = serde_json::to_value(&bundled.kinds[kind]).unwrap();
    let marks = bundled.input_for(kind).marks;
    // The raw shell stand-in has a visible line prompt instead of a painted box.
    if let Some(input) = entry["input"].as_object_mut() {
        input.remove("rendered_cursor");
        input.remove("boxed_activity");
    }
    entry["rules"].as_array_mut().unwrap().push(json!({
        "id":"fixture-composer","state":"idle","last_line":marks
    }));
    let local = json!({"version":1,"kinds":{(kind):entry}});
    ok(&r, "agent.manifest_load", json!({"json":local.to_string()}));
    let waited = ok(
        &r,
        "agent.wait",
        json!({"agents": ["worker", "sibling"], "mode": "all", "timeout_ms": 20000}),
    );
    assert_eq!(waited["satisfied"], true, "{}: {waited}", say("wait"));
    assert_eq!(waited["timed_out"], false, "{kind}: {waited}");
    let waiting = waited["agents"].as_array().unwrap();
    assert_eq!(waiting.len(), 2, "{kind}: {waited}");
    for (row, expected) in waiting.iter().zip(["worker", "sibling"]) {
        assert_eq!(row["agent"], expected, "{kind}: {waited}");
        assert_eq!(row["state"], "idle", "{kind}: {waited}");
        assert_eq!(row["source"], "observed", "{kind}: {row}");
    }

    // Mail: send as the lead (its token proves it), read, acknowledge.
    ok(
        &r,
        "agent.mail_grant",
        json!({"agent": "worker", "from": "lead"}),
    );
    let sent = ok(
        &r,
        "agent.mail_send",
        json!({"from": "lead", "token": lead_token, "to": "worker", "subject": "hello", "body": "mail for the worker"}),
    );
    assert!(sent["id"].is_u64(), "{sent}");
    assert_eq!(sent["to"], "worker");
    assert_eq!(sent["from"], "lead");
    assert_eq!(sent["verified_sender"], true);
    let mail = ok(
        &r,
        "agent.mail_read",
        json!({"agent": "worker", "unread_only": true}),
    );
    let messages = mail["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("{}: {mail}", say("mail")));
    assert_eq!(messages.len(), 1, "{}: {mail}", say("one unread"));
    assert_eq!(messages[0]["body"], "mail for the worker");
    assert_eq!(messages[0]["from"], "lead");
    assert_eq!(messages[0]["subject"], "hello");
    assert_eq!(messages[0]["id"], sent["id"]);
    assert_eq!(messages[0]["thread"], sent["thread"]);
    let ack = ok(
        &r,
        "agent.mail_ack",
        json!({"agent": "worker", "ids": [sent["id"]]}),
    );
    assert_eq!(ack["marked"], 1, "{ack}");
    let after = ok(
        &r,
        "agent.mail_read",
        json!({"agent": "worker", "unread_only": true}),
    );
    assert_eq!(
        after["messages"],
        json!([]),
        "{}",
        say("acknowledged mail is read")
    );

    // Access: the first writer has the folder; a second one is refused by name unless the task reads,
    // shares or takes its own worktree.
    let first = ok(
        &r,
        "agent.task",
        json!({"from": "lead", "to": "worker", "task": "change things"}),
    );
    let denied = r
        .call(
            "agent.task",
            json!({"from": "lead", "to": "sibling", "task": "change things too"}),
        )
        .unwrap_err();
    assert_eq!(
        denied.code,
        "shared_writer",
        "{}: {}",
        say("second writer"),
        denied.message
    );
    assert!(denied.message.contains("worktree:true"));
    let reader = ok(
        &r,
        "agent.task",
        json!({"from": "lead", "to": "sibling", "task": "read only", "access": "read"}),
    );
    assert_ne!(reader["task"], first["task"]);

    // A delegation's result comes back as labelled data, and agent.reply reads exactly that task's.
    let task = first["task"].as_str().unwrap().to_owned();
    ok(
        &r,
        "agent.result",
        json!({"task": task, "result": "done by the worker", "token": worker_token}),
    );
    let awaited = ok(
        &r,
        "agent.await",
        json!({"tasks": [task], "timeout_ms": 20000}),
    );
    assert_eq!(
        awaited["done"][0]["status"],
        "done",
        "{}: {awaited}",
        say("await")
    );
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
    let third_token = token_of(&r, "third");
    let handed = ok(
        &r,
        "agent.handover",
        json!({"from": "lead", "to": "third", "task": "carry on", "access": "read"}),
    );
    let handed = handed["task"].as_str().unwrap().to_owned();
    until(&say("handover delivered"), || {
        (ok(&r, "agent.handovers", json!({"task": handed}))["delivery"] == "delivered")
            .then_some(())
    });
    ok(
        &r,
        "agent.result",
        json!({"task": handed, "result": "carried on", "token": third_token}),
    );
    let finished = ok(
        &r,
        "agent.await",
        json!({"tasks": [handed], "timeout_ms": 20000}),
    );
    assert_eq!(
        finished["done"][0]["result"]["text"],
        "carried on",
        "{}: {finished}",
        say("handover result")
    );

    // A task in its own worktree of a repository: a new agent of the kind starts in a checkout that
    // is not the repository folder, so it can write beside the other writers.
    if Command::new("git").arg("--version").output().is_err() {
        common::skipped("git is not installed");
        return;
    }
    let disposable = repo(kind);
    let source = disposable.canonicalize().unwrap();
    for name in ["writer", "other-writer"] {
        start(&r, kind, name, json!({"cwd":source,"placement":"tab"}));
        ready(&r, name);
    }
    let writer = ok(
        &r,
        "agent.task",
        json!({"from":"lead","to":"writer","task":"work in the source"}),
    );
    assert_eq!(writer["to"], "writer", "{writer}");
    let given = ok(
        &r,
        "agent.task",
        json!({"from": "lead", "task": "work apart", "worktree": true,
               "new": {"kind": kind, "name": "apart", "argv": standin(kind), "cwd": source.display().to_string()}}),
    );
    assert_eq!(given["created"], true, "{kind}: {given}");
    assert_eq!(given["to"], "apart", "{kind}: {given}");
    ready(&r, "apart");
    let apart = ok(&r, "agent.get", json!({"agent":"apart"}));
    assert_eq!(apart["kind"], kind);
    assert_eq!(apart["pane"], given["placement"]["pane"]);
    let path = Path::new(apart["home"]["path"].as_str().unwrap());
    assert_ne!(path, source, "{kind}: {apart}");
    let listing = Command::new("git")
        .current_dir(&source)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    assert!(listing.status.success(), "{listing:?}");
    let output = String::from_utf8(listing.stdout).unwrap();
    let paths: Vec<_> = output
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(Path::new)
        .collect();
    assert_eq!(paths, [source.as_path(), path], "{kind}: {output}");
    assert_eq!(
        std::fs::read_to_string(path.join("a.txt")).unwrap(),
        "one\n"
    );
    let denied = r
        .call(
            "agent.task",
            json!({"from":"lead","to":"other-writer","task":"compete in the source"}),
        )
        .unwrap_err();
    assert_eq!(denied.code, "shared_writer", "{kind}: {denied}");
    for agent in [
        "apart",
        "other-writer",
        "writer",
        "third",
        "sibling",
        "worker",
        "lead",
    ] {
        ok(&r, "agent.close", json!({"agent":agent}));
    }
    common::remove_own(&disposable).unwrap();
}

#[path = "agent_every_kind/approval.rs"]
mod approval;
use common::recorded_cells;
