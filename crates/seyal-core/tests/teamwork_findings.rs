//! Audit findings in the Teamwork area: caller identity for holds, mail and senders, provenance of
//! thread entries, outcome counters, depth and fan-out limits for every spawn, and fans that a
//! read-scope caller must not advance.
mod common;

use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

const STANDIN: &str =
    "echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A caller with the working scopes but not `approve`: automation, not a person.
fn automation() -> Caller {
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c
}

fn as_automation(
    r: &Arc<Runtime>,
    m: &str,
    p: Value,
) -> Result<Value, seyal_core::proto::ErrorBody> {
    access::with_caller(Some(automation()), || r.call(m, p))
}

fn start(
    r: &Arc<Runtime>,
    name: &str,
    parent: Option<&str>,
) -> Result<Value, seyal_core::proto::ErrorBody> {
    let mut p = json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN],
        "placement": "tab"});
    if let Some(par) = parent {
        p["parent"] = json!(par);
    }
    r.call("agent.start", p)
}

#[test]
fn agent_start_with_a_parent_is_held_to_the_depth_and_fanout_limits() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "a0", "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab"}),
    );
    let mut parent = "a0".to_string();
    for d in 1..=3 {
        let n = format!("a{d}");
        start(&r, &n, Some(&parent)).unwrap_or_else(|e| panic!("depth {d}: {}", e.message));
        parent = n;
    }
    let e = start(&r, "too-deep", Some(&parent)).unwrap_err();
    assert_eq!(e.code, "limit_depth", "{}", e.message);
    ok(
        &r,
        "agent.start",
        json!({"name": "wide", "kind": "standin", "argv": ["/bin/sh", "-c", STANDIN], "placement": "tab"}),
    );
    for i in 0..8 {
        start(&r, &format!("w{i}"), Some("wide"))
            .unwrap_or_else(|e| panic!("child {i}: {}", e.message));
    }
    let e = start(&r, "w9", Some("wide")).unwrap_err();
    assert_eq!(e.code, "limit_fanout", "{}", e.message);
}

