//! STATE-009 and STATE-025: live daemon handoff over SCM_RIGHTS.

use super::{
    Client, alive, echo_tab, json, read, session_pid, start_daemon, start_daemon_from, tmp,
    wait_for, wait_text,
};

#[test]
fn live_handoff_keeps_the_same_pid_and_screen_and_the_new_daemon_serves_input() {
    let dir = tmp("live");
    let sock = dir.join("core.sock");
    let mut old = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let s = echo_tab(&mut c);
    wait_text(&sock, &s, "UP-");
    let before = read(&mut c, &s);
    let pid = session_pid(&mut c, &s);
    assert!(before.contains(&format!("UP-{pid}")), "{before}");
    let snap = c.call("handoff.snapshot", json!({})).unwrap()["snapshot"].clone();
    let old_pid = snap["daemon"]["pid"].as_i64().unwrap();

    let r = c.call("handoff.live", json!({})).unwrap();
    assert_eq!(r["handed_off"][0]["pid"].as_i64(), Some(pid), "{r}");
    assert_ne!(r["successor_pid"].as_i64(), Some(old_pid));
    // The successor is not our child: the guard kills it (and the shell) if the test panics.
    let successor = r["successor_pid"].as_i64().unwrap();
    old.extra.extend([successor, pid]);
    drop(c);
    let _ = old.wait();
    assert!(!alive(old_pid), "predecessor exited");

    // The successor answers on the same socket with the same child, screen and generation.
    wait_for("successor", 20, || Client::connect(&sock).is_ok());
    let mut c = Client::connect(&sock).unwrap();
    let v = c.call("handoff.verify", json!({"snapshot": snap})).unwrap();
    assert_eq!(v["verdict"], "continuous", "{v}");
    assert_eq!(v["daemon_pid_changed"], true);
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

#[test]
fn live_handoff_refuses_a_protocol_or_schema_mismatch_so_cold_restart_is_the_fallback() {
    use seyal_core::persistence::live::check_compat;
    let legacy = json!({"schema": "seyal.handoff.live/1", "daemon": {"protocol": seyal_core::proto::VERSION}});
    assert!(check_compat(&legacy).unwrap_err().contains("cold restart"));
    let current = json!({"schema": "seyal.handoff.live/2", "daemon": {"protocol": seyal_core::proto::VERSION}});
    assert!(check_compat(&current).is_ok());
    let old = json!({"schema": "seyal.handoff.live/2", "daemon": {"protocol": 0}});
    assert!(
        check_compat(&old)
            .unwrap_err()
            .contains("protocol mismatch")
    );
    let future = json!({"schema": "seyal.handoff.live/3", "daemon": {"protocol": seyal_core::proto::VERSION}});
    assert!(check_compat(&future).unwrap_err().contains("schema"));
    // handoff.plan now says live handoff is supported and still describes the cold restart.
}

#[test]
#[ignore = "requires SEYAL_TEST_MAIN_DAEMON built from 872ceefdc"]
fn a_legacy_daemon_cannot_hand_off_to_this_build() {
    let exe = std::env::var_os("SEYAL_TEST_MAIN_DAEMON").expect("path to seyald from 872ceefdc");
    let dir = tmp("legacy-handoff");
    let sock = dir.join("core.sock");
    let mut old = start_daemon_from(exe, &sock);
    let mut client = Client::connect(&sock).unwrap();
    let session = echo_tab(&mut client);
    let pid = session_pid(&mut client, &session);
    old.extra.push(pid);
    wait_text(&sock, &session, "UP-");
    let token_file = dir.join("ext").join("tokens.json");
    let before = std::fs::read(&token_file).unwrap();
    let failure = client
        .call("handoff.live", json!({"exe":env!("CARGO_BIN_EXE_seyald")}))
        .unwrap_err()
        .to_string();
    assert!(
        failure.contains("handoff_failed")
            && failure.contains("legacy live/1")
            && failure.contains("cold restart"),
        "{failure}"
    );
    assert!(
        std::fs::read(&token_file).unwrap() == before,
        "the rejected successor changed the token store"
    );
    assert_eq!(session_pid(&mut client, &session), pid);
    client
        .call(
            "session.send_text",
            json!({"session":session,"text":"still here\n"}),
        )
        .unwrap();
    wait_text(&sock, &session, "GOT:still here");
    client.call("core.stop", json!({})).unwrap();
    assert!(old.wait().unwrap().success());
}

#[test]
#[ignore = "requires SEYAL_TEST_BASE_DAEMON built from the previous release"]
fn a_candidate_refuses_a_legacy_successor_before_its_token_store_changes() {
    let exe = std::env::var_os("SEYAL_TEST_BASE_DAEMON").expect("path to base seyald");
    let dir = tmp("candidate-to-base");
    let sock = dir.join("core.sock");
    let mut candidate = start_daemon(&sock);
    let mut client = Client::connect(&sock).unwrap();
    let session = echo_tab(&mut client);
    candidate.extra.push(session_pid(&mut client, &session));
    wait_text(&sock, &session, "UP-");
    client.call("token.issue", json!({"label":"handoff fixture","kind":"agent","subject":"legacy successor","scopes":["read"],"ttl_secs":60})).unwrap();
    let token_file = dir.join("ext").join("tokens.json");
    let before = std::fs::read(&token_file).unwrap();
    let failure = client
        .call("handoff.live", json!({"exe":std::path::PathBuf::from(exe)}))
        .unwrap_err()
        .to_string();
    assert!(
        failure.contains("handoff_failed") && failure.contains("compatibility"),
        "{failure}"
    );
    assert_eq!(
        std::fs::read(&token_file).unwrap(),
        before,
        "the rejected legacy successor changed tokens"
    );
    assert!(
        client
            .call("session.list", json!({}))
            .unwrap()
            .as_array()
            .is_some()
    );
    client.call("core.stop", json!({})).unwrap();
    assert!(candidate.wait().unwrap().success());
}
