//! Live daemon handoff evidence for STATE-009 and STATE-025.

use super::{alive, common, echo_tab, read, session_pid, start_daemon, tmp, wait_for, wait_text};
use serde_json::json;
use seyal_core::client::Client;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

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

/// #667 and #720: what a program asked of its terminal, and the theme, are the same after a live
/// handoff, because the program does not ask again. Without this a pane turned black, and a
/// program that owns the mouse got a selection drawn over it by the terminal instead. A line that
/// wrapped is still one line to copy (#720).
#[test]
fn live_handoff_keeps_each_panes_colours_and_mouse_reporting() {
    let dir = tmp("modes");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "settings.set",
        json!({"key": "term.theme", "value": "porcelain"}),
    )
    .unwrap();
    let mut start = |script: &str| {
        let s = c
            .call(
                "session.create",
                json!({"cols": 60, "rows": 10, "argv": ["/bin/sh", "-c", script]}),
            )
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_text(&sock, &s, "READY");
        s
    };
    let long = "0123456789".repeat(8);
    let plain = start(&format!("echo {long}; echo READY; exec sleep 60"));
    let agent = start(
        "stty -icanon -echo; printf '\\033[?1049h\\033[?1002h\\033[?1006h\\033]11;#102030\\033\\\\READY\\r\\n'; exec cat -v",
    );
    let look = |c: &mut Client, s: &str| {
        let report = c.call("diagnostics.bundle", json!({})).unwrap();
        let row = report["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["session"] == s)
            .unwrap()
            .clone();
        (
            row["drawn_background"].clone(),
            row["mouse_reporting"].clone(),
        )
    };
    let copy_long = |c: &mut Client| {
        for select in [
            json!({"Start": {"x": 0, "y": 0, "unit": "Cell"}}),
            json!({"Extend": {"x": 19, "y": 1}}),
        ] {
            c.call(
                "session.select",
                json!({"session": plain, "select": select}),
            )
            .unwrap();
        }
        c.call("session.selection", json!({"session": plain}))
            .unwrap()
    };
    let copied = copy_long(&mut c);
    assert!(copied.to_string().contains(&long), "{copied}");
    let before = (look(&mut c, &plain), look(&mut c, &agent));
    assert_eq!(before.0.1, false);
    assert_eq!(before.1.1, true);
    assert_ne!(before.0.0, before.1.0, "the program's own background");
    let pids = [session_pid(&mut c, &plain), session_pid(&mut c, &agent)];

    let r = c.call("handoff.live", json!({})).unwrap();
    old.extra.push(r["successor_pid"].as_i64().unwrap());
    old.extra.extend(pids);
    drop(c);
    let _ = old.wait();
    wait_for("successor", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!((look(&mut c, &plain), look(&mut c, &agent)), before);
    assert_eq!(copy_long(&mut c), copied);

    // A new pane and the adopted one agree, and the report shows it for each of them.
    let fresh = c
        .call("session.create", json!({"argv": ["/bin/sleep", "60"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let report = c.call("diagnostics.bundle", json!({})).unwrap();
    let row = |s: &str| {
        report["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["session"] == s)
            .unwrap_or_else(|| panic!("no {s}: {report}"))
            .clone()
    };
    let want = &report["theme"]["background"];
    assert!(want.is_string(), "{report}");
    assert_eq!(&row(&plain)["theme_background"], want);
    assert_eq!(&row(&fresh)["theme_background"], want);
    assert_eq!(&row(&plain)["drawn_background"], want);
    assert_eq!(row(&plain)["origin"], "handed_off");
    assert_eq!(row(&agent)["drawn_background"], "#102030");
    assert_eq!(row(&agent)["program_set_background"], true);
    assert_eq!(row(&agent)["mouse_reporting"], true);

    // The mouse still goes to the program.
    c.call(
        "session.mouse",
        json!({"session": agent, "event": {"action": "Press", "button": "Left", "x": 4, "y": 5,
            "mods": {"shift": false, "ctrl": false, "alt": false, "logo": false}}}),
    )
    .unwrap();
    wait_text(&sock, &agent, "[<0;5;6M");
    let _ = c.call("core.stop", json!({}));
    wait_for("successor stop", 10, || Client::connect(&sock).is_err());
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

/// A successor that adopts the sessions and then cannot bind (its temporary socket name is taken
/// by a directory) must leave the old daemon answering on the public path with its shell intact.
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
        include_str!("../fixtures/handoff_fail_after_bind.py"),
    )
    .unwrap();
    let wrapper = successor_script(
        &dir,
        &format!(
            "exec python3 -I '{}' {mode} '{}' '{}' {} \"$@\"",
            fixture.display(),
            marker.display(),
            seyal_client::channel::DIR,
            seyal_core::proto::VERSION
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
    let ok = json!({"schema":"seyal.handoff.live/5", "daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(check_compat(&ok).is_ok());
    let old = json!({"schema":"seyal.handoff.live/5", "daemon":{"protocol":0,"channel":seyal_client::channel::DIR}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(
        check_compat(&old)
            .unwrap_err()
            .contains("protocol mismatch")
    );
    for incompatible in [
        "seyal.handoff.live/1",
        "seyal.handoff.live/2",
        "seyal.handoff.live/3",
        "seyal.handoff.live/4",
    ] {
        let msg = json!({"schema":incompatible, "daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
        assert!(check_compat(&msg).unwrap_err().contains("schema"));
    }
    let exact = json!({"schema":"seyal.handoff.live/5", "daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR}, "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(check_compat(&exact).is_ok());
    // handoff.plan now says live handoff is supported and still describes the cold restart.
}

#[test]
fn live_handoff_refuses_the_launched_successors_protocol_before_sending_descriptors() {
    if !Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        common::skipped("no python3 for the successor protocol fixture");
        return;
    }
    let dir = tmp("protocol");
    let sock = dir.join("core.sock");
    let mut incumbent = start_daemon(&sock);
    let mut client = Client::connect(&sock).unwrap();
    let session = echo_tab(&mut client);
    wait_text(&sock, &session, "UP-");
    let pid = session_pid(&mut client, &session);
    incumbent.extra.push(pid);
    let launcher = successor_script(
        &dir,
        &format!(
            "export SEYAL_TEST_CHANNEL={}\n{}",
            seyal_client::channel::DIR,
            r#"exec python3 -I -c '
import json, os, socket, struct, sys
from pathlib import Path
with socket.socket(socket.AF_UNIX) as conn:
    conn.connect(sys.argv[2])
    hello = json.dumps({"hello": "seyal.handoff.live/5", "channel": os.environ["SEYAL_TEST_CHANNEL"], "protocol": 0}).encode()
    conn.sendall(struct.pack(">I", len(hello)) + hello)
    if conn.recv(1):
        Path(sys.argv[3] + ".offer").touch()
' "$@""#
        ),
        &dir.join("successor.log"),
    );
    let failure = client
        .call("handoff.live", json!({"exe": launcher}))
        .unwrap_err();
    assert!(
        failure.to_string().contains("protocol mismatch"),
        "{failure}"
    );
    assert!(!dir.join("core.sock.offer").exists());

    let mut still = Client::connect(&sock).unwrap();
    assert_eq!(session_pid(&mut still, &session), pid);
    still
        .call(
            "session.send_text",
            json!({"session": session, "text": "still-owned\n"}),
        )
        .unwrap();
    wait_text(&sock, &session, "GOT:still-owned");
    let _ = still.call("core.stop", json!({}));
    let _ = incumbent.wait();
}

#[test]
fn handoff_refuses_legacy_position_based_history_before_adoption() {
    use seyal_core::persistence::live::check_compat;
    for schema in [
        "seyal.handoff.live/1",
        "seyal.handoff.live/2",
        "seyal.handoff.live/3",
    ] {
        let offer = json!({"schema":schema,"daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR},"history":{"cleared":[],"cleared_through":0,"others":{}}});
        assert!(check_compat(&offer).unwrap_err().contains("schema"));
    }
    let malformed = json!({"schema":"seyal.handoff.live/5","daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR},"history":{"cleared":[],"cleared_through":0,"cleared_ranges":[[3,2]],"others":{}}});
    assert!(
        check_compat(&malformed)
            .unwrap_err()
            .contains("history format")
    );
    for others in [
        json!({"s2":[{"from":["s1"],"mark":{"Restored":"legacy"},"count":1,"lines":[]}]}),
        json!(7),
    ] {
        let offer = json!({"schema":"seyal.handoff.live/5","daemon":{"protocol":seyal_core::proto::VERSION,"channel":seyal_client::channel::DIR},"history":{"cleared":[],"cleared_through":0,"others":others}});
        assert!(check_compat(&offer).unwrap_err().contains("history format"));
    }
}

#[test]
fn live_handoff_refuses_session_and_layout_changes_after_the_snapshot() {
    let dir = tmp("admit");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut client = Client::connect(&sock).unwrap();
    let session = echo_tab(&mut client);
    wait_text(&sock, &session, "UP-");
    let pid = session_pid(&mut client, &session);
    old.extra.push(pid);
    let layout = client.call("layout.get", json!({})).unwrap()["model"].clone();
    let ready = dir.join("ready");
    let release = dir.join("release");
    // The production predecessor starts the launcher after taking the session snapshot. Keep
    // the successor at this gate so the calls below finish before the compatibility hello.
    let wrapper = successor_script(
        &dir,
        &format!(
            ": > '{}'\nwhile [ ! -f '{}' ]; do sleep 0.01; done",
            ready.display(),
            release.display()
        ),
        &dir.join("successor.log"),
    );
    let handoff = std::thread::spawn(move || client.call("handoff.live", json!({"exe": wrapper})));
    wait_for("the successor launcher gate", 10, || ready.exists());
    let mut during = Client::connect(&sock).unwrap();
    let session_result = during.call("session.create", json!({"argv": ["/bin/cat"]}));
    let layout_result = during.call("workspace.create", json!({"name": "racing workspace"}));
    std::fs::write(release, b"").unwrap();
    let result = handoff.join().unwrap().unwrap();
    old.extra.push(result["successor_pid"].as_i64().unwrap());
    let _ = old.wait();

    assert!(session_result.unwrap_err().to_string().starts_with("busy"));
    assert!(layout_result.unwrap_err().to_string().starts_with("busy"));
    let mut successor = Client::connect(&sock).unwrap();
    let rows = successor.call("session.list", json!({})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["session"], session);
    assert_eq!(session_pid(&mut successor, &session), pid);
    let after = &successor.call("layout.get", json!({})).unwrap()["model"];
    assert_eq!(after["workspaces"], layout["workspaces"]);
    assert_eq!(after["panes"].as_array().unwrap().len(), 1);
    assert_eq!(after["panes"][0]["id"], layout["panes"][0]["id"]);
    assert_eq!(after["panes"][0]["session"], session);
    successor
        .call(
            "session.send_text",
            json!({"session": session, "text": "after-gate\n"}),
        )
        .unwrap();
    wait_text(&sock, &session, "GOT:after-gate");
    let _ = successor.call("core.stop", json!({}));
}

#[test]
fn live_handoff_preserves_the_owner_of_a_local_grant_session() {
    let dir = tmp("grants");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut admin = Client::connect(&sock).unwrap();
    let unrelated = echo_tab(&mut admin);
    old.extra.push(session_pid(&mut admin, &unrelated));
    let grant = admin
        .call(
            "token.issue",
            json!({"label": "local-work", "kind": "agent", "subject": "local-test",
                "scopes": ["read", "task", "control"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut restricted = Client::connect(&sock).unwrap();
    restricted
        .call("core.auth", json!({"token": grant["token"]}))
        .unwrap();
    let created = restricted
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "echo OWNED-READY; exec /bin/cat"]}),
        )
        .unwrap();
    let session = created["session"].as_str().unwrap();
    wait_text(&sock, session, "OWNED-READY");
    let pid = session_pid(&mut admin, session);
    old.extra.push(pid);

    let result = admin.call("handoff.live", json!({})).unwrap();
    old.extra.push(result["successor_pid"].as_i64().unwrap());
    let _ = old.wait();
    let mut successor = Client::connect(&sock).unwrap();
    assert_eq!(session_pid(&mut successor, session), pid);
    let mut limited = Client::connect(&sock).unwrap();
    let authority = limited
        .call("core.auth", json!({"token": grant["token"]}))
        .unwrap();
    assert_eq!(authority["scopes"], json!(["read", "task", "control"]));
    assert!(
        limited
            .call("session.read", json!({"session": session}))
            .is_ok()
    );
    assert!(
        limited
            .call("token.revoke", json!({"token_id": grant["token_id"]}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    let revoked = successor
        .call("token.revoke", json!({"token_id": grant["token_id"]}))
        .unwrap();
    assert_eq!(revoked["stopped"]["sessions_closed"], json!([session]));
    assert!(
        successor
            .call("session.read", json!({"session": session}))
            .is_err()
    );
    wait_for("the revoked grant's process to exit", 10, || !alive(pid));
    successor
        .call(
            "session.send_text",
            json!({"session": unrelated, "text": "unaffected\n"}),
        )
        .unwrap();
    wait_text(&sock, &unrelated, "GOT:unaffected");
    let _ = successor.call("core.stop", json!({}));
}

#[test]
fn live_handoff_preserves_the_owner_of_an_adopted_idle_agent() {
    let dir = tmp("grant-agent");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut admin = Client::connect(&sock).unwrap();
    let grant = admin
        .call(
            "token.issue",
            json!({"label": "agent-work", "kind": "agent", "subject": "agent-owner",
                "scopes": ["read", "task", "control", "spawn"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut restricted = Client::connect(&sock).unwrap();
    restricted
        .call("core.auth", json!({"token": grant["token"]}))
        .unwrap();
    let agent = restricted
        .call(
            "agent.start",
            json!({"name": "suite", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "echo agent-ready; printf '> '; exec /bin/cat"]}),
        )
        .unwrap();
    let session = agent["session"].as_str().unwrap();
    let pid = session_pid(&mut admin, session);
    old.extra.push(pid);
    wait_for("a verified idle prompt", 10, || {
        admin
            .call("agent.get", json!({"agent": "suite"}))
            .is_ok_and(|view| view["state"] == "idle" && view["source"] == "observed")
    });

    let result = admin.call("handoff.live", json!({})).unwrap();
    old.extra.push(result["successor_pid"].as_i64().unwrap());
    let _ = old.wait();
    let mut successor = Client::connect(&sock).unwrap();
    assert_eq!(session_pid(&mut successor, session), pid);
    assert_eq!(
        successor
            .call("agent.get", json!({"agent": "suite"}))
            .unwrap()["session"],
        session
    );
    let result = successor
        .call("token.revoke", json!({"token_id": grant["token_id"]}))
        .unwrap();
    assert_eq!(result["stopped"]["agents_closed"], json!(["suite"]));
    wait_for("the revoked grant's agent to exit", 10, || !alive(pid));
    let _ = successor.call("core.stop", json!({}));
}
