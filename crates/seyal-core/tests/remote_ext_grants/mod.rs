//! F09 residual: revoke stops what a grant started; a forwarded remote socket is narrowed.
//! Shares the fake ssh and helpers of `remote_ext.rs`.
#![allow(
    unused_imports,
    reason = "the glob brings the parent's helpers; each use is by name"
)]

use super::*;

fn fake_master_socket(host: &str) -> PathBuf {
    log_lines(host)
        .into_iter()
        .find_map(|line| {
            line.split_whitespace()
                .find_map(|arg| arg.strip_prefix("ControlPath=").map(PathBuf::from))
        })
        .expect("the SSH fixture logged a managed socket")
}

#[test]
fn shutdown_reaps_an_ssh_master_even_while_connect_is_starting() {
    use std::{fs::OpenOptions, process::Command, time::Instant};

    let (r, _dir) = rt_in("shutdown-master-start");
    let host = "shutdown-start.example";
    let id = add(&r, "shutdown", host, json!({}));
    let fifo = fake_dir().join(format!("{host}.resume"));
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let _resume = OpenOptions::new()
        .read(true)
        .write(true)
        .open(fifo)
        .unwrap();
    let connecting = r.clone();
    let thread = thread::spawn(move || connecting.call("host.connect", json!({"host_id": id})));
    let marker = fake_dir().join(format!("{host}.started"));
    let deadline = Instant::now() + Duration::from_secs(10);
    let socket = loop {
        if let Ok(path) = std::fs::read_to_string(&marker)
            && let Some(path) = path.strip_suffix('\n')
        {
            break PathBuf::from(path);
        }
        assert!(
            Instant::now() < deadline,
            "master did not reach the startup barrier"
        );
        thread::yield_now();
    };
    let pid = std::fs::read_to_string(fake_dir().join(format!("{host}.master-pid"))).unwrap();
    let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
    assert!(rustix::process::test_kill_process(pid).is_ok());
    let report = r.shutdown(Duration::from_secs(5));
    assert_eq!(report.ssh_masters_pending, 0, "{report:?}");
    assert_eq!(thread.join().unwrap().unwrap_err().code, "shutting_down");
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    );
    assert!(!socket.exists());
}

#[test]
fn parallel_socket_forwards_keep_their_own_paths_and_failed_cancel_keeps_its_record() {
    use std::{fs::OpenOptions, io::Write, process::Command, time::Instant};

    let (r, dir) = rt_in("owned-forward-sockets");
    let host = "paused-forward.example";
    let first = add(&r, "first forward", host, json!({}));
    let second = add(&r, "second forward", "other-forward.example", json!({}));
    let grant = ok(
        &r,
        "token.issue",
        json!({"label":"forward fixture","kind":"agent","subject":"forward","scopes":["control"],"ttl_secs":60}),
    );
    let owner = grant["token_id"].as_str().unwrap().to_owned();
    as_token(&owner, || ok(&r, "host.connect", json!({"host_id": first})));
    ok(&r, "host.connect", json!({"host_id": second}));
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
    let opening = r.clone();
    let first_host = first.clone();
    let target_a = dir.join("a.sock");
    let target_b = dir.join("b.sock");
    std::fs::write(&target_a, []).unwrap();
    std::fs::write(&target_b, []).unwrap();
    let first_thread = thread::spawn(move || {
        as_token(&owner, || {
            opening.call(
                "forward.socket",
                json!({"host_id": first_host, "remote_socket":target_a}),
            )
        })
    });
    let marker = fake_dir().join(format!("{host}.started"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "forward did not reach the startup barrier"
        );
        thread::yield_now();
    }
    let b = ok(
        &r,
        "forward.socket",
        json!({"host_id": second, "remote_socket":target_b}),
    );
    resume.write_all(b"resume\n").unwrap();
    let a = first_thread.join().unwrap().unwrap();
    assert_ne!(a["socket"], b["socket"]);
    assert_eq!(
        std::fs::read_link(a["socket"].as_str().unwrap()).unwrap(),
        dir.join("a.sock")
    );
    assert_eq!(
        std::fs::read_link(b["socket"].as_str().unwrap()).unwrap(),
        dir.join("b.sock")
    );

    let reject = fake_dir().join(format!("{host}.reject-cancel"));
    std::fs::write(&reject, []).unwrap();
    let close = json!({"forward_id": a["forward_id"]});
    assert_eq!(code(&r, "forward.close", close.clone()), "forward_failed");
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        2
    );
    assert!(std::fs::read_link(a["socket"].as_str().unwrap()).is_ok());
    let revoke = || ok(&r, "token.revoke", json!({"token_id": grant["token_id"]}));
    assert_eq!(revoke()["stopped"]["hosts_kept"], json!([first]));
    std::fs::remove_file(reject).unwrap();
    let stopped = revoke();
    assert_eq!(
        stopped["stopped"]["forwards_closed"],
        json!([a["forward_id"]])
    );
    assert_eq!(stopped["stopped"]["hosts_disconnected"], json!([first]));
    assert!(std::fs::read_link(a["socket"].as_str().unwrap()).is_err());
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        1
    );
}

