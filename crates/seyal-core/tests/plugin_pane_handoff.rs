//! A `plugin.pane` program's private copy across real service processes: a live handoff moves its
//! ownership only when committed, and a stopped service leaves nothing behind for good.
mod common;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::client::Client;

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn start(sock: &Path) -> common::Daemon {
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("service", || Client::connect(sock).is_ok());
    common::Daemon {
        child,
        extra: vec![],
    }
}

fn call(sock: &Path, m: &str, p: Value) -> Value {
    Client::connect(sock)
        .unwrap()
        .call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {e}"))
}

/// The copies on disk.
fn copies(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("ext/plugins/tui/run")).map_or(vec![], |rd| {
        rd.flatten()
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().contains("/pane-"))
            .collect()
    })
}

/// A service with one plugin pane whose program keeps reading a file of its own copy and says in
/// `<dir>/seen` whether it is there. Returns its pane id.
fn open_pane(dir: &Path, sock: &Path) -> String {
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let seen = dir.join("seen");
    let script = format!(
        "while :; do if [ -f \"$0\" ]; then echo here; else echo gone; fi >> '{}'; sleep 0.1; done\n",
        seen.display()
    );
    std::fs::write(src.join("run.sh"), script).unwrap();
    let manifest = json!({"name": "tui", "version": "1", "panes": [{"name": "main", "description": "demo",
        "argv": ["/bin/sh", src.join("run.sh")]}]});
    std::fs::write(src.join("plugin.json"), manifest.to_string()).unwrap();
    let link = call(sock, "plugin.link", json!({"dir": src}));
    call(
        sock,
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    );
    call(sock, "plugin.activate", json!({"name": "tui"}));
    let ws = call(sock, "workspace.create", json!({"name": "w"}))["workspace"].clone();
    let p = json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 60"]});
    let base = call(sock, "tab.create", p)["pane"].clone();
    let opened = call(
        sock,
        "plugin.pane",
        json!({"plugin": "tui", "entry": "main", "pane": base}),
    );
    wait_for("the program", || seen.exists());
    opened["opened"]["pane"].as_str().unwrap().to_string()
}

/// The program still finds its files after `since` lines.
fn still_here(dir: &Path) {
    let seen = dir.join("seen");
    let lines = || {
        std::fs::read_to_string(&seen)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let since = lines();
    wait_for("the program to look again", || lines() > since + 3);
    assert!(
        !std::fs::read_to_string(&seen).unwrap().contains("gone"),
        "the running program lost its files"
    );
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sph{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

#[test]
fn a_committed_handoff_moves_the_copy_to_the_successor() {
    let dir = tmp("go");
    let sock = dir.join("core.sock");
    let mut old = start(&sock);
    let pane = open_pane(&dir, &sock);
    let r = call(&sock, "handoff.live", json!({}));
    old.extra.push(r["successor_pid"].as_i64().unwrap());
    let _ = old.child.wait();
    wait_for("successor", || Client::connect(&sock).is_ok());
    assert_eq!(copies(&dir).len(), 1);
    still_here(&dir);
    // The successor owns it: ending the session there removes it.
    call(
        &sock,
        "pane.terminate",
        json!({"pane": pane, "confirm": true}),
    );
    wait_for("the copy to go", || copies(&dir).is_empty());
    let _ = Client::connect(&sock).unwrap().call("core.stop", json!({}));
}

#[test]
fn an_aborted_handoff_leaves_the_copy_with_the_predecessor() {
    let dir = tmp("abort");
    let sock = dir.join("core.sock");
    let _old = start(&sock);
    let pane = open_pane(&dir, &sock);
    // A successor that adopts everything and then cannot take the socket over.
    let wrapper = dir.join("successor.sh");
    let body = format!(
        "#!/bin/sh\nmkdir \"$3.$$\"\nexec {} \"$@\"\n",
        env!("CARGO_BIN_EXE_seyald")
    );
    std::fs::write(&wrapper, body).unwrap();
    std::fs::set_permissions(
        &wrapper,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let e = Client::connect(&sock)
        .unwrap()
        .call("handoff.live", json!({"exe": wrapper}))
        .unwrap_err();
    assert!(e.to_string().contains("handoff_failed"), "{e}");
    assert_eq!(copies(&dir).len(), 1);
    still_here(&dir);
    call(
        &sock,
        "pane.terminate",
        json!({"pane": pane, "confirm": true}),
    );
    wait_for("the copy to go", || copies(&dir).is_empty());
    let _ = Client::connect(&sock).unwrap().call("core.stop", json!({}));
}

#[test]
fn a_stop_with_programs_running_leaves_no_copy_after_the_next_start() {
    let dir = tmp("stop");
    let sock = dir.join("core.sock");
    let mut old = start(&sock);
    open_pane(&dir, &sock);
    assert_eq!(copies(&dir).len(), 1);
    let _ = Client::connect(&sock).unwrap().call("core.stop", json!({}));
    let _ = old.child.wait();
    let _new = start(&sock);
    assert!(copies(&dir).is_empty(), "{:?}", copies(&dir));
    let _ = Client::connect(&sock).unwrap().call("core.stop", json!({}));
}
