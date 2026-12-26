//! Remembered typed hosts through the actions and `panel.state`. `ssh` is the real client against
//! listeners on this machine that accept and say nothing, so it stays in front with no server and
//! no key (`-F /dev/null`, no user configuration); `remote.open_typed {typed_id}` runs a stand-in
//! (`SEYAL_SSH`) that writes its arguments down.
mod common;

use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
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

/// A loopback run is the real client; any other writes its arguments down and waits.
const STUB: &str = r#"#!/bin/sh
case "$*" in *127.0.0.1*) exec ssh "$@" ;; esac
D="$(dirname "$0")"
f=$(mktemp "$D/run.XXXXXX")
printf '%s\n' "$@" > "$f"
mv "$f" "$f.args"
exec sleep 120
"#;

fn stub_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::root().join("typed-hosts-ssh");
        std::fs::create_dir_all(&d).unwrap();
        let ssh = d.join("ssh");
        std::fs::write(&ssh, STUB).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        common::use_ssh(&ssh);
        d
    })
}

/// A runtime whose remembered hosts are `seed`.
fn runtime(name: &str, seed: Value) -> (Arc<Runtime>, PathBuf) {
    stub_dir();
    let d = common::root().join(name);
    std::fs::create_dir_all(d.join("ext")).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    if seed.is_array() {
        let file = json!({"version": 1, "hosts": seed});
        std::fs::write(d.join("ext/typed-hosts.json"), file.to_string()).unwrap();
    }
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn anchor(r: &Arc<Runtime>) -> String {
    let v = ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    );
    v["pane"].as_str().unwrap().into()
}

