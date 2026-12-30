//! ssh exits 255 for its own failures, also after the command printed output: such a run is never
//! recorded as done. Run against a fake `ssh` (SEYAL_SSH); no real ssh is involved.
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const FAKE_SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o|-O|-p|-i|-J) shift 2;;
    *) shift;;
  esac
done
host="${1#*@}"; shift
[ $# -gt 0 ] || exit 0
case "$host" in
  down.*) echo "ssh: connect to host $host port 22: Connection refused" >&2; exit 255;;
  banner.*) echo welcome; exit 255;;
  partial.*) sh -c "$1" >"$D/$host.out" 2>/dev/null; head -c 7 "$D/$host.out"; exit 255;;
  errs.*) sh -c "$1" >/dev/null 2>&1; echo "client_loop: send disconnect: Broken pipe" >&2; exit 255;;
  mute.*) sh -c "$1" >/dev/null 2>&1; exit 255;;
  denied-later.*) sh -c "$1" >"$D/$host.out" 2>/dev/null; cat "$D/$host.out"
    echo "x@y: Permission denied (publickey)." >&2; exit 255;;
  killed.*) sh -c "$1"; kill -9 $$;;
esac
exec sh -c "$1"
"#;

fn fake() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("sy255-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("ssh");
        std::fs::write(&p, FAKE_SSH).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any test thread reads it (all tests call fake first).
        unsafe { std::env::set_var("SEYAL_SSH", p) };
        d
    })
}

fn rt(name: &str) -> Arc<Runtime> {
    let d = fake().join(name);
    std::fs::create_dir_all(&d).unwrap();
    Runtime::with_state(Some(d.join("layout.json")))
}

fn add(r: &Arc<Runtime>, host: &str) -> String {
    let p = json!({"label": host, "host": host, "user": "me"});
    r.call("host.add", p).unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn state(r: &Arc<Runtime>, h: &str) -> String {
    r.call("host.status", json!({"host_id": h})).unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `host.exec` or `remote.exec` of `command` on `host`, under the key `k`.
fn exec(
    r: &Arc<Runtime>,
    method: &str,
    host: &str,
    id: &str,
    command: &str,
    retry: bool,
) -> Result<Value, (String, String)> {
    let mut p = json!({"command": command, "idempotency_key": "k", "retry_uncertain": retry});
    if method == "host.exec" {
        p["host_id"] = json!(id);
    } else {
        p["host"] = json!(format!("me@{host}"));
    }
    r.call(method, p).map_err(|e| (e.code, e.message))
}

#[test]
fn a_run_that_ends_in_255_or_is_killed_is_never_recorded_as_done() {
    let hosts = [
        "partial.example",
        "errs.example",
        "mute.example",
        "killed.example",
    ];
    for (i, host) in hosts.into_iter().enumerate() {
        for method in ["host.exec", "remote.exec"] {
            let r = rt(&format!("lost{i}{method}"));
            let h = add(&r, host);
            let log = fake().join(format!("lost{i}{method}.log"));
            let cmd = format!("echo run >> '{}'; echo partial output", log.display());
            let runs = || std::fs::read_to_string(&log).map_or(0, |s| s.lines().count());
            let go = |retry| exec(&r, method, host, &h, &cmd, retry).unwrap_err().0;
            assert_eq!(go(false), "outcome_uncertain", "{method} {host}");
            assert_eq!(go(false), "outcome_uncertain", "{method} {host}");
            assert_eq!(runs(), 1, "not repeated");
            assert_eq!(go(true), "outcome_uncertain", "{method} {host}");
            assert_eq!(runs(), 2, "repeated only when asked");
        }
    }
}

#[test]
fn the_error_quotes_the_output_received_with_credentials_masked() {
    for method in ["host.exec", "remote.exec"] {
        let r = rt(&format!("quote{method}"));
        let h = add(&r, "ok.example");
        let cmd = "echo all done; echo password=hunter2; exit 255";
        let (code, message) = exec(&r, method, "ok.example", &h, cmd, false).unwrap_err();
        assert_eq!(code, "outcome_uncertain", "{method}");
        assert!(message.contains("all done"), "{message}");
        assert!(!message.contains("hunter2"), "{message}");
    }
}

#[test]
fn a_command_never_sent_frees_its_key() {
    for method in ["host.exec", "remote.exec"] {
        let r = rt(&format!("down{method}"));
        let h = add(&r, "down.example");
        let go = || {
            exec(&r, method, "down.example", &h, "true", false)
                .unwrap_err()
                .0
        };
        assert_eq!(go(), "network", "{method}");
        assert_eq!(go(), "network", "{method}");
    }
}

#[test]
fn output_shows_the_session_started_whatever_stderr_says() {
    for method in ["host.exec", "remote.exec"] {
        let r = rt(&format!("later{method}"));
        let h = add(&r, "denied-later.example");
        let go = || {
            exec(
                &r,
                method,
                "denied-later.example",
                &h,
                "echo started",
                false,
            )
        };
        assert_eq!(go().unwrap_err().0, "outcome_uncertain", "{method}");
        assert_eq!(go().unwrap_err().0, "outcome_uncertain", "{method}");
        if method == "host.exec" {
            assert_ne!(state(&r, &h), "auth_failed");
            // Not blocked: the next request is sent.
            let p = json!({"host_id": h, "command": "echo again"});
            assert_eq!(
                r.call("host.exec", p).unwrap_err().code,
                "outcome_uncertain"
            );
        }
    }
}

#[test]
fn a_write_whose_ssh_run_ends_in_255_with_output_is_uncertain() {
    let r = rt("banner");
    let p =
        json!({"host": "me@banner.example", "path": "/tmp/x", "text": "t", "idempotency_key": "w"});
    let code = || r.call("remote.write_file", p.clone()).unwrap_err().code;
    assert_eq!(code(), "outcome_uncertain");
    assert_eq!(code(), "outcome_uncertain");
}
