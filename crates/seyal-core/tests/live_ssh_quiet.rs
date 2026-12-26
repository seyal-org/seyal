//! CONN-001 (#446): connection, status, forward and saved-host pane actions run no command on the
//! remote. A real sshd (docker; local only, not in CI) runs every session through a wrapper that
//! logs it (`exec <command>` or `login-shell`); the test checks that only the pane's login shell
//! appears and that the remote shell history stays empty when nothing is typed. It also checks
//! the user's own ControlMaster setting is honoured by saved-host panes (one sign-in shared).
mod common;
#[path = "common/live_sshd.rs"]
mod live_sshd;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use live_sshd::Live;
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn live() -> Option<&'static Live> {
    static L: OnceLock<Option<Live>> = OnceLock::new();
    L.get_or_init(|| live_sshd::start(&[], true)).as_ref()
}

/// Both tests read the container's shared logs: one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

macro_rules! need_live {
    () => {
        match live() {
            Some(l) => l,
            None => {
                common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
                return;
            }
        }
    };
}

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("sylq-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn add(r: &Arc<Runtime>, label: &str, host: &str, extra: Value) -> String {
    let mut p = json!({"label": label, "host": host});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    ok(r, "host.add", p)["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn accepted(l: &Live) -> usize {
    l.sshd_log()
        .matches("Accepted publickey for tester")
        .count()
}

fn anchor(r: &Arc<Runtime>) -> String {
    ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 600"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn open_pane(r: &Arc<Runtime>, host: &str, pane: &str) -> (String, String) {
    let v = ok(
        r,
        "remote.open_session",
        json!({"host_id": host, "pane": pane, "placement": "split", "dir": "right"}),
    );
    (
        v["pane"].as_str().unwrap().to_string(),
        v["session"].as_str().unwrap().to_string(),
    )
}

#[test]
fn live_connection_status_forwards_and_idle_pane_run_no_remote_command() {
    let l = need_live!();
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, _d) = rt("quiet");
    let before = l.exec_log().len();

    // Managed profile: connect, status, forwards, disconnect, reconnect.
    let h = add(&r, "quiet", "livebox", json!({}));
    assert_eq!(
        ok(&r, "host.connect", json!({"host_id": h}))["state"],
        "connected"
    );
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "connected"
    );
    ok(&r, "host.list", json!({}));
    ok(&r, "forward.list", json!({"host_id": h}));
    let f = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": free_port(), "target_port": 22}),
    );
    ok(&r, "forward.list", json!({"host_id": h}));
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    ok(&r, "host.disconnect", json!({"host_id": h}));
    ok(&r, "host.status", json!({"host_id": h}));
    ok(&r, "host.connect", json!({"host_id": h}));
    ok(&r, "host.status", json!({"host_id": h}));
    ok(&r, "host.disconnect", json!({"host_id": h}));

    // Unmanaged profile: connect is a sign-in test only.
    let u = add(
        &r,
        "quiet-unmanaged",
        "livebox",
        json!({"managed_control": false}),
    );
    assert_eq!(
        ok(&r, "host.connect", json!({"host_id": u}))["state"],
        "connected"
    );
    ok(&r, "host.status", json!({"host_id": u}));
    ok(&r, "host.disconnect", json!({"host_id": u}));
    // Its sign-in test leaves no ssh running, and a refused host key is still reported as such.
    assert_eq!(
        common_ssh_masters(),
        0,
        "the unmanaged sign-in test left an ssh master running"
    );
    let bad = add(
        &r,
        "quiet-forged",
        "forgedbox",
        json!({"managed_control": false}),
    );
    let e = r
        .call("host.connect", json!({"host_id": bad}))
        .expect_err("a forged host key must be refused");
    assert_eq!(e.code, "host_key", "{}", e.message);
    assert_eq!(
        l.exec_log()[before..],
        [] as [String; 0],
        "connection, status and forward actions ran a remote command"
    );

    // A saved-host pane left idle: only the interactive login shell.
    l.remote("rm -f /home/tester/.bash_history");
    let a = anchor(&r);
    let (pane, _session) = open_pane(&r, &h, &a);
    wait_until("the pane's login shell", 20, || l.exec_log().len() > before);
    std::thread::sleep(Duration::from_secs(2));
    ok(&r, "pane.close", json!({"pane": pane, "confirm": true}));
    // The remote shell has gone (it saves its history as it exits).
    wait_until("the remote shell to exit", 20, || {
        l.remote("pgrep -u tester -x bash >/dev/null && echo up || echo gone") == "gone"
    });
    assert_eq!(
        l.exec_log()[before..],
        ["login-shell".to_string()],
        "an idle saved-host pane ran something besides the login shell"
    );
    assert_eq!(
        l.remote("cat /home/tester/.bash_history 2>/dev/null | wc -c"),
        "0",
        "the remote shell history holds something nobody typed"
    );

    // The history check can fail: what a person types does reach it.
    let (pane, session) = open_pane(&r, &h, &a);
    wait_until("the second login shell", 20, || {
        l.exec_log().len() > before + 1
    });
    std::thread::sleep(Duration::from_secs(1));
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": "echo census-typed\n"}),
    );
    std::thread::sleep(Duration::from_secs(1));
    ok(&r, "pane.close", json!({"pane": pane, "confirm": true}));
    wait_until("the typed command in the remote history", 20, || {
        l.remote("cat /home/tester/.bash_history 2>/dev/null")
            .contains("echo census-typed")
    });
}

