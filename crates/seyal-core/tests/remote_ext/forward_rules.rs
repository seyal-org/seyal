//! CONN-005 (#450): dynamic (SOCKS) forwards, saved forward rules, auto-start on connect, port
//! conflicts that leave nothing half-open, stale forwards after a crash and revoke. Uses the fake
//! `ssh` of `remote_ext.rs`, so this checks what Core asks ssh to do, not a live server (that is
//! `tests/live_ssh_forwards.rs`).
#![allow(
    unused_imports,
    reason = "the glob brings the parent's helpers; each use is by name"
)]

use super::*;

/// A port nothing listens on now (the OS picks it; the fake ssh does not bind it).
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn forward_lines(host: &str, needle: &str) -> usize {
    log_lines(host)
        .iter()
        .filter(|l| l.contains(needle))
        .count()
}

#[test]
fn a_dynamic_forward_opens_with_d_on_loopback_lists_and_closes() {
    let (r, _d) = rt_in("socks");
    let h = add(&r, "s", "socks.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let port = free_port();
    let f = ok(
        &r,
        "forward.open",
        json!({"host_id": h, "direction": "dynamic", "listen_port": port}),
    );
    assert_eq!(f["kind"], "dynamic");
    assert_eq!(f["listen"], format!("127.0.0.1:{port}"));
    assert_eq!(f["target"], "socks");
    assert_eq!(
        forward_lines("socks.example", &format!("-O forward -D 127.0.0.1:{port} ")),
        1
    );
    let list = ok(&r, "forward.list", json!({"host_id": h}));
    assert_eq!(list[0]["state"], "open");
    assert_eq!(list[0]["opened_by"], "person");
    assert_eq!(list[0]["kind"], "dynamic");
    // A non-loopback bind needs the explicit flag and the approve scope, and says so.
    let mut limited = seyal_core::access::Caller::full();
    limited.scopes = vec!["read".into(), "control".into()];
    let denied = seyal_core::access::with_caller(Some(limited), || {
        r.call(
            "forward.open",
            json!({"host_id": h, "direction": "dynamic", "listen_port": free_port(), "expose": true}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    ok(&r, "forward.close", json!({"forward_id": f["forward_id"]}));
    assert_eq!(
        forward_lines("socks.example", &format!("-O cancel -D 127.0.0.1:{port} ")),
        1
    );
    assert_eq!(ok(&r, "forward.list", json!({"host_id": h})), json!([]));
    let ended = ok(
        &r,
        "forward.list",
        json!({"host_id": h, "include_ended": true}),
    );
    assert_eq!(ended[0]["state"], "closed", "{ended}");
    assert_eq!(ended[0]["reason"], "closed");
    assert_eq!(ended[0]["forward_id"], f["forward_id"]);
}

#[test]
fn a_taken_port_is_a_typed_error_that_names_the_holder_and_opens_nothing() {
    let (r, _d) = rt_in("conflict");
    let a = add(&r, "a", "cfa.example", json!({}));
    let b = add(&r, "b", "cfb.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": a}));
    ok(&r, "host.connect", json!({"host_id": b}));
    // Something else on this machine holds the port.
    let busy = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = busy.local_addr().unwrap().port();
    for direction in ["local", "dynamic"] {
        let e = r
            .call(
                "forward.open",
                json!({"host_id": a, "direction": direction, "listen_port": port, "target_port": 80}),
            )
            .unwrap_err();
        assert_eq!(e.code, "port_in_use", "{}", e.message);
        assert!(e.message.contains(&port.to_string()), "{}", e.message);
    }
    assert_eq!(
        forward_lines("cfa.example", &format!(":{port}")),
        0,
        "ssh was never asked: nothing half-opens"
    );
    assert_eq!(ok(&r, "forward.list", json!({})), json!([]));
    let failed = ok(&r, "forward.list", json!({"include_ended": true}));
    assert_eq!(failed[0]["state"], "failed", "{failed}");
    assert_eq!(failed[0]["error"], "port_in_use");
    drop(busy);
    // Seyal's own forward on another host holds it: the error names that forward.
    let port = free_port();
    let first = ok(
        &r,
        "forward.open",
        json!({"host_id": a, "direction": "dynamic", "listen_port": port}),
    );
    let e = r
        .call(
            "forward.open",
            json!({"host_id": b, "direction": "local", "listen_port": port, "target_port": 80}),
        )
        .unwrap_err();
    assert_eq!(e.code, "port_in_use");
    assert!(
        e.message.contains(first["forward_id"].as_str().unwrap()),
        "{}",
        e.message
    );
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        1
    );
}

#[test]
fn rules_are_saved_validated_and_open_by_id() {
    let (r, d) = rt_in("rules");
    let h = add(&r, "r", "rules.example", json!({}));
    let port = free_port();
    let web = ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "local", "listen_port": port, "target_port": 3000, "label": "web"}),
    );
    assert_eq!(web["rule_id"], "r1");
    assert_eq!(web["target_host"], "127.0.0.1");
    assert_eq!(web["state"], "closed");
    assert_eq!(web["auto_start"], false);
    for bad in [
        json!({"host_id": h, "kind": "local", "listen_port": port, "target_port": 1}),
        json!({"host_id": h, "kind": "dynamic", "listen_port": 1, "target_port": 2}),
        json!({"host_id": h, "kind": "local", "listen_port": 2}),
        json!({"host_id": h, "kind": "local", "listen_port": 2, "target_port": 3, "target_host": "a;b"}),
        json!({"host_id": h, "kind": "local", "listen_port": 2, "target_port": 3, "nope": 1}),
        json!({"host_id": h, "kind": "sideways", "listen_port": 2}),
    ] {
        assert_eq!(
            code(&r, "forward.rule_add", bad.clone()),
            "invalid_params",
            "{bad}"
        );
    }
    let edited = ok(
        &r,
        "forward.rule_edit",
        json!({"host_id": h, "rule_id": "r1", "label": null, "auto_start": true}),
    );
    assert!(edited.get("label").is_none(), "{edited}");
    assert_eq!(edited["auto_start"], true);
    assert_eq!(
        code(&r, "forward.open", json!({"host_id": h, "rule_id": "r1"})),
        "not_connected"
    );
    // Rules are stored with the host and survive a restart.
    drop(r);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let rules = ok(&r, "forward.rule_list", json!({"host_id": h}));
    assert_eq!(rules.as_array().unwrap().len(), 1, "{rules}");
    assert_eq!(rules[0]["listen_port"], port);
    let c = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(c["forwards"][0]["state"], "open", "{c}");
    assert_eq!(
        code(&r, "forward.open", json!({"host_id": h, "rule_id": "r1"})),
        "conflict",
        "an open rule does not open twice"
    );
    assert_eq!(
        code(
            &r,
            "forward.open",
            json!({"host_id": h, "rule_id": "r1", "listen_port": 1})
        ),
        "invalid_params"
    );
    let rm = ok(
        &r,
        "forward.rule_remove",
        json!({"host_id": h, "rule_id": "r1"}),
    );
    assert_eq!(rm["forwards_closed"].as_array().unwrap().len(), 1, "{rm}");
    assert_eq!(ok(&r, "forward.list", json!({})), json!([]));
    assert_eq!(
        ok(&r, "forward.rule_list", json!({"host_id": h})),
        json!([])
    );
}

