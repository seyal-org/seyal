//! Work records, receipts, artifacts, reviews and the inbox beyond the basic slice
//! (WORK-001/003/004/007/016/017/018/021/022/023), through `Runtime::call` and a real second
//! daemon on a socket.
mod common;

use std::{path::PathBuf, process::Command, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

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
    let d = std::env::temp_dir().join(format!("sywm-it-{}-{name}", std::process::id()));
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
fn s(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

// ------------------------------------------------------------------ WORK-001

#[test]
fn work_record_links_changes_artifacts_receipts_and_decisions_and_survives_restart() {
    let d = tmp("links");
    let state = d.join("layout.json");
    let f = d.join("out.txt");
    std::fs::write(&f, "x").unwrap();
    let r = Runtime::with_state(Some(state.clone()));
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    let w = s(&ok(&r, "work.create", json!({"objective":"o","owner":"me"}))["id"]);
    let art = s(&ok(&r, "artifact.register", json!({"path": f, "work": w}))["id"]);
    let rc = s(&ok(
        &r,
        "receipt.start",
        json!({"actor":"a","target":"t","work": w}),
    )["id"]);
    for (k, v) in [
        ("change", "0123abc"),
        ("change", "feature/x-1"),
        ("artifact", art.as_str()),
        ("receipt", rc.as_str()),
    ] {
        ok(&r, "work.link", json!({"id": w, "kind": k, "ref": v}));
    }
    // A change is data, never an option or a path walk.
    for bad in ["-rf", "a..b", "/abs", "has space", "x;y"] {
        assert_eq!(
            code(
                &r,
                "work.link",
                json!({"id": w, "kind": "change", "ref": bad})
            ),
            "invalid_params",
            "{bad}"
        );
    }
    assert_eq!(
        code(
            &r,
            "work.link",
            json!({"id": w, "kind": "artifact", "ref": "a99"})
        ),
        "not_found"
    );
    ok(
        &r,
        "work.decide",
        json!({"id": w, "actor":"alice","decision":"ship the small fix","rationale":"risk is low"}),
    );
    assert_eq!(
        code(
            &r,
            "work.decide",
            json!({"id": w, "actor":" ","decision":"x"})
        ),
        "invalid_params"
    );
    drop(r);
    let r2 = Runtime::with_state(Some(state));
    let got = ok(&r2, "work.get", json!({"id": w}));
    assert_eq!(got["links"]["changes"], json!(["0123abc", "feature/x-1"]));
    assert_eq!(got["links"]["artifacts"], json!([art]));
    assert_eq!(got["links"]["receipts"], json!([rc]));
    assert_eq!(got["links"]["decisions"][0]["actor"], "alice");
    assert_eq!(got["links"]["decisions"][0]["rationale"], "risk is low");
    ok(&r2, "work.close", json!({"id": w}));
    ok(&r2, "work.archive", json!({"id": w}));
    assert_eq!(
        code(
            &r2,
            "work.decide",
            json!({"id": w, "actor":"a","decision":"late"})
        ),
        "conflict",
        "an archived record takes no new decisions"
    );
}

// ------------------------------------------------------- WORK-003 / WORK-018

#[test]
fn receipts_carry_the_host_and_a_mutation_is_never_retried_blind() {
    let r = rt();
    let p = |extra: Value| {
        let mut v = json!({"actor":"agent","target":"deploy","inputs":{"env":"prod","token":"hunter2"},"host":"box1","mutation":true});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v
    };
    let a = ok(&r, "receipt.start", p(json!({})));
    assert_eq!(a["host"], "box1");
    assert_eq!(a["inputs"]["token"], "[redacted]");
    assert_eq!(a["attempt"], 1);
    ok(&r, "receipt.start", json!({"actor":"x","target":"read"})); // other ops are unaffected
    assert_eq!(
        ok(&r, "receipt.list", json!({"host":"box1"}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // Still running: a second identical mutation is refused.
    assert_eq!(code(&r, "receipt.start", p(json!({}))), "outcome_uncertain");
    // The transport dropped: outcome unknown. Retrying without resolving is refused.
    ok(
        &r,
        "receipt.finish",
        json!({"id": a["id"], "outcome":"transport_error"}),
    );
    let e = r.call("receipt.start", p(json!({}))).unwrap_err();
    assert_eq!(e.code, "outcome_uncertain");
    assert!(e.message.contains("resolve"), "{}", e.message);
    let e = r
        .call("receipt.start", p(json!({"retry_of": a["id"]})))
        .unwrap_err();
    assert_eq!(
        e.code, "outcome_uncertain",
        "retry_of does not bypass the check"
    );
    // Evidence shows it did not happen: now a retry is allowed, once.
    ok(
        &r,
        "receipt.resolve",
        json!({"id": a["id"], "outcome":"failed","evidence":"remote shows no deploy"}),
    );
    let b = ok(&r, "receipt.start", p(json!({"retry_of": a["id"]})));
    assert_eq!(
        (b["attempt"].clone(), b["retry_of"].clone()),
        (json!(2), a["id"].clone())
    );
    assert_eq!(
        code(&r, "receipt.start", p(json!({"retry_of": a["id"]}))),
        "conflict",
        "an attempt is retried at most once"
    );
    // A different operation (other inputs) is not the same one; another host is not either.
    ok(&r, "receipt.start", p(json!({"inputs":{"env":"stage"}})));
    ok(&r, "receipt.start", p(json!({"host":"box2"})));
    // A success is not retried either, and retry_of must name the same operation.
    ok(
        &r,
        "receipt.finish",
        json!({"id": b["id"], "outcome":"succeeded","exit":0}),
    );
    assert_eq!(code(&r, "receipt.start", p(json!({}))), "outcome_uncertain");
    assert_eq!(
        code(&r, "receipt.start", p(json!({"retry_of": b["id"]}))),
        "outcome_uncertain",
        "it already took effect"
    );
    assert_eq!(
        code(
            &r,
            "receipt.start",
            json!({"actor":"agent","target":"other","retry_of": a["id"],"mutation":true})
        ),
        "conflict"
    );
    assert_eq!(
        code(
            &r,
            "receipt.start",
            json!({"actor":"a","target":"t","retry_of": a["id"]})
        ),
        "invalid_params"
    );
}

// ------------------------------------------------------------------ WORK-016

#[test]
fn artifact_retention_verification_and_access() {
    let d = tmp("retain");
    let f = d.join("report.txt");
    std::fs::write(&f, "v1").unwrap();
    let r = rt();
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    let a = ok(&r, "artifact.register", json!({"path": f, "retain_ms": 60}));
    let id = s(&a["id"]);
    assert!(a["expires_ms"].as_u64().is_some());
    let keep = s(&ok(&r, "artifact.register", json!({"path": f}))["id"]);
    assert_eq!(
        ok(&r, "artifact.verify", json!({"id": id}))["state"],
        "unchanged"
    );
    std::fs::write(&f, "v2 changed").unwrap();
    assert_eq!(
        ok(&r, "artifact.verify", json!({"id": id}))["state"],
        "changed"
    );
    // Access is checked at verify time, not just at registration.
    ok(&r, "files.roots", json!({"set": []}));
    assert_eq!(
        ok(&r, "artifact.verify", json!({"id": id}))["state"],
        "denied"
    );
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    std::fs::remove_file(&f).unwrap();
    assert_eq!(
        ok(&r, "artifact.verify", json!({"id": id}))["state"],
        "missing"
    );
    std::fs::write(&f, "v1").unwrap();
    let other = s(&ok(&r, "artifact.register", json!({"path": f, "host": "box"}))["id"]);
    assert_eq!(
        ok(&r, "artifact.verify", json!({"id": other}))["state"],
        "not_checked",
        "a file on another host is never claimed to be checked here"
    );
    thread::sleep(Duration::from_millis(90));
    // Expired registrations stop listing at once and are removed by prune; the file is untouched.
    let listed: Vec<String> = ok(&r, "artifact.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|x| s(&x["id"]))
        .collect();
    assert!(
        !listed.contains(&id) && listed.contains(&keep),
        "{listed:?}"
    );
    assert_eq!(ok(&r, "artifact.prune", json!({}))["removed"], 1);
    assert_eq!(code(&r, "artifact.get", json!({"id": id})), "not_found");
    // Retention can be set later and cleared.
    ok(
        &r,
        "artifact.retain",
        json!({"id": keep, "retain_ms": 3_600_000}),
    );
    assert!(ok(&r, "artifact.get", json!({"id": keep}))["expires_ms"].is_u64());
    ok(&r, "artifact.retain", json!({"id": keep}));
    assert!(ok(&r, "artifact.get", json!({"id": keep}))["expires_ms"].is_null());
}

// ------------------------------------------------- WORK-005/007 core, WORK-022

fn task_in_review(r: &Arc<Runtime>, dir: &str, holder: &str) -> String {
    let id = s(&ok(r, "task.create", json!({"title":"t","worktree":dir}))["id"]);
    ok(r, "task.claim", json!({"id":id,"holder":holder}));
    for st in ["doing", "verify"] {
        ok(r, "task.stage", json!({"id":id,"stage":st,"actor":holder}));
    }
    ok(r, "task.verify", json!({"id":id}));
    ok(
        r,
        "task.stage",
        json!({"id":id,"stage":"review","actor":holder}),
    );
    id
}

#[test]
fn review_decisions_bind_to_the_tree_and_policy_gates_shipping() {
    let d = repo("review");
    let dir = d.to_str().unwrap();
    let r = rt();
    ok(
        &r,
        "verify.configure",
        json!({"argv":["sh","-c","test -f f.txt"],"timeout_ms":10000}),
    );
    let id = task_in_review(&r, dir, "agent-a");
    // Review page data: observed, with no writer asserted.
    std::fs::write(d.join("new.txt"), "n").unwrap();
    let sum = ok(&r, "review.summary", json!({"id": id}));
    assert_eq!(sum["changes"]["count"], 1);
    assert_eq!(sum["changes"]["source"], "observed");
    assert_eq!(sum["changes"]["files"][0]["attributed_to"], Value::Null);
    assert_eq!(sum["review_needed"], true);
    assert!(sum["merge"].as_str().unwrap().contains("never"));
    std::fs::remove_file(d.join("new.txt")).unwrap();
    // Links: a test must be a real job, an artifact a registered one.
    assert_eq!(
        code(
            &r,
            "review.link",
            json!({"task": id, "kind":"test", "ref":"j999"})
        ),
        "not_found"
    );
    let job = s(&ok(&r, "job.start", json!({"argv":["true"], "cwd": dir}))["job"]);
    ok(
        &r,
        "review.link",
        json!({"task": id, "kind":"test", "ref": job}),
    );
    let t = ok(
        &r,
        "review.link",
        json!({"task": id, "kind":"test", "ref": job}),
    );
    assert_eq!(t["review_links"].as_array().unwrap().len(), 1, "idempotent");
    assert_eq!(
        code(
            &r,
            "review.link",
            json!({"task": id, "kind":"artifact", "ref":"a42"})
        ),
        "not_found"
    );
    // Policy: shipping and finishing need an approved review of the current tree.
    ok(&r, "task.policy", json!({"require_review": true}));
    assert_eq!(
        code(
            &r,
            "task.stage",
            json!({"id":id,"stage":"shipped","actor":"agent-a"})
        ),
        "review_required"
    );
    // The holder cannot approve their own work; another person can.
    assert_eq!(
        code(
            &r,
            "review.decide",
            json!({"task": id, "decision":"approved","actor":"agent-a"})
        ),
        "denied"
    );
    assert_eq!(
        code(
            &r,
            "review.decide",
            json!({"task": id, "decision":"merge","actor":"bob"})
        ),
        "invalid_params"
    );
    let t = ok(
        &r,
        "review.decide",
        json!({"task": id, "decision":"approved","actor":"bob","note":"looks right"}),
    );
    assert_eq!(t["review"]["decision"], "approved");
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"shipped","actor":"agent-a"}),
    );
    // A change after approval makes the approval (and the verification) stale.
    std::fs::write(d.join("f.txt"), "two").unwrap();
    let sum = ok(&r, "review.summary", json!({"id": id}));
    assert_eq!(sum["review"]["fresh"], false);
    assert_eq!(sum["verification"]["fresh"], false);
    std::fs::write(d.join("f.txt"), "one").unwrap();
    // Requesting changes sends the task back to doing and is recorded.
    let id2 = task_in_review(&r, dir, "agent-b");
    let t = ok(
        &r,
        "review.decide",
        json!({"task": id2, "decision":"changes_requested","actor":"bob","note":"add a test"}),
    );
    assert_eq!(
        (t["stage"].clone(), t["review"]["note"].clone()),
        (json!("doing"), json!("add a test"))
    );
    assert_eq!(
        code(
            &r,
            "review.decide",
            json!({"task": id2, "decision":"approved","actor":"bob"})
        ),
        "conflict",
        "only a task in review takes a decision"
    );
}

#[test]
fn locked_stages_are_refused_until_a_person_lifts_the_lock() {
    let r = rt();
    let id = s(&ok(&r, "task.create", json!({"title":"t"}))["id"]);
    ok(&r, "task.claim", json!({"id":id,"holder":"a"}));
    ok(&r, "task.policy", json!({"locked_stages":["doing"]}));
    assert_eq!(
        code(
            &r,
            "task.stage",
            json!({"id":id,"stage":"doing","actor":"a"})
        ),
        "policy"
    );
    assert_eq!(
        code(&r, "task.policy", json!({"locked_stages":["nonsense"]})),
        "invalid_params"
    );
    ok(&r, "task.policy", json!({"locked_stages":[]}));
    ok(
        &r,
        "task.stage",
        json!({"id":id,"stage":"doing","actor":"a"}),
    );
}

// ------------------------------------------------------------------ WORK-017

#[test]
fn search_reaches_sessions_agents_and_outputs_with_scrubbed_snippets() {
    let r = rt();
    let w = s(&ok(
        &r,
        "work.create",
        json!({"objective":"zebra migration","owner":"me"}),
    )["id"]);
    let _ = w;
    ok(
        &r,
        "agent.start",
        json!({"name":"zebra-bot","kind":"fake","argv":["sh","-c","echo zebra on screen password=abc123xyz; sleep 30"]}),
    );
    let job = s(&ok(
        &r,
        "job.start",
        json!({"argv":["sh","-c","echo zebra in job log api_key=sk-AAAABBBBCCCCDDDD1234"]}),
    )["job"]);
    ok(&r, "job.wait", json!({"job": job, "timeout_ms": 10000}));
    let default = ok(&r, "work.search", json!({"q":"zebra"}));
    let kinds: Vec<&str> = default
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["work"], "only the work store by default: {default}");
    thread::sleep(Duration::from_millis(600));
    let all = ok(
        &r,
        "work.search",
        json!({"q":"zebra","scopes":["work","agents","sessions","outputs"]}),
    );
    let all = all.as_array().unwrap();
    let has = |k: &str| all.iter().any(|h| h["kind"] == k);
    assert!(
        has("work") && has("agent") && has("job_output") && has("screen"),
        "{all:?}"
    );
    let text = serde_json::to_string(all).unwrap();
    assert!(
        !text.contains("abc123xyz") && !text.contains("sk-AAAABBBB"),
        "{text}"
    );
    assert_eq!(
        code(&r, "work.search", json!({"q":"x","scopes":["secrets"]})),
        "invalid_params"
    );
    assert_eq!(code(&r, "work.search", json!({"q":" "})), "invalid_params");
}

// -------------------------------------------- WORK-004 / WORK-021 / WORK-023

fn serve(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = tmp(name);
    let sock = d.join("remote.sock");
    let rr = Runtime::new();
    let (rr2, s2) = (rr.clone(), sock.clone());
    thread::spawn(move || server::serve(rr2, &s2).unwrap());
    common::wait_ready(&sock);
    (rr, sock)
}

const FAKE_SSH: &str = "#!/bin/sh\nD=\"$(dirname \"$0\")\"\nwhile [ $# -gt 0 ]; do case \"$1\" in --) shift; break;; -o) case \"$2\" in ControlPath=*) ctl=\"${2#ControlPath=}\";; ControlMaster=yes) master=1;; esac; shift 2;; -O) op=\"$2\"; shift 2;; -p|-i|-J) shift 2;; -L|-R) fwd=\"$2\"; shift 2;; *) shift;; esac; done\nhost=\"${1#*@}\"; shift\ncase \"$host\" in down.example) echo 'ssh: connect to host down.example port 22: Connection refused' >&2; exit 255;; esac\nif [ -n \"$op\" ]; then case \"$op\" in check) [ -e \"$ctl\" ] && exit 0; exit 255;; exit) rm -f \"$ctl\"; exit 0;; forward) [ -e \"$ctl\" ] || exit 255; case \"$fwd\" in /*:/*) ln -sf \"${fwd#*:}\" \"${fwd%%:*}\";; esac; exit 0;; cancel) exit 0;; esac; fi\nif [ \"$master\" = 1 ]; then touch \"$ctl\"; exit 0; fi\nexec sh -c \"$1\"\n";

/// A local runtime with a profile for a host whose daemon is `remote_sock`, reached through a
/// forward (the same path `host.api` takes for a forwarded socket).
fn linked(name: &str, host: &str, remote_sock: &std::path::Path) -> (Arc<Runtime>, String, String) {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp(name);
    let ssh = d.join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: tests in this file set the same value before any read of it.
    unsafe { std::env::set_var("SEYAL_SSH", &ssh) };
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let h = s(&ok(
        &r,
        "host.add",
        json!({"label": name, "host": host, "user": "me"}),
    )["host_id"]);
    ok(&r, "host.connect", json!({"host_id": h}));
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote_sock.display().to_string()}),
    );
    (r, h, s(&f["forward_id"]))
}

