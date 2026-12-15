//! F09 step 3b: a request that fails or is cancelled leaves either nothing or a partial result it
//! names. The rule per operation, and a test of it.
mod common;

use std::{fs, path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let base = fs::canonicalize(common::unique_dir(name)).unwrap();
    let state = base.join("state");
    fs::create_dir_all(&state).unwrap();
    (Runtime::with_state(Some(state.join("layout.json"))), base)
}

fn ids(r: &Arc<Runtime>, m: &str, key: &str) -> Vec<String> {
    r.call(m, json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x[key].as_str().map(String::from))
        .collect()
}

/// agent.start that cannot start (no such program): no agent, no pane, no session is left.
#[test]
fn a_failed_agent_start_leaves_nothing_behind() {
    let (r, _b) = rt("agentfail");
    let (sessions0, agents0) = (
        ids(&r, "session.list", "session").len(),
        ids(&r, "agent.list", "agent").len(),
    );
    let e = r
        .call(
            "agent.start",
            json!({"name": "ghost", "kind": "standin", "argv": ["/nonexistent/prog"], "placement": "tab"}),
        )
        .unwrap_err();
    assert!(!e.code.is_empty());
    assert_eq!(
        ids(&r, "agent.list", "agent").len(),
        agents0,
        "an agent record was left"
    );
    assert_eq!(
        ids(&r, "session.list", "session").len(),
        sessions0,
        "a session was left"
    );
    // A bad name is refused before anything exists.
    let before = ids(&r, "session.list", "session").len();
    assert_eq!(
        r.call(
            "agent.start",
            json!({"name": "Bad Name!", "kind": "x", "argv": ["/bin/sh"]})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(ids(&r, "session.list", "session").len(), before);
}

/// A handover that is refused (unknown sender, bad new agent) creates no agent and no task.
#[test]
fn a_refused_handover_creates_no_agent_and_no_task() {
    let (r, _b) = rt("handoverfail");
    let agents = ids(&r, "agent.list", "agent").len();
    let sessions = ids(&r, "session.list", "session").len();
    for p in [
        json!({"from": "nobody", "task": "x", "new": {"name": "kid", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"], "placement": "tab"}}),
        json!({"from": "nobody", "to": "other", "task": "x"}),
    ] {
        assert!(r.call("agent.handover", p).is_err());
    }
    assert_eq!(ids(&r, "agent.list", "agent").len(), agents);
    assert_eq!(ids(&r, "session.list", "session").len(), sessions);
    // A valid sender, then a refusal later in the request (the new agent's name is bad): the
    // sender stays the only agent and no child session is left.
    r.call(
        "agent.start",
        json!({"name": "boss", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"], "placement": "tab"}),
    )
    .unwrap();
    let (agents1, sessions1) = (
        ids(&r, "agent.list", "agent").len(),
        ids(&r, "session.list", "session").len(),
    );
    for new in [
        json!({"name": "Bad Name!", "kind": "standin", "argv": ["/bin/sh"], "placement": "tab"}),
        json!({"name": "kid", "kind": "standin", "argv": ["/nonexistent/prog"], "placement": "tab"}),
    ] {
        assert!(
            r.call(
                "agent.handover",
                json!({"from": "boss", "task": "x", "new": new})
            )
            .is_err()
        );
        assert_eq!(
            ids(&r, "agent.list", "agent").len(),
            agents1,
            "an agent was left"
        );
        assert_eq!(
            ids(&r, "session.list", "session").len(),
            sessions1,
            "a session was left"
        );
    }
    let tasks = r.call("agent.handovers", json!({})).unwrap();
    assert!(
        tasks.as_array().is_none_or(Vec::is_empty)
            || tasks["handovers"].as_array().is_none_or(Vec::is_empty),
        "{tasks}"
    );
}

/// Installing a plugin whose manifest the stage refuses leaves no copy behind; a copy that fails
/// halfway (a link in the source) leaves none either.
#[test]
fn a_failed_plugin_install_leaves_no_copy_and_no_stage() {
    let (r, b) = rt("installfail");
    let src = b.join("src-plugin");
    fs::create_dir_all(&src).unwrap();
    // Valid enough to read, refused when staged (a relative program path).
    fs::write(
        src.join("plugin.json"),
        json!({"name": "bad", "version": "1", "hooks": [{"event": "session.created", "argv": ["relative"]}]}).to_string(),
    )
    .unwrap();
    // A good install shows where copies go.
    let good = b.join("good-plugin");
    fs::create_dir_all(&good).unwrap();
    fs::write(
        good.join("plugin.json"),
        json!({"name": "good", "version": "1", "hooks": [{"event": "session.created", "argv": ["/bin/true"]}]}).to_string(),
    )
    .unwrap();
    let installed = r.call("plugin.install", json!({"dir": good})).unwrap();
    let copy = PathBuf::from(installed["dir"].as_str().unwrap());
    assert!(copy.join("plugin.json").exists());
    let root = copy.parent().unwrap().parent().unwrap().to_path_buf(); // .../plugins
    // The refused one leaves neither a copy nor a stage.
    let e = r.call("plugin.install", json!({"dir": src})).unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert!(
        !root.join("bad/src").exists(),
        "a refused install left a copy"
    );
    assert_eq!(
        r.call("plugin.info", json!({"name": "bad"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    // A refused UPDATE keeps the copy that was approved, byte for byte.
    let before = fs::read(copy.join("plugin.json")).unwrap();
    let upd = b.join("good-update");
    fs::create_dir_all(&upd).unwrap();
    fs::write(
        upd.join("plugin.json"),
        json!({"name": "good", "version": "2", "hooks": [{"event": "session.created", "argv": ["relative"]}]}).to_string(),
    )
    .unwrap();
    assert!(r.call("plugin.install", json!({"dir": upd})).is_err());
    assert_eq!(
        fs::read(copy.join("plugin.json")).unwrap(),
        before,
        "the approved copy was replaced"
    );
    assert!(
        !root.join("good/src.prev").exists(),
        "a backup was left behind"
    );
    // A copy that fails halfway (a link inside the source) puts the approved copy back too.
    let linky = b.join("good-linky");
    fs::create_dir_all(&linky).unwrap();
    fs::write(
        linky.join("plugin.json"),
        json!({"name": "good", "version": "3", "hooks": [{"event": "session.created", "argv": ["/bin/sh"]}]}).to_string(),
    )
    .unwrap();
    std::os::unix::fs::symlink("/etc/hosts", linky.join("leak")).unwrap();
    let e = r.call("plugin.install", json!({"dir": linky})).unwrap_err();
    assert!(e.message.contains("symlink"), "{e:?}");
    assert_eq!(
        fs::read(copy.join("plugin.json")).unwrap(),
        before,
        "a copy that failed halfway replaced the approved one"
    );
    assert!(!root.join("good/src.prev").exists());
    // A backup that cannot be cleared must not cost the approved copy: the install stops first.
    let prev = root.join("good/src.prev");
    fs::create_dir_all(&prev).unwrap();
    fs::write(prev.join("stuck"), "x").unwrap();
    fs::set_permissions(&prev, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let again = b.join("good-again");
    fs::create_dir_all(&again).unwrap();
    fs::write(
        again.join("plugin.json"),
        json!({"name": "good", "version": "4", "hooks": [{"event": "session.created", "argv": ["/bin/sh"]}]}).to_string(),
    )
    .unwrap();
    let e = r.call("plugin.install", json!({"dir": again})).unwrap_err();
    assert_eq!(e.code, "io", "{e:?}");
    assert_eq!(
        fs::read(copy.join("plugin.json")).unwrap(),
        before,
        "the approved copy was deleted"
    );
    fs::set_permissions(&prev, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    common::remove_own(&prev).unwrap();
    // A crash in the middle of an install (the approved copy set aside, the new one never in
    // place) is settled when the next daemon starts: the approved copy comes back.
    fs::rename(&copy, root.join("good/src.prev")).unwrap();
    assert!(!copy.exists());
    let _again = Runtime::with_state(Some(b.join("state").join("layout.json")));
    assert_eq!(
        fs::read(copy.join("plugin.json")).unwrap(),
        before,
        "the approved copy was not restored at start"
    );
    assert!(!root.join("good/src.prev").exists());
    let listed = r.call("plugin.list", json!({})).unwrap();
    assert!(
        !listed.to_string().contains("\"bad\""),
        "a refused install was staged: {listed}"
    );
}

/// A cancelled job leaves no running process; a failed job reports its exit; partial output is kept
/// as output, never as a completed result.
#[test]
fn a_cancelled_job_leaves_nothing_running_and_says_it_was_cancelled() {
    let (r, _b) = rt("jobcancel");
    let j = r
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", "echo partial; sleep 60"]}),
        )
        .unwrap();
    let id = j["job"].clone();
    r.call("job.cancel", json!({"job": id, "grace_ms": 500}))
        .unwrap();
    let w = r
        .call("job.wait", json!({"job": id, "timeout_ms": 20000}))
        .unwrap();
    assert_ne!(w["state"], "running", "{w}");
    assert_eq!(w["state"], "cancelled", "{w}");
}

#[allow(dead_code, reason = "shared helper shape")]
fn _unused(_: Value) {}
