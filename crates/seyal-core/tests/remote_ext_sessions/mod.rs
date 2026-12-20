//! Saved SSH profiles and session attachment through the real Core actions.

use super::*;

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
    for id in [&first, &second] {
        let attached = ok(
            &r,
            "remote.session",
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
            args.contains("-i /keys/test") && args.contains("-J jump.example"),
            "{args}"
        );
        assert!(args.contains("ControlPath="), "{args}");
    }
    // The destination is the one the gate authorized: another one is refused, and so is an unknown id.
    let wrong = r
        .call(
            "remote.session",
            json!({"host": "me@elsewhere.example", "host_id": first}),
        )
        .expect_err("a host that is not the saved host's destination");
    assert_eq!(wrong.code, "invalid_params");
    assert_eq!(
        code(
            &r,
            "remote.session",
            json!({"host": "me@twin.example", "host_id": "nope"})
        ),
        "not_found"
    );
}

#[test]
fn a_saved_profile_and_attachment_require_their_own_authority() {
    let (r, _d) = rt_in("session-authority");
    let host = "scoped-twin.example";
    let granted = add(&r, "granted", host, json!({"port": 2201}));
    let other = add(&r, "other", host, json!({"port": 2202}));
    let destination = format!("me@{host}");
    let mut caller = Caller::full();
    caller.hosts = Some(vec![destination.clone(), granted.clone()]);
    r.gate(&caller, "remote.session", &json!({"host": destination}))
        .expect("the destination-only grant still works for a bare host");
    r.gate(
        &caller,
        "remote.session",
        &json!({"host": destination, "host_id": granted}),
    )
    .expect("the grant can open the saved profile it names");
    let before = ok(&r, "session.list", json!({}));
    assert_eq!(
        access::with_caller(Some(caller), || code(
            &r,
            "remote.session",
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
    caller.actions = Some(vec!["remote.session".to_owned()]);
    assert_eq!(
        access::with_caller(Some(caller), || code(
            &r,
            "remote.session",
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
            "remote.session",
            json!({"host": "me@hostkey.example", "host_id": host_id})
        ),
        "host_key"
    );
    assert_eq!(ok(&r, "session.list", json!({})), json!([]));
}

#[test]
fn a_remote_session_whose_destination_pane_closed_is_rolled_back() {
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
    assert_eq!(
        code(
            &r,
            "remote.session",
            json!({"host": "missing-pane.example", "pane": sibling["pane"]})
        ),
        "not_found"
    );
    assert_eq!(
        list(),
        before,
        "the failed attachment must leave no extra session"
    );
}
