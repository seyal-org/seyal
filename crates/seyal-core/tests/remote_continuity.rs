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

/// Runs the remote command here, against the socket named after the host; a forwarded socket is a
/// link to it. `<host>.down` makes it unreachable, with the text in that file as the reason.
/// `old-*` hosts have a `seyalctl` that cannot be told whose call it makes; `nocli` has none.
const SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"
for a in "$@"; do
  case "$last" in -O) op="$a";; -L) fwd="$a";; esac
  case "$a" in
    ControlPath=*) ctl="${a#ControlPath=}";;
    ControlMaster=yes) op=master;;
    *@*.sock) host="${a#*@}";;
  esac
  last="$a"
done
[ -e "$D/$host.down" ] && { [ -z "$op" ] && echo "$*" >> "$D/$host.tried"; [ -s "$D/$host.down" ] && cat "$D/$host.down" >&2 || echo "ssh: connect to host $host port 22: Connection refused" >&2; exit 255; }
case "$op" in
  master) touch "$ctl"; exit 0;;
  check) [ -e "$ctl" ] || exit 255; exit 0;;
  forward) ln -sf "${fwd#*:}" "${fwd%%:*}"; exit 0;;
  ?*) exit 0;;
esac
echo "$last" >> "$D/$host.log"
case "$host" in old-*) PATH="$D/old:$PATH";; older.sock) PATH="$D/older:$PATH";; nocli.sock) PATH=/usr/bin:/bin;; *) PATH="$D/new:$PATH";; esac
unset SEYAL_TOKEN SEYAL_PANE_TOKEN
SEYAL_SOCKET="$D/$host" exec sh -c "$last"
"#;

/// A `seyalctl` that takes the option for the name of an action nobody has. It knows the option of
/// unreleased builds, which held a call to its scopes but dropped the grant it is made for.
const OLD: &str = r#"#!/bin/sh
case "$1" in --limits) ;; --*) echo "unknown_method: no action $1" >&2; exit 5;; esac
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
        common::first_on_path(&d); // every test here calls this before it starts ssh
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
    assert!(
        !log.lines().last().unwrap().contains("--as-caller"),
        "{log}"
    );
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

/// A caller that holds a real token of this machine, with `scopes`.
fn granted(rt: &Arc<Runtime>, list: &[&str]) -> Caller {
    let p = json!({"label": "w", "kind": "agent", "subject": "w", "ttl_secs": 600, "scopes": list});
    let mut c = scopes(list);
    c.token = Some(
        ok(rt, "token.issue", p)["token_id"]
            .as_str()
            .unwrap()
            .into(),
    );
    c
}

