//! A check of a managed connection applies only to the connection it looked at, and only when it
//! got a definite answer. `<host>.gate` makes the fake `ssh`'s next check wait for
//! `<host>.release` and then say the connection is gone; `hang-<host>` makes a check outlast its
//! time limit.
#![allow(
    unused_imports,
    reason = "the glob brings the parent's helpers; each use is by name"
)]

use super::*;

fn call(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime with one connected host and one open forward.
fn connected(host: &str, port: u16) -> (Arc<Runtime>, String) {
    let d = fake_dir().join(format!("state-{host}"));
    std::fs::create_dir_all(&d).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let h = call(&r, "host.add", json!({"label": host, "host": host}))["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    call(&r, "host.connect", json!({"host_id": h}));
    open(&r, &h, port);
    (r, h)
}

fn open(r: &Arc<Runtime>, h: &str, port: u16) {
    let p = json!({"host_id": h, "direction": "local", "listen_port": port, "target_port": 3000});
    call(r, "forward.open", p);
}

fn forwards(r: &Arc<Runtime>, h: &str) -> usize {
    call(r, "forward.list", json!({"host_id": h}))
        .as_array()
        .unwrap()
        .len()
}

fn wait_for(path: &Path) {
    for _ in 0..500 {
        if path.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("never saw {}", path.display());
}

fn reconnect_during_a_check(method: &'static str, host: &str, port: u16) {
    let (r, h) = connected(host, port);
    std::fs::write(fake_dir().join(format!("{host}.gate")), "").unwrap();
    let checking = {
        let (r, h) = (r.clone(), h.clone());
        thread::spawn(move || call(&r, method, json!({"host_id": h})))
    };
    wait_for(&fake_dir().join(format!("{host}.probing")));
    call(&r, "host.disconnect", json!({"host_id": h}));
    call(&r, "host.connect", json!({"host_id": h}));
    open(&r, &h, port + 1);
    std::fs::write(fake_dir().join(format!("{host}.release")), "").unwrap();
    checking.join().unwrap();
    assert_eq!(forwards(&r, &h), 1, "{method}: the new forward stays");
    assert_eq!(
        call(&r, "host.status", json!({"host_id": h}))["state"],
        "connected",
        "{method}"
    );
}

#[test]
fn a_reconnect_during_a_status_check_is_left_alone() {
    reconnect_during_a_check("host.status", "status.example", 48620);
}

#[test]
fn a_check_that_gets_no_answer_drops_nothing() {
    let (r, h) = connected("silent.example", 48630);
    let id = call(&r, "forward.list", json!({"host_id": h}))[0]["forward_id"].clone();
    std::fs::write(fake_dir().join("hang-silent.example"), "").unwrap();
    let asked = std::time::Instant::now();
    assert_eq!(forwards(&r, &h), 1);
    assert_eq!(
        call(&r, "host.status", json!({"host_id": h}))["state"],
        "connected"
    );
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(6), "reads waited {took:?}");
    call(&r, "forward.close", json!({"forward_id": id}));
}

#[test]
fn connecting_when_the_control_check_gets_no_answer_keeps_the_forward() {
    let (r, h) = connected("connect-silent.example", 48632);
    let forward = call(&r, "forward.list", json!({"host_id": h}))[0]["forward_id"].clone();
    let hang = fake_dir().join("hang-connect-silent.example");
    std::fs::write(&hang, "").unwrap();
    let error = r.call("host.connect", json!({"host_id": h})).unwrap_err();
    assert_eq!(error.code, "unavailable");
    std::fs::remove_file(hang).unwrap();
    assert_eq!(
        call(&r, "host.status", json!({"host_id": h}))["state"],
        "connected"
    );
    assert_eq!(
        call(&r, "forward.list", json!({"host_id": h}))[0]["forward_id"],
        forward
    );
}
