//! The service role as a real process: it outlives its clients, a second one for the same
//! session name is refused, a crashed one comes back with its layout and fresh shells, and
//! `--stop-all` ends it.
#![cfg(unix)]
mod common;

use serde_json::{Value, json};
use seyal_client::Client;
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Env {
    root: PathBuf,
    socket: PathBuf,
}

impl Env {
    fn new(tag: &str) -> Env {
        let root = std::env::temp_dir().join(format!("sv{}-{tag}", std::process::id()));
        // Short: the live-handoff socket is created inside the state directory (Unix socket paths
        // are limited to 104 bytes on macOS, and the temp directory is already long).
        std::fs::create_dir_all(root.join("s")).unwrap();
        Env {
            socket: root.join("core-ci.sock"),
            root,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_seyal-term"));
        c.args(args)
            .env("SEYAL_SOCKET", self.root.join("core.sock"))
            .env("SEYAL_STATE_DIR", self.root.join("s"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    fn service(&self) -> Child {
        self.command(&["--service", "--session", "ci"])
            .spawn()
            .unwrap()
    }

    // The window registration probes this socket for its channel using core.info.
    fn window_endpoint(&self) -> PathBuf {
        let out = self
            .command(&["session", "start", "window"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let output = String::from_utf8(out.stdout).unwrap();
        let path = output
            .trim_end_matches('\n')
            .strip_prefix("window\trunning\t")
            .unwrap_or_else(|| panic!("unexpected session start output: {output:?}"));
        PathBuf::from(path)
    }

    fn connect(&self) -> Client {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok(mut c) = Client::connect(&self.socket)
                && c.call("core.info", json!({})).is_ok()
            {
                return c;
            }
            assert!(Instant::now() < end, "service did not come up");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = self.command(&["--stop-all"]).status();
        let _ = common::remove_own(&self.root);
    }
}

fn wait_for_text(c: &mut Client, session: &str, want: &str) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let r = c.call("session.read", json!({"session": session})).unwrap();
        if r["text"].as_str().is_some_and(|t| t.contains(want)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("never saw {want}");
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn shell_pid(c: &mut Client, session: &str) -> u32 {
    c.call(
        "session.type_text",
        json!({"session": session, "text": "echo pid=$$\n"}),
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let t = c.call("session.read", json!({"session": session})).unwrap()["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        if let Some(pid) = t
            .lines()
            .filter_map(|l| l.strip_prefix("pid="))
            .find_map(|n| n.trim().parse().ok())
        {
            return pid;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("no pid printed");
}

fn socket_exists(p: &Path) -> bool {
    p.exists()
}

#[test]
fn shells_outlive_clients_and_a_crashed_service_restores_the_layout() {
    let env = Env::new("a");
    let mut service = env.service();
    let mut c = env.connect();
    c.call("workspace.create", json!({"name": "Work"})).unwrap();
    let ws = c.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call("tab.create", json!({"workspace": ws, "name": "Build"}))
        .unwrap();
    let layout = c.call("layout.get", json!({})).unwrap();
    let pane = layout["model"]["panes"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = layout["model"]["panes"][0]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call("pane.split", json!({"pane": pane, "dir": "right"}))
        .unwrap();
    c.call("pane.title", json!({"pane": pane, "title": "keepme"}))
        .unwrap();
    let pid = shell_pid(&mut c, &session);

    // Clients come and go (a window closing, or crashing): the shell is untouched.
    drop(c);
    thread::sleep(Duration::from_millis(200));
    assert!(alive(pid), "the shell outlives its client");
    let mut c = env.connect();
    wait_for_text(&mut c, &session, &format!("pid={pid}"));

    // A second service for the same session name does not start.
    let second = env
        .command(&["--service", "--session", "ci"])
        .status()
        .unwrap();
    assert!(!second.success(), "single service per session name");
    assert!(
        env.connect().call("core.info", json!({})).is_ok(),
        "the first one is unharmed"
    );

    // The service dies without cleanup; the layout comes back with fresh shells.
    drop(c);
    service.kill().unwrap();
    service.wait().unwrap();
    assert!(
        socket_exists(&env.socket),
        "a crash leaves a stale socket behind"
    );
    thread::sleep(Duration::from_millis(100));
    let mut service = env.service();
    let mut c = env.connect();
    let layout = c.call("layout.get", json!({})).unwrap();
    let panes = layout["model"]["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2, "both panes are back");
    let titles: Vec<&Value> = panes.iter().map(|p| &p["title_override"]).collect();
    assert!(titles.contains(&&json!("keepme")), "{titles:?}");
    assert_eq!(layout["model"]["workspaces"][0]["name"], "Work");
    assert_eq!(layout["model"]["workspaces"][0]["tabs"][0]["name"], "Build");
    let restored = shell_pid(&mut c, panes[0]["session"].as_str().unwrap());
    assert_ne!(restored, pid, "a fresh shell, not the old one");
    let health = c.call("core.health", json!({})).unwrap();
    let boot = health["service_interruption"].as_str().unwrap();
    drop(c);
    let mut c = env.connect();
    assert_eq!(
        c.call("core.health", json!({})).unwrap()["service_interruption"],
        boot
    );
    let notice = json!({"notice":"service-interruption","expected_boot":boot});
    let previous = json!({"notice":"service-interruption","expected_boot":"previous-service"});
    assert_eq!(c.call("notice.claim", previous).unwrap()["first"], false);
    assert_eq!(
        c.call("notice.claim", notice.clone()).unwrap()["first"],
        true
    );
    assert_eq!(
        c.call("notice.claim", notice.clone()).unwrap()["first"],
        false
    );

    // --stop-all ends it and removes its socket.
    let status = env.command(&["--stop-all"]).status().unwrap();
    assert!(status.success());
    let end = Instant::now() + Duration::from_secs(10);
    while service.try_wait().unwrap().is_none() && Instant::now() < end {
        thread::sleep(Duration::from_millis(50));
    }
    assert!(service.try_wait().unwrap().is_some(), "the service exited");
    assert!(!socket_exists(&env.socket));
    let mut service = env.service();
    let mut c = env.connect();
    assert_eq!(
        c.call("layout.get", json!({})).unwrap()["model"]["panes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(c.call("core.health", json!({})).unwrap()["service_interruption"].is_null());
    assert_eq!(c.call("notice.claim", notice).unwrap()["first"], false);
    c.call(
        "settings.set",
        json!({"key": "core.restore", "value": "off"}),
    )
    .unwrap();
    drop(c);
    service.kill().unwrap();
    service.wait().unwrap();

    let mut service = env.service();
    let mut c = env.connect();
    assert_eq!(c.call("session.list", json!({})).unwrap(), json!([]));
    assert!(c.call("core.health", json!({})).unwrap()["service_interruption"].is_string());
    assert!(env.command(&["--stop-all"]).status().unwrap().success());
    assert!(service.wait().unwrap().success());
}

#[test]
fn embedded_term_can_adopt_a_named_service_without_replacing_its_shell() {
    let env = Env::new("h");
    let mut old = env.service();
    let mut c = env.connect();
    c.call("workspace.create", json!({"name": "Work"})).unwrap();
    let workspace = c.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    c.call(
        "tab.create",
        json!({"workspace": workspace, "name": "Shell"}),
    )
    .unwrap();
    let layout = c.call("layout.get", json!({})).unwrap();
    let session = layout["model"]["panes"][0]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let pid = shell_pid(&mut c, &session);
    wait_for_text(&mut c, &session, &format!("pid={pid}"));

    let handoff = c
        .call(
            "handoff.live",
            json!({"exe": env!("CARGO_BIN_EXE_seyal-term")}),
        )
        .unwrap();
    assert_eq!(
        handoff["handed_off"][0]["pid"].as_u64(),
        Some(u64::from(pid)),
        "{handoff}"
    );
    drop(c);
    let _ = old.wait();

    let mut successor = env.connect();
    let layout = successor.call("layout.get", json!({})).unwrap();
    assert!(
        layout["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pane| pane["session"] == session),
        "{layout}"
    );
    let snapshot = successor.call("handoff.snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot["snapshot"]["sessions"][0]["pid"].as_u64(),
        Some(u64::from(pid)),
        "{snapshot}"
    );
    assert!(alive(pid), "the shell survived the service upgrade");
    successor
        .call(
            "session.send_text",
            json!({"session": session, "text": "echo GOT:$((40 + 2))\n"}),
        )
        .unwrap();
    // The shell, not the terminal's echo of the typed line, prints the sum.
    wait_for_text(&mut successor, &session, "GOT:42");
}

#[test]
fn session_commands_start_and_list_named_services() {
    let env = Env::new("b");
    let out = env
        .command(&["session", "list"])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).trim().is_empty());
    assert!(
        env.command(&["session", "start", "ci"])
            .status()
            .unwrap()
            .success()
    );
    let mut c = env.connect();
    assert!(
        c.call("window.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    // A window reports in; the service lists it, and forgets it when it says goodbye.
    let window_socket = env.window_endpoint();
    c.call(
        "window.report",
        json!({"id":"w1","socket":window_socket,"focused":true,"session":"s1"}),
    )
    .unwrap();
    // Only a real socket of ours counts: a plain file or a missing path is refused.
    std::fs::write(env.root.join("plain"), b"x").unwrap();
    for bad in [env.root.join("plain"), env.root.join("missing.sock")] {
        let e = c
            .call(
                "window.report",
                json!({"id":"w2","socket":bad,"focused":true}),
            )
            .unwrap_err();
        assert!(e.to_string().contains("invalid_params"), "{e}");
    }
    assert_eq!(
        c.call("window.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    c.call("window.detach", json!({"id": "w1"})).unwrap();
    assert!(
        c.call("window.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    // Without a window the screenshot action says so instead of hanging.
    let e = c
        .call("ui.screenshot", json!({"path": "/tmp/never.png"}))
        .unwrap_err();
    assert!(e.to_string().contains("no window"), "{e}");
    let out = env
        .command(&["session", "list"])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("ci\trunning"));
    // The confirm guard on quitting everything.
    let e = c.call("app.quit_all", json!({})).unwrap_err();
    assert!(e.to_string().contains("needs_confirm"), "{e}");
}

#[test]
fn diagnostics_combine_core_the_window_gpu_and_recorded_panics_locally() {
    let env = Env::new("d");
    // A panic recorded earlier by any role of the binary.
    std::fs::write(
        env.root.join("s/crashes.jsonl"),
        "{\"role\":\"window\",\"location\":\"src/x.rs:1\",\"message\":\"boom\"}\n",
    )
    .unwrap();
    let mut service = env.service();
    let mut c = env.connect();
    let d = c.call("app.diagnostics", json!({})).unwrap();
    assert_eq!(d["schema"], "seyal.app-diagnostics/1");
    assert_eq!(d["core"]["schema"], "seyal.diagnostics/1");
    assert!(d["client"]["version"].is_string());
    assert!(d["client"]["windows"].as_array().unwrap().is_empty());
    assert!(
        d["client"]["gpu_note"]
            .as_str()
            .unwrap()
            .contains("no window")
    );
    assert_eq!(d["crashes"][0]["message"], "boom");
    // A window reports the adapter it renders with; unknown fields are dropped.
    let window_socket = env.window_endpoint();
    c.call(
        "window.report",
        json!({"id": "w1", "socket": window_socket, "focused": true,
               "gpu": {"name": "Test Adapter", "backend": "Vulkan", "hardware": true, "serial": "x"},
               "theme": {"background": "#fafbfc", "source": "file", "unresolved": true, "path": "/x"}}),
    )
    .unwrap();
    let d = c.call("app.diagnostics", json!({})).unwrap();
    let gpu = &d["client"]["windows"][0]["gpu"];
    assert_eq!(gpu["name"], "Test Adapter");
    assert_eq!(gpu["hardware"], true);
    assert!(gpu.get("serial").is_none(), "{gpu}");
    assert_eq!(
        d["client"]["windows"][0]["theme"],
        json!({"background": "#fafbfc", "source": "file", "unresolved": true})
    );
    assert_eq!(
        c.call("window.list", json!({})).unwrap()[0]["gpu"]["backend"],
        "Vulkan"
    );
    drop(c);
    let _ = env.command(&["--stop-all"]).status();
    let _ = service.wait();
}
