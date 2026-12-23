//! The Remote pack: its state is loaded on first use, it serves its actions only while on, and
//! switching it off stops what it runs. Uses a fake `ssh` (first on PATH); this is not live ssh.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Once},
};

use serde_json::{Value, json};
use seyal_core::{packs, runtime::Runtime};

const FAKE_SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"
echo "$*" >> "$D/log"
ctl=""; op=""; master=0; fwd=""
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -tt) shift;;
    -p|-i|-J) shift 2;;
    -L|-R) fwd="$2"; shift 2;;
    *) shift;;
  esac
done
dest="$1"; shift
if [ -n "$op" ]; then
  case "$op" in
    check) [ -e "$ctl" ] && exit 0; exit 255;;
    exit) rm -f "$ctl"; exit 0;;
    forward) [ -e "$ctl" ] || exit 255; exit 0;;
    cancel) [ -e "$ctl" ] || exit 255; exit 0;;
  esac
fi
if [ "$master" = 1 ]; then touch "$ctl"; exit 0; fi
exec sh -c "$1"
"#;

fn fake_dir() -> &'static Path {
    static ONCE: Once = Once::new();
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ONCE.call_once(|| {
        let d = std::env::temp_dir().join(format!("sypr-fake-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("ssh");
        std::fs::write(&p, FAKE_SSH).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The stand-in `ssh` comes first on PATH for this whole binary (no unsafe of our own).
        common::first_on_path(&d);
        DIR.set(d).unwrap();
    });
    DIR.get().unwrap()
}

/// The lines the fake ssh logged for `host`.
fn log_for(host: &str) -> Vec<String> {
    std::fs::read_to_string(fake_dir().join("log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains(host))
        .map(String::from)
        .collect()
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    fake_dir();
    let d = std::env::temp_dir().join(format!("sypr-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn row(r: &Arc<Runtime>) -> Value {
    ok(r, "packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "remote")
        .cloned()
        .unwrap()
}

fn add(r: &Arc<Runtime>, label: &str, host: &str) -> String {
    ok(
        r,
        "host.add",
        json!({"label": label, "host": host, "user": "me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A port nothing listens on now, so a parallel test run on the same machine cannot collide.
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn connect_and_forward(r: &Arc<Runtime>, id: &str) {
    ok(r, "host.connect", json!({"host_id": id}));
    ok(
        r,
        "forward.open",
        json!({"host_id": id, "direction": "local", "listen_port": free_port(), "target_port": 3000}),
    );
}

const REMOTE_ACTIONS: &[&str] = &[
    "host.list",
    "forward.list",
    "port.discover",
    "remote.exec",
    "remote.read_file",
    "remote.session",
    "compose.list",
    "server.modes",
    "service.ssh_config",
    "host.discover",
];

#[test]
fn a_fresh_runtime_with_saved_hosts_starts_no_ssh_and_loads_nothing() {
    let (r, d) = runtime("boot");
    add(&r, "build", "boot.example");
    drop(r);
    // A second boot over the saved hosts.
    let r = Runtime::with_state(Some(d.join("layout.json")));
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(row(&r)["state"], "idle");
    assert_eq!(row(&r)["live_objects"], 0);
    assert!(log_for("boot.example").is_empty(), "ssh ran at boot");
    // The first remote action loads it.
    assert_eq!(ok(&r, "host.list", json!({})).as_array().unwrap().len(), 1);
}

#[test]
fn on_it_works_and_reports_what_it_runs() {
    let (r, _d) = runtime("on");
    let id = add(&r, "work", "on.example");
    connect_and_forward(&r, &id);
    let p = row(&r);
    assert_eq!(p["state"], "running");
    assert_eq!(p["live_objects"], 2, "one master and one forward");
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        1
    );
    assert_eq!(p["store_health"], "ok");
}

#[test]
fn off_refuses_every_remote_action_but_not_the_core_ones_that_shared_its_file() {
    let (r, _d) = runtime("off");
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.remote", "value": "off"}),
    );
    for a in REMOTE_ACTIONS {
        let e = r.call(a, json!({})).expect_err(a);
        assert_eq!(e.code, "disabled", "{a}: {}", e.message);
        assert_eq!(packs::refusal_detail(&e).unwrap()["pack"], "remote", "{a}");
    }
    // Core actions that live beside the host table keep working.
    ok(&r, "token.list", json!({}));
    ok(&r, "clipboard.policy", json!({}));
    assert!(log_for("off.example").is_empty());
}

#[test]
fn turning_it_off_with_live_objects_needs_confirm_and_ends_the_masters() {
    let (r, _d) = runtime("live");
    let id = add(&r, "work", "live.example");
    connect_and_forward(&r, &id);
    let e = r
        .call(
            "settings.set",
            json!({"key": "packs.remote", "value": "off"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "confirm_required", "{}", e.message);
    assert_eq!(row(&r)["state"], "running", "refused, nothing changed");
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.remote", "value": "off", "confirm": true}),
    );
    assert_eq!(row(&r)["state"], "off");
    assert!(
        log_for("live.example")
            .iter()
            .any(|l| l.contains("-O exit")),
        "the master was ended: {:?}",
        log_for("live.example")
    );
    // Data survives off and on; the connection and the forward do not.
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.remote", "value": "on"}),
    );
    let hosts = ok(&r, "host.list", json!({}));
    assert_eq!(hosts[0]["host_id"], id);
    assert_eq!(hosts[0]["state"], "disconnected");
    assert_eq!(ok(&r, "forward.list", json!({})), json!([]));
    assert_eq!(row(&r)["state"], "idle");
}

#[test]
fn nothing_runs_on_a_remote_host_implicitly() {
    let (r, _d) = runtime("implicit");
    let id = add(&r, "quiet", "quiet.example");
    ok(&r, "host.edit", json!({"host_id": id, "label": "quiet2"}));
    ok(&r, "host.list", json!({}));
    ok(&r, "forward.list", json!({}));
    ok(&r, "compose.list", json!({}));
    ok(&r, "server.modes", json!({}));
    // Even a settings change or a layout save starts no ssh.
    ok(&r, "session.list", json!({}));
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(
        log_for("quiet.example").is_empty(),
        "{:?}",
        log_for("quiet.example")
    );
    // A connect is only the master (no remote command), and it is announced first.
    let cursor = ok(&r, "events.poll", json!({}))
        .as_array()
        .and_then(|v| v.last().map(|e| e["seq"].as_u64().unwrap()))
        .unwrap_or(0);
    ok(&r, "host.connect", json!({"host_id": id}));
    let events = ok(&r, "events.poll", json!({"after": cursor}));
    let kinds: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    let at = |k: &str| kinds.iter().position(|x| *x == k).unwrap_or(usize::MAX);
    assert!(at("remote.activity") < at("host.state"), "{kinds:?}");
    for line in log_for("quiet.example") {
        assert!(
            line.contains("ControlMaster=yes") || line.contains("-O "),
            "a remote command ran: {line}"
        );
    }
}

fn stored(d: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(d.join("ext/hosts.json")).unwrap()).unwrap()
}

#[test]
fn the_hosts_store_gets_unique_ids_a_version_marker_and_keeps_unknown_fields() {
    let (r, d) = runtime("store");
    add(&r, "a", "a.example");
    add(&r, "b", "b.example");
    let s = stored(&d);
    let uids: Vec<&str> = s
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["uid"].as_str().unwrap())
        .collect();
    assert_eq!(uids.len(), 2);
    assert!(
        uids[0].len() >= 16 && uids[0] != uids[1],
        "each saved host needs its own uid of at least 16 characters"
    );
    // The legacy file stays an array of full profiles (older builds read it); the marker and the
    // syncable/machine-local split sit beside it.
    assert!(s[0]["id"].is_string() && s[0].get("managed_control").is_some());
    let meta: Value =
        serde_json::from_slice(&std::fs::read(d.join("ext/hosts.meta.json")).unwrap()).unwrap();
    assert_eq!(meta["version"], 2);
    assert!(
        meta["machine_local"]
            .as_array()
            .unwrap()
            .contains(&json!("identity_file"))
    );
    assert!(
        !meta["syncable"]
            .as_array()
            .unwrap()
            .contains(&json!("identity_file"))
    );
    drop(r);

    // A file from before uids, with a field this build does not know.
    std::fs::write(
        d.join("ext/hosts.json"),
        r#"[{"id":"h1","label":"old","host":"o.example","user":null,"port":null,"identity_file":null,"proxy_jump":null,"keepalive_secs":15,"future":{"x":1}}]"#,
    )
    .unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(&r, "host.list", json!({}));
    let first = stored(&d);
    let uid = first[0]["uid"].as_str().unwrap().to_string();
    assert!(!uid.is_empty(), "a uid is assigned and saved");
    assert_eq!(first[0]["future"], json!({"x": 1}), "unknown field kept");
    ok(&r, "host.edit", json!({"host_id": "h1", "label": "old2"}));
    let again = stored(&d);
    assert_eq!(again[0]["uid"], uid.as_str(), "the uid survives an edit");
    assert_eq!(again[0]["future"], json!({"x": 1}));
    drop(r);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(&r, "host.list", json!({}));
    assert_eq!(stored(&d)[0]["uid"], uid.as_str(), "and a restart");
}

#[test]
fn a_store_marked_by_a_newer_build_is_left_untouched() {
    let (r, d) = runtime("newer");
    add(&r, "a", "a.example");
    drop(r);
    std::fs::write(d.join("ext/hosts.meta.json"), r#"{"version":9}"#).unwrap();
    let before = std::fs::read(d.join("ext/hosts.json")).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(&r, "host.add", json!({"label": "b", "host": "b.example"}));
    assert_eq!(std::fs::read(d.join("ext/hosts.json")).unwrap(), before);
}
