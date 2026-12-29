//! F09 residual: revoke stops what a grant started; a forwarded remote socket is narrowed.
//! Shares the fake ssh and helpers of `remote_ext.rs`.
#![allow(
    unused_imports,
    reason = "the glob brings the parent's helpers; each use is by name"
)]

use super::*;

#[test]
fn revoking_a_grant_closes_its_sessions_forwards_and_host_connection_and_leaves_others() {
    let (rt, sock, _d) = start_daemon("revokeall");
    let h = add(&rt, "r", "ok.example", json!({}));
    let mut mine = Client::connect(&sock).unwrap();
    let person = mine
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let t = mine
        .call(
            "token.issue",
            json!({"label":"w","kind":"agent","subject":"w","scopes":["read","task","control"],"ttl_secs":600}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": t["token"]})).unwrap();
    let s1 = c
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let pane = c
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
        .unwrap();
    let s2 = pane["session"].as_str().unwrap().to_string();
    c.call("host.connect", json!({"host_id": h})).unwrap();
    // Ask the OS for a free port. The fake SSH transport does not bind it. Another process can
    // take that port between the probe and `forward.open`, so retry on `port_in_use`.
    let f = {
        let mut opened = None;
        for _ in 0..20 {
            let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            match c.call(
                "forward.open",
                json!({"host_id": h, "direction": "local", "listen_port": port, "target_port": 3000}),
            ) {
                Ok(v) => {
                    opened = Some(v);
                    break;
                }
                Err(seyal_core::client::ClientError::Service(e)) if e.code == "port_in_use" => {}
                Err(e) => panic!("forward.open: {e}"),
            }
        }
        opened.expect("a free local port for the forward")
    };
    let sessions = |c: &mut Client| -> Vec<String> {
        c.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["session"].as_str().unwrap().to_string())
            .collect()
    };
    let before = sessions(&mut mine);
    assert!(before.contains(&s1) && before.contains(&s2), "{before:?}");
    let out = mine
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    let stopped = &out["stopped"];
    let mut closed: Vec<String> = stopped["sessions_closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    closed.sort();
    let mut want = vec![s1.clone(), s2.clone()];
    want.sort();
    assert_eq!(closed, want, "{out}");
    assert_eq!(
        stopped["forwards_closed"],
        json!([f["forward_id"]]),
        "{out}"
    );
    assert_eq!(stopped["hosts_disconnected"], json!([h]), "{out}");
    // The record of remote activity (#451): the agent opened the forward under its grant, and
    // Seyal closed it because that grant ended, not at anyone's request.
    let rec = mine.call("activity.remote_list", json!({})).unwrap();
    let of = |a: &str| {
        rec["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == a)
            .cloned()
            .collect::<Vec<Value>>()
    };
    let (opened, closed): (Vec<Value>, Vec<Value>) = (
        of("forward.open")
            .into_iter()
            .filter(|e| e["outcome"]["ok"] == true)
            .collect(),
        of("forward.close")
            .into_iter()
            .filter(|e| e["outcome"]["ok"] == true)
            .collect(),
    );
    assert_eq!((opened.len(), closed.len()), (1, 1), "{rec}");
    for failed in of("forward.open")
        .into_iter()
        .filter(|e| e["outcome"]["ok"] != true)
    {
        assert_eq!(failed["outcome"]["error"], "port_in_use", "{failed}");
        assert_eq!(
            failed["caller"],
            json!({"kind": "agent", "grant": t["token_id"]}),
            "{failed}"
        );
    }
    assert_eq!(
        opened[0]["caller"],
        json!({"kind": "agent", "grant": t["token_id"]})
    );
    assert_eq!(
        closed[0]["caller"],
        json!({"kind": "system", "reason": "grant_ended", "grant": t["token_id"]})
    );
    let after = sessions(&mut mine);
    assert!(!after.contains(&s1) && !after.contains(&s2), "{after:?}");
    assert!(
        after.contains(&person),
        "the person's own session stays: {after:?}"
    );
    assert_eq!(
        mine.call("host.status", json!({"host_id": h})).unwrap()["state"],
        "disconnected"
    );
    assert_eq!(
        mine.call("forward.list", json!({})).unwrap(),
        json!([]),
        "the forward is gone"
    );
}

#[test]
fn a_connection_the_person_opened_is_not_closed_by_a_grants_revocation() {
    let (rt, sock, _d) = start_daemon("revokekeep");
    let h = add(&rt, "r", "ok.example", json!({}));
    ok(&rt, "host.connect", json!({"host_id": h}));
    let mut mine = Client::connect(&sock).unwrap();
    let t = mine
        .call(
            "token.issue",
            json!({"label":"w","kind":"agent","subject":"w","scopes":["read","control"],"ttl_secs":600}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": t["token"]})).unwrap();
    c.call("host.connect", json!({"host_id": h})).unwrap();
    let out = mine
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    assert_eq!(out["stopped"]["hosts_disconnected"], json!([]), "{out}");
    assert_eq!(
        mine.call("host.status", json!({"host_id": h})).unwrap()["state"],
        "connected"
    );
}

#[test]
fn a_forwarded_remote_socket_is_narrowed_to_the_callers_scopes_and_its_path_is_not_handed_out() {
    let (r, d) = rt_in("fsocknarrow");
    let remote = d.join("remote.sock");
    let _ = std::fs::remove_file(&remote);
    let (rr, rs) = (Runtime::new(), remote.clone());
    thread::spawn(move || server::serve(rr, &rs).unwrap());
    wait_for_socket(&remote);
    let h = add(&r, "s", "ok.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    // The person (every scope) is told the path and the warning.
    let full = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": remote.display().to_string()}),
    );
    assert!(full["socket"].is_string(), "{full}");
    assert!(full["note"].as_str().unwrap().contains("full scope"));
    // A caller with control but not admin or approve may not open one at all, nor may a caller
    // whose scopes are all there but that is limited to some targets.
    let mut limited = Caller::full();
    limited.scopes = vec!["read".into(), "control".into()];
    let mut boxed = Caller::full();
    boxed.sessions = Some(vec!["s1".into()]);
    for c in [limited.clone(), boxed] {
        let e = access::with_caller(Some(c), || {
            r.call(
                "forward.socket",
                json!({"host_id": h, "remote_socket": remote.display().to_string()}),
            )
        })
        .unwrap_err();
        assert!(
            matches!(e.code.as_str(), "denied" | "missing_scope"),
            "{e:?}"
        );
    }
    let lf = full.clone();
    let listed =
        access::with_caller(Some(limited.clone()), || r.call("forward.list", json!({}))).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["socket"].is_null()),
        "{listed}"
    );
    assert!(
        ok(&r, "forward.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["socket"].is_string())
    );
    // Over the forward, the remote daemon sees a connection narrowed to the caller: its scopes and
    // this one action, not the full scope a fresh connection there would hold.
    let info = access::with_caller(Some(limited), || {
        r.call(
            "host.api",
            json!({"host_id": h, "method": "core.info", "forward_id": lf["forward_id"]}),
        )
    })
    .unwrap();
    assert_eq!(
        info["caller"]["scopes"],
        json!(["read", "control"]),
        "{info}"
    );
    assert_eq!(info["caller"]["actions"], json!(["core.info"]), "{info}");
    // The person's own call is narrowed to the method too (the scopes are all of theirs).
    let own = ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "core.info", "forward_id": full["forward_id"]}),
    );
    assert_eq!(own["caller"]["actions"], json!(["core.info"]), "{own}");
}

/// A remote daemon stand-in: answers `core.restrict` with `restrict_reply` (an error when `None`)
/// and counts every other request it is sent.
fn restrict_peer(
    path: &Path,
    restrict_reply: Option<Value>,
) -> Arc<std::sync::atomic::AtomicUsize> {
    use seyal_protocol::{Frame, Response, frame::write_frame};
    use std::os::unix::net::UnixListener;
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path).unwrap();
    let others = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let o2 = others.clone();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            while let Ok(Some(Frame::Request(req))) =
                seyal_protocol::frame::read_frame_typed(&mut c)
            {
                let resp = if req.method == "core.restrict" {
                    match &restrict_reply {
                        Some(v) => Response::success(req.id, v.clone()),
                        None => Response::failure(
                            req.id,
                            seyal_protocol::ErrorBody::new("denied", "no"),
                        ),
                    }
                } else {
                    o2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Response::success(req.id, json!({}))
                };
                if write_frame(&mut c, &resp).is_err() {
                    break;
                }
            }
        }
    });
    others
}