#[test]
fn retrying_a_cancel_after_its_reply_was_lost_retires_the_forward_record() {
    let (r, _dir) = rt_in("lost-cancel-reply");
    let name = "lost-cancel.example";
    let host = add(&r, "cancel fixture", name, json!({}));
    ok(&r, "host.connect", json!({"host_id": host}));
    let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let forward = ok(
        &r,
        "forward.open",
        json!({"host_id":host,"direction":"reverse","listen_port":port,"target_port":22}),
    );
    let lost = fake_dir().join(format!("{name}.lost-cancel-reply"));
    std::fs::write(&lost, "").unwrap();
    assert_eq!(
        code(
            &r,
            "forward.close",
            json!({"forward_id":forward["forward_id"]})
        ),
        "forward_failed"
    );
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        1
    );
    ok(
        &r,
        "forward.close",
        json!({"forward_id":forward["forward_id"]}),
    );
    assert!(
        ok(&r, "forward.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_zero_status_cancel_with_a_failure_diagnostic_keeps_the_forward_record() {
    let (r, _dir) = rt_in("zero-status-cancel-error");
    let name = "zero-cancel.example";
    let host = add(&r, "cancel fixture", name, json!({}));
    ok(&r, "host.connect", json!({"host_id": host}));
    let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let forward = ok(
        &r,
        "forward.open",
        json!({"host_id":host,"direction":"reverse","listen_port":port,"target_port":22}),
    );
    let failed = fake_dir().join(format!("{name}.zero-status-cancel-error"));
    std::fs::write(&failed, []).unwrap();
    assert_eq!(
        code(
            &r,
            "forward.close",
            json!({"forward_id":forward["forward_id"]}),
        ),
        "forward_failed"
    );
    assert_eq!(
        ok(&r, "forward.list", json!({})).as_array().unwrap().len(),
        1
    );
}

#[test]
fn a_forward_with_a_lost_reply_is_still_owned_and_can_be_revoked() {
    let (r, _dir) = rt_in("lost-forward-reply");
    let name = "lost-forward.example";
    let host = add(&r, "lost reply", name, json!({}));
    let grant = ok(
        &r,
        "token.issue",
        json!({"label":"fixture","kind":"agent","subject":name,"scopes":["control"],"ttl_secs":60}),
    );
    let lost = fake_dir().join(format!("{name}.lost-forward-reply"));
    let reject = fake_dir().join(format!("{name}.reject-cancel"));
    std::fs::write(&lost, []).unwrap();
    std::fs::write(&reject, []).unwrap();
    as_token(grant["token_id"].as_str().unwrap(), || {
        ok(&r, "host.connect", json!({"host_id":host}));
        assert_eq!(
            code(
                &r,
                "forward.socket",
                json!({"host_id":host,"remote_socket":"/tmp/lost.sock"})
            ),
            "outcome_uncertain"
        );
    });
    let list = ok(&r, "forward.list", json!({}));
    let path = list[0]["socket"].as_str().unwrap();
    assert!(std::fs::read_link(path).is_ok());
    std::fs::remove_file(lost).unwrap();
    std::fs::remove_file(reject).unwrap();
    let out = ok(&r, "token.revoke", json!({"token_id":grant["token_id"]}));
    assert_eq!(
        out["stopped"]["forwards_closed"],
        json!([list[0]["forward_id"]])
    );
    assert_eq!(out["stopped"]["hosts_disconnected"], json!([host]));
    assert!(std::fs::read_link(path).is_err());
}

#[test]
fn a_forward_exit_255_after_a_lost_reply_stays_owned_on_someone_elses_master() {
    let (r, _dir) = rt_in("lost-forward-255");
    let name = "forward-reply-255.example";
    let host = add(&r, "lost reply", name, json!({}));
    ok(&r, "host.connect", json!({"host_id":host}));
    let socket = fake_master_socket(name);
    let grant = ok(
        &r,
        "token.issue",
        json!({
            "label":"fixture","kind":"agent","subject":name,"scopes":["control"],"ttl_secs":60
        }),
    );
    let lost = fake_dir().join(format!("{name}.lost-forward-255"));
    let reject = fake_dir().join(format!("{name}.reject-cancel"));
    let listener = fake_dir().join(format!("{name}.forward-listener"));
    std::fs::write(&lost, []).unwrap();
    std::fs::write(&reject, []).unwrap();
    as_token(grant["token_id"].as_str().unwrap(), || {
        assert_eq!(
            code(
                &r,
                "forward.open",
                json!({
                    "host_id":host,"direction":"reverse","listen_port":49101,"target_port":3000
                })
            ),
            "outcome_uncertain"
        );
    });
    assert!(listener.exists());
    let forward = ok(&r, "forward.list", json!({}))[0]["forward_id"].clone();
    std::fs::remove_file(reject).unwrap();
    let out = ok(&r, "token.revoke", json!({"token_id":grant["token_id"]}));
    assert_eq!(out["stopped"]["forwards_closed"], json!([forward]));
    assert_eq!(out["stopped"]["hosts_disconnected"], json!([]));
    assert!(!listener.exists());
    assert!(socket.exists());
    assert_eq!(
        ok(&r, "host.status", json!({"host_id":host}))["state"],
        "connected"
    );
}

#[test]
fn paused_connect_does_not_hold_control_workers_needed_by_other_hosts() {
    use std::{fs::OpenOptions, io::Write, process::Command, sync::mpsc, time::Instant};

    let (r, socket, _dir) = start_daemon("control-pool");
    let host = "paused-control-pool.example";
    let id = add(&r, "paused", host, json!({}));
    let other = add(&r, "other", "unrelated-control.example", json!({}));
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
    let mut connector = Client::connect(&socket).unwrap();
    let connect_id = id.clone();
    let task = thread::spawn(move || {
        connector.call(
            "host.connect",
            json!({"host_id":connect_id,"timeout_ms":25000}),
        )
    });
    let marker = fake_dir().join(format!("{host}.started"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "connect did not reach the barrier"
        );
        thread::yield_now();
    }
    let (tx, rx) = mpsc::channel();
    let mut requests = Vec::new();
    for target in (0..8).map(|_| id.clone()).chain([other.clone()]) {
        let mut client = Client::connect(&socket).unwrap();
        let tx = tx.clone();
        requests.push(thread::spawn(move || {
            let reply = client.call("host.status", json!({"host_id":target}));
            let _ = tx.send((target, reply));
        }));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let replies: Vec<_> = (0..requests.len())
        .map_while(|_| {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()
        })
        .collect();
    resume.write_all(b"resume\n").unwrap();
    task.join().unwrap().unwrap();
    for request in requests {
        request.join().unwrap();
    }
    assert_eq!(replies.len(), 9, "control calls stalled behind connect");
    for (target, reply) in replies {
        if target == other {
            assert_eq!(reply.unwrap()["state"], "disconnected");
        } else {
            let e = reply.unwrap_err();
            assert!(
                matches!(e, seyal_core::client::ClientError::Service(ref e) if e.code == "busy" && e.message.contains("another SSH operation")),
                "{e}"
            );
        }
    }
}

#[test]
fn inconclusive_master_commands_preserve_the_socket_and_its_grant_owner() {
    let (r, _dir) = rt_in("master-control-failure");
    let host = "pending-master.example";
    let id = add(&r, "pending master", host, json!({"port": 2201}));
    let grant = ok(
        &r,
        "token.issue",
        json!({"label":"fixture","kind":"agent","subject":host,"scopes":["control"],"ttl_secs":60}),
    );
    as_token(grant["token_id"].as_str().unwrap(), || {
        ok(&r, "host.connect", json!({"host_id": id}));
    });
    let socket = fake_master_socket(host);
    let reject_check = fake_dir().join(format!("{host}.reject-check"));
    let reject_exit = fake_dir().join(format!("{host}.reject-exit"));
    let hold_exit = fake_dir().join(format!("{host}.hold-exit"));
    std::fs::write(&hold_exit, []).unwrap();
    assert_eq!(
        code(&r, "host.disconnect", json!({"host_id": id})),
        "remote_failed"
    );
    assert!(
        socket.exists(),
        "an exit acknowledgment does not retire the listener"
    );
    std::fs::remove_file(hold_exit).unwrap();
    std::fs::write(&reject_check, []).unwrap();
    assert_eq!(
        code(&r, "host.status", json!({"host_id": id})),
        "remote_failed"
    );
    assert_eq!(
        code(&r, "host.connect", json!({"host_id": id})),
        "remote_failed"
    );
    assert!(socket.exists());
    assert_eq!(
        log_lines(host)
            .iter()
            .filter(|line| line.contains("ControlMaster=yes"))
            .count(),
        1
    );

    std::fs::write(&reject_exit, []).unwrap();
    let revoke = || ok(&r, "token.revoke", json!({"token_id": grant["token_id"]}));
    let stopped = revoke();
    assert_eq!(stopped["stopped"]["hosts_disconnected"], json!([]));
    assert_eq!(stopped["stopped"]["hosts_kept"], json!([id]));
    assert_eq!(
        code(&r, "host.edit", json!({"host_id": id, "port": 2202})),
        "remote_failed"
    );
    assert_eq!(
        code(&r, "host.remove", json!({"host_id": id})),
        "remote_failed"
    );
    assert_eq!(ok(&r, "host.list", json!({}))[0]["port"], 2201);
    assert!(socket.exists());

    std::fs::remove_file(reject_exit).unwrap();
    assert_eq!(revoke()["stopped"]["hosts_disconnected"], json!([id]));
    assert!(!socket.exists());
    std::fs::remove_file(reject_check).unwrap();
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": id}))["state"],
        "disconnected"
    );
}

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
    // Ask the OS for a free port. The fake SSH transport does not bind it.
    let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let f = c
        .call(
            "forward.open",
            json!({"host_id": h, "direction": "local", "listen_port": port, "target_port": 3000}),
        )
        .unwrap();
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
fn revocation_during_master_start_cleans_up_cold_connections_and_reconnects() {
    use std::{
        fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, process::Command, sync::mpsc,
        time::Instant,
    };

    struct Resume(std::fs::File);
    impl Drop for Resume {
        fn drop(&mut self) {
            let _ = self.0.write_all(b"resume\n");
        }
    }

    for (host, reconnect) in [
        ("revoke-cold.example", false),
        ("revoke-reconnect.example", true),
    ] {
        let (r, _d) = rt_in(host);
        let id = add(&r, "race fixture", host, json!({}));
        if reconnect {
            ok(&r, "host.connect", json!({"host_id": id}));
            // Simulate a dead transport without letting a status probe clear the stale Up state.
            std::fs::remove_file(fake_master_socket(host)).unwrap();
        }
        let signal = fake_dir().join(format!("{host}.resume"));
        assert!(
            Command::new("mkfifo")
                .arg(&signal)
                .status()
                .unwrap()
                .success()
        );
        // Keep both ends open until the fake SSH process has opened its own reader.
        let reader = OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(&signal)
            .unwrap();
        let resume = Resume(OpenOptions::new().write(true).open(signal).unwrap());
        let token = ok(
            &r,
            "token.issue",
            json!({"label": "fixture", "kind": "agent", "subject": host, "scopes": ["control"], "hosts": [format!("profile/{id}")], "ttl_secs": 60}),
        );
        let owner = token["token_id"].as_str().unwrap().to_owned();
        let (tx, rx) = mpsc::channel();
        let connector = r.clone();
        let host_id = id.clone();
        let task = thread::spawn(move || {
            tx.send(as_token(&owner, || {
                connector.call("host.connect", json!({"host_id": host_id}))
            }))
            .unwrap();
        });
        let marker = fake_dir().join(format!("{host}.started"));
        let deadline = Instant::now() + Duration::from_secs(15);
        let socket = loop {
            if let Ok(path) = std::fs::read_to_string(&marker)
                && let Some(path) = path.strip_suffix('\n')
            {
                break PathBuf::from(path);
            }
            assert!(
                Instant::now() < deadline,
                "SSH master startup did not reach the barrier"
            );
            thread::yield_now();
        };
        drop(reader);
        assert!(
            !socket.exists(),
            "the paused child has not published its listener"
        );
        ok(&r, "token.revoke", json!({"token_id": token["token_id"]}));
        drop(resume);
        let error = rx
            .recv_timeout(Duration::from_secs(15))
            .expect("host connect must finish after revocation")
            .unwrap_err();
        assert_eq!(error.code, "denied");
        task.join().unwrap();
        assert!(
            !socket.exists(),
            "revocation must retire the master it started"
        );
        assert_eq!(
            ok(&r, "host.status", json!({"host_id": id}))["state"],
            "disconnected"
        );
    }
}

#[test]
fn revocation_leaves_a_replacement_master_on_the_same_profile_running() {
    let (r, _d) = rt_in("revocation-master-instance");
    let host = "replacement-master.example";
    let id = add(&r, "replacement fixture", host, json!({}));
    let token = ok(
        &r,
        "token.issue",
        json!({"label": "fixture", "kind": "agent", "subject": "fixture", "scopes": ["control"], "hosts": [format!("profile/{id}")], "ttl_secs": 60}),
    );
    as_token(token["token_id"].as_str().unwrap(), || {
        ok(&r, "host.connect", json!({"host_id": id}))
    });
    // Reconnect without publishing a Down state that could prune the old ownership record.
    std::fs::remove_file(fake_master_socket(host)).unwrap();
    ok(&r, "host.connect", json!({"host_id": id}));
    let revoked = ok(&r, "token.revoke", json!({"token_id": token["token_id"]}));
    assert_eq!(revoked["stopped"]["hosts_disconnected"], json!([]));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": id}))["state"],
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
        assert_eq!(e.code, "denied", "{e:?}");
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
