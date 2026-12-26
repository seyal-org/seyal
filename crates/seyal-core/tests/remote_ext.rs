//! Remote actions against a fake `ssh` (SEYAL_SSH): argv, state, classification, forwards,
//! bridge, copy and tokens. No real ssh server is involved, so none of this is live ssh
//! verification; it checks what seyal-core asks ssh to do and how it reacts to ssh's answers.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Once},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const FAKE_SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"
# A run with a very long command line (the remote activity tests send multi-kilobyte arguments)
# is not logged: a long line is written in pieces and would interleave with the lines other
# tests read from this shared log.
line="$*"
[ "${#line}" -le 1000 ] && printf '%s\n' "$line" >> "$D/log"
PATH="$D:$PATH"
ctl=""; op=""; master=0; fwd=""; interactive=0
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -tt) interactive=1; shift;;
    -p|-i|-J) shift 2;;
    -L|-R|-D) fwd="$2"; shift 2;;
    *) shift;;
  esac
done
dest="$1"; shift
host="${dest#*@}"
case "$host" in
  denied.example) echo "$dest: Permission denied (publickey)." >&2; exit 255;;
  hostkey.example) echo "Host key verification failed." >&2; exit 255;;
  unknown.example) echo "No ED25519 host key is known for unknown.example and you have requested strict checking." >&2; echo "Host key verification failed." >&2; exit 255;;
  changed.example) echo "@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@" >&2; echo "Host key verification failed." >&2; exit 255;;
  weird.example) echo "something odd happened" >&2; exit 255;;
  down.example) echo "ssh: connect to host down.example port 22: Connection refused" >&2; exit 255;;
