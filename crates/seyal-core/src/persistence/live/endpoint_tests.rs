use super::*;

#[test]
fn a_reported_handoff_verification_mismatch_cannot_advance_to_takeover() {
    let rt = Runtime::new();
    let created = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
        .unwrap();
    let id = created["session"].as_str().unwrap();
    let session = rt.session(id).unwrap();
    let (pid, _) = session.pids();
    let offer =
        |generation| json!({"sessions": [{"session": id, "pid": pid, "generation": generation}]});
    let before = session.generation();
    let matched = super::super::handoff::verify(&rt, &offer(before), false);
    assert!(check_verification(Some(&matched), false).is_ok());
    let ahead = super::super::handoff::verify(&rt, &offer(before + 100), false);
    assert_eq!(ahead["sessions"][0]["attached_to_same_pid"], true);
    assert_eq!(ahead["sessions"][0]["output_continues"], false);
    assert!(check_verification(Some(&ahead), false).is_err());
    assert!(
        check_verification(None, false).is_ok(),
        "a compatible peer without a continuity report"
    );
    assert!(check_verification(Some(&json!({"verdict": "no_sessions"})), true).is_ok());
    assert!(check_verification(Some(&json!({"verdict": "no_sessions"})), false).is_err());
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn only_v5_with_exact_history_clearance_and_channel_is_accepted() {
    let valid = json!({"schema":SCHEMA,"daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR},
        "history":{"cleared":[],"cleared_through":0,"others":{}}});
    assert!(check_compat(&valid).is_ok());
    let rt = Runtime::new();
    let actual = json!({"schema":SCHEMA,"daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR},"history":super::super::restore::history_to_wire(&rt)});
    assert!(check_compat(&actual).is_ok());
    for schema in [
        "seyal.handoff.live/1",
        "seyal.handoff.live/2",
        "seyal.handoff.live/3",
        "seyal.handoff.live/4",
    ] {
        let mut old = valid.clone();
        old["schema"] = json!(schema);
        assert!(check_compat(&old).unwrap_err().contains("schema"));
    }
    let mut missing = valid.clone();
    missing.as_object_mut().unwrap().remove("history");
    assert!(check_compat(&missing).is_err());
    let mut wrong_channel = valid.clone();
    wrong_channel["daemon"]["channel"] = json!("other");
    assert!(
        check_compat(&wrong_channel)
            .unwrap_err()
            .contains("channel mismatch")
    );
    wrong_channel["daemon"]
        .as_object_mut()
        .unwrap()
        .remove("channel");
    assert!(
        check_compat(&wrong_channel)
            .unwrap_err()
            .contains("channel mismatch")
    );
    let mut malformed = valid;
    malformed["history"]["cleared_ranges"] = json!([[3, 2]]);
    assert!(check_compat(&malformed).is_err());
}

fn meta(endpoint: Value, host: Option<&str>) -> SessMeta {
    let mut s = json!({"session": "s1", "endpoint": endpoint});
    if let Some(h) = host {
        s["host"] = json!(h);
    }
    endpoint_from_wire(&s, SessMeta::default())
}

#[test]
fn a_handoff_hello_requires_the_same_native_protocol() {
    let mut hello = json!({"hello": SCHEMA, "channel": seyal_client::channel::DIR});
    assert!(check_peer(&hello, "hello", "successor").is_err());
    hello["protocol"] = json!({"unexpected": "fixture"});
    assert!(check_peer(&hello, "hello", "successor").is_err());
    hello["protocol"] = json!(0);
    assert!(
        check_peer(&hello, "hello", "successor")
            .unwrap_err()
            .to_string()
            .contains("protocol mismatch")
    );
    hello["protocol"] = json!(crate::proto::VERSION);
    assert!(check_peer(&hello, "hello", "successor").is_ok());
}

#[test]
fn old_predecessors_are_refused_before_runtime_adoption() {
    let path = std::env::temp_dir().join(format!(
        "seyal-handoff-compat-{}-{}.sock",
        std::process::id(),
        crate::security::token::random_hex(6).unwrap()
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let peer = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let hello = read_msg(&mut conn).unwrap();
        assert_eq!(hello["hello"], SCHEMA);
        assert_eq!(hello["protocol"], crate::proto::VERSION);
        write_msg(
            &mut conn,
            &json!({"schema":"seyal.handoff.live/1", "daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR}, "sessions":[]}),
        )
        .unwrap();
        read_msg(&mut conn).unwrap()
    });
    assert!(preflight(&path).is_err());
    assert!(peer.join().unwrap()["error"].as_str().is_some());
    let _ = std::fs::remove_file(path);
}

#[test]
fn wrong_channel_predecessor_never_receives_ready() {
    let path = std::env::temp_dir().join(format!(
        "seyal-handoff-channel-{}-{}.sock",
        std::process::id(),
        crate::security::token::random_hex(6).unwrap()
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let peer = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let hello = read_msg(&mut conn).unwrap();
        assert_eq!(hello["channel"], seyal_client::channel::DIR);
        write_msg(&mut conn, &json!({"schema": SCHEMA, "channel": "other"})).unwrap();
        read_msg(&mut conn).unwrap()
    });
    assert!(preflight(&path).is_err());
    let refusal = peer.join().unwrap();
    assert!(
        refusal["error"]
            .as_str()
            .unwrap()
            .contains("channel mismatch")
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn wrong_channel_successor_fails_the_hello() {
    let hello = json!({"hello": SCHEMA, "channel": "other"});
    assert!(
        check_peer(&hello, "hello", "successor")
            .unwrap_err()
            .to_string()
            .contains("channel mismatch")
    );
}

#[test]
fn a_successor_requires_the_predecessors_release_acknowledgment() {
    let (mut successor, mut peer) = UnixStream::pair().unwrap();
    let peer = std::thread::spawn(move || {
        let frame = read_msg(&mut peer).unwrap();
        assert_eq!(frame["serving"], true);
        write_msg(&mut peer, &json!({"release": false})).unwrap();
    });
    assert!(!serving(&mut successor));
    peer.join().unwrap();
}

#[test]
fn a_successor_accepts_only_a_positive_release_acknowledgment() {
    let (mut successor, mut peer) = UnixStream::pair().unwrap();
    let peer = std::thread::spawn(move || {
        assert_eq!(read_msg(&mut peer).unwrap()["serving"], true);
        write_msg(&mut peer, &json!({"release": true})).unwrap();
    });
    assert!(serving(&mut successor));
    peer.join().unwrap();
}

/// An adopted terminal starts with the configured cursor, and a shape its program chooses
/// stays until the program resets it. A socket stands in for the terminal.
#[test]
fn an_adopted_session_starts_with_the_configured_cursor() {
    use std::os::unix::process::CommandExt;
    let rt = Runtime::new();
    for (key, value) in [
        ("term.cursor_style", json!("underline")),
        ("term.cursor_blink", json!(false)),
    ] {
        rt.call("settings.set", json!({"key": key, "value": value}))
            .unwrap();
    }
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let (theirs, mut ours) = UnixStream::pair().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    rt.adopt_session(
        "s1",
        theirs.into(),
        pid,
        80,
        24,
        b"",
        (0, None),
        false,
        SessMeta::default(),
    )
    .unwrap();
    rt.sessions
        .locked()
        .get("s1")
        .unwrap()
        .activate_after_handoff();
    let mut shown = |bytes: &str, marker: &str| {
        ours.write_all(bytes.as_bytes()).unwrap();
        let waited = rt
            .call(
                "session.wait",
                json!({"session": "s1", "contains": marker, "timeout_ms": 30000}),
            )
            .unwrap();
        assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
        let v = rt.call("session.screen", json!({"session": "s1"})).unwrap();
        (v["cursor_style"].clone(), v["cursor_blink"].clone())
    };
    assert_eq!(shown("FIRST", "FIRST"), (json!("underline"), json!(false)));
    assert_eq!(shown("\x1b[5 qOWN", "OWN"), (json!("bar"), json!(true)));
    assert_eq!(
        shown("\x1b[0 qBACK", "BACK"),
        (json!("underline"), json!(false))
    );
    drop(ours);
    let _ = child.kill();
    let _ = child.wait();
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}

/// #667: a pane taken over by a new service is drawn in the configured theme, as a new pane
/// is, and a colour its own program sets still wins.
#[test]
fn an_adopted_session_starts_with_the_configured_theme() {
    use std::os::unix::process::CommandExt;
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "term.theme", "value": "porcelain"}),
    )
    .unwrap();
    let light = crate::engine::api::Theme::seyal_light();
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let (theirs, mut ours) = UnixStream::pair().unwrap();
    rt.adopt_session(
        "s1",
        theirs.into(),
        i32::try_from(child.id()).unwrap(),
        80,
        24,
        b"$ ",
        (0, None),
        false,
        SessMeta::default(),
    )
    .unwrap();
    let session = rt.session("s1").unwrap();
    session.activate_after_handoff();
    let mut shown = |bytes: &str, marker: &str| {
        ours.write_all(bytes.as_bytes()).unwrap();
        let waited = rt
            .call(
                "session.wait",
                json!({"session": "s1", "contains": marker, "timeout_ms": 30000}),
            )
            .unwrap();
        assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
        session.snapshot().screen.background
    };
    assert_eq!(shown("FIRST", "FIRST"), light.background);
    assert_eq!(
        shown("\x1b]11;#102030\x07OWN", "OWN"),
        crate::engine::api::Rgb(0x10, 0x20, 0x30)
    );
    assert_eq!(shown("\x1b]111\x07BACK", "BACK"), light.background);
    drop(ours);
    let _ = child.kill();
    let _ = child.wait();
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}

/// CONN-004: a pane's environment label survives the handoff; a bad one is dropped.
#[test]
fn the_environment_label_travels_with_the_session() {
    let mut out = json!({});
    let labelled = SessMeta {
        environment: Some("prod".into()),
        ..Default::default()
    };
    endpoint_to_wire(Some(&labelled), &mut out);
    assert_eq!(out["environment"], "prod");
    let back = endpoint_from_wire(&out, SessMeta::default());
    assert_eq!(back.environment.as_deref(), Some("prod"));
    let bad = json!({"endpoint": "local", "environment": "Prod!"});
    assert_eq!(
        endpoint_from_wire(&bad, SessMeta::default()).environment,
        None
    );
}

#[test]
fn the_handoff_message_says_where_each_session_runs() {
    let mut out = json!({});
    endpoint_to_wire(Some(&SessMeta::default()), &mut out);
    assert_eq!(out, json!({"endpoint": "local"}));
    let remote = SessMeta {
        host: Some("me@a.example".into()),
        ..Default::default()
    };
    let mut out = json!({});
    endpoint_to_wire(Some(&remote), &mut out);
    assert_eq!(out, json!({"endpoint": "remote", "host": "me@a.example"}));
    // No launch metadata: not known to be this machine.
    let mut out = json!({});
    endpoint_to_wire(None, &mut out);
    assert_eq!(out, json!({"endpoint": "unknown"}));
    let unknown = SessMeta {
        endpoint_unknown: true,
        ..Default::default()
    };
    let mut out = json!({});
    endpoint_to_wire(Some(&unknown), &mut out);
    assert_eq!(
        out["endpoint"], "unknown",
        "a second handoff keeps it unknown"
    );
}

#[test]
fn the_successor_takes_only_an_explicit_local_as_this_machine() {
    let local = meta(json!("local"), None);
    assert!(!local.off_this_machine() && local.endpoint() == "local");
    let remote = meta(json!("remote"), Some("me@a.example"));
    assert_eq!(remote.host.as_deref(), Some("me@a.example"));
    assert_eq!(remote.endpoint(), "remote");
    // An older predecessor sends no endpoint; a remote one without a usable host, or a word
    // this build does not know, is just as unknown.
    for (endpoint, host) in [
        (Value::Null, None),
        (json!("remote"), None),
        (json!("remote"), Some("-oProxyCommand=x")),
        (json!("elsewhere"), None),
    ] {
        let m = meta(endpoint.clone(), host);
        assert!(m.endpoint_unknown && m.off_this_machine(), "{endpoint}");
        assert_eq!(m.endpoint(), "unknown");
        assert!(m.host.is_none());
    }
}

#[test]
fn sidebar_agent_rows_use_the_sessions_known_host_or_unknown() {
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name": "worker", "kind": "standin", "placement": "tab",
            "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let session = agent["session"].as_str().unwrap();
    rt.call(
        "settings.set",
        json!({"key": "ui.sidebar_row", "value": "{host}"}),
    )
    .unwrap();
    let agent_host = || {
        let sidebar = rt.call("sidebar.rows", json!({})).unwrap();
        sidebar["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "agent" && row["id"] == "worker")
            .unwrap()["text"]
            .clone()
    };

    assert_eq!(agent_host(), "local");
    rt.st
        .meta
        .locked()
        .get_mut(session)
        .unwrap()
        .endpoint_unknown = true;
    assert_eq!(agent_host(), "unknown");

    {
        let mut metadata = rt.st.meta.locked();
        let record = metadata.get_mut(session).unwrap();
        record.endpoint_unknown = false;
        record.host = Some("build-box".into());
    }
    assert_eq!(agent_host(), "build-box");
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}

/// An adopted pane whose location is unknown is never shown, inspected or grouped as local.
#[test]
fn an_unknown_endpoint_is_not_local_anywhere_core_decides() {
    let rt = Runtime::new();
    let local = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let other = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let (sid, pane) = (
        other["session"].as_str().unwrap().to_owned(),
        other["pane"].as_str().unwrap().to_owned(),
    );
    rt.st.meta.locked().get_mut(&sid).unwrap().endpoint_unknown = true;

    let state = rt.call("panel.state", json!({})).unwrap();
    let row = |p: &str| {
        state["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == p)
            .cloned()
            .unwrap()
    };
    let unknown = row(&pane);
    assert_eq!(unknown["endpoint"], "unknown", "{unknown}");
    assert!(unknown["host"].is_null() && unknown["repo"].is_null());
    assert!(unknown["process"].is_null(), "no local process read");
    assert_eq!(unknown["identity"]["connection"], "unknown");
    assert_ne!(unknown["identity"]["cwd_source"], "process");
    assert!(row(local["pane"].as_str().unwrap())["endpoint"].is_null());

    let list = rt.call("session.list", json!({})).unwrap();
    let listed = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["session"] == sid.as_str());
    assert_eq!(listed.unwrap()["endpoint"], "unknown");
    assert!(rt.inherited_cwd(&pane).is_none());
    rt.call(
        "settings.set",
        json!({"key": "term.title_template", "value": "{host}"}),
    )
    .unwrap();
    let titles = rt.call("pane.titles", json!({})).unwrap();
    let title = |p: &str| {
        titles
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["pane"] == p)
            .unwrap()["title"]
            .clone()
    };
    assert_eq!(title(&pane), "unknown", "the {{host}} title is never local");
    assert_eq!(title(local["pane"].as_str().unwrap()), "local");

    // A broadcast that reaches it asks first and names it.
    for p in [local["pane"].as_str().unwrap(), pane.as_str()] {
        rt.call("pane.multifocus", json!({"pane": p, "selected": true}))
            .unwrap();
    }
    let w = rt
        .call("pane.broadcast_text", json!({"text": "uptime"}))
        .unwrap();
    assert_eq!(w["needs_confirm"], true, "{w}");
    let reasons = w["reasons"].to_string();
    assert!(reasons.contains("unknown_location") && reasons.contains("multi_host"));
    assert!(w["hosts"].to_string().contains("unknown location"), "{w}");
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}

#[test]
fn the_id_held_for_a_hidden_agent_is_the_pane_its_token_is_bound_to_in_a_handoff() {
    let rt = Runtime::new();
    let started = rt
        .call(
            "agent.start",
            json!({"name":"held","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
        )
        .unwrap();
    let session = started["session"].as_str().unwrap().to_owned();
    let held = rt.model.locked().reserved_pane(&session).map(str::to_owned);
    assert!(held.is_some(), "{started}");
    assert_eq!(
        token_bindings(&rt, std::slice::from_ref(&session)),
        vec![(session.clone(), held.clone())]
    );
    // The successor takes the record over for an adopted session that has no pane.
    let successor = Runtime::new();
    successor
        .model
        .locked()
        .adopt_held(&session, held.as_deref().unwrap());
    assert_eq!(
        token_bindings(&successor, std::slice::from_ref(&session))[0].1,
        held
    );
    let _ = rt.shutdown(Duration::from_secs(1));
}
