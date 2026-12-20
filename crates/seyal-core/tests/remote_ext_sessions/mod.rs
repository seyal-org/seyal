//! Saved SSH profiles and session attachment through the real Core actions.

use super::*;

#[test]
fn a_bare_destination_grant_cannot_open_a_saved_profile_with_a_legacy_id() {
    let (r, dir) = rt_in("legacy-host-target");
    drop(r);
    // This ID predates opaque saved-profile IDs. It is also a valid bare SSH alias.
    let profiles = json!([{"id":"h1","label":"legacy fixture","host":"h1","port":2222}]);
    let ext = dir.join("ext");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("hosts.json"), profiles.to_string()).unwrap();
    let r = Runtime::with_state(Some(dir.join("layout.json")));
    let imported = ok(&r, "host.list", json!({}));
    assert_eq!(imported[0]["host_id"], "h1");
    assert_eq!(imported[0]["port"], 2222);
    let issue = |hosts: Value| {
        let grant = ok(
            &r,
            "token.issue",
            json!({
                "label":"fixture","kind":"agent","subject":"legacy","scopes":["read","control"],
                "hosts":hosts,"ttl_secs":60
            }),
        );
        let auth = ok(&r, "core.auth", json!({"token":grant["token"]}));
        let mut caller = Caller::full();
        caller.scopes = serde_json::from_value(auth["scopes"].clone()).unwrap();
        caller.hosts = serde_json::from_value(auth["hosts"].clone()).unwrap();
        caller.token = auth["token_id"].as_str().map(str::to_owned);
        caller
    };
    let saved = json!({"host":"h1","host_id":"h1"});
    let bare = issue(json!(["h1"]));
    let event = json!({"host_id":"h1"});
    assert!(!seyal_core::events::poll::visible_to(&bare, &event));
    access::with_caller(Some(bare), || {
        assert_eq!(code(&r, "remote.open_session", saved.clone()), "denied");
        assert_eq!(code(&r, "host.status", json!({"host_id":"h1"})), "denied");
        assert!(ok(&r, "remote.open_session", json!({"host":"h1"}))["session"].is_string());
    });
    let profile_only = issue(json!(["profile/h1"]));
    assert!(seyal_core::events::poll::visible_to(&profile_only, &event));
    assert!(
        r.gate(&profile_only, "host.status", &json!({"host_id":"h1"}))
            .is_ok()
    );
    assert!(
        r.gate(&profile_only, "remote.open_session", &json!({"host":"h1"}))
            .is_err()
    );
    assert!(
        r.gate(
            &profile_only,
            "remote.open_session",
            &json!({"host":"profile/h1"})
        )
        .is_err()
    );
    let both = issue(json!(["h1", "profile/h1"]));
    access::with_caller(Some(both), || {
        assert!(ok(&r, "remote.open_session", saved)["session"].is_string());
    });
}

#[test]
fn event_poll_hides_targets_missing_from_a_restricted_callers_grant() {
    let mut caller = Caller::full();
    caller.sessions = Some(vec!["own-session".into()]);
    caller.panes = None;
    caller.hosts = None;
    assert!(!seyal_core::events::poll::visible_to(
        &caller,
        &json!({"session":"own-session", "host_id":"private-profile"})
    ));
    assert!(seyal_core::events::poll::visible_to(
        &caller,
        &json!({"session":"own-session"})
    ));
}

#[test]
fn a_long_saved_destination_can_be_opened_with_a_scoped_grant() {
    let (r, _) = rt_in("long-saved-destination-grant");
    let hostname = format!("{}.example", "h".repeat(125));
    let profile = add(&r, "long destination", &hostname, json!({}));
    let destination = format!("me@{hostname}");
    let mut caller = Caller::full();
    caller.scopes = ["control".into()].into_iter().collect();
    caller.hosts = Some(vec![destination.clone(), format!("profile/{profile}")]);
    assert!(destination.len() > 128 && destination.len() <= 320);
    let session = access::with_caller(Some(caller), || {
        let opened = ok(
            &r,
            "remote.open_session",
            json!({"host":destination,"host_id":profile}),
        );
        opened["session"].as_str().unwrap().to_owned()
    });
    ok(&r, "session.close", json!({"session":session}));
}

