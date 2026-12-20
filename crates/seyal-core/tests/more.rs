//! Evidence for the M05-M10 breadth families (history/resume, scheduling, handoff, integrations,
//! gates, workflow/dispatch, scripting/compat, security tooling, remote helpers).
//! Each test names the requirement IDs it covers.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "smore{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = common::remove_own(&d); // exactly this path: a pid reused from an earlier run
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt_in(dir: &std::path::Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("state.json")))
}

fn rt() -> (Arc<Runtime>, PathBuf) {
    let d = tmp("rt");
    (rt_in(&d), d)
}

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

fn code(r: Result<Value, seyal_core::proto::ErrorBody>) -> String {
    r.expect_err("expected an error").code
}

fn sh(rt: &Arc<Runtime>) -> String {
    rt.call("session.create", json!({"argv": ["/bin/sh"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn screen(rt: &Arc<Runtime>, s: &str) -> String {
    rt.call("session.read", json!({"session": s})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[allow(dead_code, reason = "not every test in this binary starts a job")]
fn job_done(rt: &Arc<Runtime>, argv: Value) -> (String, Value) {
    let id = rt.call("job.start", json!({"argv": argv})).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    rt.call("job.wait", json!({"job": id, "timeout_ms": 10000}))
        .unwrap();
    (id.clone(), rt.call("job.get", json!({"job": id})).unwrap())
}

// STATE-003, STATE-024
#[test]
fn history_boundary_never_runs_text() {
    let (rt, d) = rt();
    let s = sh(&rt);
    rt.call(
        "session.type_text",
        json!({"session": s, "text": "echo hello-history\n"}),
    )
    .unwrap();
    wait_for("echo", 5, || {
        screen(&rt, &s).matches("hello-history").count() >= 2
    });
    assert_eq!(
        code(rt.call("history.save", json!({"session": s}))),
        "disabled"
    );
    rt.call("history.policy", json!({"enabled": true, "max_lines": 50}))
        .unwrap();
    let saved = rt.call("history.save", json!({"session": s})).unwrap();
    assert!(saved["lines"].as_u64().unwrap() >= 2);
    // a stored line that looks like a command or escape must only be displayed
    let marker = d.join("pwned");
    let file = d.join("more/history").join(format!("{s}.json"));
    let evil = format!("touch {}\u{1b}[2J", marker.display());
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["lines"] = json!([evil]);
    std::fs::write(&file, doc.to_string()).unwrap();
    let s2 = sh(&rt);
    let r = rt
        .call("history.restore", json!({"session": s2, "from": s}))
        .unwrap();
    assert_eq!(r["typed_into_shell"], false);
    wait_for("boundary", 5, || {
        screen(&rt, &s2).contains("end of restored history")
    });
    let t = screen(&rt, &s2);
    assert!(t.contains("restored history") && t.contains("touch "));
    thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "restored text must never run");
    let got = rt.call("history.get", json!({"session": s})).unwrap();
    assert_eq!(got["restored"], true);
    assert_eq!(
        code(rt.call("history.clear", json!({"session": s}))),
        "confirm_required"
    );
    rt.call("history.clear", json!({"session": s, "confirm": "clear"}))
        .unwrap();
    assert_eq!(
        code(rt.call("history.get", json!({"session": s}))),
        "not_found"
    );
}

// STATE-003: text that looks like a credential is redacted before it is stored
#[test]
fn history_is_redacted_and_bounded() {
    let (rt, _d) = rt();
    rt.call("history.policy", json!({"enabled": true, "max_lines": 3}))
        .unwrap();
    let s = sh(&rt);
    rt.call("session.type_text", json!({"session": s, "text": "echo password=PLACEHOLDERVALUE; echo l1; echo l2; echo l3; echo l4\n"})).unwrap();
    wait_for("l4", 5, || screen(&rt, &s).matches("l4").count() >= 2);
    rt.call("history.save", json!({"session": s})).unwrap();
    let h = rt.call("history.get", json!({"session": s})).unwrap();
    assert!(h["lines"].as_array().unwrap().len() <= 3);
    assert!(!h.to_string().contains("PLACEHOLDERVALUE"));
}

// STATE-005
#[test]
fn native_resume_is_explicit_and_honest() {
    let (rt, _d) = rt();
    assert_eq!(
        code(rt.call(
            "resume.agent",
            json!({"name": "a1", "kind": "claude", "id": "abc"})
        )),
        "confirm_required"
    );
    assert_eq!(
        code(rt.call(
            "resume.agent",
            json!({"name": "a1", "kind": "gemini", "id": "abc", "trust": true})
        )),
        "unsupported"
    );
    assert_eq!(
        code(rt.call(
            "resume.agent",
            json!({"name": "a1", "kind": "claude", "id": "--evil", "trust": true})
        )),
        "unsupported"
    );
}

// STATE-006, STATE-007
#[test]
fn program_resume_and_detection_rules_fail_closed() {
    let (rt, d) = rt();
    let work = d.join("w");
    std::fs::create_dir_all(&work).unwrap();
    let cwd = work.to_str().unwrap();
    let s = sh(&rt);
    // not allowlisted -> denied
    let rep = json!({"session": s, "exe": "/bin/echo", "cwd": cwd, "args": ["--ok"], "id": "x1"});
    assert_eq!(code(rt.call("resume.report", rep.clone())), "denied");
    rt.call(
        "resume.allow",
        json!({"set": [{"exe": "/bin/echo", "flags": ["--ok"]}]}),
    )
    .unwrap();
    assert_eq!(
        code(rt.call(
            "resume.allow",
            json!({"set": [{"exe": "relative", "flags": []}]})
        )),
        "invalid_params"
    );
    let r = rt.call("resume.report", rep).unwrap();
    assert_eq!(r["source"], "claimed");
    let mut bad = json!({"session": s, "exe": "/bin/echo", "cwd": cwd, "args": ["--sneaky"]});
    assert_eq!(code(rt.call("resume.report", bad.clone())), "denied");
    bad["args"] = json!([]);
    bad["expires_ms"] = json!(1);
    assert_eq!(code(rt.call("resume.report", bad)), "invalid_params");
    // run needs confirm and a restored pane
    let rec = r["record"].as_str().unwrap();
    assert_eq!(
        code(rt.call("resume.run", json!({"record": rec, "session": s}))),
        "confirm_required"
    );
    assert_eq!(
        code(rt.call(
            "resume.run",
            json!({"record": rec, "session": s, "confirm": true})
        )),
        "not_resumable"
    );
    // detection rules: off by default, unknown flags refused, known kept/dropped
    assert_eq!(
        code(rt.call("resume.plan", json!({"argv": ["/bin/echo"], "cwd": cwd}))),
        "disabled"
    );
    rt.call("resume.rules", json!({"enabled": true, "rules": [{"command": "echo", "keep_flags": ["--keep"], "value_flags": ["--model"], "drop_flags": ["--yolo"]}]})).unwrap();
    let plan = rt
        .call(
            "resume.plan",
            json!({"argv": ["/bin/echo", "--keep", "--yolo", "--model", "m1"], "cwd": cwd}),
        )
        .unwrap();
    assert_eq!(
        plan["argv"],
        json!(["/bin/echo", "--keep", "--model", "m1"])
    );
    assert_eq!(plan["dropped"], json!(["--yolo"]));
    assert_eq!(
        code(rt.call(
            "resume.plan",
            json!({"argv": ["/bin/echo", "--other"], "cwd": cwd})
        )),
        "denied"
    );
    assert_eq!(
        code(rt.call("resume.plan", json!({"argv": ["/bin/ls"], "cwd": cwd}))),
        "denied"
    );
    assert_eq!(
        code(rt.call("resume.plan", json!({"argv": ["echo"], "cwd": cwd}))),
        "denied"
    );
}

// STATE-013
#[test]
fn job_match_literal_regex_and_existing_output() {
    let (rt, _d) = rt();
    let id = rt
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", "echo ready-42; sleep 0.4; echo later-77"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for("output", 5, || {
        rt.call("job.output", json!({"job": id})).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("ready-42")
    });
    let m = rt
        .call("job.match", json!({"job": id, "pattern": "ready-42"}))
        .unwrap();
    assert_eq!(
        (m["matched"].as_bool(), m["matched_in"].as_str()),
        (Some(true), Some("existing"))
    );
    let m = rt
        .call(
            "job.match",
            json!({"job": id, "pattern": "later-[0-9]+", "regex": true, "timeout_ms": 5000}),
        )
        .unwrap();
    assert_eq!(m["matched"], true);
    let m = rt
        .call(
            "job.match",
            json!({"job": id, "pattern": "never-there", "timeout_ms": 3000}),
        )
        .unwrap();
    assert_eq!(m["matched"], false);
    assert_eq!(
        code(rt.call(
            "job.match",
            json!({"job": id, "pattern": "(", "regex": true})
        )),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call("job.match", json!({"job": id, "pattern": "x".repeat(600)}))),
        "invalid_params"
    );
}

// STATE-016
#[test]
fn background_summary_is_concise_and_observed() {
    let (rt, _d) = rt();
    rt.call("job.start", json!({"argv": ["/bin/sleep", "5"]}))
        .unwrap();
    job_done(&rt, json!(["/bin/sh", "-c", "exit 3"]));
    job_done(&rt, json!(["/usr/bin/true"]));
    let s = rt.call("background.summary", json!({})).unwrap();
    assert_eq!(
        (
            s["running"].as_u64(),
            s["failed"].as_u64(),
            s["finished"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert!(s["line"].as_str().unwrap().contains("1 failed"));
    assert!(!s.to_string().contains("eta") || s["note"].as_str().unwrap().contains("no progress"));
    assert!(
        s["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["source"] == "observed")
    );
    let id = rt.call("job.list", json!({})).unwrap()[0]["job"]
        .as_str()
        .unwrap()
        .to_string();
    rt.call("job.cancel", json!({"job": id})).unwrap();
}

// STATE-017
#[test]
fn schedules_are_bounded_approved_and_logged_without_params() {
    let d = tmp("sched");
    let rt = rt_in(&d);
    assert_eq!(
        code(rt.call(
            "schedule.add",
            json!({"name": "x", "action": "core.stop", "every_ms": 2000})
        )),
        "denied"
    );
    assert_eq!(
        code(rt.call(
            "schedule.add",
            json!({"name": "x", "action": "job.start", "every_ms": 10})
        )),
        "invalid_params"
    );
    assert_eq!(code(rt.call("schedule.add", json!({"name": "x", "action": "job.start", "every_ms": 5000, "params": {"argv": ["a"], "env": {"API_TOKEN": "v"}}}))), "invalid_params");
    let marker = d.join("ran");
    let params = json!({"argv": ["/usr/bin/touch", marker.to_str().unwrap()]});
    let id = rt.call("schedule.add", json!({"name": "t", "action": "job.start", "params": params, "every_ms": 1000, "max_runs": 1}))
        .unwrap()["schedule"].as_str().unwrap().to_string();
    let far = seyal_core_now() + 1100;
    // unapproved destructive action does not run
    let r = rt.call("schedule.tick", json!({"now_ms": far})).unwrap();
    assert_eq!(r["ran"][0]["outcome"]["skipped"], "needs approval");
    assert!(!marker.exists());
    rt.call("schedule.approve", json!({"id": id})).unwrap();
    // catch-up skip: the missed intervals are counted, not replayed
    let r = rt
        .call("schedule.tick", json!({"now_ms": far + 10_000}))
        .unwrap();
    assert!(
        r["ran"][0]["outcome"]["skipped"]
            .as_str()
            .unwrap()
            .contains("catch-up")
    );
    let r = rt
        .call("schedule.tick", json!({"now_ms": far + 10_000 + 1500}))
        .unwrap();
    assert_eq!(r["ran"][0]["outcome"]["ok"], true);
    wait_for("marker", 5, || marker.exists());
    let list = rt.call("schedule.list", json!({})).unwrap();
    assert_eq!(list[0]["stopped"], "finished");
    assert!(
        !list.to_string().contains("touch"),
        "the log never records params"
    );
    // persisted: a new runtime on the same state dir sees it
    let rt2 = rt_in(&d);
    assert_eq!(
        rt2.call("schedule.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // changed params invalidate the approval
    let id2 = rt2.call("schedule.add", json!({"name": "u", "action": "job.start", "params": {"argv": ["/usr/bin/true"]}, "every_ms": 1000})).unwrap()["schedule"].as_str().unwrap().to_string();
    rt2.call("schedule.approve", json!({"id": id2})).unwrap();
    let l = rt2.call("schedule.list", json!({})).unwrap();
    assert!(
        l.as_array()
            .unwrap()
            .iter()
            .any(|s| s["schedule"] == id2.as_str() && s["approved"] == true)
    );
}

fn seyal_core_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

// SCRIPT-009, SCRIPT-011
#[test]
fn script_helpers_typed_args_origin_and_depth() {
    let (rt, d) = rt();
    let f = d.join("a.json");
    std::fs::write(&f, r#"{"b": 2}"#).unwrap();
    let a = rt.call("script.args", json!({"origin": "cli", "kv": ["a=1", "c:=[1,2]"], "file": f.to_str().unwrap(), "json": {"d": true}})).unwrap();
    assert_eq!(a["args"], json!({"a": "1", "c": [1, 2], "b": 2, "d": true}));
    assert_eq!(a["interpolated"], false);
    assert_eq!(
        code(rt.call(
            "script.args",
            json!({"origin": "cli", "kv": ["a=1"], "json": {"a": 2}})
        )),
        "conflict"
    );
    assert_eq!(
        code(rt.call("script.args", json!({"kv": ["a=1"]}))),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call("script.args", json!({"origin": "bad origin!", "kv": []}))),
        "invalid_params"
    );
    let v = rt
        .call(
            "script.invoke",
            json!({"origin": "script:t", "action": "session.list"}),
        )
        .unwrap();
    assert_eq!(
        (v["ok"].as_bool(), v["origin"].as_str()),
        (Some(true), Some("script:t"))
    );
    let v = rt
        .call(
            "script.invoke",
            json!({"origin": "script:t", "action": "session.close", "params": {"session": "s1"}}),
        )
        .unwrap();
    assert_eq!(v["error"]["code"], "denied");
    assert_eq!(
        code(rt.call(
            "script.invoke",
            json!({"origin": "x", "action": "script.invoke"})
        )),
        "denied"
    );
    let e = rt
        .call(
            "script.invoke",
            json!({"origin": "x", "action": "session.read", "params": {"session": "nope"}}),
        )
        .unwrap();
    assert_eq!(
        (e["ok"].as_bool(), e["error"]["code"].as_str()),
        (Some(false), Some("not_found"))
    );
    let x = rt
        .call(
            "script.exec",
            json!({"argv": ["/bin/echo", "hi"], "host": "local"}),
        )
        .unwrap();
    assert_eq!(x["output"].as_str().unwrap().trim(), "hi");
    assert_eq!(
        code(rt.call(
            "script.exec",
            json!({"argv": ["/bin/echo"], "host": "elsewhere"})
        )),
        "invalid_params"
    );
}

// SCRIPT-010
#[test]
fn script_timers_and_subscriptions_stop_cleanly() {
    let (rt, _d) = rt();
    let t = rt
        .call(
            "script.every",
            json!({"name": "poll", "ms": 1000, "action": "session.list", "max_runs": 2}),
        )
        .unwrap()["schedule"]
        .as_str()
        .unwrap()
        .to_string();
    let now = seyal_core_now();
    rt.call("schedule.tick", json!({"now_ms": now + 1500}))
        .unwrap();
    rt.call("schedule.tick", json!({"now_ms": now + 3000}))
        .unwrap();
    let l = rt.call("script.list", json!({})).unwrap();
    assert_eq!(l["timers"][0]["stopped"], "finished");
    rt.call("script.cancel", json!({"id": t})).unwrap();
    // subscription: fires on a matching event, then ends at max_fires; a failing handler ends it
    let sub = rt.call("script.subscribe", json!({"name": "w", "kinds": ["session.created"], "action": "session.list", "max_fires": 1})).unwrap()["subscription"].as_str().unwrap().to_string();
    assert_eq!(
        code(rt.call(
            "script.subscribe",
            json!({"name": "w", "kinds": ["script.x"], "action": "session.list"})
        )),
        "invalid_params"
    );
    sh(&rt);
    let r = rt.call("schedule.tick", json!({})).unwrap();
    assert_eq!(r["subscriptions"][0]["ok"], true);
    assert!(
        rt.call("script.list", json!({})).unwrap()["subscriptions"]
            .as_array()
            .unwrap()
            .is_empty(),
        "ended after max_fires"
    );
    let _ = sub;
    let bad = rt.call("script.subscribe", json!({"name": "b", "kinds": ["session.*"], "action": "session.read", "params": {"session": "nope"}})).unwrap()["subscription"].as_str().unwrap().to_string();
    for _ in 0..3 {
        sh(&rt);
        rt.call("schedule.tick", json!({})).unwrap();
    }
    assert!(
        !rt.call("script.list", json!({}))
            .unwrap()
            .to_string()
            .contains(&bad),
        "stopped after repeated handler errors"
    );
}

// STATE-009, STATE-025
#[test]
fn handoff_snapshot_is_versioned_and_verify_is_honest() {
    let (rt, _d) = rt();
    let s = sh(&rt);
    let plan = rt.call("handoff.plan", json!({})).unwrap();
    assert_eq!(plan["live_handoff"]["supported"], false);
    assert!(
        plan["cold_restart"]["ends_processes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["session"] == s.as_str())
    );
    let snap = rt.call("handoff.snapshot", json!({"write": true})).unwrap();
    assert_eq!(snap["snapshot"]["claims"]["live_handoff"], false);
    assert_eq!(snap["snapshot"]["version"], 1);
    let verify = || rt.call("handoff.verify", json!({})).unwrap();
    assert_eq!(verify()["verdict"], "continuous");
    rt.call("session.close", json!({"session": s})).unwrap(); // its child ends after this returns
    let alive = || verify()["verdict"] == "children_alive_not_attached";
    wait_for("the closed session's child to end", 10, || !alive());
    let v = verify();
    assert_eq!(
        (v["verdict"].as_str(), v["recovery"].as_str()),
        (Some("not_continuous"), Some("cold_restart"))
    );
    let v = rt
        .call(
            "handoff.verify",
            json!({"snapshot": {"schema": "seyal.handoff", "version": 99}}),
        )
        .unwrap();
    assert_eq!(v["verdict"], "incompatible");
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@e")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@e")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn repo(name: &str) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@e"]);
    std::fs::write(d.join("a.txt"), "one\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

// AGT-018
#[test]
fn integration_inventory_never_claims_qualification() {
    let (rt, _d) = rt();
    let v = rt.call("integration.inventory", json!({})).unwrap();
    let h = v["harnesses"].as_array().unwrap();
    assert!(h.len() >= 8 && h.iter().all(|x| x["qualified"] == false));
    assert!(
        h.iter()
            .any(|x| x["kind"] == "claude" && x["resume"] == true && x["hook_snippet"] == true)
    );
    assert!(
        h.iter().all(|x| x["version"].is_null()),
        "versions run nothing unless asked"
    );
}

// AGT-019
#[test]
fn hook_install_is_idempotent_confirmed_and_non_destructive() {
    let (rt, d) = rt();
    let snip = rt
        .call("integration.hook_snippet", json!({"kind": "claude"}))
        .unwrap();
    assert!(snip["content"]["hooks"]["Stop"].is_array());
    assert_eq!(
        code(rt.call("integration.hook_snippet", json!({"kind": "nope"}))),
        "unsupported"
    );
    let f = d.join("settings.json");
    std::fs::write(&f, r#"{"theme":"dark","hooks":{"Stop":[{"matcher":"example","hooks":[{"type":"command","command":"echo mine"}]}]}}"#).unwrap();
    let original = std::fs::read_to_string(&f).unwrap();
    let dry = rt
        .call(
            "integration.hook_install",
            json!({"kind": "claude", "path": f.to_str().unwrap()}),
        )
        .unwrap();
    assert_eq!(
        (dry["applied"].as_bool(), dry["would_change"].as_bool()),
        (Some(false), Some(true))
    );
    assert!(
        !std::fs::read_to_string(&f)
            .unwrap()
            .contains("seyal-report"),
        "no confirm, no edit"
    );
    let args = json!({"kind": "claude", "path": f.to_str().unwrap(), "confirm": true});
    rt.call("integration.hook_install", args.clone()).unwrap();
    let once = std::fs::read_to_string(&f).unwrap();
    let again = rt.call("integration.hook_install", args.clone()).unwrap();
    assert_eq!(again["applied"], false, "second install changes nothing");
    assert_eq!(once, std::fs::read_to_string(&f).unwrap());
    let doc: Value = serde_json::from_str(&once).unwrap();
    assert_eq!(doc["theme"], "dark");
    assert!(once.contains("echo mine") && once.contains("seyal-report"));
    assert!(d.join("settings.json.seyal.bak").exists());
    let mut un = args.clone();
    un["op"] = json!("uninstall");
    assert!(once.starts_with(
        r#"{"theme":"dark","hooks":{"Stop":[{"matcher":"example","hooks":[{"type":"command","command":"echo mine"}]},"#
    ));
    rt.call("integration.hook_install", un.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
    rt.call("integration.hook_install", args.clone()).unwrap();
    let mut mixed = doc;
    let owned = snip["content"]["hooks"]["Stop"][0]["hooks"][0].clone();
    mixed["hooks"]["Stop"] = json!([{"matcher": "mine", "hooks": [
        owned.clone(), {"type":"command", "command":"echo mine # seyal-report"}
    ]}]);
    let mixed = mixed.to_string();
    std::fs::write(&f, &mixed).unwrap();
    let user_entry = json!({"event":"Stop", "command":owned["command"]});
    let reinstall = rt.call("integration.hook_install", args.clone()).unwrap();
    assert_eq!(reinstall["applied"], false);
    assert_eq!(reinstall["kept_user_entries"], json!([user_entry]));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), mixed);
    let uninstall = rt.call("integration.hook_install", un.clone()).unwrap();
    assert_eq!(uninstall["applied"], true);
    assert_eq!(uninstall["kept_user_entries"], json!([user_entry]));
    let after: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(
        after,
        json!({"theme":"dark","hooks":{"Stop":[{"matcher":"mine","hooks":[
            owned.clone(), {"type":"command","command":"echo mine # seyal-report"}
        ]}]}})
    );
    // A later plain copy of the exact group does not inherit the retired record.
    let plain_copy = json!({"hooks":{"Stop":[{"hooks":[owned.clone()]}]}}).to_string();
    std::fs::write(&f, &plain_copy).unwrap();
    let uninstall = rt.call("integration.hook_install", un).unwrap();
    assert_eq!(uninstall["applied"], false);
    assert_eq!(uninstall["kept_user_entries"], json!([user_entry]));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), plain_copy);
    for malformed in [
        r#"{"theme":"dark","theme":"light"}"#,
        r#"{"other":[{"key":0,"\u006bey":1}]}"#,
        &format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":{}}}]}}]}}}}"#,
            owned["command"]
        ),
        r#"{"hooks":{"Foreign":{}}}"#,
        r#"{"hooks":{"Foreign":[null]}}"#,
    ] {
        std::fs::write(&f, malformed).unwrap();
        assert_eq!(
            code(rt.call("integration.hook_install", args.clone())),
            "refused"
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), malformed);
    }
    for group in [json!({"matcher": "example"}), json!({"hooks": {}})] {
        let malformed = json!({"hooks": {"Stop": [group]}}).to_string();
        std::fs::write(&f, &malformed).unwrap();
        let error = rt
            .call("integration.hook_install", args.clone())
            .unwrap_err();
        assert_eq!(error.code, "refused");
        assert!(error.message.contains("hooks.Stop[0].hooks"), "{error:?}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), malformed);
    }
    std::fs::write(&f, "not json").unwrap();
    assert_eq!(code(rt.call("integration.hook_install", args)), "refused");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "not json");
}

#[test]
fn legacy_hook_install_checks_the_proposed_json_and_toml_byte_limits() {
    let (rt, dir) = rt();
    for (kind, name, limit) in [
        ("claude", "limit.json", 4 * 1024 * 1024_usize),
        ("codex", "limit.toml", 1024 * 1024),
    ] {
        let file = dir.join(name);
        let args = json!({"kind": kind, "path": file, "confirm": true});
        let settings = |room| {
            if kind == "claude" {
                format!(r#"{{"padding":"{}"}}"#, "x".repeat(limit - room - 14))
            } else {
                format!("#{}\n", "x".repeat(limit - room - 2))
            }
        };
        let too_large = settings(1);
        std::fs::write(&file, &too_large).unwrap();
        assert_eq!(
            code(rt.call("integration.hook_install", args.clone())),
            "refused"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), too_large);
        assert!(!dir.join(format!("{name}.seyal.bak")).exists());

        if kind == "claude" {
            let empty = format!("{{{}}}", " ".repeat(limit - 3));
            std::fs::write(&file, &empty).unwrap();
            assert_eq!(
                code(rt.call("integration.hook_install", args.clone())),
                "refused"
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), empty);
            assert!(!dir.join(format!("{name}.seyal.bak")).exists());
        }

        let fits = settings(8192);
        std::fs::write(&file, &fits).unwrap();
        assert_eq!(
            rt.call("integration.hook_install", args.clone()).unwrap()["applied"],
            true
        );
        assert!(std::fs::metadata(&file).unwrap().len() <= limit as u64);
        let mut uninstall = args;
        uninstall["op"] = json!("uninstall");
        assert_eq!(
            rt.call("integration.hook_install", uninstall).unwrap()["applied"],
            true
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), fits);
    }
}

// AGT-020, AGT-036, AGT-037, AGT-038
#[test]
fn adapters_threads_context_and_disabled_mode() {
    let (rt, _d) = rt();
    rt.call(
        "agent.start",
        json!({"name": "ag1", "kind": "x", "argv": ["/bin/sh"]}),
    )
    .unwrap();
    let n = rt
        .call(
            "adapter.negotiate",
            json!({"agent": "ag1", "capabilities": ["prompt", "events", "turn_ids", "cancel", "teleport"]}),
        )
        .unwrap();
    assert_eq!(n["agreed"].as_array().unwrap().len(), 4);
    assert_eq!(n["unsupported"][0]["capability"], "teleport");
    assert_eq!(
        rt.call("context.get", json!({"agent": "ag1"})).unwrap()["known"],
        false
    );
    assert_eq!(
        code(rt.call(
            "context.report",
            json!({"agent": "ag1", "used": 9, "limit": 3})
        )),
        "invalid_params"
    );
    assert_eq!(
        rt.call(
            "context.report",
            json!({"agent": "ag1", "used": 3, "limit": 9})
        )
        .unwrap()["source"],
        "reported"
    );
    rt.call("thread.append", json!({"agent": "ag1", "source": "reported", "role": "reply", "text": "done, password=PLACEHOLDERVALUE"})).unwrap();
    let t = rt.call("thread.get", json!({"agent": "ag1"})).unwrap();
    assert_eq!(t["entries"][0]["source"], "reported");
    assert!(!t.to_string().contains("PLACEHOLDERVALUE"));
    assert_eq!(
        code(rt.call(
            "thread.append",
            json!({"agent": "ag1", "source": "guess", "role": "reply", "text": "x"})
        )),
        "invalid_params"
    );
    assert_eq!(
        rt.call("thread.recap", json!({"agent": "ag1"})).unwrap()["source"],
        "observed"
    );
    // disabled mode: agent features refuse, terminal and jobs work
    rt.call("agents.mode", json!({"enabled": false})).unwrap();
    assert_eq!(code(rt.call("agent.list", json!({}))), "disabled");
    assert_eq!(
        code(rt.call("thread.get", json!({"agent": "ag1"}))),
        "disabled"
    );
    let s = sh(&rt);
    rt.call(
        "session.type_text",
        json!({"session": s, "text": "echo alive\n"}),
    )
    .unwrap();
    wait_for("echo", 5, || screen(&rt, &s).matches("alive").count() >= 2);
    assert_eq!(
        job_done(&rt, json!(["/bin/echo", "ok"])).1["state"],
        "succeeded"
    );
    rt.call("agents.mode", json!({"enabled": true})).unwrap();
    assert!(rt.call("agent.list", json!({})).is_ok());
}

// AGT-031, AGT-032
#[test]
fn attribution_is_observed_and_gates_bind_to_the_exact_tree() {
    let (rt, _d) = rt();
    let r = repo("gate");
    let dir = r.to_str().unwrap();
    std::fs::write(r.join("b.txt"), "new\n").unwrap();
    let a = rt.call("attribution.changes", json!({"dir": dir})).unwrap();
    assert_eq!(a["files"][0]["path"], "b.txt");
    assert!(a["files"][0]["attributed_to"].is_null());
    assert_eq!(a["exclusive_writer_verified"], false);
    // gates
    assert_eq!(
        code(rt.call(
            "gate.run",
            json!({"dir": dir, "check": "test", "argv": ["/usr/bin/true"]})
        )),
        "not_found"
    );
    rt.call("gate.require", json!({"dir": dir, "checks": ["test"]}))
        .unwrap();
    assert_eq!(
        rt.call("gate.status", json!({"dir": dir})).unwrap()["checks"][0]["state"],
        "missing"
    );
    // a claimed result does not satisfy an observed gate
    let c = rt
        .call(
            "gate.record",
            json!({"dir": dir, "check": "test", "passed": true}),
        )
        .unwrap();
    assert_eq!(c["status"]["checks"][0]["state"], "unverified");
    let run = rt
        .call(
            "gate.run",
            json!({"dir": dir, "check": "test", "argv": ["/usr/bin/true"]}),
        )
        .unwrap();
    assert_eq!(run["status"]["ready"], true);
    assert_eq!(run["status"]["merge_authority"], false);
    // any change invalidates it
    std::fs::write(r.join("b.txt"), "changed\n").unwrap();
    let s = rt.call("gate.status", json!({"dir": dir})).unwrap();
    assert_eq!(
        (s["ready"].as_bool(), s["checks"][0]["state"].as_str()),
        (Some(false), Some("stale"))
    );
    // failing run is failed; a run that mutates the tree is void
    let f = rt
        .call(
            "gate.run",
            json!({"dir": dir, "check": "test", "argv": ["/usr/bin/false"]}),
        )
        .unwrap();
    assert_eq!(f["status"]["checks"][0]["state"], "failed");
    let v = rt
        .call(
            "gate.run",
            json!({"dir": dir, "check": "test", "argv": ["/bin/sh", "-c", "echo x >> b.txt"]}),
        )
        .unwrap();
    assert!(v["void"].is_string());
    assert_ne!(v["status"]["checks"][0]["state"], "satisfied");
}

// WORK-014
#[test]
fn handoff_pack_is_scoped_and_scrubbed() {
    let (rt, d) = rt();
    rt.call(
        "agent.start",
        json!({"name": "rcv", "kind": "x", "argv": ["/bin/sh"]}),
    )
    .unwrap();
    let f = d.join("notes.txt");
    std::fs::write(&f, "x").unwrap();
    let p = rt.call("context.pack", json!({"to": "rcv", "notes": "see the failing test; api_key=PLACEHOLDERVALUE", "files": [f.to_str().unwrap()]})).unwrap();
    assert_eq!(p["redacted"], true);
    assert!(!p.to_string().contains("PLACEHOLDERVALUE"));
    assert_eq!(p["delivered"], false);
    assert!(p["excluded"].to_string().contains("credentials"));
    assert!(p.get("recap").is_none(), "no history unless asked");
    assert_eq!(
        code(rt.call(
            "context.pack",
            json!({"to": "rcv", "notes": "x", "files": ["/definitely/missing"]})
        )),
        "not_found"
    );
    let d2 = rt
        .call(
            "context.pack",
            json!({"to": "rcv", "notes": "go", "deliver": true}),
        )
        .unwrap();
    assert_eq!(d2["delivered"], true);
}

// WORK-015
#[test]
fn flow_has_typed_refs_partial_failure_and_bounded_scope() {
    let (rt, _d) = rt();
    let out = rt.call(
        "flow.run",
        json!({"steps": [
            {"id": "mk", "action": "script.args", "params": {"origin": "flow", "kv": ["a=1"]}},
        ]}),
    );
    assert_eq!(code(out), "invalid_params", "helpers cannot nest in a flow");
    sh(&rt);
    let r = rt.call("flow.run", json!({"steps": [
        {"id": "a", "action": "session.list"},
        {"id": "b", "action": "session.read", "needs": ["a"], "params": {"session": {"$ref": "a.0.session"}}},
        {"id": "bad", "action": "session.read", "params": {"session": "nope"}},
        {"id": "after", "action": "session.list", "needs": ["bad"]},
        {"id": "indep", "action": "session.list"},
    ]})).unwrap();
    let st = |id: &str| {
        r["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(st("a")["status"], "ok");
    assert_eq!(st("b")["status"], "ok", "typed output reference resolved");
    assert_eq!(st("bad")["status"], "failed");
    assert_eq!(st("after")["status"], "skipped");
    assert_eq!(st("indep")["status"], "ok", "unrelated work still ran");
    assert_eq!(
        (r["ok"].as_bool(), r["partial"].as_bool()),
        (Some(false), Some(true))
    );
    // validation: cycles, undeclared refs, high-scope actions, unknown needs
    assert_eq!(code(rt.call("flow.run", json!({"steps": [{"id": "a", "action": "session.list", "needs": ["b"]}, {"id": "b", "action": "session.list", "needs": ["a"]}]}))), "invalid_params");
    assert_eq!(code(rt.call("flow.run", json!({"steps": [{"id": "a", "action": "session.list"}, {"id": "b", "action": "session.read", "params": {"session": {"$ref": "a.x"}}}]}))), "invalid_params");
    assert_eq!(
        code(rt.call(
            "flow.run",
            json!({"steps": [{"id": "a", "action": "core.stop"}]})
        )),
        "denied"
    );
    assert_eq!(
        code(rt.call(
            "flow.run",
            json!({"steps": [{"id": "a", "action": "session.list", "needs": ["zz"]}]})
        )),
        "invalid_params"
    );
    assert_eq!(
        rt.call(
            "flow.run",
            json!({"dry_run": true, "steps": [{"id": "a", "action": "session.list"}]})
        )
        .unwrap()["valid"],
        true
    );
    // non-idempotent steps are not retried
    let r = rt.call("flow.run", json!({"steps": [{"id": "x", "action": "session.read", "params": {"session": "nope"}, "retries": 2}]})).unwrap();
    assert_eq!(r["steps"][0]["attempts"], 1);
}

// WORK-019
#[test]
fn file_browser_is_authorized_and_bounded() {
    let (rt, d) = rt();
    let root = d.join("root");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("a.txt"), "hello\napi_key=PLACEHOLDERVALUE\n").unwrap();
    std::fs::write(root.join("bin.dat"), [0u8, 1, 2]).unwrap();
    std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
    let outside = d.join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();
    assert_eq!(
        code(rt.call("files.list", json!({"path": root.to_str().unwrap()}))),
        "denied"
    );
    rt.call("files.roots", json!({"set": [root.to_str().unwrap()]}))
        .unwrap();
    assert_eq!(
        code(rt.call("files.roots", json!({"set": ["/"]}))),
        "invalid_params"
    );
    let l = rt
        .call("files.list", json!({"path": root.to_str().unwrap()}))
        .unwrap();
    assert!(
        l["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "out" && e["kind"] == "symlink_outside_root")
    );
    let p = rt
        .call(
            "files.preview",
            json!({"path": root.join("a.txt").to_str().unwrap()}),
        )
        .unwrap();
    assert!(
        p["text"].as_str().unwrap().contains("hello")
            && !p["text"].as_str().unwrap().contains("PLACEHOLDERVALUE")
    );
    assert_eq!(
        (p["redacted"].as_bool(), p["executed"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        rt.call(
            "files.preview",
            json!({"path": root.join("bin.dat").to_str().unwrap()})
        )
        .unwrap()["binary"],
        true
    );
    assert_eq!(
        code(rt.call("files.preview", json!({"path": outside.to_str().unwrap()}))),
        "denied"
    );
    assert_eq!(
        code(rt.call(
            "files.preview",
            json!({"path": root.join("out/hosts").to_str().unwrap()})
        )),
        "denied",
        "symlink escape"
    );
    assert_eq!(
        code(rt.call(
            "files.preview",
            json!({"path": format!("{}/../outside.txt", root.display())})
        )),
        "denied"
    );
    assert_eq!(
        rt.call(
            "files.select",
            json!({"path": root.join("sub").to_str().unwrap()})
        )
        .unwrap()["transferred"],
        false
    );
}

// WORK-023
#[test]
fn repo_identity_and_federation_are_cautious() {
    let (rt, _d) = rt();
    let id = |u: &str| rt.call("repo.identity", json!({"url": u})).unwrap()["identity"].clone();
    assert_eq!(
        id("https://GitHub.com/Acme/Tool.git"),
        "github.com/Acme/Tool"
    );
    assert_eq!(id("git@github.com:Acme/Tool.git"), "github.com/Acme/Tool");
    assert_eq!(
        id("ssh://git@github.com:22/Acme/Tool"),
        "github.com/Acme/Tool"
    );
    assert_eq!(
        id("https://user:x@example.org:8443/a/b/"),
        "example.org:8443/a/b"
    );
    assert!(id("/local/path").is_null());
    assert!(id("https://host/only").is_null());
    assert!(id("https://host/a/../b").is_null());
    let now = 1_000_000u64;
    let r = rt
        .call(
            "federation.arbitrate",
            json!({"repo": "r", "owner_host": "h1", "now_ms": now, "reports": [
        {"host": "h1", "task": "t1", "holder": "a", "at_ms": now - 1000},
        {"host": "h2", "task": "t1", "holder": "b", "at_ms": now - 1000},
        {"host": "h2", "task": "t2", "holder": "b", "at_ms": now - 1000},
        {"host": "h3", "task": "t2", "holder": "c", "at_ms": now - 1000}]}),
        )
        .unwrap();
    let t = |id: &str| {
        r["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["task"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        (t("t1")["state"].as_str(), t("t1")["holder"].as_str()),
        (Some("assigned"), Some("a"))
    );
    assert_eq!(t("t1")["others"][0]["status"], "unconfirmed");
    assert_eq!(t("t2")["state"], "unknown");
    assert_eq!(r["duplicate_assignment_asserted"], false);
    let part = rt.call("federation.arbitrate", json!({"repo": "r", "owner_host": "h1", "now_ms": now + 10_000_000, "reports": [{"host": "h1", "task": "t1", "holder": "a", "at_ms": now}]})).unwrap();
    assert!(
        part["tasks"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("partition")
    );
}

// WORK-025, WORK-026, WORK-027
#[test]
fn dispatch_is_manual_by_default_with_safety_switches() {
    let (rt, d) = rt();
    let repo = repo("disp");
    rt.call(
        "agent.start",
        json!({"name": "w1", "kind": "x", "argv": ["/bin/sh"]}),
    )
    .unwrap();
    let t1 = rt
        .call("task.create", json!({"title": "one", "prompt": "echo one"}))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let t2 = rt
        .call("task.create", json!({"title": "two", "prompt": "echo two"}))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        rt.call("dispatch.offer", json!({"agent": "w1"})).unwrap()["offered"],
        false
    );
    assert_eq!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"],
        "mode is not auto"
    );
    // pull: no offer until the agent has explicitly finished a task
    rt.call("dispatch.policy", json!({"mode": "pull"})).unwrap();
    let o = rt.call("dispatch.offer", json!({"agent": "w1"})).unwrap();
    assert!(
        o["reason"]
            .as_str()
            .unwrap()
            .contains("not explicitly finished")
    );
    rt.call("verify.configure", json!({"argv": ["/usr/bin/true"]}))
        .unwrap();
    rt.call(
        "task.update",
        json!({"id": t1, "worktree": repo.to_str().unwrap()}),
    )
    .ok();
    rt.call("task.claim", json!({"id": t1, "holder": "w1"}))
        .unwrap();
    for stage in ["doing", "verify"] {
        rt.call(
            "task.stage",
            json!({"id": t1, "stage": stage, "actor": "w1"}),
        )
        .unwrap();
    }
    rt.call("task.verify", json!({"id": t1})).unwrap();
    rt.call(
        "task.stage",
        json!({"id": t1, "stage": "review", "actor": "w1"}),
    )
    .unwrap();
    rt.call("task.finish", json!({"id": t1, "holder": "w1"}))
        .unwrap();
    let o = rt.call("dispatch.offer", json!({"agent": "w1"})).unwrap();
    assert_eq!(
        (o["offered"].as_bool(), o["task"]["id"].as_str()),
        (Some(true), Some(t2.as_str()))
    );
    assert_eq!(o["claimed"], false);
    // auto needs confirmation and a preset
    assert_eq!(
        code(rt.call("dispatch.policy", json!({"mode": "auto"}))),
        "confirm_required"
    );
    assert_eq!(
        code(rt.call("dispatch.policy", json!({"mode": "auto", "confirm": true}))),
        "invalid_params"
    );
    rt.call("dispatch.policy", json!({"mode": "auto", "confirm": true, "preset": {"kind": "x", "argv": ["/bin/sh"]}, "max_total": 1, "failure_cutoff": 2, "ask_first": [t2]})).unwrap();
    assert_eq!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"],
        "no eligible task",
        "ask-first tasks are excluded"
    );
    let t3 = rt
        .call(
            "task.create",
            json!({"title": "three", "prompt": "echo three"}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // quiet hours (current UTC hour inside the window) skips
    let hour = (seyal_core_now() / 3_600_000) % 24;
    rt.call(
        "dispatch.policy",
        json!({"quiet_hours": {"start_hour": hour, "end_hour": (hour + 1) % 24}}),
    )
    .unwrap();
    assert_eq!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"],
        "quiet hours (UTC)"
    );
    rt.call(
        "dispatch.policy",
        json!({"quiet_hours": {"start_hour": (hour + 2) % 24, "end_hour": (hour + 3) % 24}}),
    )
    .unwrap();
    let l = rt.call("dispatch.tick", json!({})).unwrap();
    assert_eq!(l["launched"]["task"], t3.as_str(), "{l}");
    wait_for("prompt", 5, || {
        rt.call("agent.read", json!({"agent": l["launched"]["agent"]}))
            .map(|v| v.to_string().contains("three"))
            .unwrap_or(false)
    });
    // cap: one total, so no second launch and the same task is never restarted
    assert_eq!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"],
        "agent cap reached"
    );
    // failures trip the cutoff; resume needs approve and clears it; policy persists
    rt.call("dispatch.report_outcome", json!({"task": t3, "ok": false}))
        .unwrap();
    let tr = rt
        .call("dispatch.report_outcome", json!({"task": t3, "ok": false}))
        .unwrap();
    assert_eq!(tr["tripped"], true);
    assert!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"]
            .as_str()
            .unwrap()
            .starts_with("paused")
    );
    let rt2 = rt_in(&d);
    assert!(
        rt2.call("dispatch.status", json!({})).unwrap()["policy"]["paused"].is_string(),
        "pause persists"
    );
    rt.call("dispatch.resume", json!({})).unwrap();
    rt.call("dispatch.provider_limit", json!({"provider": "p"}))
        .unwrap();
    assert!(
        rt.call("dispatch.tick", json!({})).unwrap()["skipped"]
            .as_str()
            .unwrap()
            .contains("provider limit")
    );
    let spec = seyal_core::runtime::ACTIONS
        .iter()
        .find(|a| a.name == "dispatch.resume")
        .unwrap();
    assert_eq!(spec.scope, "approve");
}

// WORK-026: a launch that fails midway is cleaned up
#[test]
fn dispatch_cleans_up_a_partial_launch() {
    let (rt, _d) = rt();
    rt.call("task.create", json!({"title": "t", "prompt": "p"}))
        .unwrap();
    rt.call("dispatch.policy", json!({"mode": "auto", "confirm": true, "preset": {"kind": "x", "argv": ["/nonexistent/binary"]}})).unwrap();
    let r = rt.call("dispatch.tick", json!({})).unwrap();
    assert!(r["failed"].is_string(), "{r}");
    assert!(
        rt.call("agent.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        rt.call("dispatch.status", json!({})).unwrap()["policy"]["consecutive_failures"],
        1
    );
    assert_eq!(
        rt.call("task.list", json!({})).unwrap()[0]["claim"],
        Value::Null
    );
}

// WORK-030
#[test]
fn publish_steps_are_separate_bound_and_observed() {
    let (rt, d) = rt();
    let r = repo("pub");
    let dir = r.to_str().unwrap();
    let bare = d.join("remote.git");
    git(&d, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    git(&r, &["remote", "add", "origin", bare.to_str().unwrap()]);
    std::fs::write(r.join("c.txt"), "c\n").unwrap();
    let st = rt.call("publish.status", json!({"dir": dir})).unwrap();
    assert_eq!(
        (
            st["commit"]["needed"].as_bool(),
            st["merge"]["offered"].as_bool()
        ),
        (Some(true), Some(false))
    );
    let c = rt
        .call("publish.confirm", json!({"dir": dir, "step": "commit"}))
        .unwrap()["confirmation"]
        .as_str()
        .unwrap()
        .to_string();
    std::fs::write(r.join("c.txt"), "changed after confirm\n").unwrap();
    assert_eq!(
        code(rt.call("publish.commit", json!({"confirmation": c, "message": "m"}))),
        "stale"
    );
    assert_eq!(
        code(rt.call("publish.commit", json!({"confirmation": c, "message": "m"}))),
        "not_found",
        "single use"
    );
    let c = rt
        .call("publish.confirm", json!({"dir": dir, "step": "commit"}))
        .unwrap()["confirmation"]
        .as_str()
        .unwrap()
        .to_string();
    let done = rt
        .call(
            "publish.commit",
            json!({"confirmation": c, "message": "add c"}),
        )
        .unwrap();
    let rev = done["revision"].as_str().unwrap().to_string();
    // push confirmation is bound to the revision, a non-protected branch, and the remote
    assert_eq!(code(rt.call("publish.confirm", json!({"dir": dir, "step": "push", "revision": "deadbeef", "remote": "origin", "branch": "feat"}))), "stale");
    assert_eq!(code(rt.call("publish.confirm", json!({"dir": dir, "step": "push", "revision": rev, "remote": "origin", "branch": "main"}))), "protected");
    assert_eq!(
        code(rt.call(
            "publish.confirm",
            json!({"dir": dir, "step": "push", "revision": rev, "remote": "nope", "branch": "feat"})
        )),
        "not_found"
    );
    rt.call("gate.require", json!({"dir": dir, "checks": ["test"]}))
        .unwrap();
    let pc = rt.call("publish.confirm", json!({"dir": dir, "step": "push", "revision": rev, "remote": "origin", "branch": "feat"})).unwrap()["confirmation"].as_str().unwrap().to_string();
    assert_eq!(
        code(rt.call("publish.push", json!({"confirmation": pc}))),
        "gate_not_satisfied"
    );
    rt.call(
        "gate.run",
        json!({"dir": dir, "check": "test", "argv": ["/usr/bin/true"]}),
    )
    .unwrap();
    let pc = rt.call("publish.confirm", json!({"dir": dir, "step": "push", "revision": rev, "remote": "origin", "branch": "feat"})).unwrap()["confirmation"].as_str().unwrap().to_string();
    let pushed = rt
        .call("publish.push", json!({"confirmation": pc}))
        .unwrap();
    assert_eq!(pushed["push_exit"], 0, "{pushed}");
    assert_eq!(pushed["remote_observed"]["has_revision"], true);
    let st = rt
        .call("publish.status", json!({"dir": dir, "verify_remote": true}))
        .unwrap();
    assert_eq!(
        st["remote_observed"]["has_revision"], false,
        "status reads the current branch (main), which was not pushed"
    );
}

// SEC-007
#[test]
fn credential_brokerage_injects_scoped_and_never_logs_values() {
    use std::os::unix::fs::PermissionsExt;
    let (rt, d) = rt();
    let sf = d.join("secret.txt");
    std::fs::write(&sf, "BROKERED-VALUE-123\n").unwrap();
    std::fs::set_permissions(&sf, std::fs::Permissions::from_mode(0o600)).unwrap();
    rt.call("secret.set", json!({"name": "demo", "source": {"kind": "file", "path": sf.to_str().unwrap()}, "allow": ["/usr/bin/printenv"]})).unwrap();
    assert_eq!(
        code(rt.call(
            "secret.set",
            json!({"name": "x", "source": {"kind": "file", "path": "rel"}, "allow": ["/usr/bin/a"]})
        )),
        "invalid_params"
    );
    assert!(
        !rt.call("secret.list", json!({}))
            .unwrap()
            .to_string()
            .contains("BROKERED")
    );
    let j = rt.call("secret.job", json!({"argv": ["/usr/bin/printenv", "DEMO_ENV"], "secrets": [{"name": "demo", "env": "DEMO_ENV"}]})).unwrap();
    let id = j["job"].as_str().unwrap();
    rt.call("job.wait", json!({"job": id, "timeout_ms": 5000}))
        .unwrap();
    assert!(
        rt.call("job.output", json!({"job": id})).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("BROKERED-VALUE-123"),
        "the program received it"
    );
    let seen = format!(
        "{}{}{}",
        j,
        rt.call("job.get", json!({"job": id})).unwrap(),
        serde_json::to_string(&rt.events_after(0, Duration::ZERO)).unwrap()
    );
    assert!(
        !seen.contains("BROKERED"),
        "value must not appear in results or events"
    );
    assert_eq!(
        code(rt.call(
            "secret.job",
            json!({"argv": ["/bin/echo", "x"], "secrets": [{"name": "demo", "env": "DEMO_ENV"}]})
        )),
        "denied"
    );
    std::fs::set_permissions(&sf, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        code(rt.call(
            "secret.job",
            json!({"argv": ["/usr/bin/printenv"], "secrets": [{"name": "demo", "env": "DEMO_ENV"}]})
        )),
        "secret_unavailable"
    );
    // a schedule refuses secret-looking params; the brokered path is schedulable by name
    assert_eq!(code(rt.call("schedule.add", json!({"name": "s", "action": "secret.job", "every_ms": 5000, "params": {"argv": ["/usr/bin/printenv"], "token": "abc"}}))), "invalid_params");
    assert!(rt.call("schedule.add", json!({"name": "s", "action": "secret.job", "every_ms": 5000, "params": {"argv": ["/usr/bin/printenv"], "secrets": [{"name": "demo", "env": "DEMO_ENV"}]}})).is_ok());
}

// SEC-010, SEC-013
#[test]
fn resource_and_power_measurements_are_sampled_not_invented() {
    let (rt, _d) = rt();
    let s = sh(&rt);
    let r = rt.call("resource.sessions", json!({})).unwrap();
    let row = r["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == s.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["measured"], true, "{r}");
    assert!(
        row["rss_kib"].as_u64().unwrap() > 0
            && r["at_ms"].as_u64().unwrap() > 0
            && r["source"] == "ps"
    );
    let p = rt.call("power.report", json!({"window_ms": 300})).unwrap();
    assert!(
        p["daemon_cpu_seconds"].is_number() && p["window_ms"] == 300,
        "{p}"
    );
    assert!(p["note"].as_str().unwrap().contains("not a guarantee"));
}

// SEC-015, SEC-017
#[test]
fn diagnostics_are_redacted_and_updates_are_offline() {
    let (rt, d) = rt();
    rt.call("privacy.config", json!({"redact": ["hunter2"]}))
        .unwrap();
    sh(&rt);
    let b = rt.call("diagnostics.bundle", json!({})).unwrap();
    assert_eq!(b["schema"], "seyal.diagnostics/1");
    assert!(b["version"].is_string() && b["health"].is_object());
    let text = b.to_string();
    assert!(
        !text.contains(&std::env::var("HOME").unwrap_or_else(|_| "\u{0}".into()))
            || std::env::var("HOME").unwrap().len() <= 1
    );
    assert_eq!(
        code(rt.call(
            "diagnostics.bundle",
            json!({"path": d.join("b.json").to_str().unwrap()})
        )),
        "confirm_required"
    );
    rt.call(
        "diagnostics.bundle",
        json!({"path": d.join("b.json").to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
    assert!(d.join("b.json").exists());
    let c = rt.call("update.check", json!({})).unwrap();
    assert_eq!(
        (c["network"].as_bool(), c["performed"].as_bool()),
        (Some(false), Some(false))
    );
    assert_eq!(
        rt.call("update.channel", json!({})).unwrap()["channel"],
        "stable"
    );
    assert_eq!(
        rt.call("update.channel", json!({"set": "preview"}))
            .unwrap()["channel"],
        "preview"
    );
    assert_eq!(
        code(rt.call("update.channel", json!({"set": "nightly"}))),
        "invalid_params"
    );
    let f = d.join("pkg");
    std::fs::write(&f, "abc").unwrap();
    let ok = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(
        rt.call(
            "update.verify",
            json!({"path": f.to_str().unwrap(), "sha256": ok})
        )
        .unwrap()["match"],
        true
    );
    assert_eq!(
        rt.call(
            "update.verify",
            json!({"path": f.to_str().unwrap(), "sha256": "0".repeat(64)})
        )
        .unwrap()["match"],
        false
    );
}

// SCRIPT-027, SCRIPT-028
#[test]
fn compat_shims_translate_explicitly_and_refuse_the_rest() {
    let (rt, _d) = rt();
    let call = |m: &str, argv: &[&str]| rt.call(m, json!({"shim": "compat-mux", "argv": argv}));
    let v = call(
        "compat.call",
        &["new-session", "-d", "-s", "demo", "/bin/sh"],
    )
    .unwrap();
    let sid = v["calls"][0]["result"]["session"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(v["calls"][1]["action"], "session.rename");
    assert_eq!(
        call("compat.read", &["has-session", "-t", "demo"]).unwrap()["answer"]["exists"],
        true
    );
    assert_eq!(
        call("compat.read", &["has-session", "-t", "nope"]).unwrap()["answer"]["exists"],
        false
    );
    call(
        "compat.input",
        &["send-keys", "-t", &sid, "-l", "echo shimmed"],
    )
    .unwrap();
    call("compat.input", &["send-keys", "-t", &sid, "Enter"]).unwrap();
    wait_for("echo", 5, || {
        screen(&rt, &sid).matches("shimmed").count() >= 2
    });
    let cap = call("compat.read", &["capture-pane", "-p", "-t", &sid]).unwrap();
    assert!(
        cap["calls"][0]["result"]["text"]
            .as_str()
            .unwrap()
            .contains("shimmed")
    );
    // explicit targets, supported flags only, scope tiers
    assert_eq!(
        code(call("compat.input", &["send-keys", "hello"])),
        "invalid_params"
    );
    assert_eq!(
        code(call("compat.call", &["capture-pane", "-t", &sid])),
        "unsupported_flag"
    );
    assert_eq!(
        code(call(
            "compat.call",
            &["capture-pane", "-p", "-F", "x", "-t", &sid]
        )),
        "unsupported_flag"
    );
    assert_eq!(
        code(call("compat.call", &["attach-session", "-t", &sid])),
        "unsupported"
    );
    assert_eq!(
        code(call("compat.read", &["send-keys", "-t", &sid, "x"])),
        "denied"
    );
    assert_eq!(
        code(call("compat.input", &["kill-session", "-t", &sid])),
        "denied"
    );
    assert_eq!(
        code(call("compat.call", &["new-session", "/bin/sh"])),
        "unsupported_flag"
    );
    call("compat.call", &["kill-session", "-t", &sid]).unwrap();
    // generic pane shim: same rules, status names, unsupported verbs
    let pv = rt
        .call("compat.verbs", json!({"shim": "compat-pane"}))
        .unwrap();
    assert!(
        pv["verbs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["verb"] == "agent-status")
    );
    let s = sh(&rt);
    let r = rt
        .call(
            "compat.read",
            json!({"shim": "compat-pane", "argv": ["pane-read", "--session", s]}),
        )
        .unwrap();
    assert!(r["calls"][0]["result"]["text"].is_string());
    assert_eq!(
        code(rt.call(
            "compat.read",
            json!({"shim": "compat-pane", "argv": ["pane-resurrect"]})
        )),
        "unsupported"
    );
    assert_eq!(
        code(rt.call("compat.read", json!({"shim": "other", "argv": ["x"]}))),
        "invalid_params"
    );
}

// SCRIPT-026
#[test]
fn skill_is_generated_from_the_registry_and_install_is_careful() {
    let (rt, d) = rt();
    let t = rt.call("skill.topics", json!({})).unwrap();
    assert_eq!(t["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        t["topics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["topic"] == "job")
    );
    let g = rt.call("skill.get", json!({"topic": "job"})).unwrap();
    assert!(
        g["text"].as_str().unwrap().contains("job.match") && g["external_instructions"] == false
    );
    assert_eq!(
        code(rt.call("skill.get", json!({"topic": "nonesuch"}))),
        "not_found"
    );
    let dir = d.join("skills");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), "mine").unwrap();
    assert_eq!(
        code(rt.call(
            "skill.install",
            json!({"dir": dir.to_str().unwrap(), "confirm": true})
        )),
        "refused"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
        "mine"
    );
    std::fs::remove_file(dir.join("SKILL.md")).unwrap();
    assert_eq!(
        rt.call("skill.install", json!({"dir": dir.to_str().unwrap()}))
            .unwrap()["written"],
        false
    );
    assert!(!dir.join("SKILL.md").exists());
    rt.call(
        "skill.install",
        json!({"dir": dir.to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
    assert!(
        std::fs::read_to_string(dir.join("SKILL.md"))
            .unwrap()
            .contains(env!("CARGO_PKG_VERSION"))
    );
    rt.call(
        "skill.install",
        json!({"dir": dir.to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
}

// SCRIPT-029
#[test]
fn bridge_is_transactional_and_versioned() {
    let (rt, d) = rt();
    let m = rt.call("bridge.manifest", json!({})).unwrap();
    assert!(m["experimental"] == true && m["actions"].as_array().unwrap().len() > 100);
    let f = d.join("bridge.json");
    assert_eq!(
        rt.call("bridge.install", json!({"path": f.to_str().unwrap()}))
            .unwrap()["written"],
        false
    );
    assert!(!f.exists());
    rt.call(
        "bridge.install",
        json!({"path": f.to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
    rt.call(
        "bridge.install",
        json!({"path": f.to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
    assert!(d.join("bridge.json.bak").exists());
    std::fs::write(&f, r#"{"seyal_bridge":true,"bridge_version":99}"#).unwrap();
    assert_eq!(
        code(rt.call(
            "bridge.install",
            json!({"path": f.to_str().unwrap(), "confirm": true})
        )),
        "version"
    );
    std::fs::write(&f, "foreign").unwrap();
    assert_eq!(
        code(rt.call(
            "bridge.uninstall",
            json!({"path": f.to_str().unwrap(), "confirm": true})
        )),
        "not_found"
    );
    std::fs::write(&f, r#"{"seyal_bridge":true,"bridge_version":1}"#).unwrap();
    rt.call(
        "bridge.uninstall",
        json!({"path": f.to_str().unwrap(), "confirm": true}),
    )
    .unwrap();
    assert!(
        std::fs::read_to_string(&f)
            .unwrap()
            .contains("seyal_bridge"),
        "backup restored"
    );
}

// SCRIPT-016
#[test]
fn plugin_panes_open_in_a_real_pty_only_when_approved() {
    let (rt, d) = rt();
    let dir = d.join("pl");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.json"), json!({"name": "tui", "version": "1", "panes": [{"name": "main", "description": "demo", "argv": ["/bin/sh", "-c", "echo plugin-tui-up; sleep 5"]}]}).to_string()).unwrap();
    let link = rt
        .call("plugin.link", json!({"dir": dir.to_str().unwrap()}))
        .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let pane = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        code(rt.call(
            "plugin.pane",
            json!({"plugin": "tui", "entry": "main", "pane": pane})
        )),
        "not_active"
    );
    rt.call(
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    )
    .unwrap();
    rt.call("plugin.activate", json!({"name": "tui"})).unwrap();
    assert_eq!(
        code(rt.call(
            "plugin.pane",
            json!({"plugin": "tui", "entry": "nope", "pane": pane})
        )),
        "not_found"
    );
    let r = rt
        .call(
            "plugin.pane",
            json!({"plugin": "tui", "entry": "main", "pane": pane}),
        )
        .unwrap();
    let new_pane = r["opened"]["pane"].as_str().expect("new pane").to_string();
    let sid = rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == new_pane.as_str())
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for("tui", 5, || screen(&rt, &sid).contains("plugin-tui-up"));
    rt.call(
        "compat.call",
        json!({"shim": "compat-pane", "argv": ["pane-close", "--pane", new_pane]}),
    )
    .unwrap();
}

fn fake_ssh() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("smore-ssh-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let body = "#!/bin/sh\nctl=\"\"; master=0\nwhile [ $# -gt 0 ]; do case \"$1\" in --) shift; break;; -o) case \"$2\" in ControlPath=*) ctl=\"${2#ControlPath=}\";; ControlMaster=yes) master=1;; esac; shift 2;; -O) shift 2;; -p|-i|-J) shift 2;; *) shift;; esac; done\nshift\nif [ \"$master\" = 1 ]; then touch \"$ctl\"; exit 0; fi\nexec sh -c \"$1\"\n";
        std::fs::write(d.join("ssh"), body).unwrap();
        std::fs::set_permissions(d.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once before any test in this binary reads it (callers run fake_ssh first).
        unsafe { std::env::set_var("SEYAL_SSH", d.join("ssh")) };
    });
}

// REMOTE-010, REMOTE-024
#[test]
fn server_modes_and_ssh_service_config_are_conservative() {
    use std::os::unix::fs::PermissionsExt;
    let (rt, d) = rt();
    let m = rt.call("server.modes", json!({})).unwrap();
    assert_eq!(
        (
            m["modes"]["per_user"]["supported"].as_bool(),
            m["modes"]["shared_account"]["supported"].as_bool(),
            m["modes"]["multi_user_daemon"]["supported"].as_bool()
        ),
        (Some(true), Some(false), Some(false))
    );
    let keys = d.join("authorized_keys");
    std::fs::write(&keys, "# none\n").unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        code(rt.call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap()})
        )),
        "invalid_params",
        "no keys, no service"
    );
    std::fs::write(
        &keys,
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEXAMPLEEXAMPLEEXAMPLEEXAMPLEEXAMPLEEXAMPLE test\n",
    )
    .unwrap();
    let c = rt
        .call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap()}),
        )
        .unwrap();
    let cfg = c["config"].as_str().unwrap();
    assert!(
        cfg.contains("ListenAddress 127.0.0.1")
            && cfg.contains("PasswordAuthentication no")
            && cfg.contains("AuthenticationMethods publickey")
    );
    assert_eq!(
        (
            c["listener_started"].as_bool(),
            c["public_listener"].as_bool(),
            c["applied"].as_bool()
        ),
        (Some(false), Some(false), Some(false))
    );
    assert_eq!(
        code(rt.call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap(), "listen": "0.0.0.0"})
        )),
        "denied"
    );
    assert_eq!(
        rt.call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap(), "listen": "0.0.0.0", "expose": true})
        )
        .unwrap()["public_listener"],
        true
    );
    assert_eq!(
        code(rt.call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap(), "port": 22})
        )),
        "invalid_params"
    );
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(
        code(rt.call(
            "service.ssh_config",
            json!({"authorized_keys": keys.to_str().unwrap()})
        )),
        "invalid_params"
    );
}

// REMOTE-015
#[test]
fn remote_files_open_only_on_explicit_requests() {
    fake_ssh();
    let (rt, d) = rt();
    let h = rt
        .call(
            "host.add",
            json!({"label": "f", "host": "ok.example", "user": "me"}),
        )
        .unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let remote = d.join("note.txt");
    std::fs::write(&remote, "remote bytes").unwrap();
    assert_eq!(code(rt.call("remote.fetch_open", json!({"host_id": h, "remote_path": remote.to_str().unwrap(), "origin": "terminal_output"}))), "denied");
    assert_eq!(
        code(rt.call(
            "remote.fetch_open",
            json!({"host_id": h, "remote_path": "/tmp/../etc/passwd", "origin": "explicit"})
        )),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call(
            "remote.fetch_open",
            json!({"host_id": h, "remote_path": "relative", "origin": "explicit"})
        )),
        "invalid_params"
    );
    let r = rt
        .call(
            "remote.fetch_open",
            json!({"host_id": h, "remote_path": remote.to_str().unwrap(), "origin": "explicit"}),
        )
        .unwrap();
    assert_eq!(
        (r["opened"].as_bool(), r["executed"].as_bool()),
        (Some(false), Some(false))
    );
    assert_eq!(
        std::fs::read_to_string(r["local_path"].as_str().unwrap()).unwrap(),
        "remote bytes"
    );
    assert!(r["local_path"].as_str().unwrap().contains("/more/fetched/"));
    assert_eq!(code(rt.call("remote.fetch_open", json!({"host_id": h, "remote_path": remote.to_str().unwrap(), "origin": "explicit", "open": true}))), "confirm_required");
    let script = d.join("tool.sh");
    std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
    let r = rt.call("remote.fetch_open", json!({"host_id": h, "remote_path": script.to_str().unwrap(), "origin": "explicit", "open": true, "confirm": true})).unwrap();
    assert_eq!(r["opened"], false, "scripts are never opened");
    assert!(r["open_refused"].is_string());
}

// REMOTE-017
#[test]
fn clipboard_policy_blocks_silent_exfiltration() {
    let (rt, _d) = rt();
    let req = |dir: &str, origin: &str| {
        rt.call(
            "clipboard.request",
            json!({"host": "h1", "direction": dir, "origin": origin, "text": "copied"}),
        )
        .unwrap()
    };
    assert_eq!(req("read", "osc")["decision"], "deny");
    assert_eq!(
        req("read", "explicit")["decision"],
        "deny",
        "read is deny by default"
    );
    let w = req("write", "osc");
    assert_eq!(w["decision"], "ask");
    assert!(w["note"].as_str().unwrap().contains("nothing is written"));
    assert_eq!(
        rt.call("clipboard.consent", json!({"id": w["id"], "allow": false}))
            .unwrap()["written"],
        false
    );
    let w = req("write", "osc");
    assert_eq!(
        rt.call("clipboard.consent", json!({"id": w["id"], "allow": true}))
            .unwrap()["written"],
        true
    );
    rt.call(
        "clipboard.policy",
        json!({"set": {"hosts": {"h1": {"read": "allow", "write": "deny"}}}}),
    )
    .unwrap();
    assert_eq!(req("write", "explicit")["decision"], "deny");
    assert_eq!(
        req("read", "osc")["decision"],
        "deny",
        "terminal escapes never read even when the host allows reads"
    );
    assert_eq!(req("read", "explicit")["decision"], "allow");
    assert_eq!(req("read", "explicit")["text"], "copied");
    assert_eq!(
        code(rt.call(
            "clipboard.policy",
            json!({"set": {"default": {"read": "yes", "write": "deny"}}})
        )),
        "invalid_params"
    );
}

// REMOTE-021
#[test]
fn composed_items_keep_their_execution_host() {
    fake_ssh();
    let (rt, _d) = rt();
    let h = rt
        .call(
            "host.add",
            json!({"label": "w", "host": "ok.example", "user": "me"}),
        )
        .unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let a = rt
        .call(
            "compose.attach",
            json!({"host": h, "kind": "session", "target": "s3", "title": "build"}),
        )
        .unwrap();
    assert!(a["title"].as_str().unwrap().starts_with(&h));
    assert_eq!(a["execution_host"], h.as_str());
    rt.call(
        "compose.attach",
        json!({"host": "other", "kind": "pane", "target": "p1"}),
    )
    .unwrap();
    let l = rt.call("compose.list", json!({})).unwrap();
    assert_eq!(l.as_array().unwrap().len(), 2);
    assert!(l.as_array().unwrap().iter().all(|i| {
        i["title"]
            .as_str()
            .unwrap()
            .contains(i["execution_host"].as_str().unwrap())
    }));
    assert_eq!(
        code(rt.call(
            "compose.attach",
            json!({"host": h, "kind": "tab", "target": "x"})
        )),
        "invalid_params"
    );
    let id = a["id"].as_str().unwrap();
    // the call goes through host.api; the unreachable remote daemon is reported, with the host named
    let r = rt.call("compose.call", json!({"id": id, "action": "session.read"}));
    assert!(r.is_err() || r.unwrap()["execution_host"] == h.as_str());
    rt.call("compose.detach", json!({"id": id})).unwrap();
    assert_eq!(
        rt.call("compose.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// AGT-019 (codex TOML)
#[test]
fn toml_hook_install_is_a_managed_block_and_never_shadows_user_notify() {
    let (rt, d) = rt();
    let f = d.join("config.toml");
    let original = "\r\n\r\nmodel = \"x\"\r\n\r\n[tui]\r\nfoo = 1";
    std::fs::write(&f, original).unwrap();
    let args = json!({"kind": "codex", "path": f.to_str().unwrap()});
    let dry = rt.call("integration.hook_install", args.clone()).unwrap();
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["would_change"], true);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
    let mut go = args.clone();
    go["confirm"] = json!(true);
    rt.call("integration.hook_install", go.clone()).unwrap();
    let once = std::fs::read_to_string(&f).unwrap();
    assert!(
        once.starts_with("# seyal-managed:begin\nnotify = ["),
        "{once}"
    );
    assert!(once.ends_with(original));
    let again = rt.call("integration.hook_install", go.clone()).unwrap();
    assert_eq!(again["applied"], false, "idempotent");
    assert_eq!(once, std::fs::read_to_string(&f).unwrap());
    assert!(d.join("config.toml.seyal.bak").exists());
    let mut un = go.clone();
    un["op"] = json!("uninstall");
    rt.call("integration.hook_install", un.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
    assert_eq!(
        rt.call("integration.hook_install", un.clone()).unwrap()["applied"],
        false
    );
    let embedded = format!(
        "example = '''\n{}'''\n",
        once.strip_suffix(original).unwrap()
    );
    std::fs::write(&f, &embedded).unwrap();
    assert_eq!(
        rt.call("integration.hook_install", un.clone()).unwrap()["applied"],
        false
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), embedded);

    let edited = once.replacen("/bin/sh", "/bin/true", 1);
    std::fs::write(&f, &edited).unwrap();
    assert_eq!(code(rt.call("integration.hook_install", un)), "refused");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), edited);

    // A quoted root key is still a notify entry.
    std::fs::write(&f, "\"notify\" = [\"/bin/true\"]\n").unwrap();
    assert_eq!(
        code(rt.call("integration.hook_install", go.clone())),
        "refused"
    );
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "\"notify\" = [\"/bin/true\"]\n"
    );
    // damaged block is refused untouched; wrong extension is invalid
    std::fs::write(&f, "# seyal-managed:begin\nnotify = []\n").unwrap();
    assert_eq!(
        code(rt.call("integration.hook_install", go.clone())),
        "refused"
    );
    let mut bad = go;
    bad["path"] = json!(d.join("c.json").to_str().unwrap());
    assert_eq!(
        code(rt.call("integration.hook_install", bad)),
        "invalid_params"
    );
}