/// What only a person may do is refused to a token there as it is here, over ssh and over a
/// forwarded socket: the other daemon must not take the token's call for the person's.
#[test]
fn a_token_is_not_taken_for_a_person_on_the_other_machine() {
    let (here, there, h) = pair("person");
    let c = granted(&here, &["read", "input", "control"]);
    ok(&there, "clipboard.write", json!({"text": "kept"}));
    ok(
        &there,
        "clipboard.policy",
        json!({"set": {"hosts": {"far": {"read": "allow", "write": "allow"}}}}),
    );
    ok(&here, "host.connect", json!({"host_id": h}));
    let sock = dir().join("person.sock");
    let p = json!({"host_id": h, "remote_socket": sock.display().to_string()});
    let forward = ok(&here, "forward.socket", p);
    // Both daemons run in this process and read its one config file.
    let file = PathBuf::from(std::env::var_os("SEYAL_CONFIG").expect("common sets it"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "version = 1\n[keys]\nclose_pane = \"ctrl+alt+k\"\n").unwrap();
    let refused = [
        ("clipboard.write", json!({"text": "ESCAPED"})),
        (
            "clipboard.request",
            json!({"host": "far", "origin": "explicit", "direction": "read"}),
        ),
        (
            "clipboard.request",
            json!({"host": "far", "origin": "explicit", "direction": "write", "text": "ESCAPED"}),
        ),
        (
            "pane.timeline_clear",
            json!({"all": true, "confirm": "clear"}),
        ),
    ];
    for via in [json!(null), forward["forward_id"].clone()] {
        let call = |c: Option<&Caller>, method: &str, params: &Value| {
            let mut p = json!({"host_id": h, "method": method, "params": params});
            if !via.is_null() {
                p["forward_id"] = via.clone();
            }
            access::with_caller(c.cloned(), || here.call("host.api", p))
        };
        for (method, params) in &refused {
            let e = call(Some(&c), method, params).unwrap_err();
            assert_eq!(e.code, "denied", "{method} via {via}: {e:?}");
        }
        let reload = json!({});
        let r = call(Some(&c), "config.reload", &reload).unwrap();
        assert_eq!(r["keys_applied"], false, "via {via}: {r}");
        // The person's own calls are not held back, so the refusals came from the token.
        let read = json!({"host": "far", "origin": "explicit", "direction": "read"});
        let r = call(None, "clipboard.request", &read).unwrap();
        assert_eq!(r["text"], "kept", "via {via}: {r}");
        let r = call(None, "config.reload", &reload).unwrap();
        assert_eq!(r["keys_applied"], true, "via {via}: {r}");
    }
}

/// A daemon of this channel that answers `core.hello` (every client negotiates first) and
/// `core.restrict` with `reply`, and must be asked nothing else.
fn peer(name: &str, reply: impl Fn(&Value) -> Result<Value, ErrorBody> + Send + 'static) {
    use seyal_protocol::{Frame, Response, frame};
    let l = std::os::unix::net::UnixListener::bind(dir().join(format!("{name}.sock"))).unwrap();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            while let Ok(Some(Frame::Request(req))) = frame::read_frame_typed(&mut c) {
                let r = if req.method == "core.hello" {
                    let hello = json!({"negotiated": 1, "protocol": 1, "min_protocol": 1,
                        "features": [], "channel": seyal_client::channel::DIR});
                    Response::success(req.id, hello)
                } else {
                    assert_eq!(req.method, "core.restrict", "called without the limits");
                    match reply(&req.params) {
                        Ok(v) => Response::success(req.id, v),
                        Err(e) => Response::failure(req.id, e),
                    }
                };
                if frame::write_frame(&mut c, &r).is_err() {
                    break;
                }
            }
        }
    });
}

/// Limits that could not be applied say why, and leave the key free: nothing was called.
#[test]
fn a_failure_to_apply_the_limits_keeps_its_reason_and_its_key() {
    dir();
    let here = Runtime::new();
    let c = granted(&here, &["read", "input", "control"]);
    let refuse = |code: &'static str| move |_: &Value| Err(ErrorBody::new(code, "not now"));
    peer("busy", refuse("busy"));
    peer("ending", refuse("shutting_down"));
    peer("refusing", refuse("denied"));
    peer("wider", |_| {
        Ok(json!({"scopes": ["admin"], "actions": null}))
    });
    // Narrows, but does not know how a grant is named.
    peer("before", |p| {
        Ok(json!({"scopes": p["scopes"], "actions": p["actions"]}))
    });
    // Answers `grant` with the boolean an earlier development build used.
    peer("boolean", |p| {
        Ok(json!({"scopes": p["scopes"], "actions": p["actions"], "grant": true}))
    });
    for (name, code) in [
        ("busy", "busy"),
        ("ending", "shutting_down"),
        ("refusing", "remote_failed"),
        ("wider", "remote_failed"),
        ("before", "missing_feature"),
        ("boolean", "missing_feature"),
    ] {
        let h = add(&here, name);
        for _ in 0..2 {
            let p = json!({"host_id": h, "method": "session.send_text", "idempotency_key": "k",
                "params": {"session": "s1", "text": "x"}});
            let e = access::with_caller(Some(c.clone()), || here.call("host.api", p)).unwrap_err();
            assert_eq!(e.code, code, "{name}: {e:?}");
        }
    }
}

fn running(rt: &Arc<Runtime>, session: &str) -> bool {
    let l = ok(rt, "session.list", json!({}));
    l.as_array()
        .unwrap()
        .iter()
        .any(|s| s["session"] == session)
}

fn start_there(
    here: &Arc<Runtime>,
    c: &Caller,
    h: &str,
    forward: &Value,
) -> Result<String, ErrorBody> {
    let mut p = json!({"host_id": h, "method": "session.create",
        "params": {"argv": ["/bin/sh", "-c", "sleep 600"]}});
    if !forward.is_null() {
        p["forward_id"] = forward.clone();
    }
    let r = access::with_caller(Some(c.clone()), || here.call("host.api", p))?;
    Ok(r["session"].as_str().unwrap().into())
}

