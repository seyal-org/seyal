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
    Runtime::with_state(Some(d.join("layout.json")))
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
    let text = "version = 1\n[mcp]\ngrant = true\n[update]\nauto_check = true\nrelease_source = \"https://example.invalid/r\"\n[timeline]\nstates = false\nsnapshots = true\nscope = \"all\"\nsnapshot_interval_secs = 7\npane_bytes = 70000\ntotal_bytes = 300000\nmax_age_mins = 5\n";
    let keys = [
        "mcp.grant",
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
    assert_eq!(pending(&r).len(), 10);
    // Reloading the file as an agent changes nothing either, and does not ask twice.
    access::with_caller(Some(agent()), || {
        ok(&r, "config.reload", json!({"path": f}));
    });
    assert_eq!(pending(&r).len(), 10);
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
fn the_first_run_adopts_what_is_in_force_and_asks_nothing() {
    let d = dir("adopt");
    let r = runtime(&d);
    let f = d.join("config.toml");
    // An existing user's file already sets consent keys.
    edit(&r, &f, SNAP_ON);
    assert_eq!(value(&r, "timeline.snapshots"), true);
    assert!(pending(&r).is_empty());
    drop(r);
    // The record survives a restart; an unchanged file asks nothing and a changed one is held.
    let r = runtime(&d);
    ok(&r, "config.reload", json!({"path": f}));
    assert!(pending(&r).is_empty());
    edit(&r, &f, SNAP_OFF);
    assert_eq!(pending(&r).len(), 1);
    assert_eq!(value(&r, "timeline.snapshots"), true);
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
    assert!(
        text.contains("outside Seyal") && text.contains("Seyal window"),
        "the way forward is named: {text}"
    );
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