#[test]
fn closing_session_cancels_reader_when_a_quiet_helper_keeps_the_pty_slave_open() {
    let (r, _) = rt_in("quiet-pty-helper");
    let host = format!("helper-holds-slave-{}.example", std::process::id());
    let close_while_helper_holds_slave = |session: String| {
        let pid_path = fake_dir().join(format!("{host}.helper-pid"));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let helper_pid = loop {
            if let Ok(contents) = std::fs::read_to_string(&pid_path)
                && let Ok(pid) = contents.trim().parse::<i32>()
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the quiet PTY helper did not publish a complete PID"
            );
            thread::sleep(Duration::from_millis(10));
        };
        let closing = r.clone();
        let (done, closed) = std::sync::mpsc::channel();
        let closer = thread::spawn(move || {
            let _ = done.send(closing.call("session.close", json!({"session":session})));
        });
        let result = closed.recv_timeout(Duration::from_secs(2));
        let _ = std::process::Command::new("kill")
            .arg("-KILL")
            .arg(helper_pid.to_string())
            .status();
        closer.join().unwrap();
        assert!(
            result.is_ok(),
            "session close waited for EOF while the helper held the PTY slave"
        );
        let _ = std::fs::remove_file(pid_path);
    };

    let bare = ok(&r, "remote.session", json!({"host":host}))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    close_while_helper_holds_slave(bare);

    let host_id = add(&r, "quiet helper", &host, json!({}));
    let opened = ok(
        &r,
        "remote.open_session",
        json!({"host":format!("me@{host}"),"host_id":host_id}),
    );
    close_while_helper_holds_slave(opened["session"].as_str().unwrap().to_owned());
}

#[test]
fn handoff_preserves_the_broadcast_boundary_between_ports_on_one_host() {
    use std::process::{Command, Stdio};

    let fake = fake_dir().join("ssh");
    let socket = common::unique_dir("ssh-handoff").join("core.sock");
    let mut daemon = common::Daemon {
        child: Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&socket)
            .env("SEYAL_SSH", fake)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        extra: vec![],
    };
    common::wait_ready(&socket);
    let mut client = Client::connect(&socket).unwrap();
    let base = client
        .call("pane.new", json!({"argv":["/bin/cat"]}))
        .unwrap();
    let mut panes = vec![];
    let host = "handoff-twin.example";
    for port in [2201, 2202] {
        let profile = client
            .call(
                "host.add",
                json!({"label":format!("server-{port}"),"host":host,"port":port}),
            )
            .unwrap();
        let attached = client
            .call(
                "remote.open_session",
                json!({"host":host,"host_id":profile["host_id"],"pane":base["pane"]}),
            )
            .unwrap();
        panes.push((attached["pane"].clone(), profile));
    }
    for (pane, _) in &panes {
        client
            .call("pane.multifocus", json!({"pane":pane, "selected":true}))
            .unwrap();
    }
    let expected = json!([
        "handoff-twin.example (port 2201)",
        "handoff-twin.example (port 2202)"
    ]);
    let warning = client
        .call("pane.broadcast_text", json!({"text":"uptime"}))
        .unwrap();
    assert_eq!(warning["hosts"], expected);
    assert_eq!(warning["sent"], json!([]));

    // A master belongs to this daemon and must be disconnected before it can hand off.
    let profile = &panes[0].1["host_id"];
    client
        .call("host.connect", json!({"host_id":profile}))
        .unwrap();
    assert!(
        client
            .call("handoff.live", json!({}))
            .unwrap_err()
            .to_string()
            .contains("busy")
    );
    client
        .call("host.disconnect", json!({"host_id":profile}))
        .unwrap();

    let grant = client.call("token.issue", json!({"label":"handoff fixture","kind":"agent","subject":"ssh","scopes":["control"],"ttl_secs":60})).unwrap();
    let mut worker = Client::connect(&socket).unwrap();
    worker
        .call("core.auth", json!({"token":grant["token"]}))
        .unwrap();
    let grant_session = worker
        .call(
            "remote.open_session",
            json!({"host":host,"host_id":profile}),
        )
        .unwrap();
    assert!(
        client
            .call("handoff.live", json!({}))
            .unwrap_err()
            .to_string()
            .contains("grant-owned SSH")
    );
    let revoked = client
        .call("token.revoke", json!({"token_id":grant["token_id"]}))
        .unwrap();
    assert_eq!(
        revoked["stopped"]["sessions_closed"],
        json!([grant_session["session"]])
    );

    let handoff = client.call("handoff.live", json!({})).unwrap();
    daemon
        .extra
        .push(handoff["successor_pid"].as_i64().unwrap());
    daemon.extra.extend(
        handoff["handed_off"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["pid"].as_i64().unwrap()),
    );
    assert!(daemon.wait().unwrap().success());
    let mut successor = Client::connect(&socket).unwrap();
    let panel = successor
        .call("panel.state", json!({"processes":false}))
        .unwrap();
    for (pane, profile) in &panes {
        let row = panel["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == *pane)
            .unwrap();
        assert_eq!(row["host"], host);
        assert_eq!(row["host_id"], profile["host_id"]);
        assert_eq!(row["host_connection"], profile["host_connection"]);
        assert_eq!(row["host_port"], profile["port"]);
        // UI selection is transient. Select the adopted panes in the successor.
        successor
            .call("pane.multifocus", json!({"pane":pane, "selected":true}))
            .unwrap();
    }
    let adopted = successor
        .call("pane.broadcast_text", json!({"text":"uptime"}))
        .unwrap();
    assert_eq!(adopted["hosts"], expected);
    assert_eq!(adopted["reasons"], json!(["multi_host"]));
    assert_eq!(adopted["sent"], json!([]));
    successor.call("core.stop", json!({})).unwrap();
}