/// Revoking a token stops what it started on another machine, over ssh and over a forwarded
/// socket, itself or through an approval; what others started there goes on.
#[test]
fn work_a_token_started_on_the_other_machine_ends_with_the_token() {
    let (here, there, h) = pair("ends");
    let (c, other) = (
        granted(&here, &["read", "control"]),
        granted(&here, &["read", "control"]),
    );
    ok(&here, "host.connect", json!({"host_id": h}));
    let remote = dir().join("ends.sock").display().to_string();
    let p = json!({"host_id": h, "remote_socket": remote});
    let forward = ok(&here, "forward.socket", p)["forward_id"].clone();
    let mut approved = scopes(&["control"]);
    approved.approved_for = c.token.clone();
    let mine = [
        start_there(&here, &c, &h, &Value::Null).unwrap(),
        start_there(&here, &c, &h, &forward).unwrap(),
        start_there(&here, &approved, &h, &Value::Null).unwrap(),
    ];
    let kept = [
        start_there(&here, &other, &h, &Value::Null).unwrap(),
        echo(&there),
    ];
    assert!(mine.iter().chain(&kept).all(|s| running(&there, s)));
    let out = ok(&here, "token.revoke", json!({"token_id": c.token}));
    assert_eq!(out["stopped"]["ending_on_hosts"], json!([h]), "{out}");
    until("the token's work there to end", || {
        !mine.iter().any(|s| running(&there, s))
    });
    assert!(kept.iter().all(|s| running(&there, s)));
    for via in [Value::Null, forward] {
        let e = start_there(&here, &c, &h, &via).unwrap_err();
        assert_eq!(e.code, "auth_failed", "{e:?}");
    }
}

/// A machine that cannot be reached when the token is revoked is told once it can be.
#[test]
fn a_machine_that_was_away_is_told_when_it_is_back() {
    let (here, there, h) = pair("away");
    let c = granted(&here, &["read", "control"]);
    let s = start_there(&here, &c, &h, &Value::Null).unwrap();
    let down = dir().join("away.sock.down");
    std::fs::write(&down, "").unwrap();
    ok(&here, "token.revoke", json!({"token_id": c.token}));
    let log = || std::fs::read_to_string(dir().join("away.sock.log")).unwrap();
    until("the attempt to tell it", || {
        ok(&here, "host.status", json!({"host_id": h}))["state"] != "disconnected"
    });
    assert!(running(&there, &s));
    assert!(!log().contains("token.revoke"), "{}", log());
    let ending = || ok(&here, "host.list", json!({}))[0]["grants_ending"].clone();
    assert_eq!(ending(), 1);
    let listed = ok(&here, "token.list", json!({}));
    assert_eq!(listed[0]["ending_on_hosts"], json!([h]), "{listed}");
    std::fs::remove_file(&down).unwrap();
    ok(&here, "host.connect", json!({"host_id": h}));
    until("the work there to end", || !running(&there, &s));
    until("the notice to be done with", || ending() == 0);
    until("the event that says so", || {
        let e = ok(&here, "events.poll", json!({"after": 0}));
        let e = e.as_array().unwrap().iter();
        e.filter(|e| e["kind"] == "token.host_ended")
            .any(|e| e["data"] == json!({"grant": c.token, "host_id": h, "outcome": "told"}))
    });
}

/// What a token started elsewhere is still known after a restart here, and so is an end that could
/// not be told before one.
#[test]
fn a_restart_here_does_not_keep_the_other_machine_from_being_told() {
    let sock = dir().join("restart.sock");
    let there = Runtime::new();
    let (rt, s) = (there.clone(), sock.clone());
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let layout = common::unique_dir("restart").join("layout.json");
    let start = || Runtime::with_state(Some(layout.clone()));
    let here = start();
    let h = add(&here, "restart");
    let tokens = [0, 1].map(|_| granted(&here, &["read", "control"]));
    let work = [0, 1].map(|n| start_there(&here, &tokens[n], &h, &Value::Null).unwrap());
    let here = start();
    let out = ok(&here, "token.revoke", json!({"token_id": tokens[0].token}));
    assert_eq!(out["stopped"]["ending_on_hosts"], json!([h]), "{out}");
    until("the first token's work to end", || {
        !running(&there, &work[0])
    });
    assert!(running(&there, &work[1]), "the other token still stands");
    let down = dir().join("restart.sock.down");
    std::fs::write(&down, "").unwrap();
    ok(&here, "token.revoke", json!({"token_id": tokens[1].token}));
    let tried = dir().join("restart.sock.tried");
    until("the attempt to tell it", || tried.exists());
    std::fs::remove_file(&down).unwrap();
    let here = start();
    ok(&here, "host.connect", json!({"host_id": h}));
    until("the second token's work to end", || {
        !running(&there, &work[1])
    });
}

