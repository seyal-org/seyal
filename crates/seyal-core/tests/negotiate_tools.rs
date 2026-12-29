//! `seyalctl`, `seyal-mcp` and the hook entry points against stand-in services that speak an
//! older, a newer or a matching protocol major. Each stand-in answers `core.hello` as the real
//! service does and counts every other request. TMPDIR short paths: socket paths are length-bound.
mod common;

use std::io::Write;
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;
use seyal_protocol::{ErrorBody, Frame, Hello, Response, read_frame, version, write_frame};

struct StandIn {
    dir: PathBuf,
    path: PathBuf,
    hellos: Arc<AtomicU64>,
    others: Arc<AtomicU64>,
}

/// A service speaking majors `min..=max`.
fn stand_in(name: &str, min: u32, max: u32) -> StandIn {
    let dir = std::env::temp_dir().join(format!("sy-neg-{}-{name}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (hellos, others) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let (h, o) = (hellos.clone(), others.clone());
    std::thread::spawn(move || {
        let offer = version::Offer {
            min,
            max,
            features: &[],
        };
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let (h, o) = (h.clone(), o.clone());
            std::thread::spawn(move || {
                while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                    let reply: Result<serde_json::Value, ErrorBody> = if q.method == "core.hello" {
                        h.fetch_add(1, Ordering::SeqCst);
                        Hello::from_params(&q.params)
                            .and_then(|hello| {
                                version::negotiate(&offer, &hello).map_err(ErrorBody::from)
                            })
                            .map(
                                |v| json!({"negotiated": v, "channel": seyal_client::channel::DIR}),
                            )
                    } else if q.method == "core.info" {
                        Ok(json!({"channel": seyal_client::channel::DIR}))
                    } else {
                        o.fetch_add(1, Ordering::SeqCst);
                        match q.method.as_str() {
                            "test.lost_reply" => return,
                            "core.auth" if q.params == json!({"token": "valid-legacy-fixture"}) => {
                                Ok(json!({"scopes": ["control", "read"]}))
                            }
                            "core.auth" => Err(ErrorBody {
                                code: "auth_failed".into(),
                                message: "unknown token".into(),
                            }),
                            "test.refused" => Err(ErrorBody {
                                code: "denied".into(),
                                message: "target is outside the grant".into(),
                            }),
                            _ => Ok(json!({"ok": true, "sessions": []})),
                        }
                    };
                    let r = match reply {
                        Ok(v) => Response::success(q.id, v),
                        Err(e) => Response::failure(q.id, e),
                    };
                    if write_frame(&mut conn, &r).is_err() {
                        return;
                    }
                }
            });
        }
    });
    StandIn {
        dir,
        path,
        hellos,
        others,
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = common::remove_own(&self.dir);
    }
}

fn ctl(s: &StandIn, args: &[&str]) -> (i32, String, String) {
    ctl_at(&s.path, args)
}

fn ctl_at(path: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", path)
        .env_remove("SEYAL_PANE_TOKEN")
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

const NEWER: (u32, u32) = (version::VERSION + 1, version::VERSION + 2);
const OLDER: (u32, u32) = (0, 0);

#[test]
fn seyalctl_exits_6_naming_which_side_to_upgrade_and_sends_nothing_else() {
    for (name, (min, max), advice) in [
        ("newer", NEWER, "upgrade the client"),
        ("older", OLDER, "upgrade seyald"),
    ] {
        let s = stand_in(name, min, max);
        let (code, out, err) = ctl(&s, &["session.list"]);
        assert_eq!(code, 6, "{name}: {err}");
        assert!(out.is_empty(), "{name}: {out}");
        assert!(err.contains("incompatible_protocol"), "{name}: {err}");
        assert!(err.contains(advice), "{name}: {err}");
        assert_eq!(
            s.others.load(Ordering::SeqCst),
            0,
            "{name}: a request got through"
        );
    }
}

#[test]
fn seyalctl_json_only_allows_mcp_fallback_for_an_unavailable_local_socket() {
    let s = stand_in("fallback", 1, version::VERSION);
    let unavailable = ctl_at(&s.dir.join("absent.sock"), &["--json", "agent.start"]);
    let refused = ctl(&s, &["--json", "test.refused"]);
    let lost = ctl(&s, &["--json", "test.lost_reply"]);
    let unsafe_dir = s.dir.join("unsafe");
    std::fs::create_dir(&unsafe_dir).unwrap();
    std::fs::set_permissions(&unsafe_dir, std::fs::Permissions::from_mode(0o772)).unwrap();
    let untrusted = ctl_at(&unsafe_dir.join("absent.sock"), &["--json", "agent.start"]);
    let unsafe_default = unsafe_dir.join(seyal_client::channel::DIR);
    std::fs::create_dir(&unsafe_default).unwrap();
    std::fs::set_permissions(&unsafe_default, std::fs::Permissions::from_mode(0o772)).unwrap();
    let default = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env_remove("SEYAL_SOCKET")
        .env("XDG_RUNTIME_DIR", &unsafe_dir)
        .args(["--json", "agent.start"])
        .output()
        .unwrap();
    assert_eq!(default.status.code(), Some(3));
    let error: serde_json::Value = serde_json::from_slice(&default.stdout).unwrap();
    assert_eq!(error["error"]["mcp_fallback"], false);
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("writable")
    );
    let auth = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &s.path)
        .env("SEYAL_PANE_TOKEN", "synthetic-invalid")
        .args(["--json", "agent.start"])
        .output()
        .unwrap();
    assert_eq!(auth.status.code(), Some(4));
    let error: serde_json::Value = serde_json::from_slice(&auth.stdout).unwrap();
    assert_eq!(error["error"]["code"], "auth_failed");
    assert_eq!(error["error"]["outcome"], "not_dispatched");
    assert_eq!(error["error"]["mcp_fallback"], false);
    let newer = stand_in("fallback-newer", NEWER.0, NEWER.1);
    let incompatible = ctl(&newer, &["--json", "agent.start"]);

    for ((status, out, err), expected_status, outcome, fallback) in [
        (unavailable, 3, "not_dispatched", true),
        (untrusted, 3, "not_dispatched", false),
        (refused, 4, "service_error", false),
        (lost, 1, "unknown", false),
        (incompatible, 6, "not_dispatched", false),
    ] {
        assert_eq!(status, expected_status, "{out} {err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["error"]["outcome"], outcome);
        assert_eq!(value["error"]["mcp_fallback"], fallback);
    }
    assert_eq!(s.others.load(Ordering::SeqCst), 3);
    assert_eq!(newer.others.load(Ordering::SeqCst), 0);
}