#[test]
fn a_deleted_profile_grant_cannot_authorize_its_replacement_after_restart() {
    let (r, dir) = rt_in("ssh-host-id-restart");
    let host = "replace-profile.example";
    let destination = format!("me@{host}");
    let deleted = add(&r, "original", host, json!({"port": 2222}));
    let grant = ok(
        &r,
        "token.issue",
        json!({
            "label": "saved host fixture", "kind": "agent", "subject": "fixture",
            "scopes": ["control"], "hosts": [destination, format!("profile/{deleted}")], "ttl_secs": 60,
        }),
    );
    ok(&r, "host.remove", json!({"host_id": deleted}));
    drop(r);

    let r = Runtime::with_state(Some(dir.join("layout.json")));
    let replacement = add(&r, "replacement", host, json!({"port": 2200}));
    assert_ne!(replacement, deleted);
    let identity = ok(&r, "core.auth", json!({"token": grant["token"]}));
    let mut caller = Caller::full();
    caller.token = identity["token_id"].as_str().map(str::to_owned);
    caller.scopes = serde_json::from_value(identity["scopes"].clone()).unwrap();
    caller.hosts = serde_json::from_value(identity["hosts"].clone()).unwrap();
    // Removing the original profile can already have logged a control-master exit.
    let calls_before_open = log_lines(host);
    access::with_caller(Some(caller), || {
        assert_eq!(
            code(
                &r,
                "remote.open_session",
                json!({"host": destination, "host_id": replacement})
            ),
            "denied"
        );
        assert_eq!(
            code(
                &r,
                "remote.open_session",
                json!({"host": destination, "host_id": deleted})
            ),
            "not_found"
        );
    });
    assert_eq!(log_lines(host), calls_before_open);
}