/// The machine that was called is told, not the one its profile leads to by then.
#[test]
fn a_host_edited_or_removed_since_is_still_told() {
    let (here, there, h) = pair("moved");
    let (_, elsewhere, _) = pair("elsewhere");
    let log = |name: &str| {
        std::fs::read_to_string(dir().join(format!("{name}.sock.log"))).unwrap_or_default()
    };
    for change in ["host.edit", "host.remove"] {
        let c = granted(&here, &["read", "control"]);
        let s = start_there(&here, &c, &h, &Value::Null).unwrap();
        let mut p = json!({"host_id": h});
        if change == "host.edit" {
            p["host"] = json!("elsewhere.sock");
        }
        ok(&here, change, p);
        ok(&here, "token.revoke", json!({"token_id": c.token}));
        until(change, || !running(&there, &s));
        assert!(!log("elsewhere").contains("token.revoke"));
        if change == "host.edit" {
            ok(&here, change, json!({"host_id": h, "host": "moved.sock"}));
        }
    }
    drop(elsewhere);
}

/// With a forward to the daemon open, ending a grant there takes no `seyalctl` on that machine.
#[test]
fn an_open_forward_tells_a_machine_without_seyalctl() {
    let (here, there, h) = pair("nocli");
    let c = granted(&here, &["read", "control"]);
    ok(&here, "host.connect", json!({"host_id": h}));
    let remote = dir().join("nocli.sock").display().to_string();
    let p = json!({"host_id": h, "remote_socket": remote});
    let forward = ok(&here, "forward.socket", p)["forward_id"].clone();
    let s = start_there(&here, &c, &h, &forward).unwrap();
    ok(&here, "token.revoke", json!({"token_id": c.token}));
    until("the work there to end", || !running(&there, &s));
}

/// A second daemon on the machine that is gone for good does not keep the first from being told.
#[test]
fn a_daemon_that_is_gone_does_not_hold_up_another_on_its_machine() {
    let (here, there, h) = pair("first");
    let (_second, _, _) = pair("second");
    let c = granted(&here, &["read", "control"]);
    ok(&here, "host.connect", json!({"host_id": h}));
    let gone = dir().join("second.sock");
    let p = json!({"host_id": h, "remote_socket": gone.display().to_string()});
    let forward = ok(&here, "forward.socket", p)["forward_id"].clone();
    start_there(&here, &c, &h, &forward).unwrap();
    let s = start_there(&here, &c, &h, &Value::Null).unwrap();
    std::fs::remove_file(&gone).unwrap();
    ok(&here, "token.revoke", json!({"token_id": c.token}));
    until("the first daemon to be told", || !running(&there, &s));
}

/// A daemon that accepts and never answers holds up the others for seconds, not minutes.
#[test]
fn a_daemon_that_never_answers_does_not_hold_up_another_machine() {
    let (here, there, h) = pair("prompt");
    let (_hung, _, _) = pair("hung");
    let h2 = add(&here, "hung");
    let c = granted(&here, &["read", "control"]);
    ok(&here, "host.connect", json!({"host_id": h2}));
    let sock = dir().join("hung.sock");
    let p = json!({"host_id": h2, "remote_socket": sock.display().to_string()});
    let forward = ok(&here, "forward.socket", p)["forward_id"].clone();
    start_there(&here, &c, &h2, &forward).unwrap();
    let s = start_there(&here, &c, &h, &Value::Null).unwrap();
    std::fs::remove_file(&sock).unwrap();
    let _silent = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    ok(&here, "token.revoke", json!({"token_id": c.token}));
    until("the machine that answers to be told", || {
        !running(&there, &s)
    });
}