esac
if [ "$interactive" = 1 ] && [ $# -eq 0 ]; then
  printf 'ENV host=%s token_present=%s pane_present=%s session_present=%s cli_present=%s\n' "$host" "${SEYAL_TOKEN+x}" "${SEYAL_PANE_TOKEN+x}" "${SEYAL_SESSION+x}" "${SEYAL_CLI+x}" >> "$D/env-log"
  exec cat
fi
if [ -n "$op" ]; then
  case "$op" in
    check) [ -e "$ctl" ] && exit 0; echo "Control socket connect($ctl): No such file or directory" >&2; exit 255;;
    exit) rm -f "$ctl"; exit 0;;
    forward) [ -e "$ctl" ] || exit 255
      case "$fwd" in /*:/*) ln -sf "${fwd#*:}" "${fwd%%:*}";; esac; exit 0;;
    cancel) [ -e "$ctl" ] || exit 255; exit 0;;
  esac
fi
if [ "$master" = 1 ]; then touch "$ctl"; exit 0; fi
case "$host" in drop*.example) dropping=1;; *) dropping=0;; esac
if [ "$dropping" = 1 ]; then
  # The request reaches the far side and runs; the link dies before the answer comes back.
  sh -c "$1" >/dev/null 2>&1
  echo "client_loop: send disconnect: Broken pipe" >&2; exit 255
fi
# The remote shell reports a filesystem permission error (a non-255 exit) for any command it is
# asked to run: ssh connected fine, so this must not be mistaken for an ssh auth failure.
case "$host" in permfail.example) echo "cat: /x: Permission denied" >&2; exit 1;; esac
exec sh -c "$1"
"#;

const FAKE_SEYALCTL: &str = r#"#!/bin/sh
case "$1" in
  core.info) echo '{"protocol":1,"min_protocol":1,"version":"x","features":[]}';;
  *) printf '{"method":"%s","params":%s}' "$1" "$2";;
esac
"#;

fn fake_dir() -> &'static Path {
    static ONCE: Once = Once::new();
    static mut DIR: Option<PathBuf> = None;
    ONCE.call_once(|| {
        let d = std::env::temp_dir().join(format!("syfake-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (n, body) in [("ssh", FAKE_SSH), ("seyalctl", FAKE_SEYALCTL)] {
            let p = d.join(n);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // SAFETY: set once, before any test thread reads it (all tests call fake_dir first).
        unsafe {
            std::env::set_var("SEYAL_SSH", d.join("ssh"));
            DIR = Some(d);
        }
    });
    #[allow(
        static_mut_refs,
        reason = "DIR is written once under a Once, then only read"
    )]
    // SAFETY: DIR is written once under the surrounding Once and only read afterwards.
    unsafe {
        DIR.as_deref().unwrap()
    }
}

fn log_lines(host: &str) -> Vec<String> {
    std::fs::read_to_string(fake_dir().join("log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            l.ends_with(host) || l.contains(&format!("{host} ")) || l.contains(&format!("@{host}"))
        })
        .map(String::from)
        .collect()
}

fn rt_in(name: &str) -> (Arc<Runtime>, PathBuf) {
    fake_dir();
    let d = std::env::temp_dir().join(format!("syrx-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn add(r: &Arc<Runtime>, label: &str, host: &str, extra: Value) -> String {
    let mut p = json!({"label": label, "host": host, "user": "me"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    ok(r, "host.add", p)["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn profiles_are_validated_persisted_and_independent() {
    let (r, d) = rt_in("profiles");
    let a = add(&r, "alpha", "ok.example", json!({"port": 2200}));
    let b = add(&r, "beta", "down.example", json!({}));
    assert_ne!(a, b);
    assert_eq!(
        code(
            &r,
            "host.add",
            json!({"label":"x","host":"-oProxyCommand=evil"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "host.add", json!({"label":"alpha","host":"y.example"})),
        "conflict"
    );
    assert_eq!(
        code(&r, "host.connect", json!({"host_id":"h99"})),
        "not_found"
    );
    // Agent forwarding is off unless explicitly enabled per host.
    let list = ok(&r, "host.list", json!({}));
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|h| h["forward_agent"] == false)
    );
    // One host failing does not touch the other.
    ok(&r, "host.connect", json!({"host_id": a}));
    assert_eq!(code(&r, "host.connect", json!({"host_id": b})), "network");
    let states: Vec<String> = ok(&r, "host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["state"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(states, ["connected", "failed"]);
    // Persisted: a new runtime on the same directory sees the profiles (not connections).
    drop(r);
    let r2 = Runtime::with_state(Some(d.join("layout.json")));
    let l = ok(&r2, "host.list", json!({}));
    assert_eq!(l.as_array().unwrap().len(), 2);
    assert_eq!(l[0]["port"], 2200);
    assert!(
        l.as_array()
            .unwrap()
            .iter()
            .all(|h| h["state"] == "disconnected")
    );
    ok(&r2, "host.remove", json!({"host_id": a}));
    assert_eq!(ok(&r2, "host.list", json!({})).as_array().unwrap().len(), 1);
}

#[test]
fn connect_reuses_control_connection_and_exec_runs_through_it() {
    let (r, _d) = rt_in("conn");
    let h = add(&r, "ok", "reuse.ok", json!({"keepalive_secs": 30}));
    let v = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(v["state"], "connected");
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo hi; echo err >&2"}),
    );
    assert_eq!(
        (o["status"].clone(), o["stdout"].as_str().unwrap().trim()),
        (json!(0), "hi")
    );
    let log = log_lines("reuse.ok").join("\n");
    assert!(
        log.contains("ControlMaster=yes") && log.contains("ControlPersist"),
        "{log}"
    );
    assert!(log.contains("BatchMode=yes") && log.contains("ServerAliveInterval=30"));
    assert!(log.contains("-a "), "agent forwarding explicitly off");
    assert!(!log.contains("-A "));
    // Second connect is a no-op reuse (no new master).
    let masters = || {
        log_lines("reuse.ok")
            .iter()
            .filter(|l| l.contains("ControlMaster=yes"))
            .count()
    };
    let before = masters();
    ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(masters(), before);
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "connected"
    );
    ok(&r, "host.disconnect", json!({"host_id": h}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "disconnected"
    );
}

#[test]
fn agent_forwarding_is_per_host_opt_in_and_edit_drops_the_connection() {
    let (r, _d) = rt_in("agent");
    let h = add(&r, "fwd", "agent.ok", json!({"forward_agent": true}));
    ok(&r, "host.connect", json!({"host_id": h}));
    assert!(log_lines("agent.ok").iter().any(|l| l.contains("-A ")));
    let e = ok(
        &r,
        "host.edit",
        json!({"host_id": h, "forward_agent": false}),
    );
    assert_eq!(e["disconnected_for_edit"], true);
    assert_eq!(e["state"], "disconnected");
    assert_eq!(e["forward_agent"], false);
}

#[test]
fn auth_failure_is_classified_and_never_retried_in_a_loop() {
    let (r, _d) = rt_in("auth");
    let h = add(&r, "den", "denied.example", json!({}));
    assert_eq!(
        code(&r, "host.connect", json!({"host_id": h})),
        "auth_failed"
    );
    let n = log_lines("denied.example").len();
    assert!(n >= 1);
    // No further ssh attempts without force, for any operation.
    for (m, p) in [
        ("host.connect", json!({"host_id": h})),
        ("host.exec", json!({"host_id": h, "command": "true"})),
        ("host.check", json!({"host_id": h})),
    ] {
        let e = r.call(m, p);
        assert!(e.is_err() || m == "host.check", "{m}");
        if let Err(e) = e {
            assert_eq!(e.code, "auth_failed", "{m}");
            assert!(e.message.contains("force:true"));
        }
    }
    assert_eq!(log_lines("denied.example").len(), n, "no ssh was started");
    let v = ok(&r, "host.list", json!({}));
    assert_eq!(v[0]["state"], "auth_failed");
    assert_eq!(v[0]["error"]["retry_safe"], false);
    // After the person fixes credentials, force tries again (and fails again here).
    assert_eq!(
        code(&r, "host.connect", json!({"host_id": h, "force": true})),
        "auth_failed"
    );
    assert!(log_lines("denied.example").len() > n);
    let k = add(&r, "key", "hostkey.example", json!({}));
    assert_eq!(code(&r, "host.connect", json!({"host_id": k})), "host_key");
    let net = r
        .call(
            "host.connect",
            json!({"host_id": add(&r, "dn", "down.example", json!({}))}),
        )
        .unwrap_err();
    assert!(net.message.contains("retry_safe=true"), "{}", net.message);
}

#[test]
fn host_check_reports_setup_without_installing_anything() {
    let (r, _d) = rt_in("check");
    let h = add(&r, "chk", "ok.example", json!({}));
    let v = ok(&r, "host.check", json!({"host_id": h}));
    let checks: Vec<(String, bool)> = v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["check"].as_str().unwrap().into(),
                c["ok"].as_bool().unwrap(),
            )
        })
        .collect();
    assert!(
        checks.contains(&("link".into(), true))
            && checks.contains(&("authentication".into(), true)),
        "{checks:?}"
    );
    // The fake host has our fake seyalctl and seyald on PATH only if present; seyald is not.
    assert!(
        checks.contains(&("seyald_installed".into(), false)),
        "{checks:?}"
    );
    assert_eq!(v["ok"], false);
    let bad = add(&r, "den2", "hostkey.example", json!({}));
    let v = ok(&r, "host.check", json!({"host_id": bad}));
    assert_eq!(v["ok"], false);
    assert!(
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check"] == "host_trust" && c["ok"] == false)
    );
}

#[test]
fn forwards_default_to_loopback_conflict_and_clean_up_on_disconnect() {
    let (r, _d) = rt_in("fwd");
    let h = add(&r, "f", "fwd.ok", json!({}));
    let req = |port: u16, extra: Value| {
        let mut p =
            json!({"host_id": h, "direction": "local", "listen_port": port, "target_port": 3000});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    assert_eq!(
        code(&r, "forward.open", req(48001, json!({}))),
        "not_connected"
    );
    ok(&r, "host.connect", json!({"host_id": h}));
    let f = ok(&r, "forward.open", req(48001, json!({})));
    assert_eq!(f["listen"], "127.0.0.1:48001");
    assert_eq!(f["exposed"], false);
    assert!(
        log_lines("fwd.ok")
            .iter()
            .any(|l| l.contains("-O forward -L 127.0.0.1:48001:127.0.0.1:3000"))
    );
    assert_eq!(code(&r, "forward.open", req(48001, json!({}))), "conflict");
    let _busy = std::net::TcpListener::bind(("127.0.0.1", 48002)).unwrap();
    assert_eq!(
        code(&r, "forward.open", req(48002, json!({}))),
        "port_in_use"
    );
    assert_eq!(
        code(&r, "forward.open", req(0, json!({}))),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "forward.open",
            req(48003, json!({"target_host": "a;b"}))
        ),
        "invalid_params"
    );
    let wide = ok(&r, "forward.open", req(48004, json!({"expose": true})));
    assert_eq!(wide["exposed"], true);
    assert!(
        wide["note"]
            .as_str()
            .unwrap()
            .contains("Not verified secure")
    );
    let rev = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "reverse", "listen_port": 9100, "target_port": 3000}),
    );
    assert_eq!(
        rev["listening_observed"],
        Value::Null,
        "reverse cannot be observed locally"
    );
    assert_eq!(
        ok(&r, "forward.list", json!({"host_id": h}))
            .as_array()
            .unwrap()
            .len(),
        3
    );
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        2
    );
    ok(&r, "host.disconnect", json!({"host_id": h}));
    assert!(
        ok(&r, "forward.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty(),
        "forwards die with the connection"
    );
    assert!(
        log_lines("fwd.ok")
            .iter()
            .any(|l| l.contains("-O cancel -R 127.0.0.1:9100"))
    );
    let events = r.events_after(0, Duration::from_millis(1));
    assert!(events.iter().filter(|e| e.kind == "forward.closed").count() >= 3);
}

#[test]
fn bridge_quotes_everything_and_rejects_unsupported_actions() {
    let (r, _d) = rt_in("bridge");
    let h = add(&r, "b", "ok.example", json!({}));
    let marker = std::env::temp_dir().join(format!("pwned-{}", std::process::id()));
    let nasty = format!("'; touch {}; echo '", marker.display());
    let v = ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "session.list", "params": {"x": nasty}}),
    );
    assert_eq!(v["method"], "session.list");
    assert_eq!(
        v["params"]["x"],
        nasty.as_str(),
        "param arrived intact, not interpreted"
    );
    assert!(!marker.exists());
    for bad in [
        "host.exec",
        "remote.exec",
        "token.issue",
        "core.restrict",
        "events.poll",
        "nope.nothing",
        "x'; touch y; '",
    ] {
        assert_eq!(
            code(&r, "host.api", json!({"host_id": h, "method": bad})),
            "unsupported",
            "{bad}"
        );
    }
}

#[test]
fn forwarded_socket_reaches_a_real_remote_seyald() {
    let (r, d) = rt_in("sock");
    // A real daemon plays the remote side; the fake ssh "forwards" by linking its socket.
    let remote = d.join("remote.sock");
    let _ = std::fs::remove_file(&remote);
    let (rr, rs) = (Runtime::new(), remote.clone());
    thread::spawn(move || server::serve(rr, &rs).unwrap());
    wait_for_socket(&remote);
    let h = add(&r, "s", "ok.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(
        code(
            &r,
            "forward.socket",
            json!({"host_id": h, "remote_socket": "relative.sock"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "forward.socket",
            json!({"host_id": h, "remote_socket": "/a:b"})
        ),
        "invalid_params"
    );
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote.display().to_string()}),
    );
    let local = PathBuf::from(f["socket"].as_str().unwrap());
    let mut c = Client::connect(&local).unwrap();
    assert_eq!(c.call("core.info", json!({})).unwrap()["protocol"], 1);
    let info = ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "core.info", "forward_id": f["forward_id"]}),
    );
    assert_eq!(info["name"], "seyal-core");
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    assert!(
        std::fs::symlink_metadata(&local).is_err(),
        "local socket removed with the forward"
    );
    let _ = d;
}

#[test]
fn copy_through_ssh_resumes_and_verifies() {
    let (r, d) = rt_in("copy");
    let h = add(&r, "c", "ok.example", json!({}));
    let src = d.join("big.bin");
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 241) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let dst = d.join("remote copy.bin");
    let p = |extra: Value| {
        let mut v = json!({"host_id": h, "local_path": src, "remote_path": dst});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v
    };
    let a = ok(&r, "host.copy_to", p(json!({"max_bytes": 60_000})));
    assert_eq!(a["complete"], false);
    let b = ok(&r, "host.copy_to", p(json!({})));
    assert_eq!(
        (
            b["complete"].clone(),
            b["resumed_from"].clone(),
            b["verified"].clone()
        ),
        (json!(true), json!(60_000), json!(true))
    );
    assert_eq!(std::fs::read(&dst).unwrap(), data);
    assert_eq!(
        code(&r, "host.copy_to", p(json!({}))),
        "copy_failed",
        "no silent overwrite"
    );
    assert_eq!(
        code(
            &r,
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "remote_path": "/tmp/../etc/x"})
        ),
        "copy_failed"
    );
    let back = d.join("back.bin");
    let v = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": dst, "local_path": back}),
    );
    assert_eq!(v["verified"], true);
    assert_eq!(std::fs::read(&back).unwrap(), data);
}

#[test]
fn version_negotiation_explains_incompatibility() {
    let (r, _d) = rt_in("ver");
    let info = ok(&r, "core.info", json!({}));
    assert_eq!(info["protocol"], 1);
    assert_eq!(info["min_protocol"], 1);
    assert!(
        info["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "scoped-tokens")
    );
    assert_eq!(
        ok(&r, "core.hello", json!({"protocol": 7, "min_protocol": 1}))["negotiated"],
        1
    );
    let e = r
        .call("core.hello", json!({"protocol": 9, "min_protocol": 4}))
        .unwrap_err();
    assert_eq!(e.code, "incompatible_protocol");
    assert!(e.message.contains("upgrade seyald"), "{}", e.message);
    assert_eq!(
        code(
            &r,
            "core.hello",
            json!({"protocol": 1, "require": ["teleport"]})
        ),
        "missing_feature"
    );
}

/// Bounded wait: a daemon that failed to start fails the test instead of hanging it.
fn wait_for_socket(p: &std::path::Path) {
    common::wait_ready(p);
}

fn start_daemon(name: &str) -> (Arc<Runtime>, PathBuf, PathBuf) {
    let (rt, d) = rt_in(name);
    let sock = d.join("tok.sock"); // private dir: the daemon refuses sockets in shared directories
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    wait_for_socket(&sock);
    (rt, sock, d)
}

#[test]
fn tokens_are_scoped_hashed_expiring_revocable_and_bound_to_sessions() {
    let (rt, sock, d) = start_daemon("tok");
    let mut admin = Client::connect(&sock).unwrap();
    let s1 = admin
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let s2 = admin
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // Escalation to approve is refused at issue time.
    let e = admin
        .call(
            "token.issue",
            json!({"label":"x","kind":"agent","subject":"a","scopes":["approve"],"ttl_secs":60}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    let t = admin.call("token.issue", json!({"label":"phone","kind":"device","subject":"pixel","scopes":["read","input"],"sessions":[s1],"ttl_secs":3600})).unwrap();
    let secret = t["token"].as_str().unwrap().to_string();
    let stored = std::fs::read_to_string(d.join("ext/tokens.json")).unwrap();
    assert!(!stored.contains(&secret), "only a hash is stored");
    assert!(!format!("{:?}", admin.call("token.list", json!({})).unwrap()).contains(&secret));

    let mut c = Client::connect(&sock).unwrap();
    assert!(
        c.call("core.auth", json!({"token": "syt_wrong"}))
            .unwrap_err()
            .to_string()
            .starts_with("auth_failed")
    );
    let a = c.call("core.auth", json!({"token": secret})).unwrap();
    assert_eq!(a["scopes"], json!(["read", "input"]));
    // Verbs: control and approve are gone; sessions: only s1.
    assert!(
        c.call("session.create", json!({}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    assert!(
        c.call("token.list", json!({}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    assert!(c.call("session.read", json!({"session": s1})).is_ok());
    let wrong = c
        .call("session.read", json!({"session": s2}))
        .unwrap_err()
        .to_string();
    assert!(
        wrong.starts_with("denied") && wrong.contains("limited to sessions"),
        "{wrong}"
    );
    // Events are filtered to the token's sessions: no cross-session event leak.
    let ev = c.call("events.poll", json!({})).unwrap();
    assert_eq!(ev["filtered"], true);
    assert!(
        ev["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["data"]["session"] == s1.as_str()),
        "no cross-session event leak: {ev}"
    );
    // Revocation takes effect on the live connection.
    admin
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    assert!(
        c.call("session.read", json!({"session": s1}))
            .unwrap_err()
            .to_string()
            .starts_with("auth_failed")
    );
    assert!(
        Client::connect(&sock)
            .unwrap()
            .call("core.auth", json!({"token": secret}))
            .unwrap_err()
            .to_string()
            .contains("revoked")
    );
    // Persisted grants survive a restart; expiry is enforced.
    let rt2 = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(
        rt2.call("token.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let short = rt
        .call(
            "token.issue",
            json!({"label":"s","kind":"agent","subject":"a","scopes":["read"],"ttl_secs":1}),
        )
        .unwrap();
    thread::sleep(Duration::from_millis(2100));
    let e = rt
        .call("core.auth", json!({"token": short["token"]}))
        .unwrap_err();
    assert_eq!(e.code, "auth_failed");
    assert!(e.message.contains("expired"));
}

// ---- F09 step 3: host identity, forwarding defaults, uncertain outcomes -------------------------

fn all_log() -> String {
    std::fs::read_to_string(fake_dir().join("log")).unwrap_or_default()
}

#[test]
fn unknown_and_changed_host_keys_fail_closed_and_are_never_accepted_automatically() {
    let (r, _d) = rt_in("hostid");
    for (label, host) in [("unk", "unknown.example"), ("chg", "changed.example")] {
        let h = add(&r, label, host, json!({}));
        assert_eq!(
            code(&r, "host.connect", json!({"host_id": h})),
            "host_key",
            "{host}"
        );
        let n = log_lines(host).len();
        // Not retried by anything without force; the hint says to resolve it through ssh itself.
        for (m, p) in [
            ("host.connect", json!({"host_id": h})),
            ("host.exec", json!({"host_id": h, "command": "true"})),
            ("host.api", json!({"host_id": h, "method": "session.list"})),
        ] {
            let e = r.call(m, p).unwrap_err();
            assert_eq!(e.code, "host_key", "{host} {m}");
            assert!(e.message.contains("force:true"), "{}", e.message);
        }
        assert_eq!(log_lines(host).len(), n, "{host}: ssh was started again");
        let st = ok(&r, "host.status", json!({"host_id": h}));
        assert_eq!(st["state"], "failed");
        assert_eq!(st["error"]["code"], "host_key");
        assert!(
            st["error"]["hint"]
                .as_str()
                .unwrap()
                .contains("known_hosts yourself"),
            "{st}"
        );
    }
    // Seyal never tells ssh to trust anything: no option that disables or auto-accepts checking.
    let log = all_log();
    for banned in [
        "StrictHostKeyChecking",
        "UserKnownHostsFile",
        "accept-new",
        "CheckHostIP",
        "VerifyHostKeyDNS",
    ] {
        assert!(!log.contains(banned), "ssh was run with {banned}: {log}");
    }
}

#[test]
fn no_agent_x11_or_port_forwarding_unless_the_profile_asks_and_forwards_are_explicit() {
    let (r, _d) = rt_in("fwddefaults");
    let h = add(&r, "plain", "plain.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    ok(&r, "host.exec", json!({"host_id": h, "command": "true"}));
    ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "session.list"}),
    );
    let lines = log_lines("plain.ok");
    assert!(lines.len() >= 3, "{lines:?}");
    for l in &lines {
        let words: Vec<&str> = l.split_whitespace().collect();
        assert!(words.contains(&"-a"), "agent forwarding not off: {l}");
        assert!(
            words.contains(&"-x") && l.contains("ForwardX11=no"),
            "X11 not off: {l}"
        );
        assert!(
            l.contains("ClearAllForwardings=yes"),
            "config forwards not cleared: {l}"
        );
        for flag in ["-A", "-X", "-Y", "-L", "-R", "-D", "-W"] {
            assert!(!words.contains(&flag), "{flag} in {l}");
        }
    }
    // A forward is the one request that omits the clear, and it names exactly what it forwards.
    let f = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": 48411, "target_port": 3000}),
    );
    assert_eq!(f["listen"], "127.0.0.1:48411");
    let fl: Vec<String> = log_lines("plain.ok")
        .into_iter()
        .filter(|l| l.contains("-O forward"))
        .collect();
    assert_eq!(fl.len(), 1, "{fl:?}");
    assert!(fl[0].contains("-L 127.0.0.1:48411:127.0.0.1:3000"));
    assert!(!fl[0].contains("ClearAllForwardings") && fl[0].contains("-x"));
    // ...and it never reads the user's ssh config, whose LocalForward/RemoteForward/DynamicForward
    // entries `ssh -O forward` would otherwise request too. Every other run still reads it.
    assert!(fl[0].contains("-F /dev/null"), "{}", fl[0]);
    assert!(
        log_lines("plain.ok")
            .iter()
            .filter(|l| !l.contains("-O forward"))
            .all(|l| !l.contains("-F /dev/null")),
        "only the forward request ignores the config"
    );
    // Agent forwarding is the profile's explicit opt-in, and only that.
    let a = add(&r, "agent", "agentfwd.ok", json!({"forward_agent": true}));
    ok(&r, "host.connect", json!({"host_id": a}));
    let al = log_lines("agentfwd.ok").join("\n");
    assert!(al.contains("-A ") && !al.contains(" -a "), "{al}");
    assert!(
        al.contains("-x") && al.contains("ClearAllForwardings=yes"),
        "{al}"
    );
}

#[test]
fn a_dropped_link_after_a_state_changing_request_is_uncertain_and_never_repeated() {
    let (r, d) = rt_in("uncertain");
    let h = add(&r, "drop", "drop.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let side = d.join("side");
    let cmd = format!("echo ran >> {}", side.display());
    let n0 = log_lines("drop.example").len();
    // The request ran remotely; the link died before the answer.
    let e = r
        .call(
            "host.exec",
            json!({"host_id": h, "command": cmd, "idempotency_key": "deploy-1"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    assert!(
        e.message.contains("deploy-1") && e.message.contains("not retried"),
        "{}",
        e.message
    );
    assert_eq!(std::fs::read_to_string(&side).unwrap().lines().count(), 1);
    assert_eq!(
        log_lines("drop.example").len(),
        n0 + 1,
        "exactly one ssh run, no retry"
    );
    // Asking again with the same key does not run it again: the caller must look first.
    let again = r
        .call(
            "host.exec",
            json!({"host_id": h, "command": cmd, "idempotency_key": "deploy-1"}),
        )
        .unwrap_err();
    assert_eq!(again.code, "outcome_uncertain");
    assert_eq!(
        std::fs::read_to_string(&side).unwrap().lines().count(),
        1,
        "repeated blindly"
    );
    assert_eq!(
        log_lines("drop.example").len(),
        n0 + 1,
        "ssh was started for a refused repeat"
    );
    // Reconciling is the caller's decision, made explicit: only then is it run once more.
    let _ = r.call(
        "host.exec",
        json!({"host_id": h, "command": cmd, "idempotency_key": "deploy-1", "retry_uncertain": true}),
    );
    assert_eq!(std::fs::read_to_string(&side).unwrap().lines().count(), 2);
    // Without a key one is made up and reported, so the same reconcile path exists.
    let e = r
        .call("host.exec", json!({"host_id": h, "command": cmd}))
        .unwrap_err();
    assert_eq!(e.code, "outcome_uncertain");
    assert!(e.message.contains("op-"), "{}", e.message);
    // A bridged state-changing action is tracked the same way; a read-only one is not.
    let e = r
        .call(
            "host.api",
            json!({"host_id": h, "method": "session.close", "params": {"session": "s1"}, "idempotency_key": "close-1"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    let e = r
        .call("host.api", json!({"host_id": h, "method": "session.list"}))
        .unwrap_err();
    assert_eq!(e.code, "connection_dropped", "{e:?}");
    assert!(e.message.contains("retry_safe=false"), "{}", e.message);
}

#[test]
fn a_completed_operation_key_is_not_run_a_second_time() {
    let (r, d) = rt_in("oncekey");
    let h = add(&r, "ok", "once.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let side = d.join("side");
    let cmd = format!("echo ran >> {}", side.display());
    let first = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": cmd, "idempotency_key": "k1"}),
    );
    assert_eq!(first["operation_key"], "k1");
    assert_eq!(
        code(
            &r,
            "host.exec",
            json!({"host_id": h, "command": cmd, "idempotency_key": "k1"})
        ),
        "already_done"
    );
    assert_eq!(std::fs::read_to_string(&side).unwrap().lines().count(), 1);
    // A key belongs to one host: the same key on another host is its own operation.
    let other = add(&r, "other", "other.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": other}));
    ok(
        &r,
        "host.exec",
        json!({"host_id": other, "command": "true", "idempotency_key": "k1"}),
    );
}

#[test]
fn local_copy_paths_stay_inside_the_authorized_roots_even_through_links() {
    let (r, d) = rt_in("copyroots");
    let h = add(&r, "c", "ok.example", json!({}));
    let outside = std::env::temp_dir().join(format!("syout-{}", std::process::id()));
    let _ = common::remove_own(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret"), "OUTSIDE-COPY-SENTINEL").unwrap();
    std::os::unix::fs::symlink(outside.join("secret"), d.join("link-in")).unwrap();
    // Upload: a path outside, a link inside that points outside, and `..` out of the root.
    for src in [
        outside.join("secret"),
        d.join("link-in"),
        d.join("../../etc/hosts"),
    ] {
        let e = r
            .call(
                "host.copy_to",
                json!({"host_id": h, "local_path": src, "remote_path": d.join("up.out")}),
            )
            .unwrap_err();
        assert!(
            ["denied", "not_found"].contains(&e.code.as_str()),
            "{src:?}: {e:?}"
        );
    }
    assert!(!d.join("up.out").exists());
    // Download: the resumable partial is a link to a file outside: refused, nothing written.
    std::fs::write(d.join("remote.bin"), "payload").unwrap();
    std::os::unix::fs::symlink(outside.join("secret"), d.join("dl.bin.seyal-part")).unwrap();
    let e = r
        .call(
            "host.copy_from",
            json!({"host_id": h, "remote_path": d.join("remote.bin"), "local_path": d.join("dl.bin")}),
        )
        .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    assert_eq!(
        std::fs::read_to_string(outside.join("secret")).unwrap(),
        "OUTSIDE-COPY-SENTINEL"
    );
    assert!(!d.join("dl.bin").exists());
    // And a target outside the roots is refused up front.
    let e = r
        .call(
            "host.copy_from",
            json!({"host_id": h, "remote_path": d.join("remote.bin"), "local_path": outside.join("x")}),
        )
        .unwrap_err();
    assert_eq!(e.code, "denied");
}

use seyal_core::access::{self, Caller};

fn as_token<T>(token: &str, f: impl FnOnce() -> T) -> T {
    let mut c = Caller::full();
    c.token = Some(token.to_string());
    access::with_caller(Some(c), f)
}

#[test]
fn a_grant_cannot_relabel_or_repoint_a_host_via_host_edit() {
    let (r, _d) = rt_in("h7edit");
    let hid = add(&r, "db", "prod.example", json!({"environment": "prod"}));
    let tok = ok(
        &r,
        "token.issue",
        json!({"label":"a","kind":"agent","subject":"bot","scopes":["read","control"],
            "hosts":[hid.clone()],"ttl_secs":600}),
    )["token"]
        .as_str()
        .unwrap()
        .to_string();
    // A grant must not strip the protected label, repoint the host, or turn on agent forwarding --
    // including by sending a locked field as null, which `patch` treats as "clear" (CONN-004).
    for field in [
        json!({"environment": "dev"}),
        json!({"environment": null}), // null clears the protected label in `patch` (the bypass)
        json!({"host": "other.example"}),
        json!({"proxy_jump": "jump.example"}),
        json!({"forward_agent": true}),
        json!({"label": "renamed"}),
    ] {
        let mut p = json!({"host_id": hid});
        for (k, v) in field.as_object().unwrap() {
            p[k] = v.clone();
        }
        let e = as_token(&tok, || r.call("host.edit", p.clone()))
            .expect_err("grant reconfig must be refused");
        assert_eq!(e.code, "denied", "field {p}");
    }
    // A benign field is still allowed for the grant, even while it echoes back the host's current
    // (unchanged) protected label -- only a real change is a reconfiguration.
    as_token(&tok, || {
        r.call("host.edit", json!({"host_id": hid, "favorite": true}))
    })
    .expect("benign edit allowed for a grant");
    as_token(&tok, || {
        r.call(
            "host.edit",
            json!({"host_id": hid, "favorite": false, "environment": "prod"}),
        )
    })
    .expect("echoing the unchanged protected label is allowed for a grant");
    ok(
        &r,
        "host.edit",
        json!({"host_id": hid, "environment": "dev"}),
    );
}

#[test]
fn every_ssh_run_is_hardened_including_the_legacy_remote_actions() {
    let (r, _d) = rt_in("hardened");
    let host = "legacy.ok";
    ok(&r, "remote.exec", json!({"host": host, "command": "true"}));
    let _ = r.call(
        "remote.read_file",
        json!({"host": host, "path": "/etc/hostname"}),
    );
    let _ = r.call(
        "remote.write_file",
        json!({"host": host, "path": "/tmp/syf9-w", "text": "x"}),
    );
    let _ = r.call("remote.session", json!({"host": host}));
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while log_lines(host).len() < 4 && std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    let lines = log_lines(host);
    assert!(lines.len() >= 4, "{lines:?}");
    for l in &lines {
        let words: Vec<&str> = l.split_whitespace().collect();
        assert!(words.contains(&"-a") && words.contains(&"-x"), "{l}");
        assert!(
            l.contains("ForwardX11=no") && l.contains("ClearAllForwardings=yes"),
            "{l}"
        );
        for flag in ["-A", "-X", "-Y", "-L", "-R", "-D"] {
            assert!(!words.contains(&flag), "{flag} in {l}");
        }
    }
}

#[test]
fn a_key_still_in_flight_is_never_started_twice() {
    let (r, d) = rt_in("inflight");
    let h = add(&r, "slow", "slow.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let (begun, side) = (d.join("begun"), d.join("side"));
    let cmd = format!(
        "touch {}; sleep 2; echo ran >> {}",
        begun.display(),
        side.display()
    );
    let r2 = r.clone();
    let (h2, cmd2) = (h.clone(), cmd.clone());
    let first = thread::spawn(move || {
        r2.call(
            "host.exec",
            json!({"host_id": h2, "command": cmd2, "idempotency_key": "slow-1"}),
        )
    });
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !begun.exists() && std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    // Even with retry_uncertain, a request that is running is not started again.
    for retry in [false, true] {
        let e = r
            .call(
                "host.exec",
                json!({"host_id": h, "command": cmd, "idempotency_key": "slow-1", "retry_uncertain": retry}),
            )
            .unwrap_err();
        assert_eq!(e.code, "in_progress", "retry={retry}: {e:?}");
    }
    first.join().unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&side).unwrap().lines().count(), 1);
}

#[test]
fn operation_keys_belong_to_their_caller_host_and_command_and_generated_ones_cannot_be_squatted() {
    let (r, d) = rt_in("keys");
    let h = add(&r, "k", "keys.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let side = d.join("side");
    let run = |token: &str, key: Option<&str>, cmd: &str| {
        let mut p = json!({"host_id": h, "command": cmd});
        if let Some(k) = key {
            p["idempotency_key"] = json!(k);
        }
        as_token(token, || r.call("host.exec", p))
    };
    // A caller who completes op-1..op-50 does not make a keyless request look done.
    for i in 1..=50 {
        run("tA", Some(&format!("op-{i}")), "true").unwrap();
    }
    let cmd = format!("echo ran >> {}", side.display());
    let a = run("tB", None, &cmd).unwrap();
    let b = run("tB", None, &cmd).unwrap();
    assert_eq!(
        std::fs::read_to_string(&side).unwrap().lines().count(),
        2,
        "a keyless call did not run"
    );
    let (ka, kb) = (
        a["operation_key"].as_str().unwrap(),
        b["operation_key"].as_str().unwrap(),
    );
    assert!(
        ka.starts_with("op-") && ka.len() >= 20 && ka != kb,
        "{ka} {kb}"
    );
    // Another caller's key is another namespace: the same key and command run for each.
    run("tA", Some("shared"), &cmd).unwrap();
    run("tB", Some("shared"), &cmd).unwrap();
    assert_eq!(std::fs::read_to_string(&side).unwrap().lines().count(), 4);
    // The same key with another command is refused for its owner, not re-run.
    let e = run("tA", Some("shared"), "echo other").unwrap_err();
    assert_eq!(e.code, "conflict", "{e:?}");
    assert_eq!(
        run("tA", Some("shared"), &cmd).unwrap_err().code,
        "already_done"
    );
}

#[test]
fn only_failures_that_sent_nothing_forget_the_key_and_the_store_is_bounded() {
    let (r, d) = rt_in("forget");
    // Nothing was sent (host unreachable): the key is forgotten and the same key may run again.
    let down = add(&r, "dn", "down.example", json!({}));
    let n0 = log_lines("down.example").len();
    for _ in 0..2 {
        let e = r
            .call(
                "host.exec",
                json!({"host_id": down, "command": "true", "idempotency_key": "k"}),
            )
            .unwrap_err();
        assert_eq!(e.code, "network", "{e:?}");
    }
    assert!(
        log_lines("down.example").len() >= n0 + 2,
        "the second attempt was never made"
    );
    // An unclassified ssh failure (exit 255) may have run something: uncertain, not repeated.
    let weird = add(&r, "w", "weird.example", json!({}));
    let e = r
        .call(
            "host.exec",
            json!({"host_id": weird, "command": "true", "idempotency_key": "k"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    let n = log_lines("weird.example").len();
    let e = r
        .call(
            "host.exec",
            json!({"host_id": weird, "command": "true", "idempotency_key": "k"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "outcome_uncertain");
    assert_eq!(
        log_lines("weird.example").len(),
        n,
        "ssh was started for a refused repeat"
    );
    // Bounded: unresolved records fill the store, then new requests are refused, not unbounded.
    let drop = add(&r, "dr", "dropb.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": drop}));
    let mut refused = None;
    for i in 0..300 {
        if let Err(e) = r.call(
            "host.exec",
            json!({"host_id": drop, "command": format!("echo {i} >> {}", d.join("s").display()), "idempotency_key": format!("u{i}")}),
        ) && e.code == "busy"
        {
            refused = Some(i);
            break;
        }
    }
    assert!(
        refused.is_some_and(|i| i <= 256),
        "the store never refused: {refused:?}"
    );
}

#[test]
fn an_interrupted_copy_reports_what_arrived_and_never_creates_the_final_file() {
    let (r, d) = rt_in("partialcopy");
    let h = add(&r, "c", "ok.example", json!({}));
    let src = d.join("remote-big.bin");
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 239) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let dst = d.join("local-big.bin");
    let part = d.join("local-big.bin.seyal-part");
    // Download cut off after 50 000 bytes: the answer says so; only the partial exists.
    let a = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": src, "local_path": dst, "max_bytes": 50_000}),
    );
    assert_eq!(
        (
            a["complete"].clone(),
            a["bytes"].clone(),
            a["total"].clone()
        ),
        (json!(false), json!(50_000), json!(150_000))
    );
    assert_eq!(a["verified"], false);
    assert!(
        !dst.exists(),
        "the final file exists before the transfer verified"
    );
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 50_000);
    // The source changes underneath the partial: the resume is refused as a mismatch, the bad
    // partial is not kept as if it were good, and the final file still does not exist.
    let mut other = data.clone();
    other[10] ^= 0xff;
    std::fs::write(&src, &other).unwrap();
    let b = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": src, "local_path": dst}),
    );
    assert_eq!(
        b["resumed_from"], 0,
        "a partial that does not match was resumed: {b}"
    );
    assert_eq!(b["complete"], true);
    assert_eq!(std::fs::read(&dst).unwrap(), other);
    assert!(!part.exists(), "the partial outlived the finished transfer");
    // A request that fails outright (remote file gone) leaves no final file and no new partial.
    std::fs::remove_file(&src).unwrap();
    let dst2 = d.join("never.bin");
    assert!(
        r.call(
            "host.copy_from",
            json!({"host_id": h, "remote_path": src, "local_path": dst2})
        )
        .is_err()
    );
    assert!(!dst2.exists());
}

#[test]
fn one_caller_cannot_fill_the_store_or_evict_anothers_completed_key() {
    let (r, d) = rt_in("quota");
    let dropped = add(&r, "dr", "dropb.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": dropped}));
    let fine = add(&r, "ok", "quota.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": fine}));
    let exec = |token: Option<&str>, host: &str, key: &str, cmd: &str| {
        let p = json!({"host_id": host, "command": cmd, "idempotency_key": key});
        match token {
            Some(t) => as_token(t, || r.call("host.exec", p)),
            None => r.call("host.exec", p),
        }
    };
    // B completes a key first; the person has one too.
    exec(Some("tB"), &fine, "b-key", "true").unwrap();
    exec(None, &fine, "p-key", "true").unwrap();
    // A leaves 64 unresolved records, then is refused (only A).
    let side = d.join("s");
    for i in 0..64 {
        let e = exec(
            Some("tA"),
            &dropped,
            &format!("u{i}"),
            &format!("echo {i} >> {}", side.display()),
        )
        .unwrap_err();
        assert_eq!(e.code, "outcome_uncertain", "{i}: {e:?}");
    }
    let e = exec(Some("tA"), &dropped, "u64", "true").unwrap_err();
    assert_eq!(e.code, "busy");
    // Everyone else still works: B, another token, and the person.
    exec(Some("tB"), &fine, "b-2", "true").unwrap();
    exec(Some("tC"), &fine, "c-1", "true").unwrap();
    exec(None, &fine, "p-2", "true").unwrap();
    // Another grant's churn of completed requests evicts only its own records, never B's or the
    // person's.
    for i in 0..150 {
        exec(
            Some("tD"),
            &fine,
            &format!("churn{i}"),
            &format!("echo {i}"),
        )
        .unwrap();
    }
    assert_eq!(
        exec(Some("tB"), &fine, "b-key", "true").unwrap_err().code,
        "already_done"
    );
    assert_eq!(
        exec(None, &fine, "p-key", "true").unwrap_err().code,
        "already_done"
    );
}

// Revocation and forwarded-socket narrowing tests live in their own module.
#[path = "remote_ext_grants/mod.rs"]
mod grants;

// Idempotency tests for the remote.* and forwarded-socket paths live in their own module.
#[path = "remote_ext_keys/mod.rs"]
mod keys;

/// A connection that was up and whose control master is gone is a lost transport: a typed
/// failure the person must see, and one `host.connect` recovers from without `force`.
#[test]
fn a_lost_transport_is_a_typed_failure_and_reconnect_recovers_it() {
    let (r, _d) = rt_in("lost");
    let h = add(&r, "lost", "lost.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let listed = ok(&r, "host.list", json!({}));
    assert_eq!(listed[0]["state"], "connected");
    assert_eq!(listed[0]["transport"], "ssh");
    // The master dies under us: its control socket disappears.
    let ctl = log_lines("lost.example")
        .iter()
        .find_map(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("ControlPath=").map(PathBuf::from))
        })
        .expect("the control path was logged");
    std::fs::remove_file(&ctl).unwrap();
    let st = ok(&r, "host.status", json!({"host_id": h}));
    assert_eq!(st["state"], "failed", "{st}");
    assert_eq!(st["error"]["code"], "connection_dropped", "{st}");
    assert_eq!(st["error"]["retry_safe"], false);
    let listed = ok(&r, "host.list", json!({}));
    assert_eq!(listed[0]["error"]["code"], "connection_dropped");
    // Not an auth or host-key failure: reconnecting needs no force.
    let back = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(back["state"], "connected", "{back}");
}

/// A pane opened with `remote.session` says where it runs, so a client can show the location.
#[test]
fn a_remote_pane_row_names_its_host_and_a_local_one_does_not() {
    let (r, _d) = rt_in("panehost");
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh"]}),
    );
    let local = tab["pane"].as_str().unwrap().to_owned();
    let remote = ok(&r, "remote.session", json!({"host": "me@pane.example"}))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let attached = ok(
        &r,
        "pane.attach",
        json!({"session": remote, "pane": local, "dir": "right"}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let state = ok(&r, "panel.state", json!({"processes": false}));
    let rows = state["rows"].as_array().unwrap();
    let row = |pane: &str| rows.iter().find(|x| x["pane"] == pane).unwrap().clone();
    assert_eq!(row(&attached)["host"], "me@pane.example");
    assert!(row(&local)["host"].is_null());
}

#[path = "remote_ext/saved_host_panes.rs"]
mod saved_host_panes;

/// EXT-04: only the connect step asks for a master; every other run says `ControlMaster=no`
/// (a user's `ControlMaster auto` cannot make one that outlives us).
#[test]
fn only_the_connect_step_may_become_a_control_master() {
    let (r, _d) = rt_in("master-no");
    let h = add(&r, "m", "mno.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    ok(&r, "host.exec", json!({"host_id": h, "command": "true"}));
    let lines = log_lines("mno.ok");
    assert!(!lines.is_empty());
    for l in &lines {
        if l.contains("ControlMaster=yes") {
            let (yes, no) = (l.find("ControlMaster=yes"), l.find("ControlMaster=no"));
            assert!(yes < no || no.is_none(), "yes must come first: {l}");
        } else {
            assert!(l.contains("ControlMaster=no"), "{l}");
        }
    }
    assert!(lines.iter().any(|l| l.contains("ControlMaster=yes")));
}

/// EXT-05: a reverse forward to anything but this machine's loopback needs approve.
#[test]
fn a_reverse_forward_beyond_loopback_needs_approve() {
    let (r, _d) = rt_in("rev-approve");
    let h = add(&r, "f", "revap.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let req = |target: &str, port: u16| json!({"host_id": h, "direction": "reverse", "listen_port": port, "target_host": target, "target_port": 22});
    let mut c = Caller::full();
    c.scopes = vec!["read".into(), "control".into()];
    let denied = access::with_caller(Some(c.clone()), || {
        r.call("forward.open", req("10.9.8.7", 9200))
    });
    assert_eq!(denied.expect_err("lan target").code, "denied");
    let own = access::with_caller(Some(c), || r.call("forward.open", req("127.0.0.1", 9201)));
    assert_eq!(own.unwrap()["kind"], "reverse");
    // A caller with approve (the person) may.
    let lan = ok(&r, "forward.open", req("10.9.8.7", 9202));
    assert!(
        lan["note"]
            .as_str()
            .unwrap()
            .contains("remote host's loopback")
    );
}

/// EXT-06: probes (host.check, host.ports) never pass -A, even for a profile that opts in.
#[test]
fn probes_never_forward_the_agent() {
    let (r, _d) = rt_in("probe-a");
    let h = add(&r, "a", "probea.ok", json!({"forward_agent": true}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let _ = r.call("host.check", json!({"host_id": h}));
    let _ = r.call("host.ports", json!({"host_id": h}));
    let probes: Vec<String> = log_lines("probea.ok")
        .into_iter()
        .filter(|l| !l.contains("-O ") && !l.contains("ControlMaster=yes"))
        .collect();
    assert!(!probes.is_empty());
    for l in probes {
        assert!(!l.split_whitespace().any(|w| w == "-A"), "{l}");
    }
}

/// EXT-08: remote.write_file keeps an existing file's mode and refuses to replace a symlink.
#[test]
fn remote_write_file_keeps_the_mode_and_refuses_a_symlink() {
    let (r, d) = rt_in("write-mode");
    let f = d.join("target.sh");
    std::fs::write(&f, "old").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    ok(
        &r,
        "remote.write_file",
        json!({"host": "wm.ok", "path": f, "text": "new"}),
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
    assert_eq!(
        std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let link = d.join("link");
    std::os::unix::fs::symlink(&f, &link).unwrap();
    let e = r
        .call(
            "remote.write_file",
            json!({"host": "wm.ok", "path": link, "text": "x"}),
        )
        .expect_err("symlink target");
    assert!(
        e.message.contains("symlink") || e.code != "ok",
        "{}",
        e.message
    );
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
}
/// Finding: a copy that fails with a remote-side "Permission denied" (a non-255 exit) is a remote
/// filesystem error, not an ssh authentication failure, so it must not block the whole host.
#[test]
fn a_remote_copy_permission_error_does_not_block_the_host() {
    let (r, d) = rt_in("copyperm");
    let h = add(&r, "pf", "permfail.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let src = d.join("src.bin");
    std::fs::write(&src, b"payload").unwrap();
    let e = r
        .call(
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "remote_path": "/root/no-perm"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "copy_failed", "{e:?}");
    assert!(
        !e.message.contains("[remote]"),
        "sentinel leaked: {}",
        e.message
    );
    let st = ok(&r, "host.status", json!({"host_id": h}));
    assert_eq!(
        st["state"], "connected",
        "a remote permission error wrongly blocked the host: {st}"
    );
}

/// Finding: host ids are never reused. A grant can name a host id, so a freed id (a removed host)
/// must not be handed out again after a restart and silently reach a newly-added host.
#[test]
fn host_ids_are_never_reused_after_a_restart() {
    let (r, d) = rt_in("idreuse");
    add(&r, "a", "a.ok", json!({}));
    add(&r, "b", "b.ok", json!({}));
    let c = add(&r, "c", "c.ok", json!({}));
    assert_eq!(c, "h3");
    ok(&r, "host.remove", json!({"host_id": c}));
    drop(r);
    let r2 = Runtime::with_state(Some(d.join("layout.json")));
    let dnew = add(&r2, "d", "d.ok", json!({}));
    assert_ne!(dnew, "h3", "a freed host id was reused");
    assert_eq!(dnew, "h4");
}

fn ctl_path_of(host: &str) -> PathBuf {
    log_lines(host)
        .iter()
        .find_map(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("ControlPath=").map(PathBuf::from))
        })
        .expect("the control path was logged")
}

/// Finding: forward records must be cleared on a reconnect. After a silent drop, a fresh connection
/// must reopen the auto-start rules instead of skipping them as if their forwards were still open.
#[test]
fn a_reconnect_reopens_auto_start_forwards_after_a_silent_drop() {
    let (r, _d) = rt_in("reconn-auto");
    let h = add(&r, "as", "reconn.ok", json!({}));
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "local", "listen_port": 48560, "target_port": 3000, "auto_start": true}),
    );
    let c1 = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(c1["forwards"].as_array().unwrap().len(), 1, "{c1}");
    assert_eq!(c1["forwards"][0]["state"], "open");
    // The master dies silently (its control socket vanishes), unnoticed by host.status.
    std::fs::remove_file(ctl_path_of("reconn.ok")).unwrap();
    let c2 = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(
        c2["forwards"].as_array().unwrap().len(),
        1,
        "the auto-start rule was skipped on reconnect: {c2}"
    );
    assert_eq!(c2["forwards"][0]["state"], "open");
    assert_eq!(
        ok(&r, "forward.list", json!({"host_id": h}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// Finding: a grant without the approve scope must not plant or retarget an auto-start forward
/// rule, which would later open with the person's authority on host.connect.
#[test]
fn a_grant_without_approve_cannot_plant_or_retarget_an_auto_start_rule() {
    let (r, _d) = rt_in("autorule");
    let h = add(&r, "b6", "b6.ok", json!({}));
    let grant = |scopes: Vec<String>| {
        let mut c = Caller::full();
        c.scopes = scopes;
        c.token = Some("grant-token".into());
        c
    };
    let as_grant = |p: Value| {
        access::with_caller(Some(grant(vec!["read".into(), "control".into()])), || {
            r.call("forward.rule_add", p)
        })
    };
    // Adding an auto-start rule is refused for a grant that lacks approve.
    let e = as_grant(
        json!({"host_id": h, "kind": "local", "listen_port": 48570, "target_port": 3000, "auto_start": true}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    // A plain (non-auto-start) rule is still allowed.
    let rid =
        as_grant(json!({"host_id": h, "kind": "local", "listen_port": 48571, "target_port": 3000}))
            .unwrap()["rule_id"]
            .as_str()
            .unwrap()
            .to_string();
    // ...and it cannot be turned into an auto-start rule by the grant.
    let e = access::with_caller(Some(grant(vec!["read".into(), "control".into()])), || {
        r.call(
            "forward.rule_edit",
            json!({"host_id": h, "rule_id": rid, "auto_start": true}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    // A person (full authority, holds approve) may add an auto-start rule.
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "local", "listen_port": 48572, "target_port": 3000, "auto_start": true}),
    );
}

/// Finding: a remote command that itself exits 255 is not an ssh failure — its output is kept and
/// the host is not blocked (only ssh's own 255, which prints nothing on stdout, is a transport
/// failure).
#[test]
fn a_remote_command_exit_255_keeps_its_output_and_does_not_block_the_host() {
    let (r, _d) = rt_in("exit255");
    let h = add(&r, "x", "exit255.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo hi; exit 255"}),
    );
    assert_eq!(o["status"], 255);
    assert_eq!(o["stdout"].as_str().unwrap().trim(), "hi");
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "connected",
        "a remote exit 255 wrongly blocked the host"
    );
}

/// Finding: forward.list reconciles with the live connections behind it — a managed connection
/// that ended on its own (an idle timeout) must not leave its forwards listed as open.
#[test]
fn forward_list_reconciles_when_the_managed_connection_has_ended() {
    let (r, _d) = rt_in("fwdreconcile");
    let h = add(&r, "idle", "idle.ok", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": 48580, "target_port": 3000}),
    );
    assert_eq!(
        ok(&r, "forward.list", json!({"host_id": h}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    std::fs::remove_file(ctl_path_of("idle.ok")).unwrap();
    let list = ok(&r, "forward.list", json!({"host_id": h}));
    assert!(
        list.as_array().unwrap().is_empty(),
        "a forward whose connection ended is still listed: {list}"
    );
    let st = ok(&r, "host.status", json!({"host_id": h}));
    assert_eq!(st["error"]["code"], "connection_dropped", "{st}");
}

/// Finding: editing a host whose state is `failed` must still drop the old machine's ssh master
/// when the connection identity changes, or the repointed profile would reuse it and run on the
/// previous machine.
#[test]
fn editing_a_failed_host_identity_drops_the_old_machines_master() {
    let (r, _d) = rt_in("editfailed");
    let h = add(&r, "ef", "dropb.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let ctl = ctl_path_of("dropb.example");
    assert!(ctl.exists(), "the master socket should exist after connect");
    // A command drops the link: the host enters a failed state but the master socket lingers.
    let _ = r.call("host.exec", json!({"host_id": h, "command": "true"}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "failed"
    );
    assert!(
        ctl.exists(),
        "the old master lingers while the host is failed"
    );
    // Repointing the host to another machine must drop that old master.
    let v = ok(
        &r,
        "host.edit",
        json!({"host_id": h, "host": "other.example"}),
    );
    assert_eq!(v["disconnected_for_edit"], true, "{v}");
    assert!(
        !ctl.exists(),
        "the edited profile kept the previous machine's ssh master"
    );
}

#[path = "remote_ext/install_key.rs"]
mod install_key;

#[path = "remote_ext/host_organize.rs"]
mod host_organize;

#[path = "remote_ext/activity.rs"]
mod activity;
#[path = "remote_ext/agent_scopes.rs"]
mod agent_scopes;
#[path = "remote_ext/environments.rs"]
mod environments;
#[path = "remote_ext/forward_rules.rs"]
mod forward_rules;
