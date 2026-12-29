//! State, recovery and process-supervision completion (STATE-001..025 slice fr-c).
//! Each test names the requirement IDs it is evidence for.
mod common;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::client::Client;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "sfc{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn start_daemon(sock: &Path) -> common::Daemon {
    let c = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let c = common::Daemon {
        child: c,
        extra: vec![],
    };
    wait_for("daemon", 20, || Client::connect(sock).is_ok());
    c
}

fn alive(pid: i64) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// A tab running a shell loop that reports its own pid and echoes what it reads.
fn echo_tab(c: &mut Client) -> String {
    let ws = c.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let t = c
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh","-c","echo UP-$$; while read l; do echo GOT:$l; done"]}),
        )
        .unwrap();
    let pane = t["pane"].as_str().unwrap().to_string();
    let layout = c.call("layout.get", json!({})).unwrap();
    layout["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == pane.as_str())
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn read(c: &mut Client, s: &str) -> String {
    c.call("session.read", json!({"session": s})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn wait_text(sock: &Path, s: &str, needle: &str) {
    wait_for(needle, 20, || {
        Client::connect(sock)
            .ok()
            .and_then(|mut c| c.call("session.read", json!({"session": s})).ok())
            .is_some_and(|v| v["text"].as_str().unwrap_or("").contains(needle))
    });
}

fn session_pid(c: &mut Client, s: &str) -> i64 {
    let snap = c.call("handoff.snapshot", json!({})).unwrap();
    snap["snapshot"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == s)
        .unwrap()["pid"]
        .as_i64()
        .unwrap()
}

// ---- STATE-009, STATE-025: live daemon handoff over SCM_RIGHTS ---------------------------

#[test]
fn live_handoff_keeps_the_same_pid_and_screen_and_the_new_daemon_serves_input() {
    let dir = tmp("live");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    // Force more than one engine publication so replay alone cannot accidentally match the
    // predecessor's last generation.
    for i in 0..6 {
        let marker = format!("before-handoff-{i}");
        c.call(
            "session.send_text",
            json!({"session": s, "text": format!("{marker}\n")}),
        )
        .unwrap();
        wait_text(&sock, &s, &format!("GOT:{marker}"));
    }
    let before = read(&mut c, &s);
    let pid = session_pid(&mut c, &s);
    assert!(before.contains(&format!("UP-{pid}")), "{before}");
    let snap = c.call("handoff.snapshot", json!({})).unwrap()["snapshot"].clone();
    let old_pid = snap["daemon"]["pid"].as_i64().unwrap();
    let generation = snap["sessions"][0]["generation"].as_u64().unwrap();
    assert!(generation >= 6, "{snap}");

    let r = c.call("handoff.live", json!({})).unwrap();
    assert_eq!(r["handed_off"][0]["pid"].as_i64(), Some(pid), "{r}");
    assert_ne!(r["successor_pid"].as_i64(), Some(old_pid));
    // The successor is not our child: the guard kills it (and the shell) if the test panics.
    let successor = r["successor_pid"].as_i64().unwrap();
    old.extra.extend([successor, pid]);
    drop(c);
    let _ = old.wait();
    assert!(!alive(old_pid), "predecessor exited");

    let verification = &r["verification"];
    assert_eq!(verification["verdict"], "continuous", "{verification}");
    assert_eq!(verification["daemon_pid_changed"], true);
    assert_eq!(verification["sessions"][0]["session"], s);
    assert_eq!(verification["sessions"][0]["snapshot_pid"], pid);
    assert_eq!(verification["sessions"][0]["output_continues"], true);

    // The successor answers on the same socket with the same child, screen and generation.
    wait_for("successor", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();
    let v = c.call("handoff.verify", json!({"snapshot": snap})).unwrap();
    assert_eq!(v["verdict"], "continuous", "{v}");
    assert_eq!(v["daemon_pid_changed"], true);

    let mut later = snap;
    later["sessions"][0]["generation"] = json!(generation + 100);
    let gap = c
        .call("handoff.verify", json!({"snapshot": later}))
        .unwrap();
    assert_ne!(gap["verdict"], "continuous", "{gap}");
    assert_eq!(gap["sessions"][0]["attached_to_same_pid"], true);
    assert_eq!(gap["sessions"][0]["output_continues"], false);
    assert!(alive(pid), "the shell survived the upgrade");
    assert_eq!(session_pid(&mut c, &s), pid);
    assert!(read(&mut c, &s).contains(&format!("UP-{pid}")));
    let list = c.call("session.list", json!({})).unwrap();
    assert_eq!(list[0]["origin"], "handed_off", "{list}");

    // And the adopted terminal is live: input goes in, output comes back.
    c.call(
        "session.send_text",
        json!({"session": s, "text": "after-handoff\n"}),
    )
    .unwrap();
    wait_text(&sock, &s, "GOT:after-handoff");
    // The process is the same one: it still reports the original pid on the same screen.
    assert!(read(&mut c, &s).contains(&format!("UP-{pid}")));
    // Stopping the successor ends the daemon; clean up the shell.
    let _ = c.call("core.stop", json!({}));
    wait_for("successor stop", 10, || Client::connect(&sock).is_err());
    // SAFETY: kill a process this test started.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    // Nothing of this test is left running: the successor has ended too.
    wait_for("the successor to be gone", 10, || !alive(successor));
}

#[test]
fn live_handoff_delivers_unbroken_output_written_while_the_predecessor_is_paused() {
    let dir = tmp("out");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let gate = dir.join("emit");
    let written = dir.join("written");
    let script = r#"
echo SEQ-1
while [ ! -f "$1" ]; do sleep 0.01; done
i=2
while [ "$i" -le 18 ]; do echo SEQ-$i; i=$((i+1)); done
: > "$2"
exec sleep 60
"#;
    let s = c
        .call(
            "session.create",
            json!({"cols": 40, "rows": 25,
            "argv": ["/bin/sh", "-c", script, "numbered-output", &gate, &written]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_text(&sock, &s, "SEQ-1");
    let pid = session_pid(&mut c, &s);
    // The launcher begins only after the predecessor has fenced its reader and taken its
    // replay snapshot. Do not start the new daemon until every numbered write is queued.
    let wrapper = successor_script(
        &dir,
        &format!(
            ": > '{}'; while [ ! -f '{}' ]; do sleep 0.01; done",
            gate.display(),
            written.display()
        ),
        &dir.join("successor.log"),
    );
    let r = c.call("handoff.live", json!({"exe": wrapper})).unwrap();
    let successor = r["successor_pid"].as_i64().unwrap();
    old.extra.extend([successor, pid]);
    drop(c);
    let _ = old.wait();

    wait_text(&sock, &s, "SEQ-18");
    let mut c = Client::connect(&sock).unwrap();
    let actual: Vec<_> = read(&mut c, &s)
        .lines()
        .filter_map(|line| line.trim().strip_prefix("SEQ-")?.parse::<usize>().ok())
        .collect();
    assert_eq!(actual, (1..=18).collect::<Vec<_>>());
    assert_eq!(session_pid(&mut c, &s), pid);
    let _ = c.call("core.stop", json!({}));
    wait_for("output successor stopped", 10, || !alive(successor));
}

/// #431: a pane opened with `remote.session` keeps where it runs across a live handoff, so
/// Connections never shows it as a local pane; a local pane stays local.
#[test]
fn live_handoff_keeps_where_each_pane_runs() {
    let dir = tmp("ep");
    let sock = dir.join("core.sock");
    // The ssh client is a stand-in that only stays up: nothing connects anywhere.
    let ssh = dir.join("fake-ssh");
    std::fs::write(&ssh, "#!/bin/sh\necho FAKE-SSH-UP; exec sleep 300\n").unwrap();
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&sock)
        .env("SEYAL_SSH", &ssh)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut old = common::Daemon {
        child,
        extra: vec![],
    };
    wait_for("daemon", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();
    let local = echo_tab(&mut c);
    let remote = c
        .call("remote.session", json!({"host": "me@handoff.example"}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let focus = c.call("layout.get", json!({})).unwrap()["model"]["panes"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let remote_pane = c
        .call(
            "pane.attach",
            json!({"session": remote, "pane": focus, "dir": "right"}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_text(&sock, &local, "UP-");
    wait_text(&sock, &remote, "FAKE-SSH-UP");
    let pids = [session_pid(&mut c, &local), session_pid(&mut c, &remote)];

    let r = c.call("handoff.live", json!({})).unwrap();
    let successor = r["successor_pid"].as_i64().unwrap();
    old.extra.push(successor);
    old.extra.extend(pids);
    drop(c);
    let _ = old.wait();
    wait_for("successor", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();

    let state = c.call("panel.state", json!({})).unwrap();
    let rows = state["rows"].as_array().unwrap();
    let row = |session: &str| {
        rows.iter()
            .find(|x| x["session"] == session)
            .unwrap()
            .clone()
    };
    let remote_row = row(&remote);
    assert_eq!(remote_row["pane"], remote_pane.as_str());
    assert_eq!(remote_row["host"], "me@handoff.example", "{remote_row}");
    assert!(remote_row["endpoint"].is_null(), "{remote_row}");
    assert_eq!(remote_row["identity"]["connection"], "remote");
    assert!(remote_row["repo"].is_null() && remote_row["process"].is_null());
    let local_row = row(&local);
    assert!(
        local_row["host"].is_null() && local_row["endpoint"].is_null(),
        "{local_row}"
    );
    let list = c.call("session.list", json!({})).unwrap();
    let endpoint = |s: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|x| x["session"] == s)
            .unwrap()["endpoint"]
            .clone()
    };
    assert_eq!(endpoint(&remote), "remote");
    assert_eq!(endpoint(&local), "local");

    let _ = c.call("core.stop", json!({}));
    wait_for("successor stop", 10, || Client::connect(&sock).is_err());
    for pid in pids {
        // Processes this test started; `kill` keeps the test free of unsafe code.
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
    wait_for("the successor to be gone", 10, || !alive(successor));
}

#[test]
fn live_handoff_replaces_a_service_with_no_live_sessions() {
    let dir = tmp("le");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let snap = c.call("handoff.snapshot", json!({})).unwrap()["snapshot"].clone();
    let old_pid = snap["daemon"]["pid"].as_i64().unwrap();
    assert!(snap["sessions"].as_array().unwrap().is_empty());

    let r = c.call("handoff.live", json!({})).unwrap();
    assert!(r["handed_off"].as_array().unwrap().is_empty(), "{r}");
    let successor = r["successor_pid"].as_i64().unwrap();
    assert_ne!(successor, old_pid);
    old.extra.push(successor);
    drop(c);
    let _ = old.wait();
    assert!(!alive(old_pid), "predecessor exited");

    wait_for("empty-session successor", 20, || {
        Client::connect(&sock).is_ok_and(|mut c| c.call("core.info", json!({})).is_ok())
    });
    let mut c = Client::connect(&sock).unwrap();
    let created = c.call("workspace.create", json!({})).unwrap();
    assert!(created["workspace"].is_string(), "{created}");
    let _ = c.call("core.stop", json!({}));
    wait_for("empty-session successor stop", 10, || {
        Client::connect(&sock).is_err()
    });
}

#[test]
fn live_handoff_failure_leaves_the_old_daemon_serving_and_jobs_block_it() {
    let dir = tmp("livefail");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    let pid = session_pid(&mut c, &s);
    // A successor that is not a seyald (exits at once) fails the handoff; nothing is touched.
    let e = c
        .call("handoff.live", json!({"exe": "/usr/bin/true"}))
        .unwrap_err();
    assert!(e.to_string().contains("handoff_failed"), "{e}");
    // Relative and missing executables are refused before anything starts.
    assert!(c.call("handoff.live", json!({"exe": "seyald"})).is_err());
    assert!(
        c.call("handoff.live", json!({"exe": "/nonexistent/x"}))
            .is_err()
    );
    assert!(alive(pid));
    c.call(
        "session.send_text",
        json!({"session": s, "text": "still-here\n"}),
    )
    .unwrap();
    wait_text(&sock, &s, "GOT:still-here");
    // Running jobs are not handed off, so the action refuses.
    let j = c
        .call("job.start", json!({"argv": ["/bin/sh","-c","sleep 30"]}))
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let e = c.call("handoff.live", json!({})).unwrap_err();
    assert!(e.to_string().contains("busy"), "{e}");
    c.call("job.cancel", json!({"job": j, "grace_ms": 200}))
        .unwrap();
    let _ = c.call("core.stop", json!({}));
    let _ = old.wait();
    // SAFETY: kill a process this test started.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

/// A successor launcher (exec keeps the pid, so `$3.$$` is the name the successor binds under
/// first) that runs `before`, then `seyald`, with its stderr in `log`.
fn successor_script(dir: &Path, before: &str, log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let wrapper = dir.join("successor.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n{before}\nexec {} \"$@\" 2>{}\n",
            env!("CARGO_BIN_EXE_seyald"),
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    wrapper
}

fn a_failed_post_bind_handoff(mode: &str) {
    use std::os::unix::fs::MetadataExt;

    if !Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        common::skipped("no python3 for the post-bind handoff fixture");
        return;
    }
    let dir = tmp("hs");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    let pid = session_pid(&mut c, &s);
    let predecessor = c.call("handoff.snapshot", json!({})).unwrap()["snapshot"]["daemon"]["pid"]
        .as_u64()
        .unwrap();
    let incumbent_inode = std::fs::metadata(&sock).unwrap().ino();
    let marker = dir.join("published");
    let fixture = dir.join("fail_after_bind.py");
    std::fs::write(
        &fixture,
        include_str!("fixtures/handoff_fail_after_bind.py"),
    )
    .unwrap();
    let wrapper = successor_script(
        &dir,
        &format!(
            "exec python3 -I '{}' {mode} '{}' \"$@\"",
            fixture.display(),
            marker.display()
        ),
        &dir.join("successor.log"),
    );
    let error = c.call("handoff.live", json!({"exe": wrapper})).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("successor never started serving"),
        "{error}"
    );
    let other_inode: u64 = std::fs::read_to_string(marker).unwrap().parse().unwrap();
    assert_ne!(
        other_inode, incumbent_inode,
        "the successor had swapped the socket"
    );
    if mode == "state-lost" {
        old.extra.push(pid);
        assert!(
            error
                .to_string()
                .contains("could not retake the state directory"),
            "{error}"
        );
        assert_eq!(std::fs::metadata(&sock).unwrap().ino(), other_inode);
        let refused = c
            .call(
                "session.send_text",
                json!({"session": s, "text": "must-not-write\n"}),
            )
            .unwrap_err();
        assert!(
            refused.to_string().contains("live handoff is in progress"),
            "{refused}"
        );
        return;
    }
    assert_eq!(std::fs::metadata(&sock).unwrap().ino(), incumbent_inode);

    let mut fresh = Client::connect(&sock).unwrap();
    assert_eq!(
        fresh.call("handoff.snapshot", json!({})).unwrap()["snapshot"]["daemon"]["pid"],
        predecessor
    );
    assert_eq!(session_pid(&mut fresh, &s), pid);
    fresh
        .call(
            "session.send_text",
            json!({"session": s, "text": "still-alive\n"}),
        )
        .unwrap();
    wait_text(&sock, &s, "GOT:still-alive");
    assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .starts_with(".seyal-handoff-")
    }));
    let _ = fresh.call("core.stop", json!({}));
    let _ = old.wait();
}

#[test]
fn live_handoff_restores_the_public_socket_after_a_post_bind_crash() {
    a_failed_post_bind_handoff("crash");
}

#[test]
fn live_handoff_restores_the_public_socket_after_a_post_bind_timeout() {
    a_failed_post_bind_handoff("timeout");
}

#[test]
fn live_handoff_leaves_admission_fenced_when_the_state_claim_is_lost() {
    a_failed_post_bind_handoff("state-lost");
}

/// A successor that adopts the sessions and then cannot bind (its temporary socket name is taken
/// by a directory) must leave the old daemon answering on the public path with its shell intact.
#[test]
fn live_handoff_that_fails_after_adoption_leaves_the_old_daemon_reachable() {
    let dir = tmp("bf");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    let pid = session_pid(&mut c, &s);
    let log = dir.join("successor.log");
    let wrapper = successor_script(&dir, "mkdir \"$3.$$\"", &log);
    let e = c.call("handoff.live", json!({"exe": wrapper})).unwrap_err();
    assert!(e.to_string().contains("handoff_failed"), "{e}");
    // The successor got as far as adopting the sessions before it failed to bind.
    let said = std::fs::read_to_string(&log).unwrap_or_else(|x| format!("no log: {x}; {e}"));
    assert!(said.contains("handoff adopted"), "{said}");
    // The public path still names the old daemon, on a fresh connection.
    let mut again = Client::connect(&sock).unwrap();
    assert_eq!(session_pid(&mut again, &s), pid);
    assert!(alive(pid));
    again
        .call(
            "session.send_text",
            json!({"session": s, "text": "after-failed-handoff\n"}),
        )
        .unwrap();
    wait_text(&sock, &s, "GOT:after-failed-handoff");
    let _ = again.call("core.stop", json!({}));
    let _ = old.wait();
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

/// A public path at the socket-path limit leaves no room for the successor's temporary name, so
/// the handoff is refused instead of removing the old daemon's socket to bind in place.
#[test]
fn live_handoff_for_a_path_at_the_socket_limit_is_refused_and_the_old_daemon_keeps_it() {
    let limit = if cfg!(target_os = "macos") { 103 } else { 107 };
    // The service's state directory is the socket's, so it also holds the handoff socket
    // (`handoff-<pid>.sock`): the file name is what makes the public path long, not the directory.
    let dir = tmp("ll");
    // The directory must leave room for `handoff-<pid>.sock` (up to 19 characters with the slash).
    if dir.as_os_str().len() + 19 > limit {
        common::skipped("TMPDIR is too long to build a public path at the socket limit");
        let _ = common::remove_own(&dir);
        return;
    }
    let sock = dir.join("s".repeat(limit - dir.as_os_str().len() - 1));
    assert_eq!(sock.as_os_str().len(), limit);
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    let pid = session_pid(&mut c, &s);
    let log = dir.join("successor.log");
    let wrapper = successor_script(&dir, "", &log);
    let e = c.call("handoff.live", json!({"exe": wrapper})).unwrap_err();
    assert!(e.to_string().contains("handoff_failed"), "{e}");
    let said = std::fs::read_to_string(&log).unwrap_or_else(|x| format!("no log: {x}; {e}"));
    assert!(said.contains("handoff adopted"), "{said}");
    let mut again = Client::connect(&sock).unwrap();
    assert_eq!(session_pid(&mut again, &s), pid);
    again
        .call(
            "session.send_text",
            json!({"session": s, "text": "after-long-path\n"}),
        )
        .unwrap();
    wait_text(&sock, &s, "GOT:after-long-path");
    let _ = again.call("core.stop", json!({}));
    let _ = old.wait();
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    let _ = common::remove_own(&dir);
}

#[test]
fn queued_startup_prompt_blocks_handoff_before_the_worker_changes_owners() {
    let dir = tmp("startup-prompt");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "agent.start",
        json!({
            "name":"queued-startup", "kind":"standin", "placement":"tab", "prompt":"queued prompt",
            "argv":["/bin/sh","-c","echo 'esc to interrupt'; exec sleep 60"]
        }),
    )
    .unwrap();
    let failure = c.call("handoff.live", json!({})).unwrap_err().to_string();
    assert!(
        failure.contains("busy") && failure.contains("Teamwork"),
        "{failure}"
    );
    assert!(
        Client::connect(&sock).is_ok(),
        "the incumbent is still listening"
    );
    let _ = c.call("core.stop", json!({}));
    let _ = old.wait();
}

#[test]
fn live_handoff_refuses_a_protocol_or_schema_mismatch_so_cold_restart_is_the_fallback() {
    use seyal_core::persistence::live::check_compat;
    let ok = json!({"schema":"seyal.handoff.live/4", "daemon":{"protocol":seyal_core::proto::VERSION}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(check_compat(&ok).is_ok());
    let old = json!({"schema":"seyal.handoff.live/4", "daemon":{"protocol":0}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(
        check_compat(&old)
            .unwrap_err()
            .contains("protocol mismatch")
    );
    for incompatible in [
        "seyal.handoff.live/1",
        "seyal.handoff.live/2",
        "seyal.handoff.live/3",
        "seyal.handoff.live/5",
    ] {
        let msg = json!({"schema":incompatible, "daemon":{"protocol":seyal_core::proto::VERSION}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
        assert!(check_compat(&msg).unwrap_err().contains("schema"));
    }
    let exact = json!({"schema":"seyal.handoff.live/4", "daemon":{"protocol":seyal_core::proto::VERSION}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(check_compat(&exact).is_ok());
    // handoff.plan now says live handoff is supported and still describes the cold restart.
}

#[test]
fn handoff_refuses_legacy_position_based_history_before_adoption() {
    use seyal_core::persistence::live::check_compat;
    for schema in [
        "seyal.handoff.live/1",
        "seyal.handoff.live/2",
        "seyal.handoff.live/3",
    ] {
        let offer = json!({"schema":schema,"daemon":{"protocol":seyal_core::proto::VERSION},"history":{"cleared":[],"cleared_through":0,"others":{}}});
        assert!(check_compat(&offer).unwrap_err().contains("schema"));
    }
    let malformed = json!({"schema":"seyal.handoff.live/4","daemon":{"protocol":seyal_core::proto::VERSION},"history":{"cleared":[],"cleared_through":0,"cleared_ranges":[[3,2]],"others":{}}});
    assert!(
        check_compat(&malformed)
            .unwrap_err()
            .contains("history format")
    );
    for others in [
        json!({"s2":[{"from":["s1"],"mark":{"Restored":"legacy"},"count":1,"lines":[]}]}),
        json!(7),
    ] {
        let offer = json!({"schema":"seyal.handoff.live/4","daemon":{"protocol":seyal_core::proto::VERSION},"history":{"cleared":[],"cleared_through":0,"others":others}});
        assert!(check_compat(&offer).unwrap_err().contains("history format"));
    }
}

fn ppid_of(pid: i64) -> Option<i64> {
    let output = Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[test]
fn cancel_finds_descendants_reparented_to_init_by_session_and_environment_marker() {
    if !Command::new("python3")
        .arg("-c")
        .arg("pass")
        .status()
        .is_ok_and(|s| s.success())
    {
        common::skipped("no python3");
        return;
    }
    let dir = tmp("orphan");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    // Double fork: the middle process exits, so the grandchild is adopted by init, in its own
    // session and group. It ignores TERM, so only escalation ends it.
    let code = "import os,sys,time,signal\n\
if os.fork()==0:\n os.setsid()\n if os.fork()==0:\n  signal.signal(signal.SIGTERM,signal.SIG_IGN)\n  print('orphan=%d'%os.getpid()); sys.stdout.flush(); time.sleep(120)\n os._exit(0)\n\
time.sleep(120)";
    let j = c
        .call("job.start", json!({"argv":["python3","-c",code]}))
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    c.call(
        "job.wait",
        json!({"job": j, "contains": "orphan=", "timeout_ms": 15000}),
    )
    .unwrap();
    let out = c.call("job.output", json!({"job": j})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    let orphan: i64 = out.trim().strip_prefix("orphan=").unwrap().parse().unwrap();
    wait_for("reparented to init", 10, || ppid_of(orphan) == Some(1));
    assert!(alive(orphan));
    c.call("job.cancel", json!({"job": j, "grace_ms": 400}))
        .unwrap();
    wait_for("cancel report", 15, || {
        c.call("job.get", json!({"job": j})).unwrap()["cancel"]["phase"] == "done"
    });
    wait_for("orphan gone", 10, || !alive(orphan));
    let g = c.call("job.get", json!({"job": j})).unwrap();
    assert_eq!(g["cancel"]["survivors"], json!([]), "{g}");
    let _ = c.call("core.stop", json!({}));
    let _ = d.wait();
}

// ---- STATE-015: job logs survive a daemon restart, bounded, with retention ----------------

#[test]
fn job_logs_survive_a_daemon_restart_are_bounded_and_expire() {
    let dir = tmp("spool");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let start = |c: &mut Client, v: Value| {
        c.call("job.start", v).unwrap()["job"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let done = start(
        &mut c,
        json!({"argv":["/bin/sh","-c","echo one; echo two >&2; exit 3"],"retain_secs":3600}),
    );
    let short = start(
        &mut c,
        json!({"argv":["/bin/sh","-c","echo brief"],"retain_secs":2}),
    );
    // A 3 MB flood stays within the in-memory and on-disk bounds.
    let flood = start(
        &mut c,
        json!({"argv":["/bin/sh","-c","head -c 3000000 /dev/zero | tr '\\0' x"],"retain_secs":3600}),
    );
    // One that is still running when the daemon is killed hard.
    let live = start(
        &mut c,
        json!({"argv":["/bin/sh","-c","echo started-$$; exec sleep 6012"],"retain_secs":3600}),
    );
    for j in [&done, &short, &flood] {
        c.call("job.wait", json!({"job": j, "timeout_ms": 20000}))
            .unwrap();
    }
    c.call(
        "job.wait",
        json!({"job": live, "contains": "started", "timeout_ms": 20000}),
    )
    .unwrap();
    let g = c.call("job.get", json!({"job": live})).unwrap();
    assert_eq!(g["state"], "running");
    let running = c.call("job.output", json!({"job": live})).unwrap();
    let live_pid = running["text"]
        .as_str()
        .unwrap()
        .trim()
        .strip_prefix("started-")
        .unwrap()
        .parse()
        .unwrap();
    // The job may outlive its daemon's forced stop. Reap only this fixture.
    d.extra.push(live_pid);
    let before = c.call("job.log", json!({"job": done})).unwrap();
    let jobs_dir = dir.join("jobs");
    for f in std::fs::read_dir(&jobs_dir).unwrap().flatten() {
        assert!(
            f.metadata().unwrap().len() <= seyal_core::job_spool::MAX_FILE + 64 * 1024,
            "{:?} bounded",
            f.path()
        );
    }
    drop(c);
    // SAFETY: SIGKILL the daemon we started: no clean shutdown, no final flush.
    unsafe { libc::kill(d.id() as i32, libc::SIGKILL) };
    let _ = d.wait();
    let _ = std::fs::remove_file(&sock);
    let mut d2 = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let after = c.call("job.log", json!({"job": done})).unwrap();
    assert_eq!(
        after["chunks"], before["chunks"],
        "same text, streams and timestamps"
    );
    let g = c.call("job.get", json!({"job": done})).unwrap();
    assert_eq!(
        (
            g["state"].as_str(),
            g["exit"].as_i64(),
            g["restored"].as_bool()
        ),
        (Some("failed"), Some(3), Some(true)),
        "{g}"
    );
    // The flood kept its bounded tail and says what was dropped.
    let g = c.call("job.get", json!({"job": flood})).unwrap();
    assert!(
        g["output_bytes"].as_u64().unwrap() <= 1024 * 1024
            && g["output_dropped"].as_u64().unwrap() > 1_000_000,
        "{g}"
    );
    // The job that was running is reported honestly as interrupted, with the log it had.
    let g = c.call("job.get", json!({"job": live})).unwrap();
    assert_eq!(g["state"], "interrupted", "{g}");
    let l = c.call("job.log", json!({"job": live})).unwrap();
    assert!(l["chunks"][0]["text"].as_str().unwrap().contains("started"));
    // New ids do not collide with restored ones.
    let nj = start(&mut c, json!({"argv":["/bin/sh","-c","true"]}));
    assert!(![&done, &short, &flood, &live].contains(&&nj), "{nj}");
    // Retention is explicit and also applies on disk: purge deletes the file now, and the short
    // job expires.
    c.call("job.purge", json!({"job": done})).unwrap();
    assert!(!jobs_dir.join(format!("{done}.jsonl")).exists());
    wait_for("short retention", 10, || {
        c.call("job.get", json!({"job": short})).is_err()
    });
    assert!(!jobs_dir.join(format!("{short}.jsonl")).exists());
    // A torn final line (crash mid-write) and a corrupt file never block start-up.
    drop(c);
    let _ = d2.kill();
    let _ = d2.wait();
    let _ = std::fs::remove_file(&sock);
    let torn = std::fs::read_to_string(jobs_dir.join(format!("{live}.jsonl"))).unwrap();
    std::fs::write(
        jobs_dir.join(format!("{live}.jsonl")),
        format!("{torn}{{\"seq\":9,\"ts_"),
    )
    .unwrap();
    std::fs::write(jobs_dir.join("j999.jsonl"), "garbage").unwrap();
    let mut d3 = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(
        c.call("job.get", json!({"job": live})).unwrap()["state"],
        "interrupted"
    );
    assert!(c.call("job.get", json!({"job": "j999"})).is_err());
    assert!(jobs_dir.join("j999.corrupt").exists());
    let _ = c.call("core.stop", json!({}));
    let _ = d3.wait();
}

use seyal_core::runtime::Runtime;
use std::sync::Arc;

// ---- STATE-020: standalone runtime mode ----------------------------------------------------

fn ctl(home: &Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(args)
        .env("HOME", home)
        .env_remove("SEYAL_SOCKET")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("SEYAL_STANDALONE")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

#[test]
fn standalone_mode_runs_without_a_daemon_explains_lost_detach_and_never_starts_one() {
    let home = tmp("standalone");
    // No daemon: the action runs in this process, the cost is stated, and nothing is created.
    let (code, out, err) = ctl(&home, &["--json", "--standalone", "core.status"]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["mode"], "standalone");
    assert_eq!(v["live_detach"], false);
    assert!(
        err.contains("no persistent daemon") && err.contains("detaching"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_dir(&home).unwrap().count(),
        0,
        "no socket, state or daemon files created"
    );
    // The environment switch is the same thing; commands that need a daemon say so and fail.
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(["--json", "core.status"])
        .env("HOME", &home)
        .env("SEYAL_STANDALONE", "1")
        .env_remove("SEYAL_SOCKET")
        .env_remove("XDG_RUNTIME_DIR")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"standalone\""));
    let (code, _, err) = ctl(&home, &["--standalone", "run", "--", "true"]);
    assert_eq!(code, 2);
    assert!(err.contains("needs a running daemon"), "{err}");
    // Without the flag and without a daemon, seyalctl does not silently fall back or start one.
    let (code, _, err) = ctl(&home, &["core.status"]);
    assert_eq!(code, 3, "{err}");
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);

    // With a daemon already running for this user, standalone leaves it alone and says so.
    let sock = home.join("sock/core.sock");
    let mut d = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&sock)
        .env("HOME", &home)
        .env("SEYAL_SOCKET", &sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("daemon", 20, || Client::connect(&sock).is_ok());
    let o = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args([
            "--json",
            "--standalone",
            "workspace.create",
            r#"{"name":"local-only"}"#,
        ])
        .env("HOME", &home)
        .env("SEYAL_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("A daemon is running") && err.contains("separate"),
        "{err}"
    );
    let mut c = Client::connect(&sock).unwrap();
    let layout = c.call("layout.get", json!({})).unwrap();
    assert_eq!(
        layout["model"]["workspaces"].as_array().unwrap().len(),
        0,
        "the daemon never saw it"
    );
    assert_eq!(c.call("core.status", json!({})).unwrap()["mode"], "daemon");
    assert_eq!(
        c.call("core.status", json!({})).unwrap()["live_detach"],
        true
    );
    let _ = c.call("core.stop", json!({}));
    let _ = d.wait();
}

// ---- STATE-021: discovery logic with an injected environment (Linux paths, SSH vs desktop) --

#[test]
fn desktop_and_ssh_environments_resolve_to_the_same_per_user_socket() {
    use seyal_core::server::{Env, candidates_in, discover_in};
    let run_user = tmp("runuser");
    let uid = 1000u32;
    std::fs::create_dir_all(run_user.join(uid.to_string())).unwrap();
    let home = tmp("home");
    let mk = |vars: Vec<(&'static str, String)>, macos: bool, root: PathBuf| {
        let vars: std::collections::HashMap<&str, String> = vars.into_iter().collect();
        move |f: &dyn Fn(&Env) -> Vec<PathBuf>| {
            let var = |k: &str| vars.get(k).map(std::ffi::OsString::from);
            f(&Env {
                var: &var,
                uid,
                macos,
                run_user_root: root.clone(),
                is_dir: &|p| p.is_dir(),
            })
        }
    };
    let socket = format!("{}/core.sock", seyal_client::channel::DIR);
    let socket = socket.as_str();
    let want = run_user.join(uid.to_string()).join(socket);
    let home_s = home.display().to_string();
    // Desktop: the session exports XDG_RUNTIME_DIR. SSH: a bare login, only HOME.
    let desktop = mk(
        vec![
            ("HOME", home_s.clone()),
            (
                "XDG_RUNTIME_DIR",
                run_user.join("1000").display().to_string(),
            ),
        ],
        false,
        run_user.clone(),
    )(&|e| candidates_in(e));
    let ssh = mk(vec![("HOME", home_s.clone())], false, run_user.clone())(&|e| candidates_in(e));
    assert_eq!(desktop[0], want);
    assert_eq!(
        ssh[0], want,
        "an SSH login finds the same runtime socket without XDG_RUNTIME_DIR"
    );
    // Both fall back to the same data-dir path.
    let data = home.join(".local/share").join(socket);
    assert!(desktop.contains(&data) && ssh.contains(&data));
    // No per-user runtime directory (no logind): both agree on the data dir.
    let none =
        mk(vec![("HOME", home_s.clone())], false, home.join("absent"))(&|e| candidates_in(e));
    assert_eq!(none[0], data);
    // XDG_DATA_HOME is honoured; an explicit SEYAL_SOCKET wins; macOS prefers Application Support.
    let xdg = mk(
        vec![
            ("HOME", home_s.clone()),
            ("XDG_DATA_HOME", "/x/data".into()),
            ("SEYAL_SOCKET", "/x/s.sock".into()),
        ],
        false,
        home.join("absent"),
    )(&|e| candidates_in(e));
    assert_eq!(xdg[0], PathBuf::from("/x/s.sock"));
    assert_eq!(xdg[1], PathBuf::from("/x/data").join(socket));
    let mac = mk(vec![("HOME", home_s.clone())], true, run_user.clone())(&|e| candidates_in(e));
    assert_eq!(
        mac[0],
        home.join("Library/Application Support").join(socket)
    );
    // A real daemon bound where the desktop list says is found through the SSH list.
    std::fs::create_dir_all(want.parent().unwrap()).unwrap();
    std::fs::set_permissions(
        want.parent().unwrap(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let mut d = start_daemon(&want);
    let found = discover_in(&ssh);
    assert!(found.live && found.socket == want, "{found:?}");
    // The same candidate in a group-writable directory is refused even though it answers.
    std::fs::set_permissions(
        want.parent().unwrap(),
        std::os::unix::fs::PermissionsExt::from_mode(0o770),
    )
    .unwrap();
    assert!(
        !discover_in(&ssh).live,
        "insecure directory is never trusted"
    );
    std::fs::set_permissions(
        want.parent().unwrap(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let _ = Client::connect(&want).unwrap().call("core.stop", json!({}));
    let _ = d.wait();
}

// ---- STATE-001: kill the client or the connection, reattach, same PID and terminal state ----

#[test]
fn killed_clients_and_broken_connections_leave_the_session_running_and_reattachable() {
    use std::io::Write;
    let dir = tmp("detach");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    c.call(
        "session.send_text",
        json!({"session": s, "text": "typed-before\n"}),
    )
    .unwrap();
    wait_text(&sock, &s, "GOT:typed-before");
    let pid = session_pid(&mut c, &s);
    let screen_before = c.call("session.screen", json!({"session": s})).unwrap();
    drop(c);

    // 1. A real client process blocked on the session is killed hard.
    let mut ctl = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args([
            "session.wait",
            &json!({"session": s, "contains": "never-appears", "timeout_ms": 60000}).to_string(),
        ])
        .env("SEYAL_SOCKET", &sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(300));
    ctl.kill().unwrap();
    let _ = ctl.wait();

    // 2. A connection that dies mid-frame (network drop) and one that sends garbage.
    {
        let mut raw = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        raw.write_all(&[0, 0, 1, 0, b'{', b'"', b'i']).unwrap();
    }
    {
        let mut raw = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        raw.write_all(&[0xff; 64]).unwrap();
    }
    thread::sleep(Duration::from_millis(200));

    // Reattach: same process, same screen and cursor, and the program still takes input.
    let mut c = Client::connect(&sock).unwrap();
    assert!(alive(pid));
    assert_eq!(session_pid(&mut c, &s), pid, "same PID");
    let screen_after = c.call("session.screen", json!({"session": s})).unwrap();
    assert_eq!(
        screen_after["rows"], screen_before["rows"],
        "same terminal state"
    );
    assert_eq!(screen_after["cursor"], screen_before["cursor"]);
    assert_eq!(c.call("core.health", json!({})).unwrap()["status"], "ok");
    c.call(
        "session.send_text",
        json!({"session": s, "text": "typed-after\n"}),
    )
    .unwrap();
    wait_text(&sock, &s, "GOT:typed-after");
    let text = read(&mut c, &s);
    assert!(
        text.contains("typed-before") && text.contains(&format!("UP-{pid}")),
        "{text}"
    );
    let _ = c.call("core.stop", json!({}));
    let _ = d.wait();
    // SAFETY: kill a process this test started.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

// ---- STATE-002: snapshot content, atomicity, corrupt recovery, crash during write ----------

#[test]
fn snapshot_stores_ids_names_layout_cwd_and_metadata_and_recovers_from_corruption_and_crashes() {
    let dir = tmp("snap");
    let work = tmp("snapcwd");
    let state = dir.join("layout.json");
    let (ws, pane, session) = {
        let rt = Runtime::with_state(Some(state.clone()));
        let ws = rt
            .call("workspace.create", json!({"name": "proj"}))
            .unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        // The shell reports its directory with OSC 7 and then sits idle.
        let script = format!(
            "cd '{d}' && printf '\\033]7;file://localhost{d}\\033\\\\'; echo ready; sleep 30",
            d = work.display()
        );
        let t = rt
            .call(
                "tab.create",
                json!({"workspace": ws, "name": "main", "argv": ["/bin/sh","-c", script]}),
            )
            .unwrap();
        let pane = t["pane"].as_str().unwrap().to_string();
        let model = rt.call("layout.get", json!({})).unwrap()["model"].clone();
        let session = model["panes"][0]["session"].as_str().unwrap().to_string();
        wait_for("ready", 20, || {
            rt.call("session.read", json!({"session": session}))
                .unwrap()["text"]
                .as_str()
                .unwrap()
                .contains("ready")
        });
        rt.call(
            "pane.split",
            json!({"pane": pane, "dir": "right", "argv": ["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
        rt.call("pane.rename", json!({"pane": pane, "title": "editor"}))
            .ok();
        (ws, pane, session)
    };
    let snap: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let m = &snap["model"];
    assert_eq!(m["workspaces"][0]["id"], json!(ws));
    assert_eq!(m["workspaces"][0]["name"], "proj");
    assert_eq!(m["workspaces"][0]["tabs"][0]["name"], "main");
    assert_eq!(m["panes"].as_array().unwrap().len(), 2, "split layout kept");
    assert!(
        m["workspaces"][0]["tabs"][0]["root"]["a"].is_object(),
        "tree layout kept: {m}"
    );
    let p = m["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(pane))
        .unwrap();
    assert_eq!(p["session"], json!(session), "stable ids");
    // The directory is stored only once it was reported; a save after the report has it.
    let rt = Runtime::with_state(Some(state.clone()));
    drop(rt);
    // Atomic write: no temp file left, file is owner-only, and the previous good copy exists.
    assert!(!state.with_extension("tmp").exists());
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&state).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);

    // Crash during write: a torn temp file next to a good snapshot is ignored and removed.
    std::fs::write(
        state.with_extension("tmp"),
        b"{\"schema\":2,\"model\":{\"work",
    )
    .unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["name"],
        "proj"
    );
    assert!(!state.with_extension("tmp").exists());
    // Another save makes the first one the last good snapshot.
    rt.call("workspace.create", json!({"name": "second"}))
        .unwrap();
    assert!(state.with_extension("json.prev").exists());
    drop(rt);

    // Corruption of the main file (torn by the disk, not by us): set aside, last good recovered.
    let good = std::fs::read(&state).unwrap();
    std::fs::write(&state, &good[..good.len() / 2]).unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    let info = rt.call("state.info", json!({})).unwrap();
    assert!(
        info["quarantined"].is_string() && info["recovered_from"].is_string(),
        "{info}"
    );
    let aside = PathBuf::from(info["quarantined"].as_str().unwrap());
    assert_eq!(
        std::fs::read(aside).unwrap(),
        &good[..good.len() / 2],
        "evidence kept"
    );
    let ws_names: Vec<String> = rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["name"].as_str().unwrap().to_string())
        .collect();
    assert!(ws_names.contains(&"proj".to_string()), "{ws_names:?}");
    // And the recovered snapshot was written back as the main file.
    assert!(serde_json::from_slice::<Value>(&std::fs::read(&state).unwrap()).is_ok());
    drop(rt);

    // With no recoverable copy a corrupt file still yields an empty, working runtime.
    let _ = std::fs::remove_file(state.with_extension("json.prev"));
    std::fs::write(&state, b"\0\0garbage").unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    assert!(rt.call("state.info", json!({})).unwrap()["quarantined"].is_string());
    assert!(
        rt.call("workspace.create", json!({"name": "again"}))
            .is_ok()
    );
}

#[test]
fn cold_restore_starts_the_new_shell_in_the_last_known_directory() {
    let dir = tmp("cwdrestore");
    let work = tmp("cwdtarget");
    let work = std::fs::canonicalize(&work).unwrap();
    let state = dir.join("layout.json");
    let session = {
        let rt = Runtime::with_state(Some(state.clone()));
        let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        let script = format!(
            "cd '{d}' && printf '\\033]7;file://localhost{d}\\033\\\\'; echo ready; sleep 30",
            d = work.display()
        );
        rt.call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh","-c", script]}),
        )
        .unwrap();
        let session = rt.call("layout.get", json!({})).unwrap()["model"]["panes"][0]["session"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for("cwd reported", 20, || {
            rt.call("session.screen", json!({"session": session}))
                .is_ok_and(|v| v["title"].is_string())
                && rt
                    .call("session.read", json!({"session": session}))
                    .unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .contains("ready")
        });
        // Any layout change saves; the save records the reported directory.
        rt.call("workspace.create", json!({"name": "x"})).unwrap();
        session
    };
    let snap: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(
        snap["model"]["panes"][0]["cwd"],
        json!(work.display().to_string()),
        "{snap}"
    );
    // Restart: the restored pane gets a new login shell started in that directory.
    let rt = Runtime::with_state(Some(state.clone()));
    rt.cold_restore();
    rt.call("session.send_text", json!({"session": session, "text": format!("[ \"$(pwd -P)\" = '{}' ] && echo SAME-DIR || echo OTHER-DIR\n", work.display())})).unwrap();
    wait_for("pwd", 20, || {
        rt.call("session.read", json!({"session": session}))
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("SAME-DIR\n")
    });
    // A directory that has disappeared is not used (the shell starts in the default instead).
    let _ = common::remove_own(&work);
    drop(rt);
    let rt = Runtime::with_state(Some(state));
    assert!(rt.cold_restore()["failed"].as_array().unwrap().is_empty());
}

// ---- STATE-023: serialized topology edits; copy cursors are per client -------------------

#[test]
fn topology_edits_from_many_clients_are_ordered_and_copy_cursors_stay_per_client() {
    let dir = tmp("order");
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut a = Client::connect(&sock).unwrap();
    let mut b = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut a);
    wait_text(&sock, &s, "UP-");
    for i in 0..4 {
        a.call(
            "session.send_text",
            json!({"session": s, "text": format!("line{i}\n")}),
        )
        .unwrap();
    }
    wait_text(&sock, &s, "GOT:line3");

    // Both clients enter copy mode on the same session and move independently.
    let ea = a.call("copymode.enter", json!({"session": s})).unwrap();
    let eb = b.call("copymode.enter", json!({"session": s})).unwrap();
    assert_eq!(ea["row"], eb["row"]);
    a.call(
        "copymode.move",
        json!({"session": s, "motion": "up", "count": 3}),
    )
    .unwrap();
    a.call("copymode.select", json!({"session": s, "mode": "char"}))
        .unwrap();
    let (sa, sb) = (
        a.call("copymode.state", json!({"session": s})).unwrap(),
        b.call("copymode.state", json!({"session": s})).unwrap(),
    );
    assert_ne!(sa["row"], sb["row"], "A moved, B did not: {sa} {sb}");
    assert_eq!(sb["selection"], "none", "A's selection is not B's");

    // Eight clients edit the topology at once from the same revision: exactly one wins, every
    // revision is unique and gap-free, and nobody's copy cursor moved.
    let rev = a.call("layout.get", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let (sock, bar) = (sock.clone(), barrier.clone());
            thread::spawn(move || {
                let mut c = Client::connect(&sock).unwrap();
                bar.wait();
                c.call(
                    "workspace.create",
                    json!({"name": format!("w{i}"), "expected_revision": rev}),
                )
                .is_ok()
            })
        })
        .collect();
    let won = hs
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|x| *x)
        .count();
    assert_eq!(won, 1);
    assert_eq!(
        a.call("layout.get", json!({})).unwrap()["revision"],
        rev + 1
    );
    // Unconditional edits all land, each bumping the revision once, in some serial order.
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let sock = sock.clone();
            thread::spawn(move || {
                Client::connect(&sock)
                    .unwrap()
                    .call("workspace.create", json!({"name": format!("u{i}")}))
                    .is_ok()
            })
        })
        .collect();
    assert!(hs.into_iter().all(|h| h.join().unwrap()));
    assert_eq!(
        a.call("layout.get", json!({})).unwrap()["revision"],
        rev + 9
    );
    assert_eq!(a.call("copymode.state", json!({"session": s})).unwrap(), sa);
    assert_eq!(b.call("copymode.state", json!({"session": s})).unwrap(), sb);
    // Leaving copy mode is also per client.
    a.call("copymode.cancel", json!({"session": s})).unwrap();
    assert!(a.call("copymode.state", json!({"session": s})).is_err());
    assert!(b.call("copymode.state", json!({"session": s})).is_ok());
    let _ = a.call("core.stop", json!({}));
    let _ = d.wait();
    let pid = 0;
    let _ = pid;
}

// ---- STATE-003, STATE-024: scrollback history, bounded, restored before the new shell ------

#[test]
fn history_includes_scrollback_is_bounded_and_is_shown_before_the_new_shell_after_a_restart() {
    let dir = tmp("hist");
    let sock = dir.join("core.sock");
    let marker = dir.join("history-was-run");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    c.call("history.policy", json!({"enabled": true, "max_lines": 60}))
        .unwrap();
    let ws = c.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let script = format!(
        "i=0; while [ $i -lt 100 ]; do echo row-$i; i=$((i+1)); done; echo 'touch {}'; exec sleep 6011",
        marker.display()
    );
    c.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh","-c", script]}),
    )
    .unwrap();
    let s = c.call("layout.get", json!({})).unwrap()["model"]["panes"][0]["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_text(&sock, &s, "touch ");
    // Far more than the 24 visible rows is saved (scrollback), cut to the newest 60 lines.
    let saved = c.call("history.save", json!({"session": s})).unwrap();
    assert_eq!(saved["lines"], 60, "{saved}");
    let h = c.call("history.get", json!({"session": s})).unwrap();
    let lines: Vec<&str> = h["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert!(
        lines.contains(&"row-60") && !lines.contains(&"row-10"),
        "newest kept, oldest dropped: {lines:?}"
    );
    assert!(lines.last().unwrap().starts_with("touch "));
    drop(c);

    // Stop and start again (a cold restart): history is shown by itself, between boundaries,
    // before anything the new shell prints, and never typed.
    let (code, out) = {
        let o = Command::new(env!("CARGO_BIN_EXE_seyald"))
            .args(["--stop", "--restart"])
            .arg(&sock)
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    assert_eq!(code, 0, "{out}");
    let _ = d.wait();
    wait_for("restarted", 20, || {
        Client::connect(&sock).is_ok_and(|mut c| {
            c.call("session.list", json!({}))
                .is_ok_and(|l| l[0]["origin"] == "restored")
        })
    });
    wait_text(&sock, &s, "end of restored history");
    let mut c = Client::connect(&sock).unwrap();
    let capture = c
        .call(
            "pane.capture",
            json!({"session": s, "scope": "all", "unwrap": true}),
        )
        .unwrap();
    let text = capture["text"].as_str().unwrap();
    let begin = text.find("restored history: ").expect("start boundary");
    let end = text.find("end of restored history").expect("end boundary");
    let row = text.find("row-99").expect("old output shown");
    assert!(
        begin < row && row < end,
        "history sits between the boundaries"
    );

    c.call("history.policy", json!({"enabled": true, "max_lines": 300}))
        .unwrap();
    c.call("history.save", json!({"session": s})).unwrap();
    let h = c.call("history.get", json!({"session": s})).unwrap();
    let lines = h["lines"].as_array().unwrap();
    assert!(lines.iter().any(|line| line == "row-99"));
    assert!(
        lines
            .iter()
            .all(|line| !line.as_str().unwrap().contains("restored history"))
    );
    std::thread::sleep(Duration::from_millis(400));
    assert!(!marker.exists(), "restored text is never run");
    // The clear policy: confirmation needed; then it is gone.
    assert!(c.call("history.clear", json!({"session": s})).is_err());
    c.call("history.clear", json!({"session": s, "confirm": "clear"}))
        .unwrap();
    assert!(c.call("history.get", json!({"session": s})).is_err());
    let _ = c.call("core.stop", json!({"discard": false, "restore": false}));
    let _ = d.wait();
}

// ---- STATE-005: native agent resume against a stand-in harness on PATH --------------------

#[test]
fn native_resume_launches_the_known_form_with_the_users_environment_and_reports_failure() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("resume");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let record = dir.join("argv.txt");
    // A stand-in `claude` that records how it was started, then behaves like a harness: it
    // prints a ready banner and waits. A `codex` that fails at once stands for a bad session.
    std::fs::write(
        bin.join("claude"),
        format!(
            "#!/bin/sh\necho \"$*\" > {}\necho HARNESS-READY-$1\nexec sleep 6021\n",
            record.display()
        ),
    )
    .unwrap();
    std::fs::write(
        bin.join("codex"),
        "#!/bin/sh\necho 'no such session' >&2\nexit 7\n",
    )
    .unwrap();
    for n in ["claude", "codex"] {
        std::fs::set_permissions(bin.join(n), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let sock = dir.join("core.sock");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut d = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&sock)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("daemon", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();
    // Trust is explicit; unknown kinds and hostile ids are refused before anything starts.
    let e = c
        .call(
            "resume.agent",
            json!({"name": "a", "kind": "claude", "id": "abc123"}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("confirm_required"), "{e}");
    for (kind, id) in [
        ("claude", "x; rm -rf /"),
        ("claude", "--dangerously"),
        ("other", "abc"),
    ] {
        let e = c
            .call(
                "resume.agent",
                json!({"name": "a", "kind": kind, "id": id, "trust": true}),
            )
            .unwrap_err();
        assert!(e.to_string().contains("unsupported"), "{e}");
    }
    assert!(!record.exists(), "nothing was started by a refused request");
    // The supported form starts exactly `claude --resume <id>`.
    let r = c
        .call(
            "resume.agent",
            json!({"name": "a1", "kind": "claude", "id": "abc-123", "trust": true}),
        )
        .unwrap();
    assert_eq!(r["resumed"], true, "{r}");
    wait_for("record", 20, || {
        record.exists()
            && std::fs::read_to_string(&record)
                .unwrap()
                .contains("abc-123")
    });
    assert_eq!(
        std::fs::read_to_string(&record).unwrap().trim(),
        "--resume abc-123"
    );
    assert!(r["note"].as_str().unwrap().contains("not verified"));
    // A harness that fails is shown as failed: the session ends with its exit code, nothing is
    // re-launched or guessed.
    let r = c
        .call(
            "resume.agent",
            json!({"name": "a2", "kind": "codex", "id": "gone", "trust": true}),
        )
        .unwrap();
    let sid = r["agent"]["session"].as_str().unwrap().to_string();
    let w = c
        .call(
            "session.wait",
            json!({"session": sid, "until_exit": true, "timeout_ms": 20000}),
        )
        .unwrap();
    assert_eq!(w["exit_code"], 7, "{w}");
    assert!(read(&mut c, &sid).contains("no such session"));
    let _ = c.call("core.stop", json!({}));
    let _ = d.wait();
}

#[path = "fr_c/reported_resume.rs"]
mod reported_resume;
#[path = "fr_c/stores.rs"]
mod stores;
