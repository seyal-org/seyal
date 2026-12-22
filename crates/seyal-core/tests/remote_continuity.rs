//! A caller's limits hold on the other machine (F08, #27). `host.api` over ssh starts `seyalctl`
//! there, whose connection would hold every scope: here the real `seyalctl` talks to a real second
//! daemon, and only the ssh link is a stand-in that runs the command on this machine.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{Arc, OnceLock},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::Runtime,
    server,
};

/// Runs the remote command here, against the socket named after the host. `old-*` hosts have a
/// `seyalctl` from before a caller's limits were sent.
const SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"
for a in "$@"; do last="$a"; case "$a" in *@*.sock) host="${a#*@}";; esac; done
echo "$last" >> "$D/$host.log"
case "$host" in old-*) PATH="$D/old:$PATH";; *) PATH="$D/new:$PATH";; esac
unset SEYAL_TOKEN SEYAL_PANE_TOKEN
SEYAL_SOCKET="$D/$host" exec sh -c "$last"
"#;

/// What a `seyalctl` that knows no `--limits` makes of it: the name of an action nobody has.
const OLD: &str = r#"#!/bin/sh
case "$1" in --*) echo "unknown_method: no action $1" >&2; exit 5;; esac
echo '{"ran":true}'
"#;

fn dir() -> &'static PathBuf {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        let d = common::unique_dir("ssh");
        for (path, body) in [("ssh", SSH), ("old/seyalctl", OLD)] {
            let p = d.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::create_dir_all(d.join("new")).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_seyalctl"), d.join("new/seyalctl")).unwrap();
        // SAFETY: runs once, before any test of this binary starts ssh (each calls this first).
        unsafe { std::env::set_var("SEYAL_SSH", d.join("ssh")) };
        d
    })
}

/// This machine, the other machine, and the other one's id here.
fn pair(name: &str) -> (Arc<Runtime>, Arc<Runtime>, String) {
    let sock = dir().join(format!("{name}.sock"));
    let (here, there) = (Runtime::new(), Runtime::new());
    let (rt, s) = (there.clone(), sock.clone());
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let h = add(&here, name);
    (here, there, h)
}

fn add(rt: &Arc<Runtime>, name: &str) -> String {
    let p = json!({"label": name, "host": format!("{name}.sock"), "user": "me"});
    ok(rt, "host.add", p)["host_id"].as_str().unwrap().into()
}

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn scopes(list: &[&str]) -> Caller {
    let mut c = Caller::full();
    c.scopes = list.iter().map(|s| s.to_string()).collect();
    c
}

fn bridge(
    rt: &Arc<Runtime>,
    c: &Caller,
    host: &str,
    method: &str,
    params: Value,
) -> Result<Value, ErrorBody> {
    let p = json!({"host_id": host, "method": method, "params": params});
    access::with_caller(Some(c.clone()), || rt.call("host.api", p))
}

fn echo(rt: &Arc<Runtime>) -> String {
    ok(rt, "session.create", json!({"argv": ["/bin/cat"]}))["session"]
        .as_str()
        .unwrap()
        .into()
}

fn screen(rt: &Arc<Runtime>, session: &str) -> String {
    ok(rt, "session.read", json!({"session": session})).to_string()
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn the_other_daemon_sees_the_callers_scopes_and_one_action() {
    let (here, _there, h) = pair("seen");
    let c = scopes(&["read", "control"]);
    let info = bridge(&here, &c, &h, "core.info", json!({})).unwrap();
    assert_eq!(
        info["caller"]["scopes"],
        json!(["read", "control"]),
        "{info}"
    );
    assert_eq!(info["caller"]["actions"], json!(["core.info"]), "{info}");
    // The person's own call is sent as it always was, so it reaches a host of any version.
    ok(
        &here,
        "host.api",
        json!({"host_id": h, "method": "core.info"}),
    );
    let log = std::fs::read_to_string(dir().join("seen.sock.log")).unwrap();
    assert!(!log.lines().last().unwrap().contains("--limits"), "{log}");
}

#[test]
fn a_step_composed_on_the_other_machine_keeps_the_callers_scopes() {
    let (here, there, h) = pair("steps");
    let s = echo(&there);
    // It may run a flow here and there, but may type nowhere.
    let c = scopes(&["read", "task", "control"]);
    let typed = json!({"session": s, "text": "ESCAPED\n"});
    let flow = json!({"steps": [{"id": "a", "action": "session.send_text", "params": typed}]});
    let r = bridge(&here, &c, &h, "flow.run", flow).unwrap();
    assert_eq!(r["steps"][0]["error"]["code"], "denied", "{r}");
    let invoke = json!({"action": "session.send_text", "params": typed, "origin": "t"});
    let r = bridge(&here, &c, &h, "script.invoke", invoke).unwrap();
    assert_eq!(r["error"]["code"], "denied", "{r}");
    // A check the action itself makes (`approve` for a consent setting) sees the caller too.
    let before = ok(&there, "settings.get", json!({"key": "mcp.grant"}));
    let set = json!({"key": "mcp.grant", "value": before["value"] != true});
    let e = bridge(&here, &c, &h, "settings.set", set).unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    assert_eq!(
        ok(&there, "settings.get", json!({"key": "mcp.grant"}))["value"],
        before["value"]
    );
    // What the caller may do still works, so the refusals above came from its limits.
    let c = scopes(&["read", "input", "control"]);
    let p = json!({"session": s, "text": "allowed.\n"});
    bridge(&here, &c, &h, "session.send_text", p).unwrap();
    until("the allowed text", || {
        screen(&there, &s).contains("allowed.")
    });
    assert!(!screen(&there, &s).contains("ESCAPED"));
}

/// Target lists are this daemon's ids: the other machine has its own `s1`.
#[test]
fn a_target_allowed_here_is_not_the_same_named_one_there() {
    let (here, there, h) = pair("ids");
    let (mine, theirs) = (echo(&here), echo(&there));
    assert_eq!(mine, theirs, "both daemons count their sessions from one");
    let mut c = scopes(&["read", "input", "control"]);
    c.sessions = Some(vec![mine.clone()]);
    c.hosts = Some(vec![h.clone()]);
    let p = json!({"session": mine, "text": "ESCAPED\n"});
    let e = bridge(&here, &c, &h, "session.send_text", p).unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    let e = bridge(&here, &c, &h, "session.read", json!({"session": mine})).unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    thread::sleep(Duration::from_millis(200));
    assert!(!screen(&there, &theirs).contains("ESCAPED"));
}

#[test]
fn a_host_that_cannot_hold_the_callers_limits_is_not_called() {
    let here = {
        dir();
        Runtime::new()
    };
    let h = add(&here, "old-host");
    let c = scopes(&["read", "input", "control"]);
    let send = || {
        let p = json!({"host_id": h, "method": "session.send_text", "idempotency_key": "k",
            "params": {"session": "s1", "text": "x"}});
        access::with_caller(Some(c.clone()), || here.call("host.api", p)).unwrap_err()
    };
    let e = send();
    assert_eq!(e.code, "missing_feature", "{e:?}");
    assert!(e.message.contains("nothing was called"), "{}", e.message);
    // Nothing ran, so the key is free: the same call after an update there is not a repeat.
    assert_eq!(send().code, "missing_feature");
    let e = bridge(&here, &c, &h, "session.list", json!({})).unwrap_err();
    assert_eq!(e.code, "missing_feature", "{e:?}");
    let p = json!({"host_id": h, "method": "session.list"});
    assert_eq!(ok(&here, "host.api", p), json!({"ran": true}));
}