#[test]
fn a_disconnected_profile_edit_announces_itself_and_invalidates_an_older_open() {
    let (r, _d) = rt_in("ssh-profile-precondition");
    let host = "edited-profile.example";
    let id = add(&r, "edit fixture", host, json!({"port": 2222}));
    let previous = ok(&r, "host.list", json!({}))[0]["host_connection"].clone();
    let edited = ok(&r, "host.edit", json!({"host_id": id, "port": 2200}));
    assert_ne!(edited["host_connection"], previous);
    assert_eq!(edited["disconnected_for_edit"], false);
    assert!(
        r.events_after(0, Duration::ZERO)
            .iter()
            .any(|event| event.kind == "host.edited" && event.data["host_id"] == id)
    );
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host": format!("me@{host}"), "host_id": id, "host_connection": previous})
        ),
        "conflict"
    );
    assert_eq!(ok(&r, "session.list", json!({})), json!([]));
    assert!(log_lines(host).is_empty());
    let opened = ok(
        &r,
        "remote.open_session",
        json!({
            "host": format!("me@{host}"), "host_id": id, "host_connection": edited["host_connection"],
        }),
    );
    assert!(opened["session"].is_string());
}

/// Two saved hosts that differ only by port are two servers: a session opened for a saved host
/// connects as its profile says, and `host` stays the destination the pane reports.
#[test]
fn a_saved_host_session_uses_its_profile_not_just_its_destination() {
    let (r, _d) = rt_in("sessionprofile");
    let host = "twin.example";
    let profile =
        |port| json!({"port": port, "identity_file": "/keys/test", "proxy_jump": "jump.example"});
    let first = add(&r, "first", host, profile(2201));
    let second = add(&r, "second", host, profile(2202));
    let workspace = ok(&r, "workspace.create", json!({"name": "w"}));
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": workspace["workspace"], "argv": ["/bin/sh"]}),
    );
    let destination = format!("me@{host}");
    let mut panes = Vec::new();
    for id in [&first, &second] {
        let attached = ok(
            &r,
            "remote.open_session",
            json!({"host": destination, "host_id": id, "pane": tab["pane"]}),
        );
        let state = ok(&r, "panel.state", json!({"processes": false}));
        let row = state["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == attached["pane"])
            .expect("attached pane row");
        assert_eq!(row["host"], destination);
        assert_eq!(row["host_id"], id.as_str());
        let hosts = ok(&r, "host.list", json!({}));
        let saved = hosts
            .as_array()
            .unwrap()
            .iter()
            .find(|saved| saved["host_id"] == id.as_str())
            .unwrap();
        assert_eq!(row["host_connection"], saved["host_connection"]);
        assert_eq!(row["host_port"], saved["port"]);
        panes.push(attached["pane"].clone());
    }
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while log_lines(host).len() < 2 && std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    let lines = log_lines(host);
    let line = |port: &str| {
        lines
            .iter()
            .find(|l| l.contains(&format!("-p {port} ")))
            .unwrap_or_else(|| panic!("no session on port {port}: {lines:?}"))
            .clone()
    };
    for args in [line("2201"), line("2202")] {
        assert!(
            args.contains("-tt") && !args.contains("BatchMode"),
            "{args}"
        );
        assert!(
            args.contains("-i /keys/test")
                && args.contains("ProxyCommand=exec")
                && args.contains("jump.example")
                && args.contains("ControlMaster=no")
                && !args.contains(" -J "),
            "{args}"
        );
        assert!(args.contains("ControlPath="), "{args}");
    }
    // The confirmation uses the endpoints that actually launched the two panes.
    ok(&r, "host.edit", json!({"host_id": first, "port": 2202}));
    for pane in panes {
        ok(
            &r,
            "pane.multifocus",
            json!({"pane": pane, "selected": true}),
        );
    }
    let broadcast = ok(&r, "pane.broadcast_text", json!({"text": "uptime"}));
    assert_eq!(broadcast["needs_confirm"], true);
    assert_eq!(broadcast["sent"], json!([]));
    assert_eq!(broadcast["reasons"], json!(["multi_host"]));
    assert_eq!(
        broadcast["hosts"],
        json!([
            "me@twin.example (port 2201) via jump.example",
            "me@twin.example (port 2202) via jump.example"
        ])
    );
    let sent = ok(
        &r,
        "pane.broadcast_text",
        json!({"text": "uptime", "confirm": true}),
    );
    assert_eq!(sent["sent"].as_array().unwrap().len(), 2);
    // The destination is the one the gate authorized: another one is refused, and so is an unknown id.
    let wrong = r
        .call(
            "remote.open_session",
            json!({"host": "me@elsewhere.example", "host_id": first}),
        )
        .expect_err("a host that is not the saved host's destination");
    assert_eq!(wrong.code, "invalid_params");
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host": "me@twin.example", "host_id": "nope"})
        ),
        "not_found"
    );
}