#[test]
fn auto_start_rules_open_on_connect_close_on_disconnect_and_report_failures() {
    let (r, _d) = rt_in("autostart");
    let h = add(&r, "a", "auto.example", json!({}));
    let (p1, p2) = (free_port(), free_port());
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "dynamic", "listen_port": p1, "auto_start": true}),
    );
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "local", "listen_port": p2, "target_port": 80}),
    );
    let busy = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let p3 = busy.local_addr().unwrap().port();
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "local", "listen_port": p3, "target_port": 80, "auto_start": true}),
    );
    // Nothing opens before an explicit connect.
    assert_eq!(forward_lines("auto.example", "-O forward"), 0);
    let c = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(
        c["state"], "connected",
        "a failed rule does not fail the connect"
    );
    let fw = c["forwards"].as_array().unwrap();
    assert_eq!(fw.len(), 2, "{c}");
    assert_eq!(fw[0]["state"], "open");
    assert_eq!(fw[1]["state"], "failed");
    assert_eq!(fw[1]["error"], "port_in_use");
    let rules = ok(&r, "forward.rule_list", json!({"host_id": h}));
    assert_eq!(rules[0]["state"], "open");
    assert_eq!(rules[1]["state"], "closed", "manual rules wait to be asked");
    assert_eq!(rules[2]["state"], "failed");
    assert!(
        rules[2]["last_error"]
            .as_str()
            .unwrap()
            .contains(&p3.to_string())
    );
    let listed = ok(&r, "host.list", json!({}));
    assert_eq!(listed[0]["forwards_open"], 1);
    assert_eq!(listed[0]["forward_rules"], 3);
    let open = ok(&r, "forward.list", json!({"host_id": h}));
    assert_eq!(open[0]["rule_id"], "r1");
    // Connecting again opens only what is not open yet.
    drop(busy);
    let again = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(again["forwards"].as_array().unwrap().len(), 1, "{again}");
    assert_eq!(again["forwards"][0]["rule_id"], "r3");
    assert_eq!(
        ok(&r, "forward.rule_list", json!({"host_id": h}))[2]["state"],
        "open",
        "a rule that opens clears its last error"
    );
    ok(&r, "host.disconnect", json!({"host_id": h}));
    assert_eq!(ok(&r, "forward.list", json!({})), json!([]));
    let rules = ok(&r, "forward.rule_list", json!({"host_id": h}));
    assert!(
        rules
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["state"] == "closed"),
        "{rules}"
    );
    let ended = ok(&r, "forward.list", json!({"include_ended": true}));
    assert!(
        ended
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["reason"] == "host_disconnected")
            .count()
            == 2,
        "{ended}"
    );
}

