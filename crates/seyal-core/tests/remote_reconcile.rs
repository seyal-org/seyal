//! A check of a managed connection applies only to the connection it looked at, and only when it
//! got a definite answer. Run against a fake `ssh` (SEYAL_SSH); no real ssh is involved.
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

/// `-O check`: a `<host>.gate` file makes the next check wait for `<host>.release` and then say
/// the connection is gone; `<host>.hang` makes a check outlast its time limit.
const FAKE_SSH: &str = r#"#!/bin/sh
D="$(dirname "$0")"; ctl=""; op=""; master=0
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -p|-i|-J|-L|-R|-D) shift 2;;
    *) shift;;
  esac
done
host="${1#*@}"; shift
case "$op" in
  check)
    if mv "$D/$host.gate" "$D/$host.probing" 2>/dev/null; then
      i=0; while [ ! -e "$D/$host.release" ] && [ $i -lt 300 ]; do sleep 0.02; i=$((i+1)); done
      echo "Control socket connect($ctl): No such file or directory" >&2; exit 255
    fi
    [ -e "$D/$host.hang" ] && exec sleep 30
    [ -e "$ctl" ] && exit 0; echo "Control socket connect($ctl): No such file or directory" >&2; exit 255;;
  exit) rm -f "$ctl"; exit 0;;
  forward|cancel) [ -e "$ctl" ] || exit 255; exit 0;;
esac
if [ "$master" = 1 ]; then touch "$ctl"; exit 0; fi
exec sh -c "$1"
"#;

fn fake() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("syrec-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("ssh");
        std::fs::write(&p, FAKE_SSH).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any test thread reads it (all tests call fake first).
        unsafe { std::env::set_var("SEYAL_SSH", p) };
        d
    })
}

fn call(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime with one connected host and one open forward.
fn connected(host: &str, port: u16) -> (Arc<Runtime>, String) {
    let d = fake().join(format!("state-{host}"));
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
    std::fs::write(fake().join(format!("{host}.gate")), "").unwrap();
    let checking = {
        let (r, h) = (r.clone(), h.clone());
        thread::spawn(move || call(&r, method, json!({"host_id": h})))
    };
    wait_for(&fake().join(format!("{host}.probing")));
    call(&r, "host.disconnect", json!({"host_id": h}));
    call(&r, "host.connect", json!({"host_id": h}));
    open(&r, &h, port + 1);
    std::fs::write(fake().join(format!("{host}.release")), "").unwrap();
    checking.join().unwrap();
    assert_eq!(forwards(&r, &h), 1, "{method}: the new forward stays");
    assert_eq!(
        call(&r, "host.status", json!({"host_id": h}))["state"],
        "connected",
        "{method}"
    );
}

#[test]
fn a_reconnect_during_a_forward_listing_is_left_alone() {
    reconnect_during_a_check("forward.list", "listing.example", 48610);
}

#[test]
fn a_reconnect_during_a_status_check_is_left_alone() {
    reconnect_during_a_check("host.status", "status.example", 48620);
}

#[test]
fn a_check_that_gets_no_answer_drops_nothing() {
    let (r, h) = connected("silent.example", 48630);
    let id = call(&r, "forward.list", json!({"host_id": h}))[0]["forward_id"].clone();
    std::fs::write(fake().join("silent.example.hang"), "").unwrap();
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