/// A removed host gets no use of the person's ssh agent, and one refusal is the end of it.
#[test]
fn a_removed_host_is_told_without_the_agent_and_not_again_once_it_refuses() {
    let (here, _there, _) = pair("agent");
    let p = json!({"label": "a", "host": "agent.sock", "user": "you", "forward_agent": true});
    let h = ok(&here, "host.add", p)["host_id"].clone();
    let h = h.as_str().unwrap();
    let c = granted(&here, &["read", "control"]);
    start_there(&here, &c, h, &Value::Null).unwrap();
    let why = "you@agent.sock: Permission denied (publickey).\n";
    std::fs::write(dir().join("agent.sock.down"), why).unwrap();
    ok(&here, "host.remove", json!({"host_id": h}));
    let out = ok(&here, "token.revoke", json!({"token_id": c.token}));
    assert_eq!(out["stopped"]["ending_on_hosts"], json!([h]), "{out}");
    until("the refusal to settle it", || {
        let e = ok(&here, "events.poll", json!({"after": 0}));
        let mut e = e.as_array().unwrap().iter();
        e.any(|e| e["kind"] == "token.host_ended" && e["data"]["outcome"] == "refused")
    });
    let tried = std::fs::read_to_string(dir().join("agent.sock.tried")).unwrap();
    let args: Vec<&str> = tried.split_whitespace().collect();
    assert!(args.contains(&"-a") && !args.contains(&"-A"), "{tried}");
    let listed = ok(&here, "token.list", json!({}));
    assert_eq!(listed[0]["ending_on_hosts"], json!([]), "{listed}");
}

