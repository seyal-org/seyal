//! Cancelling a connect (#555): `host.disconnect`, a connection edit or `host.remove` while a
//! `host.connect` waits must stop its ssh, answer `cancelled`, leave the host not connected and
//! open none of its auto-start forwards. The fake `ssh` holds each step until told.

use std::{
    path::Path,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

use super::{add, fake_dir, ok, rt_in};

/// A runtime with one saved host that has an auto-start forward.
fn with_host(name: &str) -> (Arc<Runtime>, String, String) {
    let dir = fake_dir();
    let host = format!("{name}.example");
    let _ = std::fs::remove_file(dir.join(format!("release.{host}")));
    let _ = std::fs::remove_file(dir.join(format!("pid.{host}")));
    let (r, _) = rt_in(&format!("cancel-{name}"));
    let id = add(&r, name, &host, json!({}));
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": id, "kind": "local", "listen_port": free_port(),
            "target_port": 80, "auto_start": true}),
    );
    (r, id, host)
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn connect(r: &Arc<Runtime>, id: &str) -> JoinHandle<Result<Value, String>> {
    let (r, id) = (r.clone(), id.to_owned());
    thread::spawn(move || {
        r.call("host.connect", json!({"host_id": id}))
            .map_err(|e| e.code)
    })
}

/// The process id of the ssh that waits for this host.
fn waiting(host: &str) -> u32 {
    let file = fake_dir().join(format!("pid.{host}"));
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let read = std::fs::read_to_string(&file).ok();
        if let Some(pid) = read.and_then(|t| t.trim().parse().ok()) {
            return pid;
        }
        assert!(Instant::now() < end, "ssh never waited");
        thread::sleep(Duration::from_millis(5));
    }
}

fn release(host: &str) {
    std::fs::write(fake_dir().join(format!("release.{host}")), "").unwrap();
}

fn assert_not_connected(r: &Arc<Runtime>, id: &str, host: &str) {
    let hosts = ok(r, "host.list", json!({}));
    if let Some(h) = hosts
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["host_id"] == id)
    {
        assert_eq!(h["state"], "disconnected", "{h}");
        assert_eq!(h["forwards_open"], 0, "{h}");
    }
    if let Ok(ctl) = std::fs::read_to_string(fake_dir().join(format!("ctl.{host}"))) {
        assert!(!Path::new(ctl.trim()).exists(), "the master is closed");
    }
}

fn forwards_run(host: &str) -> usize {
    std::fs::read_to_string(fake_dir().join("forwards"))
        .unwrap_or_default()
        .lines()
        .filter(|l| *l == host)
        .count()
}

fn gone(pid: u32) -> bool {
    // Listed by `ps`, on Linux and macOS alike, until it has been reaped.
    let out = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .expect("ps runs");
    out.stdout.iter().all(u8::is_ascii_whitespace)
}

/// `stop` while ssh waits at `name`: the ssh ends without being released.
fn cancelled_by(name: &str, stop: &str, params: impl Fn(&str) -> Value) {
    let (r, id, host) = with_host(name);
    let running = connect(&r, &id);
    let pid = waiting(&host);
    let began = Instant::now();
    ok(&r, stop, params(&id));
    let answer = running.join().unwrap();
    assert_eq!(answer.unwrap_err(), "cancelled", "{name}");
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{name}: it waited"
    );
    assert!(gone(pid), "{name}: ssh {pid} still runs");
    assert_not_connected(&r, &id, &host);
    // The event names the host, since the reply does not.
    let events = ok(&r, "events.poll", json!({"after": 0}));
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "host.state"
                && e["data"]["host_id"] == id.as_str()
                && e["data"]["cancelled"] == true),
        "{name}: {events}"
    );
    release(&host);
    thread::sleep(Duration::from_millis(100));
    assert_not_connected(&r, &id, &host);
    assert_eq!(forwards_run(&host), 0, "{name}: a forward was started");
    if stop != "host.remove" {
        // A second connect afterwards works, forwards and all.
        let again = ok(&r, "host.connect", json!({"host_id": id}));
        assert_eq!(again["state"], "connected");
        assert_eq!(again["forwards"][0]["state"], "open", "{again}");
    }
}

#[test]
fn disconnect_stops_a_connect_that_is_waiting() {
    cancelled_by("slow.a", "host.disconnect", |id| json!({"host_id": id}));
}

#[test]
fn a_connection_edit_stops_a_connect_that_is_waiting() {
    cancelled_by(
        "slow.b",
        "host.edit",
        |id| json!({"host_id": id, "port": 2200}),
    );
}

#[test]
fn removing_the_host_stops_a_connect_that_is_waiting() {
    cancelled_by("slow.c", "host.remove", |id| json!({"host_id": id}));
}

#[test]
fn a_master_that_is_just_up_is_closed_by_cancel() {
    cancelled_by("up.a", "host.disconnect", |id| json!({"host_id": id}));
}

#[test]
fn a_label_edit_does_not_stop_a_connect() {
    let (r, id, host) = with_host("slow.d");
    let running = connect(&r, &id);
    waiting(&host);
    ok(
        &r,
        "host.edit",
        json!({"host_id": id, "label": "renamed", "favorite": true}),
    );
    release(&host);
    assert_eq!(running.join().unwrap().unwrap()["state"], "connected");
}

#[test]
fn cancel_while_a_forward_opens_leaves_no_forward_and_no_connection() {
    let (r, id, host) = with_host("fwd.a");
    let running = connect(&r, &id);
    waiting(&host);
    ok(&r, "host.disconnect", json!({"host_id": id}));
    release(&host);
    assert_eq!(running.join().unwrap().unwrap_err(), "cancelled");
    assert_not_connected(&r, &id, &host);
    assert_eq!(ok(&r, "forward.list", json!({"host_id": id})), json!([]));
}

/// ssh succeeding in the same moment as the cancel: whichever wins, a `cancelled` connect
/// never leaves the host connected.
#[test]
fn a_success_that_races_the_cancel_does_not_connect() {
    for i in 0..12 {
        let (r, id, host) = with_host(&format!("slow.race{i}"));
        let running = connect(&r, &id);
        waiting(&host);
        release(&host);
        thread::sleep(Duration::from_millis(i * 3));
        ok(&r, "host.disconnect", json!({"host_id": id}));
        match running.join().unwrap() {
            Err(code) => assert_eq!(code, "cancelled"),
            Ok(v) => assert_eq!(v["state"], "connected", "it had finished first"),
        }
        assert_not_connected(&r, &id, &host);
    }
}

#[test]
fn cancel_reaches_the_first_look_for_an_open_connection() {
    cancelled_by("probe.a", "host.disconnect", |id| json!({"host_id": id}));
}