fn typed(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "host.typed_list", json!({}))["hosts"]
        .as_array()
        .unwrap()
        .clone()
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    ok(r, "panel.state", json!({}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .cloned()
        .unwrap()
}

/// A socket client holding a new grant made from `p`.
fn client(r: &Arc<Runtime>, sock: &Path, mut p: Value) -> Client {
    p["kind"] = json!("agent");
    p["ttl_secs"] = json!(600);
    let token = ok(r, "token.issue", p)["token"].clone();
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}

fn serve(r: &Arc<Runtime>, d: &Path) -> PathBuf {
    let sock = d.join("s.sock");
    let (r2, s2) = (r.clone(), sock.clone());
    thread::spawn(move || server::serve(r2, &s2).unwrap());
    common::wait_ready(&sock);
    sock
}

/// A port that accepts a connection and never answers.
fn silent() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn accept(listener: &TcpListener) -> TcpStream {
    listener.accept().unwrap().0
}

/// A shell pane in which `ssh … -p <port> deploy@127.0.0.1` has been typed.
fn typed_pane(r: &Arc<Runtime>, port: u16) -> String {
    let v = ok(r, "pane.new", json!({"argv": ["/bin/sh", "-i"]}));
    let line = format!("ssh -F /dev/null -p {port} deploy@127.0.0.1\n");
    ok(
        r,
        "session.send_text",
        json!({"session": v["session"], "text": line}),
    );
    v["pane"].as_str().unwrap().into()
}

#[test]
fn the_typed_row_carries_user_and_port() {
    let (r, _d) = runtime("row", Value::Null);
    let (listener, port) = silent();
    let pane = typed_pane(&r, port);
    let _held = accept(&listener);
    let end = Instant::now() + Duration::from_secs(20);
    let to = loop {
        let row = row(&r, &pane);
        if row["identity"]["typed"].is_object() {
            break row["identity"]["typed"].clone();
        }
        assert!(Instant::now() < end, "{row}");
        thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(to["destination"], "127.0.0.1");
    assert_eq!(to["user"], "deploy");
    assert_eq!(to["port"], port);
    assert_eq!(to["replay"], true);
    // `-F` is more than user, host and port.
    assert_eq!(to["plain"], false, "{to}");
    assert!(to.get("typed_id").is_none(), "nothing remembered yet: {to}");
}

/// The whole path, at the real 30 seconds: typed at a shell, opened by address, and one that
/// something else started on `ssh`.
#[test]
fn a_typed_and_an_opened_ssh_are_remembered_from_panel_state() {
    let (r, d) = runtime("end", Value::Null);
    let sock = serve(&r, &d);
    let ports: Vec<(TcpListener, u16)> = (0..3).map(|_| silent()).collect();
    typed_pane(&r, ports[0].1);
    let anchor = anchor(&r);
    ok(
        &r,
        "remote.open_typed",
        json!({"text": format!("ssh -F /dev/null -p {} ops@127.0.0.1", ports[1].1),
            "pane": anchor, "placement": "split"}),
    );
    let port = ports[2].1.to_string();
    ok(
        &r,
        "pane.new",
        json!({"argv": ["ssh", "-F", "/dev/null", "-p", port, "argv@127.0.0.1"]}),
    );
    let _held: Vec<TcpStream> = ports.iter().map(|(l, _)| accept(l)).collect();
    let started = Instant::now();
    ok(&r, "panel.state", json!({}));
    assert!(typed(&r).is_empty(), "not before 30 seconds");

    thread::sleep(Duration::from_secs(32).saturating_sub(started.elapsed()));
    // A token polling the same rows writes nothing.
    let mut reader = client(
        &r,
        &sock,
        json!({"label": "r", "subject": "r", "scopes": ["read"]}),
    );
    reader.call("panel.state", json!({})).unwrap();
    assert!(!d.join("ext/typed-hosts.json").exists());

    let end = Instant::now() + Duration::from_secs(20);
    while typed(&r).len() < 2 {
        assert!(Instant::now() < end, "{:?}", typed(&r));
        ok(&r, "panel.state", json!({}));
        thread::sleep(Duration::from_millis(500));
    }
    let mut seen: Vec<(String, u64)> = typed(&r)
        .iter()
        .map(|h| {
            assert_eq!(h["config_file"], "/dev/null");
            (
                h["user"].as_str().unwrap().into(),
                h["port"].as_u64().unwrap(),
            )
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("deploy".to_owned(), u64::from(ports[0].1)),
            ("ops".to_owned(), u64::from(ports[1].1)),
        ]
    );
}

fn seed() -> Value {
    json!([
        {"id": "t_0000000000a1", "user": "deploy", "host": "replay.example", "port": 2200,
         "identity_file": "/keys/id", "config_file": "/etc/x", "jump": "j.example",
         "other_options": true, "replay": true, "hostname": "10.0.0.7", "first_ms": 1, "last_ms": 1},
        {"id": "t_0000000000a2", "host": "newer.example", "first_ms": 2, "last_ms": 2},
        {"id": "t_0000000000a3", "host": "-oProxyCommand=x", "last_ms": 3},
        {"id": "t_0000000000a4", "host": "rel.example", "identity_file": "rel", "last_ms": 3},
        {"id": "t_0000000000a5", "host": "jump.example", "jump": "a b", "last_ms": 3},
    ])
}

fn open_id(r: &Arc<Runtime>, id: &str, pane: &str) -> Result<Value, seyal_core::proto::ErrorBody> {
    r.call(
        "remote.open_typed",
        json!({"typed_id": id, "pane": pane, "placement": "split"}),
    )
}

#[test]
fn open_by_id_runs_only_the_stored_fields() {
    let (r, _d) = runtime("replay", seed());
    let pane = anchor(&r);
    let reply = open_id(&r, "t_0000000000a1", &pane).unwrap();
    assert_eq!(reply["display"], "deploy@replay.example:2200");
    let end = Instant::now() + Duration::from_secs(20);
    let run = loop {
        let found = std::fs::read_dir(stub_dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "args"))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .find(|t| t.contains("replay.example"));
        if let Some(t) = found {
            break t;
        }
        assert!(Instant::now() < end, "ssh never ran");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        run.lines().collect::<Vec<_>>(),
        [
            "-p",
            "2200",
            "-l",
            "deploy",
            "-i",
            "/keys/id",
            "-F",
            "/etc/x",
            "-J",
            "j.example",
            "-o",
            "HostName=10.0.0.7",
            "--",
            "replay.example"
        ]
    );
    // Opening it moved it to the front.
    assert_eq!(typed(&r)[0]["id"], "t_0000000000a1");
    let record = ok(&r, "activity.remote_list", json!({}))["entries"][0].clone();
    assert_eq!(
        record["command"],
        "ssh -p 2200 -l deploy -i /keys/id -F /etc/x -J j.example -o HostName=10.0.0.7 -- replay.example"
    );
    assert_eq!(
        open_id(&r, "t_ffffffffffff", &pane).unwrap_err().code,
        "not_found"
    );
    // Entries that did not check out are not listed and cannot be opened.
    assert_eq!(typed(&r).len(), 2);
    for id in ["t_0000000000a3", "t_0000000000a4", "t_0000000000a5"] {
        assert_eq!(open_id(&r, id, &pane).unwrap_err().code, "not_found");
    }
    let neither = r
        .call(
            "remote.open_typed",
            json!({"pane": pane, "placement": "split"}),
        )
        .unwrap_err();
    assert_eq!(neither.code, "invalid_params");
    // Hidden entries cannot be opened either.
    ok(
        &r,
        "settings.set",
        json!({"key": "connections.remember_typed", "value": false}),
    );
    assert_eq!(
        open_id(&r, "t_0000000000a1", &pane).unwrap_err().code,
        "not_found"
    );
}

#[test]
fn an_entry_that_cannot_be_replayed_is_refused_by_id() {
    let seed = json!([
        {"id": "t_0000000000c1", "host": "lossy.example", "other_options": true, "last_ms": 1},
    ]);
    let (r, _d) = runtime("lossy", seed);
    let pane = anchor(&r);
    assert_eq!(typed(&r)[0]["replay"], false);
    let e = open_id(&r, "t_0000000000c1", &pane).unwrap_err();
    assert_eq!(e.code, "invalid_params", "{}", e.message);
    assert!(
        e.message.contains("Type the command again"),
        "{}",
        e.message
    );
}

#[test]
fn open_by_id_is_denied_to_a_token() {
    let (r, d) = runtime("replay-token", seed());
    let sock = serve(&r, &d);
    let pane = anchor(&r);
    let mut c = client(
        &r,
        &sock,
        json!({"label": "f", "subject": "f",
            "scopes": ["read", "input", "task", "control", "spawn"]}),
    );
    // Known or unknown, the answer is the same: authority comes first.
    for id in ["t_0000000000a2", "t_ffffffffffff"] {
        let e = c
            .call(
                "remote.open_typed",
                json!({"typed_id": id, "pane": pane, "placement": "split"}),
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains("denied"), "{e}");
    }
    let mut limited = Caller::full();
    limited.approved_for = Some("t1".into());
    let e = access::with_caller(Some(limited), || open_id(&r, "t_0000000000a2", &pane));
    assert_eq!(e.unwrap_err().code, "denied");
}

#[test]
fn removing_is_refused_to_a_host_limited_grant() {
    let (r, d) = runtime("limited", seed());
    let sock = serve(&r, &d);
    let host = ok(&r, "host.add", json!({"label": "h", "host": "h.example"}))["host_id"].clone();
    let mut c = client(
        &r,
        &sock,
        json!({"label": "h", "subject": "h", "scopes": ["read", "control"], "hosts": [host]}),
    );
    for (action, params) in [
        ("host.typed_remove", json!({"all": true})),
        ("host.typed_remove", json!({"id": "t_0000000000a1"})),
        ("host.typed_list", json!({})),
    ] {
        let e = c.call(action, params).unwrap_err().to_string();
        assert!(e.contains("denied"), "{action}: {e}");
    }
    assert_eq!(typed(&r).len(), 2);
}