#[test]
fn another_holders_hold_is_not_cleared_or_taken_by_automation() {
    let r = Runtime::new();
    start(&r, "h", None).unwrap();
    ok(&r, "agent.attach", json!({"agent": "h", "holder": "alice"}));
    for p in [
        json!({"agent": "h"}),
        json!({"agent": "h", "holder": "mallory"}),
    ] {
        let e = as_automation(&r, "agent.release", p).unwrap_err();
        assert_eq!(e.code, "denied", "{}", e.message);
        assert!(
            !e.message.contains("alice"),
            "the holder is not echoed: {}",
            e.message
        );
    }
    let e = as_automation(
        &r,
        "agent.attach",
        json!({"agent": "h", "holder": "mallory", "takeover": true}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    // The holder itself may release; a person may release anyone's.
    assert_eq!(
        as_automation(
            &r,
            "agent.release",
            json!({"agent": "h", "holder": "alice"})
        )
        .unwrap()["released"],
        true
    );
    ok(&r, "agent.attach", json!({"agent": "h", "holder": "bob"}));
    assert_eq!(
        ok(&r, "agent.release", json!({"agent": "h"}))["released"],
        true
    );
}

#[test]
fn automation_appends_only_reported_entries_and_acks_only_its_own_mail() {
    let r = Runtime::new();
    start(&r, "m", None).unwrap();
    let append = |source: &str| {
        as_automation(
            &r,
            "thread.append",
            json!({"agent": "m", "source": source, "role": "reply", "text": "x"}),
        )
    };
    append("reported").unwrap();
    for source in ["observed", "typed"] {
        assert_eq!(append(source).unwrap_err().code, "denied", "{source}");
    }
    // A person may still record what was observed.
    ok(
        &r,
        "thread.append",
        json!({"agent": "m", "source": "observed", "role": "reply", "text": "x"}),
    );
    let e = as_automation(&r, "agent.mail_ack", json!({"agent": "m", "ids": [1]})).unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    ok(&r, "agent.mail_ack", json!({"agent": "m", "ids": [1]}));
}

#[test]
fn automation_cannot_send_as_another_agent_or_zero_the_failure_count() {
    let r = Runtime::new();
    start(&r, "boss", None).unwrap();
    start(&r, "peer", None).unwrap();
    for (m, p) in [
        (
            "agent.handover",
            json!({"from": "boss", "to": "peer", "task": "t"}),
        ),
        (
            "agent.task",
            json!({"from": "boss", "to": "peer", "task": "t"}),
        ),
    ] {
        let e = as_automation(&r, m, p).unwrap_err();
        assert_eq!(e.code, "denied", "{m}: {}", e.message);
    }
    ok(
        &r,
        "dispatch.report_outcome",
        json!({"task": "x", "ok": false}),
    );
    let after_ok = as_automation(
        &r,
        "dispatch.report_outcome",
        json!({"task": "x", "ok": true}),
    )
    .unwrap();
    assert_eq!(after_ok["consecutive_failures"], 1, "{after_ok}");
    let person = ok(
        &r,
        "dispatch.report_outcome",
        json!({"task": "x", "ok": true}),
    );
    assert_eq!(person["consecutive_failures"], 0, "{person}");
}

/// A dispatch.policy call that is refused after it would have set auto mode must not leave auto
/// mode live in memory: the change is uncommitted, yet auto_tick reads live memory.
#[test]
fn a_refused_auto_policy_change_leaves_the_mode_unchanged() {
    let r = Runtime::new();
    // May set dispatch policy (admin) but may not approve unattended launches (no control).
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "admin"]
        .map(String::from)
        .to_vec();
    let e = access::with_caller(Some(c), || {
        r.call(
            "dispatch.policy",
            json!({"mode": "auto", "confirm": true, "preset": {"kind": "standin"}}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert_eq!(
        ok(&r, "dispatch.status", json!({}))["policy"]["mode"],
        "manual",
        "a refused change must not leave auto mode live"
    );
}

fn repo(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sytwf-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let git = |a: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&d)
                .args(a)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "--template=", "-b", "main"]);
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(d.join("a.txt"), "x\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "init"]);
    d
}

#[test]
fn a_read_scope_fan_status_launches_nothing_and_a_control_caller_does() {
    let r = Runtime::new();
    let d = repo("fan");
    let release = d.join("release-first-attempt");
    let f = ok(
        &r,
        "fan.start",
        json!({"id": "fx", "repo": d, "prompt": "p", "max_parallel": 1,
            "attempts": [{"kind": "fake", "argv": ["sh", "-c",
                "while [ ! -e \"$1\" ]; do sleep 0.05; done", "standin", release]},
                         {"kind": "fake", "argv": ["sh", "-c", "sleep 30"]}]}),
    );
    assert_eq!(f["attempts"][1]["status"], "pending", "{f}");
    // Release the first worker only after fan.start returned. Wait for actual exit evidence
    // before checking that a read-only caller cannot use the free slot.
    std::fs::write(&release, "").unwrap();
    let first = &f["attempts"][0]["agent"];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let sampled = r.call("agent.get", json!({"agent":first}));
        if matches!(&sampled, Ok(v) if v["process"]["exited"] == true)
            || matches!(&sampled, Err(e) if e.code == "not_found")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not exit: {sampled:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut read = Caller::full();
    read.scopes = vec!["read".into()];
    for m in ["fan.status", "fan.compare"] {
        let v = access::with_caller(Some(read.clone()), || r.call(m, json!({"id": "fx"}))).unwrap();
        assert_eq!(
            v["attempts"][1]["status"], "pending",
            "{m} must not launch: {v}"
        );
    }
    let v = ok(&r, "fan.status", json!({"id": "fx"}));
    assert_eq!(v["attempts"][1]["status"], "started", "{v}");
}