#[test]
fn a_check_on_the_old_endpoint_cannot_block_the_edited_profile() {
    use std::{fs::OpenOptions, io::Write, process::Command, time::Instant};

    let (r, _dir) = rt_in("old-endpoint-check");
    let host = "slow-check.example";
    let id = add(&r, "check fixture", host, json!({"port": 2222}));
    let fifo = fake_dir().join(format!("{host}.resume"));
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let mut resume = OpenOptions::new()
        .read(true)
        .write(true)
        .open(fifo)
        .unwrap();
    let checker = r.clone();
    let checking_id = id.clone();
    let check = thread::spawn(move || {
        checker.call(
            "host.check",
            json!({"host_id": checking_id, "timeout_ms": 30_000}),
        )
    });
    let marker = fake_dir().join(format!("{host}.started"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "old SSH check did not reach the barrier"
        );
        thread::yield_now();
    }
    let edited = ok(&r, "host.edit", json!({"host_id": id, "port": 2200}));
    resume.write_all(b"resume\n").unwrap();
    let result = check.join().unwrap().unwrap();
    assert_eq!(result["ok"], false);
    assert!(
        result["checks"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("Permission denied")
    );
    let saved = ok(&r, "host.list", json!({}));
    assert_eq!(saved[0]["state"], "disconnected");
    assert!(saved[0]["error"].is_null());
    let opened = ok(
        &r,
        "remote.open_session",
        json!({"host": format!("me@{host}"), "host_id": id, "host_connection": edited["host_connection"]}),
    );
    assert!(opened["session"].is_string());
}

#[test]
fn the_legacy_session_action_refuses_saved_profile_parameters() {
    let (r, _d) = rt_in("legacy-session-parameters");
    let host = "legacy-profile.example";
    let host_id = add(&r, "test", host, json!({"port": 2222}));
    assert_eq!(
        code(
            &r,
            "remote.session",
            json!({"host": format!("me@{host}"), "host_id": host_id})
        ),
        "invalid_params"
    );
    assert!(log_lines(host).is_empty());
}

#[test]
fn opening_an_ssh_pane_is_refused_before_approval_or_schedule_creation() {
    let (r, _d) = rt_in("ssh-delegation");
    let params = json!({"host": "me@delegation.example", "host_id": "h1", "pane": "p1"});
    let mut request = json!({"action": "remote.open_session", "params": params});
    assert_eq!(code(&r, "approval.request", request.clone()), "denied");
    let mut schedule = json!({"name": "ssh", "action": "remote.open_session", "every_ms": 60_000, "params": params});
    assert_eq!(code(&r, "schedule.add", schedule.clone()), "denied");
    // A request using the former wire spelling cannot spend an approval either.
    request["action"] = json!("remote.session");
    schedule["action"] = json!("remote.session");
    assert_eq!(code(&r, "approval.request", request), "invalid_params");
    assert_eq!(code(&r, "schedule.add", schedule), "invalid_params");
    assert_eq!(ok(&r, "schedule.list", json!({})), json!([]));
}

#[test]
fn ending_an_ssh_session_stops_its_child_with_a_reader_still_attached() {
    let (r, _d) = rt_in("ssh-retained-session");
    let host_id = add(&r, "test", "retained-session.example", json!({}));
    let opened = ok(
        &r,
        "remote.open_session",
        json!({"host": "me@retained-session.example", "host_id": host_id}),
    );
    let id = opened["session"].as_str().unwrap();
    let reader = r.session(id).expect("reader holds a live session");
    assert!(reader.exit_info().is_none());
    // Rollback and session.close use the same lifetime owner.
    ok(&r, "session.close", json!({"session": id}));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while reader.exit_info().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "SSH child is still alive"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_saved_profile_and_attachment_require_their_own_authority() {
    let (r, _d) = rt_in("session-authority");
    let host = "scoped-twin.example";
    let granted = add(&r, "granted", host, json!({"port": 2201}));
    let other = add(&r, "other", host, json!({"port": 2202}));
    let destination = format!("me@{host}");
    let mut caller = Caller::full();
    caller.hosts = Some(vec![destination.clone(), format!("profile/{granted}")]);
    r.gate(&caller, "remote.session", &json!({"host": destination}))
        .expect("the destination-only grant still works for a bare host");
    r.gate(
        &caller,
        "remote.open_session",
        &json!({"host": destination, "host_id": granted}),
    )
    .expect("the grant can open the saved profile it names");
    let before = ok(&r, "session.list", json!({}));
    assert_eq!(
        access::with_caller(Some(caller), || code(
            &r,
            "remote.open_session",
            json!({"host": destination, "host_id": other})
        )),
        "denied"
    );

    let workspace = ok(&r, "workspace.create", json!({"name": "w"}));
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": workspace["workspace"], "argv": ["/bin/sh"]}),
    );
    let mut caller = Caller::full();
    caller.actions = Some(vec!["remote.open_session".to_owned()]);
    assert_eq!(
        access::with_caller(Some(caller), || code(
            &r,
            "remote.open_session",
            json!({"host": destination, "pane": tab["pane"]})
        )),
        "denied"
    );
    let after = ok(&r, "session.list", json!({}));
    assert_eq!(
        after.as_array().unwrap().len(),
        before.as_array().unwrap().len() + 1
    );
    assert!(log_lines(host).is_empty());
}

#[test]
fn opening_a_saved_host_does_not_retry_a_rejected_host_key() {
    let (r, _d) = rt_in("session-host-key");
    let host_id = add(&r, "test", "hostkey.example", json!({}));
    assert_eq!(
        code(&r, "host.connect", json!({"host_id": host_id})),
        "host_key"
    );
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host": "me@hostkey.example", "host_id": host_id})
        ),
        "host_key"
    );
    assert_eq!(ok(&r, "session.list", json!({})), json!([]));
}

