//! The printed service units keep a stable supervisor during live daemon updates.

mod common;

use std::{
    os::unix::{fs::PermissionsExt, process::CommandExt},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::client::Client;

#[test]
fn a_managed_service_keeps_its_shell_and_releases_the_unit_on_stop() {
    let dir = std::env::temp_dir().join(format!(
        "managed-{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = dir.join("s");
    let binary = env!("CARGO_BIN_EXE_seyald");
    let child = Command::new(binary)
        .arg("--supervise")
        .arg(&socket)
        .stdin(Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut supervisor = common::Daemon {
        child,
        extra: vec![],
    };
    common::wait_ready(&socket);
    let mut client = Client::connect(&socket).unwrap();
    let created = client
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","while read line; do printf 'GOT:%s\\n' \"$line\"; done"]}),
        )
        .unwrap();
    let session = created["session"].as_str().unwrap();
    let snapshot = client.call("handoff.snapshot", json!({})).unwrap();
    let initial = snapshot["snapshot"]["daemon"]["pid"].as_i64().unwrap();
    supervisor.extra.push(initial);
    let pid = |client: &mut Client| {
        let snapshot = client.call("handoff.snapshot", json!({})).unwrap();
        snapshot["snapshot"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["session"] == session)
            .unwrap()["pid"]
            .as_i64()
            .unwrap()
    };
    let shell = pid(&mut client);
    supervisor.extra.push(shell);

    for turn in 1..=2 {
        let reply = client.call("handoff.live", json!({})).unwrap();
        supervisor
            .extra
            .push(reply["successor_pid"].as_i64().unwrap());
        let deadline = Instant::now() + Duration::from_secs(6);
        let output = format!("GOT:managed-{turn}");
        loop {
            assert!(Instant::now() < deadline, "the successor never answered");
            if let Ok(probe) = Client::connect(&socket) {
                client = probe;
                if client
                    .call(
                        "session.send_text",
                        json!({"session":session,"text":format!("managed-{turn}\n")}),
                    )
                    .is_ok()
                {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        loop {
            assert!(Instant::now() < deadline, "the shell never echoed input");
            let read = client
                .call("session.read", json!({"session":session}))
                .unwrap();
            if read["text"]
                .as_str()
                .is_some_and(|text| text.contains(&output))
            {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(pid(&mut client), shell);
        assert!(supervisor.try_wait().unwrap().is_none());
    }

    let previous = *supervisor.extra.last().unwrap();
    client.call("core.stop", json!({"restart":true})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "cold replacement never answered");
        if let Ok(mut probe) = Client::connect(&socket)
            && let Ok(snapshot) = probe.call("handoff.snapshot", json!({}))
            && let Some(pid) = snapshot["snapshot"]["daemon"]["pid"].as_i64()
            && pid != previous
        {
            supervisor.extra.push(pid);
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(supervisor.try_wait().unwrap().is_none());

    let stop = Command::new(binary)
        .args(["--stop", "--wait"])
        .arg(&socket)
        .status()
        .unwrap();
    assert!(stop.success());
    assert!(!socket.exists());
    assert!(supervisor.wait().unwrap().success());
    supervisor.extra.clear();
}