#[test]
fn forwards_a_crashed_run_left_open_are_cancelled_and_reported_at_the_next_start() {
    let (r, d) = rt_in("stale");
    let h = add(&r, "st", "stale.example", json!({}));
    let port = free_port();
    ok(
        &r,
        "forward.rule_add",
        json!({"host_id": h, "kind": "dynamic", "listen_port": port, "auto_start": true}),
    );
    ok(&r, "host.connect", json!({"host_id": h}));
    assert!(
        d.join("ext/forwards.json").exists(),
        "open forwards are recorded"
    );
    let ctl = log_lines("stale.example")
        .iter()
        .find_map(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("ControlPath=").map(String::from))
        })
        .unwrap();
    // A crash: the runtime never shuts down, so nothing is closed.
    std::mem::forget(r);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let ended = loop {
        let e = ok(&r, "forward.list", json!({"include_ended": true}));
        if !e.as_array().unwrap().is_empty() || std::time::Instant::now() > deadline {
            break e;
        }
        thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(ended[0]["reason"], "stale_after_restart", "{ended}");
    assert_eq!(ended[0]["state"], "closed");
    assert_eq!(ended[0]["cancelled"], true, "{ended}");
    assert_eq!(ended[0]["rule_id"], "r1");
    assert!(
        log_lines("stale.example")
            .iter()
            .any(|l| l.contains("-O cancel -D") && l.contains(&format!("ControlPath={ctl}"))),
        "cancelled on the earlier run's control socket"
    );
    assert!(!d.join("ext/forwards.json").exists());
    assert_eq!(ok(&r, "forward.list", json!({})), json!([]));
    assert_eq!(
        ok(&r, "forward.rule_list", json!({"host_id": h}))[0]["state"],
        "closed"
    );
}

#[test]
fn revoking_a_grant_closes_the_forwards_it_opened_from_rules_and_keeps_the_persons() {
    let (rt, sock, _d) = start_daemon("revokerule");
    let h = add(&rt, "rv", "revrule.example", json!({}));
    let (p1, p2) = (free_port(), free_port());
    ok(
        &rt,
        "forward.rule_add",
        json!({"host_id": h, "kind": "dynamic", "listen_port": p1}),
    );
    ok(&rt, "host.connect", json!({"host_id": h}));
    let mine = ok(
        &rt,
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": p2, "target_port": 80}),
    );
    let mut admin = Client::connect(&sock).unwrap();
    let t = admin
        .call(
            "token.issue",
            json!({"label":"fw","kind":"agent","subject":"fw","scopes":["read","control"],"ttl_secs":600}),
        )
        .unwrap();
    let mut agent = Client::connect(&sock).unwrap();
    agent
        .call("core.auth", json!({"token": t["token"]}))
        .unwrap();
    let theirs = agent
        .call("forward.open", json!({"host_id": h, "rule_id": "r1"}))
        .unwrap();
    let listed = admin.call("forward.list", json!({})).unwrap();
    let by = |id: &Value| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["forward_id"] == *id)
            .unwrap()["opened_by"]
            .clone()
    };
    assert_eq!(by(&theirs["forward_id"]), t["token_id"]);
    assert_eq!(by(&mine["forward_id"]), "person");
    let before = forward_lines("revrule.example", &format!("-O cancel -D 127.0.0.1:{p1} "));
    let started = std::time::Instant::now();
    let out = admin
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    // Census: the revoke returns with the forward gone from the table and cancelled over ssh,
    // within a second; the person's own forward is untouched.
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(
        forward_lines("revrule.example", &format!("-O cancel -D 127.0.0.1:{p1} ")),
        before + 1
    );
    assert_eq!(
        out["stopped"]["forwards_closed"],
        json!([theirs["forward_id"]]),
        "{out}"
    );
    let left = admin.call("forward.list", json!({})).unwrap();
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["forward_id"], mine["forward_id"]);
    assert_eq!(
        admin
            .call("forward.rule_list", json!({"host_id": h}))
            .unwrap()[0]["state"],
        "closed"
    );
}