#[test]
fn seyalctl_negotiates_once_then_works_against_a_service_sharing_a_major() {
    let s = stand_in("same", 1, version::VERSION + 3);
    let (code, out, err) = ctl(&s, &["session.list"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"ok\""), "{out}");
    assert_eq!(
        s.hellos.load(Ordering::SeqCst),
        1,
        "one hello per connection"
    );
}

#[test]
fn the_hook_entry_points_never_negotiate_and_fail_open_against_an_incompatible_service() {
    let s = stand_in("hook", NEWER.0, NEWER.1);
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &s.path)
        .env("SEYAL_PANE", "p1")
        .env_remove("SEYAL_PANE_TOKEN")
        .args(["agent", "hook", "claude", "Stop"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"{}").unwrap();
    let started = std::time::Instant::now();
    let o = child.wait_with_output().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(o.stdout.is_empty(), "a hook prints nothing");
    assert_eq!(
        s.hellos.load(Ordering::SeqCst),
        0,
        "a hook adds no round trip"
    );
}

fn mcp_call(s: &StandIn) -> serde_json::Value {
    mcp_tool(s, "seyal_session_list", json!({}), None)
}

fn mcp_tool(
    s: &StandIn,
    name: &str,
    arguments: serde_json::Value,
    token: Option<&str>,
) -> serde_json::Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seyal-mcp"));
    command
        .env("SEYAL_SOCKET", &s.path)
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(token) = token {
        command.env("SEYAL_TOKEN", token);
    }
    let mut mcp = command.spawn().unwrap();
    let mut input = mcp.stdin.take().unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}})
    )
    .unwrap();
    drop(input);
    let out = mcp.wait_with_output().unwrap();
    let line = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(line.lines().next().unwrap()).unwrap()
}

#[test]
fn seyal_mcp_first_mutation_authenticates_against_a_strict_older_daemon() {
    let server = stand_in("legacy-auth", 1, version::VERSION);
    let reply = mcp_tool(
        &server,
        "seyal_call",
        json!({"action":"agent.start","params":{"kind":"synthetic-fixture"}}),
        Some("valid-legacy-fixture"),
    );
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert_eq!(
        server.others.load(Ordering::SeqCst),
        3,
        "auth, restrict, action"
    );
}

#[test]
fn seyal_mcp_refuses_an_incompatible_service_with_a_message_naming_the_side_to_upgrade() {
    for (name, (min, max), advice) in [
        ("mnewer", NEWER, "upgrade the client"),
        ("molder", OLDER, "upgrade seyald"),
    ] {
        let s = stand_in(name, min, max);
        let reply = mcp_call(&s);
        assert_eq!(reply["result"]["isError"], true, "{name}: {reply}");
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("seyal-mcp cannot use the running Seyal service"),
            "{text}"
        );
        assert!(text.contains(advice), "{text}");
        assert_eq!(
            s.others.load(Ordering::SeqCst),
            0,
            "{name}: a request got through"
        );
    }
}

#[test]
fn seyal_mcp_negotiates_once_per_connection_against_a_matching_service() {
    let s = stand_in("msame", 1, version::VERSION + 3);
    let reply = mcp_call(&s);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert!(s.hellos.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        s.hellos.load(Ordering::SeqCst),
        1,
        "one hello for the one connection"
    );
}

#[test]
fn cli_refuses_a_marked_foreign_pane_before_connecting() {
    let other = if seyal_client::channel::RELEASE {
        "seyal-beta"
    } else {
        "seyal"
    };
    let s = stand_in("foreign-pane", 1, version::VERSION);
    for args in [
        &["--json", "session.list"][..],
        &["--json", "config", "path"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", &s.path)
            .env("SEYAL_SESSION", "s1")
            .env("SEYAL_PANE_CHANNEL", other)
            .env("SEYAL_PANE_ROUTE", s.dir.join("pane-service.json"))
            .env("SEYAL_PANE_TOKEN", "fixture-foreign-token")
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let message = String::from_utf8_lossy(&output.stdout);
        assert!(message.contains("different Seyal channel"), "{message}");
    }
    assert_eq!(s.hellos.load(Ordering::SeqCst), 0);
    assert_eq!(s.others.load(Ordering::SeqCst), 0);
}
