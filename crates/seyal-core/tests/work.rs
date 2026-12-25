//! Work records, receipts, tasks, verification and inbox through `Runtime::call`.
mod common;

use std::{path::PathBuf, process::Command, sync::Arc};

use serde_json::{Value, json};
use seyal_core::runtime::{ACTIONS, Runtime};

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sywork-it-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn git(dir: &PathBuf, args: &[&str]) {
    let s = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .status()
        .unwrap();
    assert!(s.success(), "git {args:?}");
}
fn repo(name: &str) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q", "--template="]);
    std::fs::write(d.join("f.txt"), "one").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

#[test]
fn every_work_action_is_registered_with_a_scope() {
    for m in [
        "work.create",
        "receipt.start",
        "artifact.register",
        "attachment.put",
        "task.claim",
        "task.next",
        "verify.configure",
        "inbox.snooze",
    ] {
        assert!(ACTIONS.iter().any(|a| a.name == m), "{m}");
    }
    let verify = ACTIONS
        .iter()
        .find(|a| a.name == "verify.configure")
        .unwrap();
    assert_eq!(
        verify.scope, "approve",
        "agents must not set the verification command"
    );
}

#[test]
fn work_record_cli_flow_and_search() {
    let r = rt();
    let w = ok(
        &r,
        "work.create",
        json!({"objective":"Fix the flaky build","owner":"alice"}),
    );
    let id = w["id"].as_str().unwrap();
    ok(
        &r,
        "work.link",
        json!({"id":id,"kind":"session","ref":"s1"}),
    );
    ok(
        &r,
        "work.link",
        json!({"id":id,"kind":"worktree","ref":"/w/x"}),
    );
    assert_eq!(
        ok(&r, "work.get", json!({"id":id}))["links"]["sessions"],
        json!(["s1"])
    );
    assert_eq!(
        ok(&r, "work.search", json!({"q":"FLAKY"}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    ok(&r, "work.close", json!({"id":id,"outcome":"fixed"}));
    assert_eq!(
        ok(&r, "work.list", json!({"status":"open"}))
            .as_array()
            .unwrap()
            .len(),
        0
    );
    ok(&r, "work.archive", json!({"id":id}));
    assert_eq!(
        code(&r, "work.link", json!({"id":id,"kind":"agent","ref":"a"})),
        "conflict"
    );
    assert_eq!(code(&r, "work.get", json!({"id":"w99"})), "not_found");
}

#[test]
fn receipts_redact_and_flag_uncertain_outcomes() {
    let r = rt();
    let rc = ok(
        &r,
        "receipt.start",
        json!({"actor":"agent-1","target":"deploy","inputs":{"env":"prod","api_token":"sekrit","argv":["x","--password","hunter2"]}}),
    );
    let s = rc.to_string();
    assert!(!s.contains("sekrit") && !s.contains("hunter2"), "{s}");
    assert_eq!(rc["inputs"]["env"], "prod");
    let id = rc["id"].as_str().unwrap();
    let f = ok(
        &r,
        "receipt.finish",
        json!({"id":id,"outcome":"transport_error"}),
    );
    assert_eq!(f["uncertain"], true);
    assert_eq!(f["retry_safe"], false);
    assert_eq!(
        code(&r, "receipt.finish", json!({"id":id,"outcome":"succeeded"})),
        "conflict"
    );
    let v = ok(
        &r,
        "receipt.resolve",
        json!({"id":id,"outcome":"verified","evidence":"job j1"}),
    );
    assert_eq!(v["outcome"], "verified");
    assert_eq!(v["retry_safe"], true);
}

#[test]
fn receipts_survive_restart_and_open_ones_become_unknown() {
    let dir = tmp("restart");
    let state = dir.join("layout.json");
    let r = Runtime::with_state(Some(state.clone()));
    let w = ok(&r, "work.create", json!({"objective":"o","owner":"me"}));
    let rc = ok(
        &r,
        "receipt.start",
        json!({"actor":"a","target":"t","work":w["id"]}),
    );
    let t = ok(&r, "task.create", json!({"title":"keep me"}));
    drop(r);
    let r2 = Runtime::with_state(Some(state));
    assert_eq!(ok(&r2, "work.get", json!({"id":w["id"]}))["objective"], "o");
    assert_eq!(
        ok(&r2, "receipt.get", json!({"id":rc["id"]}))["outcome"],
        "unknown"
    );
    assert_eq!(
        ok(&r2, "task.get", json!({"id":t["id"]}))["title"],
        "keep me"
    );
    // Ids continue instead of colliding.
    assert_eq!(ok(&r2, "task.create", json!({"title":"b"}))["id"], "t2");
}

#[test]
fn artifacts_record_real_hashes() {
    let d = tmp("art");
    let f = d.join("out.json");
    std::fs::write(&f, b"hello").unwrap();
    let r = rt();
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    let a = ok(&r, "artifact.register", json!({"path":f}));
    assert_eq!(
        a["sha256"],
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_eq!(a["size"], 5);
    assert_eq!(a["media_type"], "application/json");
    assert_eq!(a["local"], true);
    let remote = ok(&r, "artifact.register", json!({"path":f,"host":"box2"}));
    assert_eq!(remote["local"], false);
    assert_eq!(
        code(&r, "artifact.register", json!({"path":d})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "artifact.register", json!({"path":d.join("nope")})),
        "not_found"
    );
    assert_eq!(
        ok(&r, "artifact.list", json!({})).as_array().unwrap().len(),
        2
    );
}

#[test]
fn attachments_store_by_hash_with_quota_and_gc() {
    let r = rt();
    let t = ok(&r, "task.create", json!({"title":"with files"}));
    let id = t["id"].as_str().unwrap();
    let a = ok(
        &r,
        "attachment.put",
        json!({"name":"n.txt","media_type":"text/plain","data":"aGVsbG8=","task":id}),
    );
    assert_eq!(
        a["sha256"],
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    let g = ok(
        &r,
        "attachment.get",
        json!({"sha256":a["sha256"],"download":true}),
    );
    assert_eq!(g["preview"], "hello");
    assert_eq!(g["data"], "aGVsbG8=");
    let bin = ok(
        &r,
        "attachment.put",
        json!({"name":"b","media_type":"application/octet-stream","data":"AAEC"}),
    );
    assert!(
        ok(&r, "attachment.get", json!({"sha256":bin["sha256"]}))
            .get("preview")
            .is_none()
    );
    assert_eq!(
        code(
            &r,
            "attachment.put",
            json!({"name":"x","media_type":"x/y","data":"!!"})
        ),
        "invalid_params"
    );
    let huge = "A".repeat(12 * 1024 * 1024);
    assert_eq!(
        code(
            &r,
            "attachment.put",
            json!({"name":"x","media_type":"x/y","data":huge})
        ),
        "quota"
    );
    assert_eq!(
        code(&r, "attachment.get", json!({"sha256":"../../etc/passwd"})),
        "not_found"
    );
    assert_eq!(
        ok(&r, "attachment.gc", json!({}))["removed"],
        1,
        "only the unreferenced blob"
    );
    assert_eq!(
        ok(&r, "attachment.list", json!({}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn claim_arbitration_through_actions() {
    let r = rt();
    let id = ok(&r, "task.create", json!({"title":"t"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = ok(&r, "task.claim", json!({"id":id,"holder":"a"}));
    assert_eq!(c["repeated"], false);
    assert_eq!(
        ok(&r, "task.claim", json!({"id":id,"holder":"a"}))["repeated"],
        true
    );
    assert_eq!(
        code(&r, "task.claim", json!({"id":id,"holder":"b"})),
        "conflict"
    );
    assert_eq!(
        code(&r, "task.release", json!({"id":id,"holder":"b"})),
        "denied"
    );
    assert_eq!(
        code(
            &r,
            "task.stage",
            json!({"id":id,"stage":"doing","actor":"b"})
        ),
        "denied"
    );
    // Concurrent claims: exactly one winner.
    let id2 = ok(&r, "task.create", json!({"title":"race"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let wins: usize = (0..12)
        .map(|i| {
            let (r, id2) = (r.clone(), id2.clone());
            std::thread::spawn(move || {
                r.call("task.claim", json!({"id":id2,"holder":format!("h{i}")}))
                    .is_ok()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap() as usize)
        .sum();
    assert_eq!(wins, 1);
    // Expiry: a short claim goes stale and another holder takes over, with evidence.
    let id3 = ok(&r, "task.create", json!({"title":"stale"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(&r, "task.claim", json!({"id":id3,"holder":"a","ttl_ms":20}));
    std::thread::sleep(std::time::Duration::from_millis(60));
    let c = ok(&r, "task.claim", json!({"id":id3,"holder":"b"}));
    assert_eq!(c["released_stale"], "a");
    let t = ok(&r, "task.get", json!({"id":id3}));
    assert!(t["journal"].to_string().contains("stale claim of a"));
    ok(&r, "task.claim", json!({"id":id3,"holder":"b","ttl_ms":10}));
    std::thread::sleep(std::time::Duration::from_millis(40));
    let reaped = ok(&r, "task.reap", json!({}));
    assert_eq!(reaped[0]["holder"], "b");
}

#[test]
fn blocking_next_and_events_in_order() {
    let r = rt();
    let before = r.last_seq();
    let a = ok(&r, "task.create", json!({"title":"first"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = ok(&r, "task.create", json!({"title":"second"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(ok(&r, "task.next", json!({}))["task"]["id"], a.as_str());
    ok(
        &r,
        "task.block",
        json!({"id":a,"reason":"need creds","actor":"x"}),
    );
    assert_eq!(ok(&r, "task.next", json!({}))["task"]["id"], b.as_str());
    assert_eq!(
        code(&r, "task.claim", json!({"id":a,"holder":"h"})),
        "blocked"
    );
    ok(&r, "task.unblock", json!({"id":a,"actor":"x"}));
    ok(&r, "task.claim", json!({"id":a,"holder":"h"}));
    ok(&r, "task.stage", json!({"id":a,"stage":"plan","actor":"h"}));
    assert_eq!(
        ok(&r, "task.get", json!({"id":a}))["stage"],
        "plan",
        "next never started it"
    );
    let ev = r.events_after(before, std::time::Duration::from_millis(0));
    let kinds: Vec<&str> = ev
        .iter()
        .filter(|e| e.data["task"] == a.as_str())
        .map(|e| e.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "task.created",
            "task.blocked",
            "task.unblocked",
            "task.claimed",
            "task.stage"
        ]
    );
    let revs: Vec<u64> = ev
        .iter()
        .filter(|e| e.data["task"] == a.as_str())
        .map(|e| e.data["rev"].as_u64().unwrap())
        .collect();
    assert!(revs.windows(2).all(|w| w[0] < w[1]), "{revs:?}");
}

#[test]
fn verification_runs_independently_and_gates_review() {
    let d = repo("verify");
    let r = rt();
    let dir = d.to_str().unwrap();
    let id = ok(&r, "task.create", json!({"title":"v","worktree":dir}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(code(&r, "task.verify", json!({"id":id})), "not_configured");
    // The command is fixed by the human-scope action; task.verify takes no command.
    ok(
        &r,
        "verify.configure",
        json!({"argv":["sh","-c","test \"$(cat f.txt)\" = one"],"timeout_ms":10000}),
    );
    ok(&r, "task.claim", json!({"id":id,"holder":"a"}));
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"doing","actor":"a"}),
    );
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"verify","actor":"a"}),
    );
    assert_eq!(
        code(
            &r,
            "task.stage",
            json!({"id":id,"stage":"review","actor":"a"})
        ),
        "verification",
        "not verified yet"
    );
    let t = ok(&r, "task.verify", json!({"id":id}));
    assert_eq!(t["verification"]["passed"], true);
    assert_eq!(t["verification"]["exit"], 0);
    assert_eq!(t["verification"]["revision"].as_str().unwrap().len(), 40);
    // Changing the tree after verification makes it stale.
    std::fs::write(d.join("f.txt"), "two").unwrap();
    assert_eq!(
        code(
            &r,
            "task.stage",
            json!({"id":id,"stage":"review","actor":"a"})
        ),
        "verification"
    );
    // Failing verification returns the task for correction.
    let t = ok(&r, "task.verify", json!({"id":id}));
    assert_eq!(t["verification"]["passed"], false);
    assert_eq!(t["stage"], "doing");
    std::fs::write(d.join("f.txt"), "one").unwrap();
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"verify","actor":"a"}),
    );
    ok(&r, "task.verify", json!({"id":id}));
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"review","actor":"a"}),
    );
    assert_eq!(
        code(&r, "task.finish", json!({"id":id,"holder":"b"})),
        "denied"
    );
    assert_eq!(
        ok(&r, "task.finish", json!({"id":id,"holder":"a"}))["stage"],
        "done"
    );
}

#[test]
fn verification_timeout_is_a_failure_with_captured_output() {
    let d = repo("verify-timeout");
    let r = rt();
    let id = ok(
        &r,
        "task.create",
        json!({"title":"slow","worktree":d.to_str().unwrap()}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &r,
        "verify.configure",
        json!({"argv":["sh","-c","echo started; sleep 30"],"timeout_ms":300}),
    );
    ok(&r, "task.claim", json!({"id":id,"holder":"a"}));
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"doing","actor":"a"}),
    );
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"verify","actor":"a"}),
    );
    let t = ok(&r, "task.verify", json!({"id":id}));
    assert_eq!(t["verification"]["timed_out"], true);
    assert_eq!(t["verification"]["passed"], false);
    assert!(
        t["verification"]["output_tail"]
            .as_str()
            .unwrap()
            .contains("started")
    );
    assert_eq!(t["stage"], "doing");
    assert_eq!(t["verifying"], false);
}

#[test]
fn inbox_groups_and_protects_blocked_and_approvals() {
    let r = rt();
    let t = ok(&r, "task.create", json!({"title":"stuck"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &r,
        "task.block",
        json!({"id":t,"reason":"waiting","actor":"x"}),
    );
    let rq = ok(
        &r,
        "request.create",
        json!({"kind":"approve","title":"run rm?"}),
    );
    let rc = ok(&r, "receipt.start", json!({"actor":"a","target":"push"}));
    ok(
        &r,
        "receipt.finish",
        json!({"id":rc["id"],"outcome":"unknown"}),
    );
    let rc2 = ok(&r, "receipt.start", json!({"actor":"a","target":"build"}));
    ok(
        &r,
        "receipt.finish",
        json!({"id":rc2["id"],"outcome":"failed","exit":2}),
    );
    let inbox = ok(&r, "inbox.list", json!({}));
    assert_eq!(inbox["counts"]["blocked"], 2);
    assert_eq!(inbox["counts"]["failed"], 1);
    assert_eq!(inbox["counts"]["unknown"], 1);
    let items = inbox["items"].as_array().unwrap();
    assert!(items[0]["group"] == "blocked", "attention first");
    let key = |kind: &str| {
        items.iter().find(|i| i["kind"] == kind).unwrap()["key"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        code(&r, "inbox.dismiss", json!({"key":key("approval")})),
        "denied"
    );
    assert_eq!(
        code(
            &r,
            "inbox.snooze",
            json!({"key":key("task"),"snooze_ms":60000})
        ),
        "denied"
    );
    assert_eq!(
        code(&r, "inbox.dismiss", json!({"key":"nope"})),
        "not_found"
    );
    let unknown = items.iter().find(|i| i["group"] == "unknown").unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    ok(&r, "inbox.snooze", json!({"key":unknown,"snooze_ms":60000}));
    assert_eq!(ok(&r, "inbox.list", json!({}))["counts"]["unknown"], 0);
    assert_eq!(
        ok(&r, "inbox.list", json!({"include_hidden":true}))["counts"]["unknown"],
        1
    );
    ok(&r, "inbox.restore", json!({"key":unknown}));
    assert_eq!(ok(&r, "inbox.list", json!({}))["counts"]["unknown"], 1);
    // Answering the approval removes it from the inbox; it was never hideable.
    ok(&r, "request.answer", json!({"id":rq["id"],"approve":true}));
    assert_eq!(
        ok(&r, "inbox.list", json!({"group":"blocked"}))["counts"]["blocked"],
        1
    );
    assert_eq!(
        code(&r, "inbox.list", json!({"group":"bogus"})),
        "invalid_params"
    );
}

#[test]
fn the_mcp_profile_still_verifies_with_the_command_a_person_configured() {
    // EXT-01: no profile reaches job.start, but task.verify runs the stored command, not one the
    // caller chose, so the shared profile keeps verifying its tasks.
    use seyal_core::access::{self, Caller, Trust};
    let d = repo("verify-profile");
    let r = rt();
    let dir = d.to_str().unwrap();
    ok(&r, "files.roots", json!({"set": [dir]}));
    let id = ok(&r, "task.create", json!({"title":"v","worktree":dir}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &r,
        "verify.configure",
        json!({"argv":["sh","-c","test \"$(cat f.txt)\" = one"],"timeout_ms":10000}),
    );
    ok(&r, "task.claim", json!({"id":id,"holder":"a"}));
    for stage in ["doing", "verify"] {
        ok(&r, "task.stage", json!({"id":id,"stage":stage,"actor":"a"}));
    }
    let mut c = Caller {
        trust: Trust::Managed,
        scopes: ["read", "input", "task", "control", "approve", "admin"]
            .map(String::from)
            .to_vec(),
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    };
    seyal_core::profiles::find("mcp").unwrap().narrow(&mut c);
    assert!(!c.actions.as_ref().unwrap().iter().any(|a| a == "job.start"));
    let t = access::with_caller(Some(c), || r.call("task.verify", json!({"id":id}))).unwrap();
    assert_eq!(t["verification"]["passed"], true, "{t}");
}