#[test]
fn a_remote_that_will_not_narrow_or_narrows_wrongly_is_never_called() {
    let (r, d) = rt_in("nonarrow");
    let h = add(&r, "s", "ok.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let cases = [
        ("refuses", None),
        // Answers, but not with this caller's scopes and this one action.
        (
            "wider",
            Some(
                json!({"scopes": ["read","input","task","control","admin","approve"], "actions": null}),
            ),
        ),
        (
            "other-action",
            Some(json!({"scopes": ["read"], "actions": ["session.close"]})),
        ),
    ];
    for (name, reply) in cases {
        let sock = d.join(format!("{name}.sock"));
        let others = restrict_peer(&sock, reply);
        let f = ok(
            &r,
            "forward.socket",
            json!({"host_id": h, "remote_socket": sock.display().to_string()}),
        );
        let e = r
            .call(
                "host.api",
                json!({"host_id": h, "method": "session.list", "forward_id": f["forward_id"]}),
            )
            .unwrap_err();
        assert_eq!(e.code, "remote_failed", "{name}: {e:?}");
        assert!(e.message.contains("narrow"), "{name}: {}", e.message);
        assert_eq!(
            others.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "{name}: a request was sent to the remote after narrowing failed"
        );
    }
    // A remote that narrows correctly is called.
    let sock = d.join("good.sock");
    let others = restrict_peer(
        &sock,
        Some(
            json!({"scopes": ["read","input","task","control","admin","approve"], "actions": ["session.list"]}),
        ),
    );
    let f = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": sock.display().to_string()}),
    );
    ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "session.list", "forward_id": f["forward_id"]}),
    );
    assert_eq!(others.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn a_hosts_connection_stays_while_another_callers_forward_is_open_on_it() {
    let (rt, sock, _d) = start_daemon("revokehostkeep");
    let h = add(&rt, "r", "ok.example", json!({}));
    let mut mine = Client::connect(&sock).unwrap();
    let t = mine
        .call(
            "token.issue",
            json!({"label":"w","kind":"agent","subject":"w","scopes":["read","control"],"ttl_secs":600}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": t["token"]})).unwrap();
    c.call("host.connect", json!({"host_id": h})).unwrap();
    // The person opens a forward over the grant's connection.
    mine.call(
        "forward.socket",
        json!({"host_id": h, "remote_socket": "/tmp/mine.sock"}),
    )
    .unwrap();
    let out = mine
        .call("token.revoke", json!({"token_id": t["token_id"]}))
        .unwrap();
    assert_eq!(out["stopped"]["hosts_disconnected"], json!([]), "{out}");
    assert_eq!(out["stopped"]["hosts_kept"], json!([h]), "{out}");
    assert_eq!(
        mine.call("host.status", json!({"host_id": h})).unwrap()["state"],
        "connected"
    );
}