/// The two read actions about forwards agree once a managed connection has ended, whichever is
/// asked first.
#[test]
fn both_forward_reads_see_that_a_connection_has_ended() {
    for (name, host, rules_first) in [
        ("reads-rules", "rdrules.example", true),
        ("reads-list", "rdlist.example", false),
    ] {
        let (r, _d) = rt_in(name);
        let h = add(&r, "a", host, json!({}));
        ok(&r, "host.connect", json!({"host_id": h}));
        ok(
            &r,
            "forward.rule_add",
            json!({"host_id": h, "kind": "local", "listen_port": free_port(),
                "target_port": 3000, "auto_start": true}),
        );
        ok(&r, "host.connect", json!({"host_id": h}));
        std::fs::remove_file(ctl_path_of(host)).unwrap();
        let rules = || ok(&r, "forward.rule_list", json!({"host_id": h}));
        let list = || ok(&r, "forward.list", json!({"host_id": h}));
        let (rules, list) = if rules_first {
            let a = rules();
            (a, list())
        } else {
            let b = list();
            (rules(), b)
        };
        assert_eq!(rules[0]["state"], "closed", "{rules}");
        assert_eq!(list, json!([]));
    }
}

/// Control connections that do not answer are asked all at once, so the listing is delayed by
/// one bound and not by one per host.
#[test]
fn a_forward_list_does_not_wait_for_unanswering_hosts_one_after_another() {
    let (r, _d) = rt_in("hungreads");
    let hosts = ["hr1.example", "hr2.example", "hr3.example"];
    for host in hosts {
        let h = add(&r, host, host, json!({}));
        ok(&r, "host.connect", json!({"host_id": h}));
        ok(
            &r,
            "forward.open",
            json!({"host_id": h, "direction": "local", "listen_port": free_port(),
                "target_port": 3000}),
        );
        std::fs::write(fake_dir().join(format!("hang-{host}")), "").unwrap();
    }
    let t = std::time::Instant::now();
    ok(&r, "forward.list", json!({}));
    let took = t.elapsed();
    for host in hosts {
        std::fs::remove_file(fake_dir().join(format!("hang-{host}"))).unwrap();
    }
    assert!(took < Duration::from_secs(14), "{took:?}");
}

#[test]
fn rules_and_forwards_of_every_host_are_listed_without_a_host_id() {
    let (r, _d) = rt_in("all-rules");
    let a = add(&r, "a", "rules-a.example", json!({}));
    let b = add(&r, "b", "rules-b.example", json!({}));
    for (h, port) in [(&a, 15001), (&b, 15002)] {
        ok(
            &r,
            "forward.rule_add",
            json!({"host_id": h, "kind": "dynamic", "listen_port": port}),
        );
    }
    for bad in [json!(1), json!(["h1"]), json!(true)] {
        let e = r
            .call("forward.rule_list", json!({"host_id": bad}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{bad}");
    }
    let all = ok(&r, "forward.rule_list", json!({}));
    let hosts: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["host_id"].as_str().unwrap())
        .collect();
    assert_eq!(hosts, [a.as_str(), b.as_str()]);
    ok(&r, "forward.list", json!({}));
    // A host-limited caller still names a host it may see.
    let mut c = Caller::full();
    c.hosts = Some(vec![a.clone()]);
    for m in ["forward.rule_list", "forward.list"] {
        assert!(r.gate(&c, m, &json!({})).is_err(), "{m}");
        assert!(r.gate(&c, m, &json!({"host_id": a})).is_ok(), "{m}");
        assert!(r.gate(&c, m, &json!({"host_id": b})).is_err(), "{m}");
    }
}