/// What could not be ended after a restart is not started; reading, and the person, go on.
#[test]
fn work_that_cannot_be_recorded_is_not_started_on_the_other_machine() {
    let (_, there, _) = pair("unsaved");
    let state = common::unique_dir("unsaved");
    let start = || Runtime::with_state(Some(state.join("layout.json")));
    let here = start();
    let h = add(&here, "unsaved");
    let c = granted(&here, &["read", "control"]);
    let file = state.join("ext/grants-there.json");
    std::fs::create_dir_all(&file).unwrap(); // nothing can be written over a directory
    let e = start_there(&here, &c, &h, &Value::Null).unwrap_err();
    assert_eq!(e.code, "persist_failed", "{e:?}");
    bridge(&here, &c, &h, "session.list", json!({})).unwrap();
    // Also once the machine is known from a call that started nothing.
    let e = start_there(&here, &c, &h, &Value::Null).unwrap_err();
    assert_eq!(e.code, "persist_failed", "{e:?}");
    assert_eq!(ok(&there, "session.list", json!({})), json!([]));
    start_there(&here, &Caller::full(), &h, &Value::Null).unwrap();
    std::fs::remove_dir(&file).unwrap();
    let s = start_there(&here, &c, &h, &Value::Null).unwrap();
    assert!(running(&there, &s));
    // Written by a newer build: left alone.
    std::fs::write(&file, r#"{"store_schema": 99, "data": []}"#).unwrap();
    let here = start();
    let e = start_there(&here, &c, &h, &Value::Null).unwrap_err();
    assert_eq!(e.code, "store_frozen", "{e:?}");
}

/// One failed attempt puts off everything that machine is to be told: with many ended grants there
/// it does not hold up the others.
#[test]
fn a_machine_that_does_not_answer_is_tried_once_for_all_its_grants() {
    let (here, _there, h) = pair("silent");
    let (_, answers, _) = pair("answers");
    let h2 = add(&here, "answers");
    let c = [0, 1, 2].map(|_| granted(&here, &["read", "control"]));
    for c in &c {
        start_there(&here, c, &h, &Value::Null).unwrap();
    }
    let s = start_there(&here, &c[2], &h2, &Value::Null).unwrap();
    std::fs::write(dir().join("silent.sock.down"), "").unwrap();
    ok(&here, "token.revoke_subject", json!({"subject": "w"}));
    until("the machine that answers to be told", || {
        !running(&answers, &s)
    });
    let tried = std::fs::read_to_string(dir().join("silent.sock.tried")).unwrap();
    assert_eq!(tried.lines().count(), 1, "{tried}");
}

/// The other daemon ends the work by itself when the token runs out, told or not.
#[test]
fn the_other_machine_ends_an_expired_tokens_work_by_itself() {
    let (_here, there, _h) = pair("expiry");
    let mut c = seyal_core::client::Client::connect(&dir().join("expiry.sock")).unwrap();
    let id = format!("remote:{}", "a".repeat(32));
    let limits = |id: &str| json!({"scopes": ["read", "control"], "actions": ["session.create"], "grant": {"id": id, "ttl_secs": 2}});
    let got = c.call("core.restrict", limits(&id)).unwrap();
    assert_eq!(got["grant"], json!({"id": id, "approved": false}));
    let made = c
        .call("session.create", json!({"argv": ["/bin/cat"]}))
        .unwrap();
    let s = made["session"].as_str().unwrap().to_string();
    assert!(running(&there, &s));
    until("the token to run out", || {
        ok(&there, "schedule.tick", json!({}));
        !running(&there, &s)
    });
    let e = c.call("session.create", json!({})).unwrap_err().to_string();
    assert!(e.starts_with("auth_failed"), "{e}");
    // An id that names no grant leaves the connection with nothing.
    let mut c = seyal_core::client::Client::connect(&dir().join("expiry.sock")).unwrap();
    let e = c.call("core.restrict", limits("t1")).unwrap_err();
    assert!(e.to_string().starts_with("invalid_params"), "{e}");
    let e = c.call("session.list", json!({})).unwrap_err().to_string();
    assert!(e.starts_with("denied"), "{e}");
    // `grant` was a boolean on development builds: it names no grant to expire or revoke, so it is
    // refused the same way.
    for grant in [true, false] {
        let mut c = seyal_core::client::Client::connect(&dir().join("expiry.sock")).unwrap();
        let p = json!({"scopes": ["read", "control"], "grant": grant});
        let e = c.call("core.restrict", p).unwrap_err().to_string();
        assert!(e.starts_with("invalid_params"), "{grant}: {e}");
        let e = c.call("session.list", json!({})).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{grant}: {e}");
    }
}

/// A `seyalctl` that is not there, or finds no daemon, called nothing: its key is free again.
#[test]
fn a_call_that_never_reached_a_daemon_leaves_its_key_free() {
    dir();
    let here = Runtime::new();
    let h = add(&here, "nobody"); // no daemon listens there
    let c = granted(&here, &["read", "input", "control"]);
    for _ in 0..2 {
        let p = json!({"host_id": h, "method": "session.send_text", "idempotency_key": "k",
            "params": {"session": "s1", "text": "x"}});
        let e = access::with_caller(Some(c.clone()), || here.call("host.api", p)).unwrap_err();
        assert_eq!(e.code, "remote_failed", "{e:?}");
        assert!(e.message.contains("cannot reach seyald"), "{e:?}");
    }
}

/// The same refusal from a real older release, daemon and `seyalctl`, not from a stand-in.
#[test]
fn a_real_older_release_refuses_a_limited_call_and_serves_the_persons() {
    let Some(older) = std::env::var_os("SEYAL_TEST_OLDER_SEYAL").map(PathBuf::from) else {
        common::skipped(
            "set SEYAL_TEST_OLDER_SEYAL to a directory with seyald and seyalctl of an older Seyal, v2026.12.22 for example",
        );
        return;
    };
    std::os::unix::fs::symlink(&older, dir().join("older")).unwrap();
    let sock = dir().join("older.sock");
    let state = common::unique_dir("older");
    let mut daemon = std::process::Command::new(older.join("seyald"))
        .env("SEYAL_SOCKET", &sock)
        .env("HOME", &state)
        .env("XDG_DATA_HOME", state.join("data"))
        .spawn()
        .unwrap();
    common::wait_ready(&sock);
    let here = Runtime::new();
    let h = add(&here, "older");
    let c = granted(&here, &["read", "control"]);
    ok(&here, "host.connect", json!({"host_id": h}));
    let p = json!({"host_id": h, "remote_socket": sock.display().to_string()});
    let forward = ok(&here, "forward.socket", p)["forward_id"].clone();
    let refused = [Value::Null, forward].map(|via| start_there(&here, &c, &h, &via));
    let p = json!({"host_id": h, "method": "session.list"});
    let own = here.call("host.api", p);
    let _ = daemon.kill();
    let _ = daemon.wait();
    for r in refused {
        assert_eq!(r.unwrap_err().code, "missing_feature");
    }
    assert_eq!(own.unwrap(), json!([]), "nothing was started there");
}
