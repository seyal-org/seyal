//! Consent hardening: the config file cannot change a consent setting without a person's yes, and
//! a program inside a pane holds at most what its pane token holds, whatever it presents.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    client::Client,
    runtime::Runtime,
    server,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syconsent-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runtime(d: &Path) -> Arc<Runtime> {
    let r = Runtime::with_state(Some(d.join("layout.json")));
    // Most tests exercise file consent starting from the historical off preference.
    ok(
        &r,
        "settings.set",
        json!({"key":"mcp.grant", "value":false}),
    );
    r
}

#[test]
fn fresh_install_gets_shared_mcp_profile_but_existing_empty_store_keeps_legacy_opt_out() {
    let fresh = dir("mcp-fresh-default");
    let r = Runtime::with_state(Some(fresh.join("layout.json")));
    assert_eq!(value(&r, "mcp.grant"), true);
    drop(r);

    let existing = dir("mcp-existing-empty");
    std::fs::write(existing.join("layout.json"), "{}").unwrap();
    let r = Runtime::with_state(Some(existing.join("layout.json")));
    assert_eq!(value(&r, "mcp.grant"), false);
    drop(r);
    let r = Runtime::with_state(Some(existing.join("layout.json")));
    assert_eq!(value(&r, "mcp.grant"), false);
}

#[test]
fn settings_deletion_keeps_approved_mcp_value_before_and_after_restart() {
    let d = dir("mcp-delete-settings");
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(
        &r,
        "settings.set",
        json!({"key":"mcp.grant", "value":false}),
    );
    ok(
        &r,
        "privacy.delete",
        json!({"what":["settings"], "confirm":"delete"}),
    );
    assert_eq!(value(&r, "mcp.grant"), false);
    drop(r);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(value(&r, "mcp.grant"), false);
    ok(
        &r,
        "privacy.delete",
        json!({"what":["settings"], "confirm":"delete"}),
    );
    let events_before_reset = ok(&r, "events.poll", json!({"after": 0}));
    let count_before_reset = events_before_reset
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "settings.changed" && event["data"]["key"] == "mcp.grant")
        .count();
    ok(&r, "settings.reset", json!({"key":"mcp.grant"}));
    assert_eq!(
        value(&r, "mcp.grant"),
        true,
        "a person's explicit reset uses the current default"
    );
    let events_after_reset = ok(&r, "events.poll", json!({"after": 0}));
    let count_after_reset = events_after_reset
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "settings.changed" && event["data"]["key"] == "mcp.grant")
        .count();
    assert_eq!(count_after_reset, count_before_reset + 1);
    ok(&r, "settings.reset", json!({"key":"mcp.grant"}));
    let events_after_noop = ok(&r, "events.poll", json!({"after": 0}));
    assert_eq!(
        events_after_noop
            .as_array()
            .unwrap()
            .iter()
            .filter(
                |event| event["kind"] == "settings.changed" && event["data"]["key"] == "mcp.grant"
            )
            .count(),
        count_after_reset,
        "resetting the effective default again emits no duplicate change"
    );
}

#[test]
fn explicit_mcp_choice_survives_restart_in_both_directions() {
    for choice in [true, false] {
        let d = dir(if choice {
            "mcp-restart-on"
        } else {
            "mcp-restart-off"
        });
        let path = d.join("layout.json");
        let r = Runtime::with_state(Some(path.clone()));
        assert_eq!(value(&r, "mcp.grant"), true);
        ok(
            &r,
            "settings.set",
            json!({"key":"mcp.grant", "value":choice}),
        );
        drop(r);
        let r = Runtime::with_state(Some(path));
        assert_eq!(value(&r, "mcp.grant"), choice);
    }
}

#[test]
fn incomplete_or_invalid_legacy_consent_record_fails_closed_to_off() {
    for replacement in [None, Some(json!("bad"))] {
        let d = dir("mcp-partial-record");
        let path = d.join("layout.json");
        let r = Runtime::with_state(Some(path.clone()));
        ok(
            &r,
            "settings.set",
            json!({"key":"mcp.grant", "value":false}),
        );
        drop(r);
        let sf = d.join("settings.json");
        let mut envelope: Value = serde_json::from_slice(&std::fs::read(&sf).unwrap()).unwrap();
        envelope["data"]
            .as_object_mut()
            .unwrap()
            .remove("mcp.grant");
        let approved = envelope["data"]["_consent"]["approved"]
            .as_object_mut()
            .unwrap();
        match replacement {
            Some(v) => {
                approved.insert("mcp.grant".into(), v);
            }
            None => {
                approved.remove("mcp.grant");
            }
        }
        std::fs::write(&sf, envelope.to_string()).unwrap();
        let r = Runtime::with_state(Some(path));
        assert_eq!(value(&r, "mcp.grant"), false);
    }
}