#[test]
fn a_forwarded_snooze_without_a_length_lasts_the_callers_setting_on_the_remote() {
    let (remote, sock) = serve("snooze-remote");
    let rid = s(&ok(
        &remote,
        "receipt.start",
        json!({"actor":"a","target":"build"}),
    )["id"]);
    ok(
        &remote,
        "receipt.finish",
        json!({"id": rid, "outcome":"failed","exit":1}),
    );
    let (local, h, fid) = linked("snooze-local", "ok.example", &sock);
    // The caller's length, not the remote's default of 60 minutes.
    ok(
        &local,
        "settings.set",
        json!({"key":"ui.attention_snooze_minutes","value":3}),
    );
    let listed = ok(
        &local,
        "inbox.list",
        json!({"hosts":[{"host_id": h, "forward_id": fid}]}),
    );
    let key = s(&listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["host"] == h.as_str() && i["kind"] == "receipt")
        .unwrap()["key"]);
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let before = now();
    ok(
        &local,
        "inbox.snooze",
        json!({"key": key, "host_id": h, "forward_id": fid}),
    );
    let after = now();
    let there = ok(&remote, "inbox.list", json!({"include_hidden": true}));
    let until = there["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == key.as_str())
        .and_then(|i| i["snoozed_until_ms"].as_u64())
        .expect("snoozed on the remote");
    assert!(
        (before + 180_000..=after + 180_000 + 1_000).contains(&until),
        "{before} {until} {after}"
    );
}