/// Sign-in test masters still running on this machine (they carry ControlPersist=5).
fn common_ssh_masters() -> usize {
    std::process::Command::new("pgrep")
        .args(["-f", "ControlPersist=5 -N -f"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count())
        .unwrap_or(0)
}

#[test]
fn live_saved_host_panes_honour_the_users_control_master() {
    let l = need_live!();
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The user's own ssh config, not Seyal, shares one sign-in across panes.
    // Directly in the test root: a Unix socket path must stay under about 104 bytes (ssh adds a
    // 17-byte suffix while creating it), and the temp dir inside the root is too deep on macOS.
    let cm = common::root().join("cm");
    std::fs::create_dir_all(&cm).unwrap();
    let config = l.dir.join("config");
    let base = std::fs::read_to_string(&config).unwrap();
    if !base.contains("Host cmbox") {
        let block = base
            .split("Host ")
            .find(|b| b.starts_with("livebox\n"))
            .unwrap()
            .replacen("livebox", "cmbox", 1);
        std::fs::write(
            &config,
            format!(
                "Host {}  ControlMaster auto\n  ControlPath {}/%p\n  ControlPersist 60\n{base}",
                block,
                cm.display()
            ),
        )
        .unwrap();
    }
    let (r, _d) = rt("cm");
    let h = add(&r, "cm", "cmbox", json!({}));
    let a = anchor(&r);
    let logins = || l.exec_log().iter().filter(|x| *x == "login-shell").count();
    let signins = accepted(l);
    let shells = logins();
    let (p1, _) = open_pane(&r, &h, &a);
    wait_until(
        "the first pane's login shell and the user's control socket",
        20,
        || logins() > shells && std::fs::read_dir(&cm).unwrap().next().is_some(),
    );
    let (p2, _) = open_pane(&r, &h, &a);
    wait_until("the second pane's login shell", 20, || {
        logins() > shells + 1
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        accepted(l) - signins,
        1,
        "two saved-host panes on a ControlMaster host signed in more than once"
    );
    ok(&r, "pane.close", json!({"pane": p1, "confirm": true}));
    ok(&r, "pane.close", json!({"pane": p2, "confirm": true}));
    // End the user's master so nothing outlives the test.
    let _ = std::process::Command::new("ssh")
        .args(["-F", config.to_str().unwrap(), "-O", "exit", "cmbox"])
        .output();
    let _ = common::remove_own(&cm);
}

/// Everything Quick Connect and the Connections view read before the person presses anything
/// makes no connection to a saved host: sshd (at VERBOSE) logs nothing new.
#[test]
fn live_opening_connections_data_makes_no_connection() {
    let l = need_live!();
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (r, d) = rt("reads");
    add(&r, "reads", "livebox", json!({}));
    add(
        &r,
        "by-port",
        "127.0.0.1",
        json!({"port": l.port, "user": "tester"}),
    );
    anchor(&r);
    // A config to import and a kubeconfig whose cluster is that same port.
    let ssh_config = d.join("ssh_config");
    std::fs::write(
        &ssh_config,
        format!("Host listed\n  HostName 127.0.0.1\n  Port {}\n", l.port),
    )
    .unwrap();
    let kubectl = d.join("kubectl");
    std::fs::write(
        &kubectl,
        format!(
            "#!/bin/sh\necho '{{\"contexts\":[{{\"name\":\"c\",\"context\":{{\"cluster\":\"https://127.0.0.1:{}\"}}}}]}}'\n",
            l.port
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        &kubectl,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    ok(
        &r,
        "settings.set",
        json!({"key": "kube.kubectl_path", "value": kubectl}),
    );

    // A real connection does show in this log, so silence below means something.
    let _ = std::net::TcpStream::connect(("127.0.0.1", l.port)).unwrap();
    let mut before = String::new();
    wait_until("sshd to log the probe", 20, || {
        before = l.sshd_log();
        before.contains("Connection closed by") || before.contains("Connection from")
    });
    std::thread::sleep(Duration::from_millis(500));
    let before = l.sshd_log();
    let commands = l.exec_log().len();

    assert_eq!(ok(&r, "host.list", json!({})).as_array().unwrap().len(), 2);
    ok(&r, "host.typed_list", json!({}));
    ok(
        &r,
        "host.read_address",
        json!({"text": format!("ssh -p {} tester@127.0.0.1", l.port)}),
    );
    let dry = ok(&r, "host.import_ssh_config", json!({"path": ssh_config}));
    assert_eq!(dry["dry_run"], true, "{dry}");
    let contexts = ok(&r, "kube.contexts", json!({}));
    assert_eq!(
        contexts["contexts"].as_array().unwrap().len(),
        1,
        "{contexts}"
    );
    ok(&r, "palette.scopes", json!({}));
    ok(&r, "connections.show", json!({"view": "quick"}));
    ok(&r, "connections.show", json!({"view": "manage"}));
    ok(&r, "panel.state", json!({}));

    std::thread::sleep(Duration::from_secs(2));
    let after = l.sshd_log();
    assert_eq!(after, before, "a read contacted the host");
    assert_eq!(l.exec_log().len(), commands);
}
