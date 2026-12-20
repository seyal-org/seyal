//! Agent enumeration on a saved host through the bridge, against a fake `ssh` and a real remote
//! seyald on a forwarded socket (not a live ssh verification).
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Once},
    thread,
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

const FAKE_SSH: &str = r#"#!/bin/sh
case " $* " in *' -G '*) printf 'forkafterauthentication no\n'; exit 0;; esac
D="$(dirname "$0")"
echo "$*" >> "$D/log"
PATH="$D:$PATH"
ctl=""; op=""; master=0; fwd=""
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -p|-i|-J) shift 2;;
    -L|-R) fwd="$2"; shift 2;;
    *) shift;;
  esac
done
dest="$1"; shift
host="${dest#*@}"
case "$host" in
  denied.example) echo "$dest: Permission denied (publickey)." >&2; exit 255;;
  hostkey.example) echo "Host key verification failed." >&2; exit 255;;
  down.example) echo "ssh: connect to host down.example port 22: Connection refused" >&2; exit 255;;
esac
if [ -n "$op" ]; then
  case "$op" in
    check) [ -e "$ctl" ] && exit 0; echo "Control socket connect($ctl): No such file or directory" >&2; exit 255;;
    exit) rm -f "$ctl"; exit 0;;
    forward) [ -e "$ctl" ] || exit 255
      case "$fwd" in /*:/*) ln -sf "${fwd#*:}" "${fwd%%:*}";; esac; exit 0;;
    cancel) [ -e "$ctl" ] || exit 255; exit 0;;
  esac
fi
if [ "$master" = 1 ]; then
  parent="$PPID"
  touch "$ctl"
  while [ -e "$ctl" ] && kill -0 "$parent" 2>/dev/null; do sleep 0.02; done
  if ! kill -0 "$parent" 2>/dev/null; then rm -f "$ctl"; fi
  exit 0
fi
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

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn agents_on_a_saved_host_are_listed_through_the_bridge_with_its_scopes() {
    fake_dir();
    let d = std::env::temp_dir().join(format!("syah-{}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    common::restrict(&d); // 0700 whatever the umask: a socket directory open to group is refused
    let r = Runtime::with_state(Some(d.join("layout.json")));
    // the remote side: a real daemon with one agent
    let remote = d.join("remote.sock");
    let remote_rt = Runtime::new();
    ok(
        &remote_rt,
        "agent.start",
        json!({"name": "far", "kind": "fake", "argv": ["sh", "-c", "sleep 60"]}),
    );
    let (rr, rs) = (remote_rt.clone(), remote.clone());
    thread::spawn(move || server::serve(rr, &rs).unwrap());
    common::wait_ready(&remote);
    let h = ok(
        &r,
        "host.add",
        json!({"label": "far", "host": "ok.example", "user": "me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(&r, "host.connect", json!({"host_id": h}));
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote.display().to_string()}),
    );
    // a local agent does not appear in the remote listing, and the remote one carries its host
    ok(
        &r,
        "agent.start",
        json!({"name": "near", "kind": "fake", "argv": ["sh", "-c", "sleep 60"]}),
    );
    let local = ok(&r, "agent.list", json!({}));
    assert_eq!(local.as_array().unwrap().len(), 1);
    assert_eq!(local[0]["agent"], "near");
    let remote_list = ok(
        &r,
        "agent.list",
        json!({"host_id": h, "forward_id": f["forward_id"]}),
    );
    assert_eq!(remote_list.as_array().unwrap().len(), 1, "{remote_list}");
    assert_eq!(remote_list[0]["agent"], "far");
    assert_eq!(remote_list[0]["host_id"], h.as_str());
    let one = ok(
        &r,
        "agent.get",
        json!({"host_id": h, "forward_id": f["forward_id"], "agent": "far"}),
    );
    assert_eq!(one["agent"], "far");
    // an unknown host is an explicit error, not an empty list
    assert_eq!(
        r.call("agent.list", json!({"host_id": "nope"}))
            .unwrap_err()
            .code,
        "not_found"
    );
}