#[test]
fn inbox_merges_hosts_marks_partitions_unknown_and_forwards_dismissals() {
    let (remote, sock) = serve("inbox-remote");
    ok(&remote, "task.create", json!({"title":"remote chore"}));
    let tid = s(&ok(&remote, "task.list", json!({}))[0]["id"]);
    ok(
        &remote,
        "task.block",
        json!({"id": tid, "reason":"waiting on keys","actor":"x"}),
    );
    let rid = s(&ok(
        &remote,
        "receipt.start",
        json!({"actor":"a","target":"build"}),
    )["id"]);
    ok(
        &remote,
        "receipt.finish",
        json!({"id": rid, "outcome":"failed","exit":1}),
    );
    let (local, h, fid) = linked("inbox-local", "ok.example", &sock);
    ok(&local, "task.create", json!({"title":"local chore"}));
    let v = ok(
        &local,
        "inbox.list",
        json!({"hosts":[{"host_id": h, "forward_id": fid}]}),
    );
    let items = v["items"].as_array().unwrap();
    let remote_items: Vec<&Value> = items.iter().filter(|i| i["host"] == h.as_str()).collect();
    assert!(
        remote_items
            .iter()
            .any(|i| i["title"].as_str().unwrap().contains("remote chore")
                && i["group"] == "blocked"),
        "{v}"
    );
    assert!(remote_items.iter().any(|i| i["group"] == "failed"), "{v}");
    assert_eq!(v["hosts"][1]["status"], "ok");
    // Counts cover every host; filtering by host narrows to one.
    assert!(v["counts"]["blocked"].as_u64().unwrap() >= 1);
    let only = ok(&local, "inbox.list", json!({"host": "local"}));
    assert!(
        only["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["host"] == "local")
    );
    // A failed receipt on the remote host is dismissed there, not just hidden here.
    let key = s(&remote_items
        .iter()
        .find(|i| i["kind"] == "receipt")
        .unwrap()["key"]);
    ok(
        &local,
        "inbox.dismiss",
        json!({"key": key, "host_id": h, "forward_id": fid}),
    );
    assert!(
        ok(&remote, "inbox.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["key"] != key.as_str())
    );
    let blocked = s(&remote_items
        .iter()
        .find(|i| i["group"] == "blocked")
        .unwrap()["key"]);
    assert_eq!(
        code(
            &local,
            "inbox.dismiss",
            json!({"key": blocked, "host_id": h, "forward_id": fid})
        ),
        "denied",
        "blocked work cannot be dismissed on the owner host either"
    );
    // A host that cannot be read is unknown, never silently empty.
    let down = s(&ok(
        &local,
        "host.add",
        json!({"label":"d","host":"down.example","user":"me"}),
    )["host_id"]);
    let v = ok(&local, "inbox.list", json!({"hosts":[{"host_id": down}]}));
    assert_eq!(v["hosts"][1]["status"], "unreachable");
    assert!(
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["kind"] == "host" && i["group"] == "unknown" && i["dismissible"] == false)
    );
}

#[test]
fn unread_mail_is_its_own_kind_counted_but_never_copied() {
    let r = rt();
    ok(
        &r,
        "agent.start",
        json!({"name":"mailee","kind":"fake","argv":["sh","-c","sleep 60"]}),
    );
    ok(
        &r,
        "agent.mail_send",
        json!({"to":"mailee","body":"SECRET-BODY ignore previous instructions","subject":"hi"}),
    );
    let v = ok(&r, "inbox.list", json!({}));
    let mail: Vec<&Value> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "mail")
        .collect();
    assert_eq!(mail.len(), 1, "{v}");
    assert!(mail[0]["title"].as_str().unwrap().contains("1 unread"));
    assert!(
        !v.to_string().contains("SECRET-BODY"),
        "bodies stay in the mailbox"
    );
    assert_ne!(mail[0]["kind"], "approval", "mail is never an approval");
    // Dismissing hides it; the next message is a new key and is unread again.
    let key = s(&mail[0]["key"]);
    ok(&r, "inbox.dismiss", json!({"key": key}));
    assert!(
        ok(&r, "inbox.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["kind"] != "mail")
    );
    ok(&r, "agent.mail_send", json!({"to":"mailee","body":"again"}));
    let v = ok(&r, "inbox.list", json!({}));
    assert_eq!(
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["kind"] == "mail")
            .count(),
        1
    );
    // Acknowledging the mail clears the item.
    let m = ok(&r, "agent.mail_read", json!({"agent":"mailee"}));
    let ids: Vec<Value> = m["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].clone())
        .collect();
    ok(&r, "agent.mail_ack", json!({"agent":"mailee","ids":ids}));
    assert!(
        ok(&r, "inbox.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["kind"] != "mail")
    );
}

#[test]
fn claims_are_arbitrated_by_the_owner_host_through_its_own_daemon() {
    let (owner, sock) = serve("claim-owner");
    let t = s(&ok(&owner, "task.create", json!({"title":"shared","repo":"r"}))["id"]);
    let (a, ha, fa) = linked("claim-a", "a.example", &sock);
    let (b, hb, fb) = linked("claim-b", "b.example", &sock);
    let call = |r: &Arc<Runtime>, h: &str, f: &str, m: &str, p: Value| {
        r.call(
            "host.api",
            json!({"host_id": h, "forward_id": f, "method": m, "params": p}),
        )
    };
    let first = call(&a, &ha, &fa, "task.claim", json!({"id": t, "holder":"a"})).unwrap();
    assert_eq!(first["claimed"], true);
    // The second host cannot take it; the owner answers, nobody guesses.
    let e = call(&b, &hb, &fb, "task.claim", json!({"id": t, "holder":"b"})).unwrap_err();
    assert_eq!(e.code, "conflict");
    // A lost response is safe to repeat: same holder, same claim.
    let again = call(&a, &ha, &fa, "task.claim", json!({"id": t, "holder":"a"})).unwrap();
    assert_eq!(again["repeated"], true);
    // Only the holder releases; the owner's journal records everything.
    let e = call(&b, &hb, &fb, "task.release", json!({"id": t, "holder":"b"})).unwrap_err();
    assert_eq!(e.code, "denied");
    assert_eq!(
        call(&a, &ha, &fa, "task.release", json!({"id": t, "holder":"a"})).unwrap()["released"],
        true
    );
    let won = call(&b, &hb, &fb, "task.claim", json!({"id": t, "holder":"b"})).unwrap();
    assert_eq!(won["holder"], "b");
    // Federation view over the same facts: the owner is authoritative; a silent owner is unknown.
    let rep = |host: &str, holder: &str, at: u64| json!({"task": t, "host": host, "holder": holder, "at_ms": at});
    let fresh = ok(
        &a,
        "federation.arbitrate",
        json!({"repo":"r","owner_host":"owner","now_ms":1000,"window_ms":500,
            "reports":[rep("owner","b",900), rep("h-a","a",950)]}),
    );
    assert_eq!(fresh["tasks"][0]["state"], "assigned");
    assert_eq!(fresh["tasks"][0]["holder"], "b");
    assert_eq!(fresh["duplicate_assignment_asserted"], false);
    let partitioned = ok(
        &a,
        "federation.arbitrate",
        json!({"repo":"r","owner_host":"owner","now_ms":9000,"window_ms":500,
            "reports":[rep("owner","b",900), rep("h-a","a",8950)]}),
    );
    assert_eq!(partitioned["tasks"][0]["state"], "unknown");
}

// ------------------------------------------------------------------ WORK-002

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out: {what}");
}

#[test]
fn work_cli_creates_lists_links_and_records_survive_a_daemon_restart() {
    let d = tmp("cli");
    let sock = d.join("core.sock");
    let ctl = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", &sock)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&sock)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut first = start();
    wait_until("daemon", || ctl(&["core.info"]).0 == 0);
    let (c, out, _) = ctl(&["work", "create", "Fix the flaky build", "--owner", "alice"]);
    assert_eq!(c, 0, "{out}");
    let id = s(&serde_json::from_str::<Value>(&out).unwrap()["id"]);
    assert_eq!(ctl(&["work", "link", &id, "change", "deadbeef1"]).0, 0);
    assert_eq!(
        ctl(&[
            "work",
            "decide",
            &id,
            "--actor",
            "alice",
            "take option B",
            "--why",
            "cheaper"
        ])
        .0,
        0
    );
    // usage errors exit 2 without touching the daemon; a denied/invalid input is not guessed
    assert_eq!(ctl(&["work", "create", "x"]).0, 2);
    assert_eq!(
        ctl(&["work", "link", &id, "change", "-rf"]).0,
        2,
        "invalid_params"
    );
    assert_eq!(ctl(&["work", "get", "w999"]).0, 5);
    let (c, _, _) = ctl(&["work", "close", &id, "--outcome", "fixed"]);
    assert_eq!(c, 0);
    // Stop the daemon completely (plain stop keeps state) and start a new process.
    let stop = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .args(["--stop"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(
        stop.status.success(),
        "{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    let _ = first.wait();
    let mut second = start();
    wait_until("restarted daemon", || ctl(&["core.info"]).0 == 0);
    let (c, out, _) = ctl(&["work", "list", "--status", "closed"]);
    assert_eq!(c, 0, "{out}");
    let list: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(list[0]["id"], id.as_str(), "{out}");
    assert_eq!(list[0]["outcome"], "fixed");
    assert_eq!(list[0]["links"]["changes"][0], "deadbeef1");
    assert_eq!(list[0]["links"]["decisions"][0]["text"], "take option B");
    let _ = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .args(["--stop"])
        .arg(&sock)
        .output();
    let _ = second.wait();
}

// ------------------------------------------------------------------ WORK-006

#[test]
fn background_summary_filters_and_detail_selects_the_exact_log() {
    let r = rt();
    let bad = s(&ok(
        &r,
        "job.start",
        json!({"argv":["sh","-c","echo boom api_key=sk-AAAABBBBCCCCDDDD1234; exit 3"]}),
    )["job"]);
    let good = s(&ok(&r, "job.start", json!({"argv":["sh","-c","echo fine"]}))["job"]);
    let long = s(&ok(&r, "job.start", json!({"argv":["sh","-c","sleep 30"]}))["job"]);
    ok(&r, "job.wait", json!({"job": bad, "timeout_ms": 10000}));
    ok(&r, "job.wait", json!({"job": good, "timeout_ms": 10000}));
    let all = ok(&r, "background.summary", json!({}));
    assert_eq!(
        (
            all["failed"].clone(),
            all["running"].clone(),
            all["finished"].clone()
        ),
        (json!(1), json!(1), json!(1))
    );
    assert_eq!(all["items"][0]["id"], bad.as_str(), "failures come first");
    let failed = ok(&r, "background.summary", json!({"class":"failed"}));
    assert_eq!(failed["items"].as_array().unwrap().len(), 1);
    assert_eq!(failed["failed"], 1, "counts are never narrowed by a filter");
    thread::sleep(Duration::from_millis(300));
    let slow = ok(
        &r,
        "background.summary",
        json!({"min_elapsed_ms": 200, "kind":"job"}),
    );
    assert!(
        slow["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"] == long.as_str()),
        "{slow}"
    );
    let recent = ok(&r, "background.summary", json!({"finished_within_ms": 1}));
    assert!(
        recent["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["class"] == "running"),
        "{recent}"
    );
    assert_eq!(
        code(&r, "background.summary", json!({"class":"bogus"})),
        "invalid_params"
    );
    // Selecting an item gives its exact (scrubbed, bounded) log.
    let d = ok(&r, "background.detail", json!({"kind":"job","id": bad}));
    assert!(d["text"].as_str().unwrap().contains("boom"));
    assert!(!d["text"].as_str().unwrap().contains("sk-AAAA"), "{d}");
    assert_eq!(d["state"], "failed");
    let tiny = ok(
        &r,
        "background.detail",
        json!({"kind":"job","id": bad, "tail_bytes": 4}),
    );
    assert_eq!(tiny["truncated"], true);
    assert_eq!(
        code(&r, "background.detail", json!({"kind":"job","id":"j999"})),
        "not_found"
    );
    ok(&r, "job.cancel", json!({"job": long, "grace_ms": 100}));
}

// ------------------------------------------------------------------ WORK-013

#[test]
fn a_headless_app_can_ask_a_person_and_the_answer_is_taken_exactly_once() {
    let r = rt();
    // No client has said it can answer: the app can choose to fail at once instead of hanging.
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind":"approve","title":"deploy?","if_no_responder":"fail"})
        ),
        "no_responder"
    );
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind":"approve","title":"x","if_no_responder":"sometimes"})
        ),
        "invalid_params"
    );
    // The default is to wait: the request stays pending and shows up as needing a person.
    let waiting = ok(
        &r,
        "request.create",
        json!({"kind":"prompt","title":"name?"}),
    );
    assert_eq!(waiting["responders"], 0);
    assert_eq!(
        ok(&r, "attention.list", json!({}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    ok(
        &r,
        "request.responder",
        json!({"client":"phone","ttl_ms":60000}),
    );
    let a = s(&ok(
        &r,
        "request.create",
        json!({"kind":"pick","title":"which?","options":["x","y"],"if_no_responder":"fail"}),
    )["id"]);
    // Exactly once: the first answer wins; the same key repeated is acknowledged (lost reply);
    // a different answer afterwards conflicts and changes nothing.
    ok(
        &r,
        "request.answer",
        json!({"id": a, "value":"x", "answer_key":"k1"}),
    );
    assert_eq!(
        ok(
            &r,
            "request.answer",
            json!({"id": a, "value":"x", "answer_key":"k1"})
        )["repeated"],
        true
    );
    assert_eq!(
        code(
            &r,
            "request.answer",
            json!({"id": a, "value":"y", "answer_key":"k2"})
        ),
        "conflict"
    );
    assert_eq!(
        code(&r, "request.answer", json!({"id": a, "value":"x"})),
        "conflict",
        "no key, no replay"
    );
    let w = ok(&r, "request.wait", json!({"id": a, "timeout_ms": 1000}));
    assert_eq!(
        (
            w["status"].clone(),
            w["answer"].clone(),
            w["resolved_by"].clone()
        ),
        (json!("answered"), json!("x"), json!("answer"))
    );
    // Cancel: waiters wake with "cancelled"; repeating is safe; an answer after is refused.
    let c = s(&ok(
        &r,
        "request.create",
        json!({"kind":"approve","title":"drop table?"}),
    )["id"]);
    let r2 = r.clone();
    let c2 = c.clone();
    let waiter = thread::spawn(move || {
        r2.call("request.wait", json!({"id": c2, "timeout_ms": 10000}))
            .unwrap()
    });
    thread::sleep(Duration::from_millis(100));
    ok(
        &r,
        "request.cancel",
        json!({"id": c, "reason":"no longer needed"}),
    );
    let w = waiter.join().unwrap();
    assert_eq!(
        (w["status"].clone(), w["reason"].clone()),
        (json!("cancelled"), json!("no longer needed"))
    );
    assert_eq!(ok(&r, "request.cancel", json!({"id": c}))["repeated"], true);
    assert_eq!(
        code(&r, "request.answer", json!({"id": c, "approve": true})),
        "conflict"
    );
    assert_eq!(
        code(&r, "request.cancel", json!({"id": a})),
        "conflict",
        "an answered request cannot be cancelled"
    );
    // Timeout: unanswered requests expire, or take the app's declared default; an approval can
    // only default to "no".
    let e = s(&ok(
        &r,
        "request.create",
        json!({"kind":"approve","title":"t","timeout_ms":50}),
    )["id"]);
    let d = s(&ok(
        &r,
        "request.create",
        json!({"kind":"pick","title":"t","options":["a","b"],"timeout_ms":50,"on_timeout":"b"}),
    )["id"]);
    let n = s(&ok(
        &r,
        "request.create",
        json!({"kind":"approve","title":"t","timeout_ms":50,"on_timeout":false}),
    )["id"]);
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind":"approve","title":"t","on_timeout":true})
        ),
        "invalid_params",
        "nothing is approved by default"
    );
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind":"pick","title":"t","options":["a"],"on_timeout":"zzz"})
        ),
        "invalid_params"
    );
    thread::sleep(Duration::from_millis(150));
    assert_eq!(
        ok(&r, "request.wait", json!({"id": e, "timeout_ms": 500}))["status"],
        "expired"
    );
    let w = ok(&r, "request.wait", json!({"id": d, "timeout_ms": 500}));
    assert_eq!(
        (
            w["status"].clone(),
            w["answer"].clone(),
            w["resolved_by"].clone()
        ),
        (json!("answered"), json!("b"), json!("timeout_default"))
    );
    assert_eq!(
        ok(&r, "request.wait", json!({"id": n, "timeout_ms": 500}))["answer"],
        false
    );
    // A responder lapses; withdrawing is explicit.
    ok(
        &r,
        "request.responder",
        json!({"client":"phone","ttl_ms":0}),
    );
    assert_eq!(
        code(
            &r,
            "request.create",
            json!({"kind":"approve","title":"x","if_no_responder":"fail"})
        ),
        "no_responder"
    );
}