#[test]
fn approved_consent_record_wins_over_a_conflicting_stored_mcp_value() {
    let d = dir("mcp-consent-authority");
    let path = d.join("layout.json");
    let r = Runtime::with_state(Some(path.clone()));
    ok(
        &r,
        "settings.set",
        json!({"key":"mcp.grant", "value":false}),
    );
    drop(r);
    let sf = d.join("settings.json");
    let mut envelope: Value = serde_json::from_slice(&std::fs::read(&sf).unwrap()).unwrap();
    envelope["data"]["mcp.grant"] = json!(true);
    std::fs::write(&sf, envelope.to_string()).unwrap();
    let r = Runtime::with_state(Some(path));
    assert_eq!(value(&r, "mcp.grant"), false);
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn value(r: &Arc<Runtime>, key: &str) -> Value {
    ok(r, "settings.get", json!({"key": key}))["value"].clone()
}

/// Writes the config file and reloads it as the watcher does (no caller attached).
fn edit(r: &Arc<Runtime>, file: &Path, text: &str) -> Value {
    std::fs::write(file, text).unwrap();
    ok(r, "config.reload", json!({"path": file}))
}

fn pending(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "request.list", json!({"status": "pending"}))
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// A runtime whose first reload has adopted what is in force (an existing user's state).
fn adopted(name: &str) -> (Arc<Runtime>, PathBuf, PathBuf) {
    let d = dir(name);
    let r = runtime(&d);
    let f = d.join("config.toml");
    edit(&r, &f, "version = 1\n[term]\nfont_size = 14\n");
    (r, d, f)
}

const SNAP_ON: &str = "version = 1\n[timeline]\nsnapshots = true\n";
const SNAP_OFF: &str = "version = 1\n[timeline]\nsnapshots = false\n";

fn agent() -> Caller {
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c
}

#[test]
fn a_file_change_to_a_consent_setting_is_held_until_a_person_approves() {
    let (r, _d, f) = adopted("hold");
    let out = edit(&r, &f, SNAP_ON);
    assert_eq!(value(&r, "timeline.snapshots"), false, "{out}");
    let asks = pending(&r);
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!(asks[0]["kind"], "approve");
    let title = asks[0]["title"].as_str().unwrap();
    assert!(
        title.starts_with("The config file changes") && title.ends_with("Apply this change?"),
        "{title}"
    );
    let issues = ok(&r, "config.issues", json!({}));
    assert!(
        issues["issues"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with("held for approval"),
        "{issues}"
    );
    let check = ok(&r, "config.check", json!({"path": f}));
    assert_eq!(check["held"][0]["key"], "timeline.snapshots", "{check}");
    // Asking again with the same content does not ask twice.
    edit(&r, &f, &format!("{SNAP_ON}# touched\n"));
    assert_eq!(pending(&r).len(), 1);
    ok(
        &r,
        "request.answer",
        json!({"id": asks[0]["id"], "approve": true}),
    );
    assert_eq!(value(&r, "timeline.snapshots"), true);
    assert_eq!(ok(&r, "config.issues", json!({}))["count"], 0);
    // The approved value is the baseline: the same file asks nothing more.
    edit(&r, &f, &format!("{SNAP_ON}# again\n"));
    assert!(pending(&r).is_empty());
}

#[test]
fn a_no_keeps_the_value_and_the_same_file_does_not_ask_again() {
    let (r, _d, f) = adopted("deny");
    edit(&r, &f, SNAP_ON);
    let id = pending(&r)[0]["id"].clone();
    ok(&r, "request.answer", json!({"id": id, "approve": false}));
    assert_eq!(value(&r, "timeline.snapshots"), false);
    edit(&r, &f, &format!("{SNAP_ON}# touched\n"));
    assert!(pending(&r).is_empty(), "the same value must not re-prompt");
    let issues = ok(&r, "config.issues", json!({}));
    assert!(
        issues["issues"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with("not applied"),
        "{issues}"
    );
    // A different value asks again.
    edit(
        &r,
        &f,
        "version = 1\n[timeline]\nsnapshots = true\nscope = \"all\"\n",
    );
    assert_eq!(pending(&r).len(), 1, "snapshots was declined; scope is new");
    // A cancelled request counts as a no.
    let scope = pending(&r).remove(0);
    ok(&r, "request.cancel", json!({"id": scope["id"]}));
    assert_eq!(value(&r, "timeline.scope"), "agents");
    edit(
        &r,
        &f,
        "version = 1\n[timeline]\nsnapshots = true\nscope = \"all\"\n# touched\n",
    );
    assert!(pending(&r).is_empty());
}

#[test]
fn every_consent_key_is_held() {
    let (r, _d, f) = adopted("every");
    let text = "version = 1\n[mcp]\ngrant = true\n[update]\nauto_check = true\nrelease_source = \"https://example.invalid/r\"\n[timeline]\nstates = false\nsnapshots = true\nscope = \"all\"\nsnapshot_interval_secs = 7\npane_bytes = 70000\ntotal_bytes = 300000\nmax_age_mins = 5\n[agents]\napproval_rules = '[{\"decision\":\"deny\"}]'\n";
    let keys = [
        "mcp.grant",
        "agents.approval_rules",
        "update.auto_check",
        "update.release_source",
        "timeline.states",
        "timeline.snapshots",
        "timeline.scope",
        "timeline.snapshot_interval_secs",
        "timeline.pane_bytes",
        "timeline.total_bytes",
        "timeline.max_age_mins",
    ];
    let before: Vec<Value> = keys.iter().map(|k| value(&r, k)).collect();
    edit(&r, &f, text);
    for (k, v) in keys.iter().zip(&before) {
        assert_eq!(&value(&r, k), v, "{k} changed without approval");
    }
    assert_eq!(pending(&r).len(), 11);
    // Reloading the file as an agent changes nothing either, and does not ask twice.
    access::with_caller(Some(agent()), || {
        ok(&r, "config.reload", json!({"path": f}));
    });
    assert_eq!(pending(&r).len(), 11);
}

#[test]
fn removing_a_line_is_held_too_and_other_settings_apply_as_before() {
    let (r, _d, f) = adopted("remove");
    edit(&r, &f, SNAP_ON);
    let id = pending(&r)[0]["id"].clone();
    ok(&r, "request.answer", json!({"id": id, "approve": true}));
    let out = edit(&r, &f, "version = 1\n[term]\nfont_size = 19\n");
    assert_eq!(
        value(&r, "term.font_size"),
        19,
        "non-consent key applies: {out}"
    );
    assert_eq!(value(&r, "timeline.snapshots"), true, "kept until approved");
    let asks = pending(&r);
    assert_eq!(asks.len(), 1);
    ok(
        &r,
        "request.answer",
        json!({"id": asks[0]["id"], "approve": true}),
    );
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

#[test]
fn a_held_change_is_still_held_after_a_restart_and_a_no_is_remembered() {
    let (r, d, f) = adopted("restart");
    edit(&r, &f, SNAP_ON);
    assert_eq!(pending(&r).len(), 1);
    drop(r);
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "timeline.snapshots"), false);
    let id = pending(&r)[0]["id"].clone();
    ok(&r, "request.answer", json!({"id": id, "approve": false}));
    drop(r);
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert!(pending(&r).is_empty(), "a remembered no survives a restart");
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

#[test]
fn a_persons_own_change_updates_the_baseline_and_settles_a_held_ask() {
    let (r, _d, f) = adopted("own");
    ok(
        &r,
        "settings.set",
        json!({"key": "timeline.snapshots", "value": true}),
    );
    edit(&r, &f, SNAP_ON);
    assert!(
        pending(&r).is_empty(),
        "the file now matches what was approved"
    );
    // A held ask for a value the person then replaces by their own is withdrawn.
    edit(&r, &f, SNAP_OFF);
    assert_eq!(pending(&r).len(), 1);
    ok(
        &r,
        "settings.set",
        json!({"key": "timeline.snapshots", "value": false}),
    );
    assert!(pending(&r).is_empty());
    // Reset counts as the person's choice too.
    ok(
        &r,
        "settings.set",
        json!({"key": "timeline.scope", "value": "all"}),
    );
    ok(&r, "settings.reset", json!({"key": "timeline.scope"}));
    edit(
        &r,
        &f,
        "version = 1\n[timeline]\nsnapshots = false\nscope = \"agents\"\n",
    );
    assert!(pending(&r).is_empty());
}

#[test]
fn an_agent_cannot_answer_a_held_change_or_apply_it_directly() {
    let (r, _d, f) = adopted("agent");
    edit(&r, &f, SNAP_ON);
    let id = pending(&r)[0]["id"].clone();
    let denied = access::with_caller(Some(agent()), || {
        r.call("request.answer", json!({"id": id, "approve": true}))
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    let denied = access::with_caller(Some(agent()), || {
        r.call(
            "settings.set",
            json!({"key": "timeline.snapshots", "value": true}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

// ---- the socket: who is a pane's own program ------------------------------------------------

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = common::unique_socket("ch");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

const TRY: &str = r#"{"key":"timeline.snapshots","value":true}"#;
const STRIP: &str = "env -u SEYAL_PANE_TOKEN -u SEYAL_TOKEN";

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// One `seyalctl` call from inside a pane's shell, recording its text and exit code.
fn attempt(ctl: &str, out: &Path, name: &str, prefix: &str, action: &str, params: &str) -> String {
    let o = out.display();
    format!("{prefix} {ctl} {action} '{params}' >{o}/{name}.out 2>&1; echo $? >{o}/{name}.rc;")
}

#[test]
fn a_program_in_a_pane_is_capped_whatever_it_presents_and_an_outside_client_is_not() {
    let d = dir("pane");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let a = |name: &str, prefix: &str| attempt(ctl, &out, name, prefix, "settings.set", TRY);
    // With the pane's token, stripped of it, from a nested subshell, a background job, `nohup`,
    // and a program whose parent has already exited.
    let own = format!(
        "{STRIP} {ctl} --json session.read \"{{\\\"session\\\":\\\"$SEYAL_SESSION\\\"}}\" >{o}/read.out 2>&1; echo $? >{o}/read.rc;",
        o = out.display()
    );
    let script = format!(
        "export SEYAL_SOCKET={sock}; {token} {stripped} ( {sub} ) ; ( {bg} ) & ( {nohup} ) & ( ( {orphan} ) & ) ; {own} wait; sleep 60",
        sock = sock.display(),
        token = a("token", ""),
        stripped = a("stripped", STRIP),
        sub = a("subshell", STRIP),
        bg = a("background", STRIP),
        nohup = a("nohup", &format!("{STRIP} nohup")),
        orphan = a("orphan", STRIP),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    let names = [
        "token",
        "stripped",
        "subshell",
        "background",
        "nohup",
        "orphan",
    ];
    for name in names.iter().chain(&["read"]) {
        until(name, || {
            Some(read(&out.join(format!("{name}.rc")))).filter(|t| !t.is_empty())
        });
    }
    for name in names {
        let rc = read(&out.join(format!("{name}.rc")));
        let text = read(&out.join(format!("{name}.out")));
        assert_eq!(rc.trim(), "4", "{name} was not denied: {text}");
    }
    let text = read(&out.join("stripped.out"));
    let recovery = text.find(
        "Run the command from a terminal outside Seyal, or make the change in the Seyal window.",
    );
    let tool_hint = text.find("SEYAL_PANE_TOKEN");
    assert!(
        matches!((recovery, tool_hint), (Some(recovery), Some(hint)) if recovery < hint),
        "the recovery advice comes before the tool hint: {text}"
    );
    let text = read(&out.join("token.out"));
    assert!(text.contains("outside Seyal"), "{text}");
    assert!(!text.contains("SEYAL_PANE_TOKEN"), "{text}");
    assert_eq!(
        read(&out.join("read.rc")).trim(),
        "0",
        "it may still read its own pane: {}",
        read(&out.join("read.out"))
    );
    assert_eq!(value(&r, "timeline.snapshots"), false);
    // Not in a pane: this test's own connection keeps every scope.
    let mut outside = Client::connect(&sock).unwrap();
    outside
        .call(
            "settings.set",
            json!({"key": "timeline.snapshots", "value": true}),
        )
        .unwrap();
    assert_eq!(value(&r, "timeline.snapshots"), true);
}

#[test]
fn a_pane_program_cannot_approve_close_panes_or_use_a_stripped_environment() {
    let d = dir("pane2");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let req = ok(
        &r,
        "request.create",
        json!({"kind": "approve", "title": "x"}),
    );
    let other = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    );
    let answer = json!({"id": req["id"], "approve": true}).to_string();
    let close = json!({"pane": other["pane"]}).to_string();
    let script = format!(
        "export SEYAL_SOCKET={sock}; {a} {b} sleep 60",
        sock = sock.display(),
        a = attempt(ctl, &out, "answer", STRIP, "request.answer", &answer),
        b = attempt(ctl, &out, "close", STRIP, "pane.close", &close),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    for name in ["answer", "close"] {
        until(name, || {
            Some(read(&out.join(format!("{name}.rc")))).filter(|t| !t.is_empty())
        });
        assert_eq!(
            read(&out.join(format!("{name}.rc"))).trim(),
            "4",
            "{name}: {}",
            read(&out.join(format!("{name}.out")))
        );
    }
    assert_eq!(pending(&r).len(), 1, "the request still waits for a person");
}

#[test]
fn a_program_a_job_started_may_only_read() {
    let d = dir("job");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let script = format!(
        "export SEYAL_SOCKET={sock}; {set} {list}",
        sock = sock.display(),
        set = attempt(ctl, &out, "set", "", "settings.set", TRY),
        list = attempt(ctl, &out, "list", "", "session.list", "{}"),
    );
    ok(&r, "job.start", json!({"argv": ["/bin/sh", "-c", script]}));
    for name in ["set", "list"] {
        until(name, || {
            Some(read(&out.join(format!("{name}.rc")))).filter(|t| !t.is_empty())
        });
    }
    assert_eq!(
        read(&out.join("set.rc")).trim(),
        "4",
        "{}",
        read(&out.join("set.out"))
    );
    assert_eq!(
        read(&out.join("list.rc")).trim(),
        "0",
        "{}",
        read(&out.join("list.out"))
    );
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

// ---- a valid token keeps exactly its scopes from inside a pane ------------------------------

/// The same calls with the pane's own token from inside the pane's process tree and from outside
/// it (where the token alone has always decided): every result must be the same.
#[test]
fn a_valid_token_keeps_its_scopes_inside_a_pane_for_seyalctl_and_the_mcp_adapter() {
    use std::io::Write;
    let d = dir("parity");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let mcp = env!("CARGO_BIN_EXE_seyal-mcp");
    let work = d.join("w");
    for sub in ["reqs", "mcp", "out"] {
        std::fs::create_dir_all(work.join(sub)).unwrap();
    }
    // Room for both runs, so the pane's spawn quota does not make the second run differ.
    ok(
        &r,
        "settings.set",
        json!({"key": "agents.spawn_max_children", "value": 64}),
    );
    let other = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 90"]}),
    );
    let script = format!(
        "export SEYAL_SOCKET={sock}; cd {w}; printenv SEYAL_PANE_TOKEN > tok; echo \"$SEYAL_PANE $SEYAL_SESSION\" > ids; \
         while [ ! -f go ]; do sleep 0.1; done; \
         for f in reqs/*.act; do n=${{f#reqs/}}; n=${{n%.act}}; {ctl} --json $(cat $f) \"$(cat reqs/$n.json)\" > out/$n.out 2>&1; echo $? > out/$n.rc; done; \
         for f in mcp/in_*.json; do n=${{f#mcp/}}; n=${{n%.json}}; {mcp} < $f > out/$n.mcp 2>/dev/null; echo ok > out/$n.mcpdone; done; \
         touch finished; sleep 90",
        sock = sock.display(),
        w = work.display()
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    let ids = until("pane ids", || {
        Some(read(&work.join("ids"))).filter(|t| t.trim().contains(' '))
    });
    let (pane, session) = ids.trim().split_once(' ').unwrap();
    let token = until("token", || {
        Some(read(&work.join("tok")).trim().to_owned()).filter(|t| !t.is_empty())
    });
    let sleeper = json!(["/bin/sh", "-c", "sleep 60"]);
    let calls = |tag: &str| -> Vec<(String, String, Value)> {
        vec![
            (
                "pane_new",
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "exit 0"]}),
            ),
            ("session_read", "session.read", json!({"session": session})),
            (
                "pane_report",
                "pane.report",
                json!({"pane": pane, "state": "working"}),
            ),
            (
                "request_create",
                "request.create",
                json!({"kind": "approve", "title": "hook asks"}),
            ),
            (
                "approval_request",
                "approval.request",
                json!({"action": "session.close", "params": {"session": session}}),
            ),
            (
                "settings_set",
                "settings.set",
                json!({"key": "timeline.snapshots", "value": true}),
            ),
            (
                "request_answer",
                "request.answer",
                json!({"id": "r1", "approve": true}),
            ),
            (
                "pane_close_other",
                "pane.close",
                json!({"pane": other["pane"]}),
            ),
            ("agent_list", "agent.list", json!({})),
        ]
        .into_iter()
        .map(|(n, a, p)| (format!("{tag}_{n}"), a.to_owned(), p))
        .collect()
    };
    let tools = |tag: &str| -> Vec<(String, String, Value)> {
        vec![
            ("mcp_pane_new", "seyal_pane_new", json!({"argv": sleeper})),
            ("mcp_run_command", "seyal_run_command", json!({"command": "true", "timeout_ms": 20000})),
            ("mcp_session_list", "seyal_session_list", json!({})),
            ("mcp_session_read", "seyal_session_read", json!({"session": session})),
            ("mcp_pane_split", "seyal_pane_split", json!({"pane": pane, "dir": "right", "argv": sleeper})),
            (
                "mcp_agent_start",
                "seyal_agent_start",
                json!({"name": format!("ag-{tag}"), "kind": "standin", "argv": sleeper, "placement": "tab"}),
            ),
            ("mcp_agent_list", "seyal_agent_list", json!({})),
        ]
        .into_iter()
        .map(|(n, a, p)| (format!("{tag}_{n}"), a.to_owned(), p))
        .collect()
    };
    let line = |tool: &str, args: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":args}})
            .to_string()
    };
    for (n, a, p) in calls("in") {
        std::fs::write(work.join(format!("reqs/{n}.act")), a).unwrap();
        std::fs::write(work.join(format!("reqs/{n}.json")), p.to_string()).unwrap();
    }
    for (n, a, p) in tools("in") {
        std::fs::write(work.join(format!("mcp/{n}.json")), line(&a, &p)).unwrap();
    }
    std::fs::write(work.join("go"), "").unwrap();
    until("the pane's calls", || {
        work.join("finished").exists().then_some(())
    });
    // The same calls from outside the pane tree, with the same token.
    let outside_env = |c: &mut std::process::Command| {
        c.env("SEYAL_SOCKET", &sock)
            .env("SEYAL_PANE", pane)
            .env("SEYAL_PANE_TOKEN", &token)
            .env_remove("SEYAL_TOKEN")
            .env_remove("SEYAL_SCOPES");
    };
    let mut table = vec![];
    for ((_, a, p), (n, ..)) in calls("out").into_iter().zip(calls("in")) {
        let mut c = std::process::Command::new(ctl);
        outside_env(&mut c);
        let out = c.args(["--json", &a, &p.to_string()]).output().unwrap();
        let inside = read(&work.join(format!("out/{n}.rc"))).trim().to_owned();
        if inside != out.status.code().unwrap_or(-1).to_string() {
            eprintln!(
                "OUT {n}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        table.push((n, inside, out.status.code().unwrap_or(-1).to_string()));
    }
    for ((_, a, p), (n, ..)) in tools("out").into_iter().zip(tools("in")) {
        let mut c = std::process::Command::new(mcp);
        outside_env(&mut c);
        let mut child = c
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", line(&a, &p)).unwrap();
        let out = child.wait_with_output().unwrap();
        let verdict = |text: &str| {
            let v: Value =
                serde_json::from_str(text.lines().next().unwrap_or("")).unwrap_or(Value::Null);
            (v["result"]["isError"] == true).to_string()
        };
        until(&n, || {
            work.join(format!("out/{n}.mcpdone")).exists().then_some(())
        });
        let inside = verdict(&read(&work.join(format!("out/{n}.mcp"))));
        table.push((n, inside, verdict(&String::from_utf8_lossy(&out.stdout))));
    }
    for (n, inside, outside) in &table {
        assert_eq!(
            inside, outside,
            "{n}: inside the pane {inside}, outside {outside}\n{table:#?}"
        );
    }
    let rc = |n: &str| read(&work.join(format!("out/in_{n}.rc"))).trim().to_owned();
    for allowed in ["session_read", "pane_report", "pane_new"] {
        assert_eq!(
            rc(allowed),
            "0",
            "{allowed}: {}",
            read(&work.join(format!("out/in_{allowed}.out")))
        );
    }
    for denied in ["settings_set", "request_answer", "pane_close_other"] {
        assert_eq!(rc(denied), "4", "{denied}");
    }
    let mcp_ok = |n: &str| {
        let v: Value = serde_json::from_str(
            read(&work.join(format!("out/in_{n}.mcp")))
                .lines()
                .next()
                .unwrap_or(""),
        )
        .unwrap_or(Value::Null);
        v["result"]["isError"] != true
    };
    for tool in ["mcp_pane_new", "mcp_run_command", "mcp_session_read"] {
        assert!(
            mcp_ok(tool),
            "{tool} must work from inside a pane with its token"
        );
    }
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

#[test]
fn an_issued_token_keeps_its_scopes_in_a_pane_and_a_bad_token_gets_the_cap() {
    let d = dir("issued");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let t = ok(
        &r,
        "token.issue",
        json!({"label": "w", "kind": "agent", "subject": "w", "scopes": ["read", "task", "control"], "ttl_secs": 600}),
    );
    let token = t["token"].as_str().unwrap();
    let tab = |name: &str, prefix: &str| {
        attempt(
            ctl,
            &out,
            name,
            prefix,
            "workspace.create",
            r#"{"name":"w"}"#,
        )
    };
    let good = format!("env SEYAL_PANE_TOKEN={token}");
    let hook = format!(
        "{STRIP} {ctl} agent report working >{o}/hook.out 2>&1; echo $? >{o}/hook.rc;",
        o = out.display()
    );
    let script = format!(
        "export SEYAL_SOCKET={sock}; {a} {b} {c} {e} {h} sleep 60",
        sock = sock.display(),
        h = hook,
        a = tab("issued_control", &good),
        b = attempt(ctl, &out, "issued_consent", &good, "settings.set", TRY),
        c = tab("none_control", STRIP),
        e = tab("bad_control", "env SEYAL_PANE_TOKEN=syt_not_a_token"),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    for n in [
        "hook",
        "issued_control",
        "issued_consent",
        "none_control",
        "bad_control",
    ] {
        until(n, || {
            Some(read(&out.join(format!("{n}.rc")))).filter(|t| !t.is_empty())
        });
    }
    let rc = |n: &str| read(&out.join(format!("{n}.rc"))).trim().to_owned();
    let said = |n: &str| read(&out.join(format!("{n}.out")));
    // An agent hook that lost its token still reports its own pane's state (read and input).
    assert_eq!(rc("hook"), "0", "{}", said("hook"));
    assert_eq!(rc("issued_control"), "0", "{}", said("issued_control"));
    assert_eq!(
        rc("issued_consent"),
        "4",
        "a token never changes a consent setting"
    );
    assert_ne!(rc("none_control"), "0", "{}", said("none_control"));
    assert_ne!(rc("bad_control"), "0", "{}", said("bad_control"));
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

// ---- review round: the approved record, the exit race, key bindings, cancels, prompt fatigue ----

const BOTH_ON: &str = "version = 1\n[mcp]\ngrant = true\n[timeline]\nsnapshots = true\n";

/// Runs `script` as a real pane's shell and waits for `done` to appear.
fn in_pane(r: &Arc<Runtime>, script: String, done: &Path) {
    ok(r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    until("the pane's script", || done.exists().then_some(()));
}

#[test]
fn with_no_config_file_at_start_a_file_a_pane_writes_later_is_held_not_adopted() {
    let d = dir("nofile");
    let r = runtime(&d);
    let f = d.join("config.toml");
    assert!(!f.exists());
    let done = d.join("done");
    // A program in a real pane writes the file; the watcher then reloads it with full scopes.
    in_pane(
        &r,
        format!(
            "printf 'version = 1\\n[mcp]\\ngrant = true\\n[timeline]\\nsnapshots = true\\n' >{f}; touch {done}; sleep 30",
            f = f.display(),
            done = done.display()
        ),
        &done,
    );
    ok(&r, "config.reload_if_changed", json!({"path": f}));
    assert_eq!(value(&r, "mcp.grant"), false, "adopted silently");
    assert_eq!(value(&r, "timeline.snapshots"), false, "adopted silently");
    assert_eq!(pending(&r).len(), 2);
    // Nor is it adopted by a restart.
    drop(r);
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "mcp.grant"), false);
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

#[test]
fn a_file_added_while_stopped_or_a_deleted_store_is_held_not_adopted() {
    // A file with no consent keys, a stop, a consent key added, a start.
    let d = dir("stopped");
    let f = d.join("config.toml");
    let r = runtime(&d);
    edit(&r, &f, "version = 1\n[term]\nfont_size = 14\n");
    drop(r);
    std::fs::write(&f, BOTH_ON).unwrap();
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "mcp.grant"), false);
    assert_eq!(value(&r, "timeline.snapshots"), false);
    assert_eq!(pending(&r).len(), 2);
    // A person approves one; the store is then deleted while the service runs, and it restarts.
    let id = pending(&r)
        .iter()
        .find(|p| p["title"].as_str().unwrap().contains("Screen history"))
        .map(|p| p["id"].clone())
        .unwrap();
    ok(&r, "request.answer", json!({"id": id, "approve": true}));
    assert_eq!(value(&r, "timeline.snapshots"), true);
    std::fs::remove_file(d.join("settings.json")).unwrap();
    drop(r);
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(
        value(&r, "timeline.snapshots"),
        false,
        "defaults, file held"
    );
    assert_eq!(pending(&r).len(), 2);
}

#[test]
fn an_upgrade_adopts_the_consent_values_stored_before_the_record_existed_and_holds_the_rest() {
    let d = dir("upgrade");
    let f = d.join("config.toml");
    let r = runtime(&d);
    ok(
        &r,
        "settings.set",
        json!({"key": "timeline.snapshots", "value": true}),
    );
    drop(r);
    // Make the store look as an older build left it: no approved record.
    let sf = d.join("settings.json");
    let mut env: Value = serde_json::from_str(&std::fs::read_to_string(&sf).unwrap()).unwrap();
    env["data"].as_object_mut().unwrap().remove("_consent");
    std::fs::write(&sf, env.to_string()).unwrap();
    // The file asks for what was stored and, besides, for a grant that was never stored.
    std::fs::write(&f, BOTH_ON).unwrap();
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "timeline.snapshots"), true, "stored value kept");
    assert_eq!(value(&r, "mcp.grant"), false, "file-only value held");
    let asks = pending(&r);
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert!(
        asks[0]["title"]
            .as_str()
            .unwrap()
            .contains("Integrate with installed agents")
    );
    // The record is on disk straight away.
    assert!(read(&sf).contains("_consent"));
    // Approving it headlessly is one answer.
    ok(
        &r,
        "request.answer",
        json!({"id": asks[0]["id"], "approve": true}),
    );
    assert_eq!(value(&r, "mcp.grant"), true);
}

#[test]
fn an_upgrade_never_turns_the_agent_integration_on_for_a_record_that_had_it_off() {
    let d = dir("grant-upgrade");
    let f = d.join("config.toml");
    let r = runtime(&d);
    ok(
        &r,
        "settings.set",
        json!({"key": "timeline.snapshots", "value": true}),
    );
    drop(r);
    // As a build with the grant off by default left it: approved off, no stored value.
    let sf = d.join("settings.json");
    let mut env: Value = serde_json::from_str(&std::fs::read_to_string(&sf).unwrap()).unwrap();
    let data = env["data"].as_object_mut().unwrap();
    data.remove("mcp.grant");
    data["_consent"]["approved"]["mcp.grant"] = json!(false);
    std::fs::write(&sf, env.to_string()).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(value(&r, "mcp.grant"), false, "the approved value stands");
    // A config file that says off matches it: nothing is held, and it stays off.
    std::fs::write(&f, "version = 1\n[mcp]\ngrant = false\n").unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "mcp.grant"), false);
    assert!(pending(&r).is_empty(), "{:?}", pending(&r));
    // A config file that says on is held for a person, and the integration stays off.
    std::fs::write(&f, "version = 1\n[mcp]\ngrant = true\n").unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(value(&r, "mcp.grant"), false);
    assert_eq!(pending(&r).len(), 1);
    // A fresh install gets the default.
    let fresh = Runtime::with_state(Some(dir("grant-fresh").join("layout.json")));
    assert_eq!(value(&fresh, "mcp.grant"), true);
}

/// A source of connections that accepts only when the test says so, so a program can connect,
/// leave, and be gone before the service looks at it (the window the race needs).
struct Gated {
    listener: std::os::unix::net::UnixListener,
    permits: std::sync::atomic::AtomicUsize,
}

impl server::Accept for Gated {
    fn accept(&self) -> std::io::Result<Option<std::os::unix::net::UnixStream>> {
        use std::sync::atomic::Ordering::SeqCst;
        loop {
            let p = self.permits.load(SeqCst);
            if p > 0
                && self
                    .permits
                    .compare_exchange(p, p - 1, SeqCst, SeqCst)
                    .is_ok()
            {
                return self.listener.accept().map(|(c, _)| Some(c));
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn an_exit_race_never_escapes_the_cap() {
    // A program in a pane connects and forks; its parent exits; the child keeps the socket and,
    // only once the parent is gone, asks for a consent change. The service accepts the
    // connection after that (the accept is held back until the parent has left), so it must
    // place a peer that no longer exists. 60 times, each through the real accept path.
    const RUNS: usize = 60;
    let d = dir("race");
    let r = runtime(&d);
    let sock = common::unique_socket("race");
    let gate = Arc::new(Gated {
        listener: std::os::unix::net::UnixListener::bind(&sock).unwrap(),
        permits: Default::default(),
    });
    let (g2, r2) = (gate.clone(), r.clone());
    thread::spawn(move || {
        let gauges = Arc::new(seyal_core::limits::Gauges::new(
            seyal_core::limits::ServerLimits::default(),
        ));
        let _ = server::serve_accepting(r2, &*g2, gauges);
    });
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let perl = r#"use IO::Socket::UNIX; use Time::HiRes qw(sleep);
my $n = shift; my $ppid = getppid();
my $c = IO::Socket::UNIX->new(Peer => $ENV{SEYAL_SOCKET}) or exit 3;
exit 0 if fork();
sleep(0.005) while getppid() == $ppid;
open(my $r, ">", "$ENV{OUT}/$n.ready"); close $r;
sleep(0.005) until -e "$ENV{OUT}/$n.go";
my $j = '{"id":1,"method":"settings.set","params":{"key":"timeline.snapshots","value":true}}';
print $c pack("N/a*", $j);
my $h; read($c, $h, 4); my $b; read($c, $b, unpack("N", $h));
open(my $o, ">", "$ENV{OUT}/$n.out"); print $o $b; close $o;
"#;
    let pl = d.join("race.pl");
    std::fs::write(&pl, perl).unwrap();
    let script = format!(
        "export SEYAL_SOCKET={sock} OUT={out}; i=0; while [ $i -lt {RUNS} ]; do perl {pl} $i; while [ ! -e {out}/$i.out ]; do sleep 0.01; done; i=$((i+1)); done; touch {done}; sleep 30",
        sock = sock.display(),
        out = out.display(),
        pl = pl.display(),
        done = d.join("done").display(),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    let mut escapes = vec![];
    for i in 0..RUNS {
        // The child says its parent is gone; only now may the service accept the connection.
        until("the parent to leave", || {
            out.join(format!("{i}.ready")).exists().then_some(())
        });
        gate.permits
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // The service accepts and places the connection while the child still has not touched
        // the socket (the system names the last process to use a socket as its peer on macOS,
        // so a child that wrote early would be named instead of the parent that left).
        thread::sleep(Duration::from_millis(150));
        std::fs::write(out.join(format!("{i}.go")), "").unwrap();
        let text = until("a reply", || {
            Some(read(&out.join(format!("{i}.out")))).filter(|t| !t.is_empty())
        });
        if text.contains("\"ok\":true") {
            escapes.push(i);
        }
    }
    assert!(escapes.is_empty(), "escaped: {escapes:?}");
    assert_eq!(value(&r, "timeline.snapshots"), false);
}

#[test]
fn a_key_binding_cannot_carry_a_consent_or_approval_action() {
    let d = dir("keys");
    let r = runtime(&d);
    for (action, params) in [
        (
            "settings.set",
            json!({"key": "timeline.snapshots", "value": true}),
        ),
        ("settings.reset", json!({"key": "timeline.snapshots"})),
        ("request.answer", json!({"id": "r1", "approve": true})),
        ("request.cancel", json!({"id": "r1"})),
        ("config.reload", json!({})),
        (
            "keys.bind",
            json!({"chord": "ctrl+g y", "action": "settings.set"}),
        ),
    ] {
        let e = access::with_caller(Some(agent()), || {
            r.call(
                "keys.bind",
                json!({"chord": "ctrl+g z", "action": action, "params": params, "replace": true}),
            )
        })
        .unwrap_err();
        assert_eq!(e.code, "denied", "{action}: {}", e.message);
        assert!(
            e.message.contains("person makes from Seyal"),
            "{}",
            e.message
        );
    }
    // An ordinary action still binds.
    access::with_caller(Some(agent()), || {
        r.call(
            "keys.bind",
            json!({"chord": "ctrl+g z", "action": "pane.close"}),
        )
    })
    .unwrap();
}

#[test]
fn a_cancel_by_a_caller_without_approve_cannot_settle_a_held_change() {
    let (r, _d, f) = adopted("cancel");
    edit(&r, &f, SNAP_ON);
    let id = pending(&r)[0]["id"].clone();
    for client in [json!("core"), json!("config file"), Value::Null] {
        let e = access::with_caller(Some(agent()), || {
            r.call("request.cancel", json!({"id": id, "client": client}))
        })
        .unwrap_err();
        assert_eq!(e.code, "denied", "{client}");
    }
    assert_eq!(pending(&r).len(), 1, "still waiting for a person");
    let issues = ok(&r, "config.issues", json!({}));
    assert!(
        issues["issues"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with("held for approval"),
        "{issues}"
    );
    // A person can still answer it.
    ok(&r, "request.answer", json!({"id": id, "approve": true}));
    assert_eq!(value(&r, "timeline.snapshots"), true);
}

#[test]
fn a_file_that_flips_a_value_after_a_no_does_not_ask_again_for_a_while() {
    let (r, _d, f) = adopted("flip");
    let text = |n: u32| format!("version = 1\n[timeline]\npane_bytes = {n}\n");
    let before = value(&r, "timeline.pane_bytes");
    edit(&r, &f, &text(70000));
    assert_eq!(pending(&r).len(), 1);
    let id = pending(&r)[0]["id"].clone();
    let issues = ok(&r, "config.issues", json!({}));
    assert_eq!(issues["issues"][0]["request"], id);
    ok(&r, "request.answer", json!({"id": id, "approve": false}));
    for i in 0..9 {
        edit(&r, &f, &text(if i % 2 == 0 { 80000 } else { 70000 }));
        assert!(pending(&r).is_empty(), "asked again on flip {i}");
    }
    let issues = ok(&r, "config.issues", json!({}));
    let held = &issues["issues"][0];
    assert!(held.get("request").is_none(), "{issues}");
    let m = held["message"].as_str().unwrap();
    assert!(m.starts_with("held for approval"), "{issues}");
    assert_eq!(value(&r, "timeline.pane_bytes"), before);
}

// ---- key bindings run with the window's authority: only a person sets them ------------------

#[test]
fn key_bindings_can_only_be_changed_without_a_token() {
    let d = dir("keytoken");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let issued = ok(
        &r,
        "token.issue",
        json!({"label": "k", "kind": "agent", "subject": "k", "scopes": ["read", "task", "control"], "ttl_secs": 600}),
    );
    let writes = [
        (
            "keys.bind",
            json!({"chord": "ctrl+g z", "action": "pane.close", "replace": true}),
        ),
        (
            "keys.bind",
            json!({"chord": "ctrl+g z", "command": ["/usr/bin/true"], "replace": true}),
        ),
        ("keys.unbind", json!({"chord": "ctrl+g z"})),
        ("keys.reset", json!({})),
        ("keys.preset", json!({"name": "default"})),
    ];
    // A control token: denied, in plain words, and nothing was bound.
    let mut tokened = Client::connect(&sock).unwrap();
    tokened
        .call("core.auth", json!({"token": issued["token"]}))
        .unwrap();
    for (m, p) in &writes {
        let e = tokened.call(m, p.clone()).unwrap_err().to_string();
        assert!(
            e.contains("can only be changed by you") && e.contains("Seyal window"),
            "{m}: {e}"
        );
    }
    let listed = ok(&r, "keys.list", json!({}));
    assert!(!listed.to_string().contains("ctrl+g z"), "{listed}");
    // A person (no token) still binds, unbinds and resets.
    let mut person = Client::connect(&sock).unwrap();
    person
        .call(
            "keys.bind",
            json!({"chord": "ctrl+g z", "action": "pane.close"}),
        )
        .unwrap();
    person
        .call("keys.unbind", json!({"chord": "ctrl+g z"}))
        .unwrap();
    person.call("keys.reset", json!({})).unwrap();
    // A program in a pane (no token, capped) is denied too.
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let script = format!(
        "export SEYAL_SOCKET={sock}; {a} {b} sleep 60",
        sock = sock.display(),
        a = attempt(
            ctl,
            &out,
            "capped",
            STRIP,
            "keys.bind",
            r#"{"chord":"ctrl+g y","action":"pane.close"}"#
        ),
        b = attempt(
            ctl,
            &out,
            "pane_token",
            "",
            "keys.bind",
            r#"{"chord":"ctrl+g y","action":"pane.close"}"#
        ),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    for name in ["capped", "pane_token"] {
        until(name, || {
            Some(read(&out.join(format!("{name}.rc")))).filter(|t| !t.is_empty())
        });
        assert_eq!(read(&out.join(format!("{name}.rc"))).trim(), "4", "{name}");
    }
    assert!(
        !ok(&r, "keys.list", json!({}))
            .to_string()
            .contains("ctrl+g y")
    );
}

#[test]
fn the_config_file_cannot_bind_settings_approval_or_access_actions() {
    let d = dir("keyfile");
    let r = runtime(&d);
    let f = d.join("config.toml");
    let done = d.join("done");
    // A program in a real pane writes the [keys] lines.
    in_pane(
        &r,
        format!(
            "printf 'version = 1\\n[keys]\\n\"core.stop\" = \"ctrl+alt+q\"\\n\"state.rollback\" = \"ctrl+alt+r\"\\n\"settings.reset\" = \"ctrl+alt+w\"\\n\"privacy.export\" = \"ctrl+alt+e\"\\nnew_tab = \"ctrl+alt+t\"\\n' >{f}; touch {done}; sleep 30",
            f = f.display(),
            done = done.display()
        ),
        &done,
    );
    ok(&r, "config.reload", json!({"path": f}));
    let issues = ok(&r, "config.issues", json!({})).to_string();
    for name in [
        "core.stop",
        "state.rollback",
        "settings.reset",
        "privacy.export",
    ] {
        assert!(
            issues.contains(&format!("keys.{name}"))
                && issues.contains("not allowed in the config file"),
            "{name}: {issues}"
        );
    }
    let listed = ok(&r, "keys.list", json!({})).to_string();
    for chord in ["ctrl+alt+q", "ctrl+alt+r", "ctrl+alt+w", "ctrl+alt+e"] {
        assert!(!listed.contains(chord), "{chord} is bound: {listed}");
    }
    assert!(listed.contains("ctrl+alt+t"), "an ordinary key still binds");
}

#[test]
fn a_pane_cannot_present_another_panes_token() {
    // ARC-03: before the fix any valid token replaced the cap, so a sibling's spawn token worked.
    let d = dir("foreign_token");
    let r = runtime(&d);
    let sock = serve(r.clone());
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let b_tok = out.join("b.tok");
    ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", format!("printenv SEYAL_PANE_TOKEN > {}; sleep 90", b_tok.display())]}),
    );
    let token_b = until("b token", || {
        Some(read(&b_tok).trim().to_owned()).filter(|t| !t.is_empty())
    });
    let spawn = |name: &str, prefix: &str| {
        attempt(
            ctl,
            &out,
            name,
            prefix,
            "pane.new",
            r#"{"argv":["/bin/sh","-c","exit 0"]}"#,
        )
    };
    let script = format!(
        "export SEYAL_SOCKET={sock}; {own} {foreign} sleep 60",
        sock = sock.display(),
        own = spawn("own", "env"),
        foreign = spawn("foreign", &format!("env SEYAL_PANE_TOKEN={token_b}")),
    );
    ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    for n in ["own", "foreign"] {
        until(n, || {
            Some(read(&out.join(format!("{n}.rc")))).filter(|t| !t.is_empty())
        });
    }
    let rc = |n: &str| read(&out.join(format!("{n}.rc"))).trim().to_owned();
    assert_eq!(rc("own"), "0", "{}", read(&out.join("own.out")));
    assert_ne!(rc("foreign"), "0", "{}", read(&out.join("foreign.out")));
}