#[test]
fn a_remote_session_with_a_closed_destination_is_rejected_before_creation() {
    let (r, _d) = rt_in("session-rollback");
    let workspace = ok(&r, "workspace.create", json!({"name": "w"}));
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": workspace["workspace"], "argv": ["/bin/sh"]}),
    );
    let sibling = ok(
        &r,
        "pane.split",
        json!({"pane": tab["pane"], "dir": "right", "argv": ["/bin/sh"]}),
    );
    ok(
        &r,
        "pane.terminate",
        json!({"pane": sibling["pane"], "confirm": true}),
    );
    let list = || {
        ok(&r, "session.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["session"].clone())
            .collect::<Vec<_>>()
    };
    let before = list();
    // Stage a credential for the next session to exercise rollback of session-owned grants.
    // An ordinary SSH launch does not issue a pane credential before attachment.
    let last = sibling["session"].as_str().unwrap();
    let next = format!(
        "s{}",
        last.strip_prefix('s').unwrap().parse::<u64>().unwrap() + 1
    );
    let grant = ok(
        &r,
        "token.issue",
        json!({
            "label": "rollback fixture", "kind": "agent", "subject": format!("pane-session:{next}"),
            "scopes": ["read"], "sessions": [next], "ttl_secs": 60,
        }),
    );
    let auth = json!({"token": grant["token"]});
    assert_eq!(ok(&r, "core.auth", auth.clone())["sessions"], json!([next]));
    let events_before = r.events_after(0, Duration::ZERO).len();
    let failed_open = r
        .call(
            "remote.open_session",
            json!({"host": "missing-pane.example", "pane": sibling["pane"]}),
        )
        .unwrap_err();
    assert_eq!(failed_open.code, "not_found");
    assert_eq!(
        list(),
        before,
        "the failed attachment must leave no extra session"
    );
    assert_eq!(
        r.events_after(0, Duration::ZERO).len(),
        events_before,
        "early split validation must emit no events"
    );
    let auth_after = ok(&r, "core.auth", auth);
    assert_eq!(auth_after["active"], true);
    assert_eq!(auth_after["used"], false);
    assert_eq!(auth_after["sessions"], json!([next]));
}