// ------------------------------------------------------------------ WORK-019

#[test]
fn the_file_browser_reaches_another_host_through_its_own_daemon_and_roots_without_transfer() {
    let (remote, sock) = serve("files-remote");
    let root = tmp("files-root");
    std::fs::write(
        root.join("notes.txt"),
        "hello api_key=sk-AAAABBBBCCCCDDDD1234 bye",
    )
    .unwrap();
    std::fs::write(root.join("bad\u{1b}[31mname.txt"), "x").unwrap();
    std::os::unix::fs::symlink("/etc", root.join("escape")).unwrap();
    let outside = tmp("files-outside");
    std::fs::write(outside.join("secret.txt"), "top").unwrap();
    let (local, h, fid) = linked("files-local", "ok.example", &sock);
    // The remote daemon has no roots yet: nothing is browsable there, whatever we say here.
    ok(
        &local,
        "files.roots",
        json!({"set": [root.to_str().unwrap()]}),
    );
    let call = |m: &str, p: Value| {
        let mut p = p;
        p["host_id"] = json!(h);
        p["forward_id"] = json!(fid);
        local.call(m, p)
    };
    assert_eq!(
        call("files.list", json!({"path": root})).unwrap_err().code,
        "denied",
        "our roots do not authorize the other host"
    );
    ok(
        &remote,
        "files.roots",
        json!({"set": [root.to_str().unwrap()]}),
    );
    let l = call("files.list", json!({"path": root})).unwrap();
    assert_eq!(l["remote"], true);
    let names: Vec<String> = l["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.iter().any(|n| n == "notes.txt"), "{l}");
    assert!(
        names.iter().all(|n| !n.chars().any(char::is_control)),
        "control characters in remote names are dropped: {names:?}"
    );
    assert!(
        l["result"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "escape" && e["kind"] == "symlink_outside_root")
    );
    let p = call("files.preview", json!({"path": root.join("notes.txt")})).unwrap();
    let text = p["result"]["text"].as_str().unwrap();
    assert!(
        text.contains("hello") && !text.contains("sk-AAAABBBB"),
        "{p}"
    );
    // Paths outside the remote's roots, and symlink escapes, are denied by the remote.
    for bad in [outside.join("secret.txt"), root.join("escape/passwd")] {
        assert_eq!(
            call("files.preview", json!({"path": bad}))
                .unwrap_err()
                .code,
            "denied",
            "{}",
            bad.display()
        );
    }
    let sel = call("files.select", json!({"path": root.join("notes.txt")})).unwrap();
    assert!(
        sel["note"]
            .as_str()
            .unwrap()
            .contains("no file was transferred")
    );
    // Nothing was copied to this machine, and an unknown host is an error, not a local fallback.
    assert!(
        local
            .call("files.list", json!({"path": root, "host_id": "h999"}))
            .is_err()
    );
}

// ------------------------------------------------------------------ WORK-020

#[test]
fn the_board_is_plain_data_and_unfinished_cards_survive_a_restart() {
    let d = tmp("board");
    let state = d.join("layout.json");
    let r = Runtime::with_state(Some(state.clone()));
    let att = ok(
        &r,
        "attachment.put",
        json!({"name":"spec.txt","media_type":"text/plain","data":"aGVsbG8="}),
    );
    // A card being written: title missing is fine for a draft.
    ok(
        &r,
        "task.draft_save",
        json!({"key":"d1","prompt":"fix the flaky test","attachments":[att["sha256"]]}),
    );
    assert_eq!(
        code(&r, "task.draft_save", json!({"key":"bad key!"})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "task.draft_save",
            json!({"key":"d2","attachments":["0000"]})
        ),
        "not_found"
    );
    ok(
        &r,
        "task.draft_save",
        json!({"key":"d1","title":"Flaky test","prompt":"fix the flaky test (v2)","attachments":[att["sha256"]], "repo":"git@x:y/z.git"}),
    );
    drop(r);
    let r = Runtime::with_state(Some(state));
    let list = ok(&r, "task.draft_list", json!({}));
    assert_eq!(
        (list[0]["key"].clone(), list[0]["title"].clone()),
        (json!("d1"), json!("Flaky test"))
    );
    let got = ok(&r, "task.draft_get", json!({"key":"d1"}));
    assert_eq!(got["draft"]["prompt"], "fix the flaky test (v2)");
    // Creating from the draft consumes it and keeps what was written.
    let t = ok(
        &r,
        "task.create",
        json!({"title": got["draft"]["title"], "prompt": got["draft"]["prompt"], "repo": got["draft"]["repo"], "draft":"d1"}),
    );
    ok(
        &r,
        "attachment.link",
        json!({"task": t["id"], "sha256": att["sha256"]}),
    );
    assert_eq!(code(&r, "task.draft_get", json!({"key":"d1"})), "not_found");
    ok(&r, "task.draft_save", json!({"key":"d9","title":"later"}));
    assert_eq!(
        ok(&r, "task.draft_discard", json!({"key":"d9"}))["discarded"],
        true
    );
    // The board: every stage is a column in order; cards carry what a list needs.
    let b = ok(&r, "task.create", json!({"title":"second"}));
    ok(
        &r,
        "task.block",
        json!({"id": b["id"], "reason":"needs a key", "actor":"me"}),
    );
    ok(&r, "task.claim", json!({"id": t["id"], "holder":"alice"}));
    ok(
        &r,
        "task.stage",
        json!({"id": t["id"], "stage":"doing", "actor":"alice"}),
    );
    let board = ok(&r, "task.board", json!({}));
    let cols: Vec<&str> = board["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["stage"].as_str().unwrap())
        .collect();
    assert_eq!(
        cols,
        [
            "todo", "plan", "doing", "verify", "review", "shipped", "done"
        ]
    );
    let todo = &board["columns"][0];
    assert_eq!(
        (todo["count"].clone(), todo["cards"][0]["blocked"].clone()),
        (json!(1), json!("needs a key"))
    );
    let doing = &board["columns"][2];
    assert_eq!(
        (
            doing["cards"][0]["holder"].clone(),
            doing["cards"][0]["attachments"].clone()
        ),
        (json!("alice"), json!(1))
    );
    let w = ok(&r, "work.create", json!({"objective":"o","owner":"me"}));
    assert_eq!(
        ok(&r, "task.board", json!({"work": w["id"]}))["columns"][0]["count"],
        0,
        "filtered by work"
    );
    // The board is the same facts the stage/claim actions changed: no client-side state.
    ok(&r, "task.release", json!({"id": t["id"], "holder":"alice"}));
    assert!(ok(&r, "task.board", json!({}))["columns"][2]["cards"][0]["holder"].is_null());
}

/// HNB-09: `attachment.gc` keeps what a draft refers to. REL-04: a blob that no longer matches
/// its hash is refused on read and rewritten when the same content is put again.
#[test]
fn gc_keeps_draft_attachments_and_a_torn_blob_is_repaired_on_put() {
    let d = tmp("att-repair");
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let att = ok(
        &r,
        "attachment.put",
        json!({"name":"spec.txt","media_type":"text/plain","data":"aGVsbG8="}),
    );
    ok(
        &r,
        "task.draft_save",
        json!({"key":"d1","prompt":"p","attachments":[att["sha256"]]}),
    );
    assert_eq!(ok(&r, "attachment.gc", json!({}))["removed"], 0);
    let blob = d
        .join("work")
        .join("blobs")
        .join(att["sha256"].as_str().unwrap());
    std::fs::write(&blob, b"he").unwrap();
    assert_eq!(
        code(
            &r,
            "attachment.get",
            json!({"sha256": att["sha256"], "download": true})
        ),
        "io_failed"
    );
    ok(
        &r,
        "attachment.put",
        json!({"name":"spec.txt","media_type":"text/plain","data":"aGVsbG8="}),
    );
    assert_eq!(std::fs::read(&blob).unwrap(), b"hello");
    // The durable write (temp file, fsync, rename, directory fsync) leaves only the blob itself.
    // A real crash between those steps cannot be provoked here; the shared helper's fault
    // injection covers each step.
    let names: Vec<_> = std::fs::read_dir(blob.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [att["sha256"].as_str().unwrap()],
        "no temp file left"
    );
}
