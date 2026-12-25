//! HNB-02: a checks gate runs only the command a person stored with `gate.require` (approve), a
//! caller's own argv is refused, and a gate stored before commands existed stays readable.
mod common;

use std::{path::PathBuf, process::Command, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller, Trust},
    runtime::Runtime,
};

fn state_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gc{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rt_in(d: &std::path::Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("state.json")))
}

fn repo(d: &std::path::Path) -> String {
    let w = state_dir(&format!(
        "{}-repo",
        d.file_name().unwrap().to_string_lossy()
    ));
    for args in [
        vec!["init", "-q", "--template=", "-b", "main"],
        vec!["config", "user.name", "t"],
        vec!["config", "user.email", "t@e"],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&w)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(w.join("a.txt"), "one\n").unwrap();
    for args in [vec!["add", "."], vec!["commit", "-qm", "init"]] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&w)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::canonicalize(&w).unwrap().display().to_string()
}

fn code(r: Result<Value, seyal_core::proto::ErrorBody>) -> String {
    common::code(r.expect_err("expected an error"))
}

fn as_scopes(scopes: &[&str]) -> Caller {
    Caller {
        trust: Trust::Managed,
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    }
}

fn strip_commands(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.contains_key("checks") {
                m.remove("commands");
            }
            m.values_mut().for_each(strip_commands);
        }
        Value::Array(a) => a.iter_mut().for_each(strip_commands),
        _ => {}
    }
}

#[test]
fn gate_run_runs_only_the_stored_command() {
    let d = state_dir("stored");
    let (rt, dir) = (rt_in(&d), repo(&d));
    // Names only is the old form: refused, with the way out named.
    assert_eq!(
        code(rt.call("gate.require", json!({"dir": dir, "checks": ["t"]}))),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call(
            "gate.require",
            json!({"dir": dir, "checks": ["t"], "commands": {"u": ["true"]}})
        )),
        "invalid_params"
    );
    rt.call(
        "gate.require",
        json!({"dir": dir, "checks": ["t"], "commands": {"t": ["/usr/bin/false"]}}),
    )
    .unwrap();
    // A caller's argv is refused; it cannot turn a failing gate into a passing one.
    assert_eq!(
        code(rt.call(
            "gate.run",
            json!({"dir": dir, "check": "t", "argv": ["/usr/bin/true"]})
        )),
        "invalid_params"
    );
    let run = rt
        .call("gate.run", json!({"dir": dir, "check": "t"}))
        .unwrap();
    assert_eq!(run["status"]["checks"][0]["state"], "failed", "{run}");
    assert_eq!(run["status"]["legacy"], false);
    assert_eq!(
        code(rt.call("gate.run", json!({"dir": dir, "check": "other"}))),
        "invalid_params"
    );
}

#[test]
fn setting_a_gate_needs_approve_not_control() {
    let d = state_dir("scope");
    let (rt, dir) = (rt_in(&d), repo(&d));
    let p =
        json!({"dir": dir, "checks": ["t"], "commands": {"t": ["true"]}, "allow_claimed": true});
    let control = as_scopes(&["read", "input", "task", "control"]);
    let e = access::with_caller(Some(control), || rt.call("gate.require", p.clone()));
    assert_eq!(code(e), "denied");
    // approve passes the scope gate (a repository outside the caller's roots is a separate refusal).
    let approve = as_scopes(&["read", "approve"]);
    let e = access::with_caller(Some(approve), || rt.call("gate.require", p)).unwrap_err();
    assert!(!e.message.contains("needs scope"), "{e:?}");
}

#[test]
fn a_gate_stored_without_commands_stays_readable_and_cannot_run() {
    let d = state_dir("legacy");
    let dir = repo(&d);
    let rt = rt_in(&d);
    rt.call(
        "gate.require",
        json!({"dir": dir, "checks": ["t"], "commands": {"t": ["true"]}, "allow_claimed": true}),
    )
    .unwrap();
    rt.call("gate.run", json!({"dir": dir, "check": "t"}))
        .unwrap();
    drop(rt);
    // Rewrite the store the way an older build wrote it: names only.
    let review = d.join("more/review.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&review).unwrap()).unwrap();
    strip_commands(&mut v);
    std::fs::write(&review, serde_json::to_vec(&v).unwrap()).unwrap();
    let rt = rt_in(&d);
    let s = rt.call("gate.status", json!({"dir": dir})).unwrap();
    assert_eq!(s["legacy"], true, "{s}");
    assert_eq!(
        s["checks"][0]["state"], "satisfied",
        "the old evidence still reads: {s}"
    );
    assert_eq!(
        code(rt.call("gate.run", json!({"dir": dir, "check": "t"}))),
        "not_configured"
    );
    // Manual records still work on it, and setting it again with commands ends the legacy state.
    rt.call(
        "gate.record",
        json!({"dir": dir, "check": "t", "passed": true}),
    )
    .unwrap();
    rt.call(
        "gate.require",
        json!({"dir": dir, "checks": ["t"], "commands": {"t": ["true"]}}),
    )
    .unwrap();
    assert_eq!(
        rt.call("gate.status", json!({"dir": dir})).unwrap()["legacy"],
        false
    );
}

#[test]
fn the_mcp_profile_still_runs_a_stored_gate_without_reaching_job_start() {
    // EXT-01: no profile resolves to job.start, but the step gate.run takes with the stored
    // command is not the caller's own start, so the shared profile keeps running its gates.
    let d = state_dir("profile");
    let (rt, dir) = (rt_in(&d), repo(&d));
    rt.call("files.roots", json!({"set": [dir]})).unwrap();
    rt.call(
        "gate.require",
        json!({"dir": dir, "checks": ["t"], "commands": {"t": ["/usr/bin/true"]}}),
    )
    .unwrap();
    let mut c = as_scopes(&["read", "input", "task", "control", "approve", "admin"]);
    seyal_core::profiles::find("mcp").unwrap().narrow(&mut c);
    assert!(!c.actions.as_ref().unwrap().iter().any(|a| a == "job.start"));
    let direct = access::with_caller(Some(c.clone()), || {
        rt.call("job.start", json!({"argv": ["/usr/bin/true"]}))
    });
    assert_eq!(code(direct), "denied");
    let run = access::with_caller(Some(c), || {
        rt.call("gate.run", json!({"dir": dir, "check": "t"}))
    })
    .unwrap();
    assert_eq!(run["status"]["ready"], true, "{run}");
}

#[test]
fn the_mcp_profile_cannot_run_a_program_with_isolation_run() {
    // isolation.run runs the caller's own argv, so it is neither in the profile nor lifted.
    let d = state_dir("isorun");
    let rt = rt_in(&d);
    let mut c = as_scopes(&["read", "input", "task", "control"]);
    seyal_core::profiles::find("mcp").unwrap().narrow(&mut c);
    let r = access::with_caller(Some(c), || {
        rt.call("isolation.run", json!({"argv": ["/usr/bin/true"]}))
    });
    assert_eq!(code(r), "denied");
    assert!(
        rt.call("job.list", json!({})).unwrap()["jobs"]
            .as_array()
            .is_none_or(|j| j.is_empty())
    );
}
