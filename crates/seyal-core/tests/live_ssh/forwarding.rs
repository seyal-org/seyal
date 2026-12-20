use super::*;

#[test]
fn killing_the_daemon_closes_a_real_ssh_master_and_its_forward() {
    struct RetireFixture<'a> {
        config: &'a Path,
        socket: &'a Path,
        armed: bool,
    }
    impl Drop for RetireFixture<'_> {
        fn drop(&mut self) {
            if self.armed {
                let _ = Command::new("ssh")
                    .arg("-F")
                    .arg(self.config)
                    .arg("-S")
                    .arg(self.socket)
                    .args(["-o", "ConnectTimeout=1", "-O", "exit", "--", "lifelinebox"])
                    .output();
            }
            let _ = std::fs::remove_file(self.socket);
            if let Some(parent) = self.socket.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }

    let l = need_live!();
    let sock = common::unique_dir("ssh-parent-exit").join("core.sock");
    let mut daemon = common::Daemon {
        child: Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&sock)
            .env("SEYAL_SSH", l.dir.join("ssh"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        extra: vec![],
    };
    common::wait_ready(&sock);
    let mut client = seyal_core::client::Client::connect(&sock).unwrap();
    let profile = client
        .call(
            "host.add",
            json!({"host":"lifelinebox","label":"lifeline fixture"}),
        )
        .unwrap();
    let host_id = &profile["host_id"];
    client
        .call("host.connect", json!({"host_id":host_id}))
        .unwrap();
    let master_pid: i64 = std::fs::read_to_string(l.dir.join("lifeline-master-pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let ctl = PathBuf::from(
        std::fs::read_to_string(l.dir.join("lifeline-socket"))
            .unwrap()
            .trim(),
    );
    let config = l.dir.join("config");
    let mut cleanup = RetireFixture {
        config: &config,
        socket: &ctl,
        armed: true,
    };
    assert!(ctl.exists());
    let port = (0..20)
        .find_map(|_| {
            let port = free_port();
            match client.call(
                "forward.open",
                json!({"host_id":host_id,"direction":"local","listen_port":port,"target_port":22}),
            ) {
                Ok(_) => Some(port),
                Err(seyal_core::client::ClientError::Service(e))
                    if matches!(e.code.as_str(), "port_in_use" | "forward_failed") =>
                {
                    None
                }
                Err(e) => panic!("forward.open: {e}"),
            }
        })
        .expect("a local port for the forwarding test");
    assert_forwarded_ssh_banner(port);

    daemon.kill().unwrap();
    assert!(!daemon.wait().unwrap().success());
    let pid_text = master_pid.to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let state = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid_text])
            .output()
            .unwrap();
        let exited = !state.status.success()
            || String::from_utf8_lossy(&state.stdout)
                .trim_start()
                .starts_with('Z');
        let forwarding = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(100),
        )
        .is_ok();
        if exited && !forwarding {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "master or forward survived the daemon"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let probe = Command::new("ssh")
        .arg("-F")
        .arg(&config)
        .arg("-S")
        .arg(&ctl)
        .args(["-O", "check", "--", "lifelinebox"])
        .output()
        .unwrap();
    assert!(
        !probe.status.success(),
        "the old control socket still answers"
    );
    cleanup.armed = false;
}

#[test]
fn live_check_copy_forward_and_ports() {
    let l = need_live!();
    let (r, d) = rt("ops");
    let h = add(&r, "ops", "livebox", json!({}));
    // host.check against a real host: link/trust/auth/platform pass; seyald is not installed.
    let v = ok(&r, "host.check", json!({"host_id": h}));
    let find = |n: &str| {
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["check"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(find("link")["ok"], true);
    assert_eq!(find("host_trust")["ok"], true);
    assert_eq!(find("authentication")["ok"], true);
    assert_eq!(find("platform")["ok"], true);
    assert_eq!(find("seyald_installed")["ok"], false);
    // No surprise installation.
    assert_eq!(remote(l, "command -v seyald || echo none"), "none");

    ok(&r, "host.connect", json!({"host_id": h}));

    // Bridge: hostile params arrive intact through the remote login shell.
    let nasty = "'; touch /tmp/pwned; echo '$(id)";
    let v = ok(
        &r,
        "host.api",
        json!({"host_id": h, "method": "session.list", "params": {"x": nasty}}),
    );
    assert_eq!(v["params"]["x"], nasty);
    assert_eq!(remote(l, "ls /tmp/pwned 2>&1 | grep -c 'No such'"), "1");
    assert_eq!(
        code(&r, "host.api", json!({"host_id": h, "method": "host.exec"})),
        "unsupported"
    );

    // Resumable verified copy through real ssh into the container.
    let src = d.join("big.bin");
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let dst = "/home/tester/up load.bin";
    let p = |extra: Value| {
        let mut v = json!({"host_id": h, "local_path": src, "remote_path": dst});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v
    };
    assert_eq!(
        ok(&r, "host.copy_to", p(json!({"max_bytes": 100_000})))["complete"],
        false
    );
    let b = ok(&r, "host.copy_to", p(json!({})));
    assert_eq!(
        (
            b["complete"].clone(),
            b["resumed_from"].clone(),
            b["verified"].clone()
        ),
        (json!(true), json!(100_000), json!(true))
    );
    assert_eq!(code(&r, "host.copy_to", p(json!({}))), "copy_failed");
    let want = sh("shasum", &["-a", "256", src.to_str().unwrap()]).unwrap();
    let got = remote(l, "sha256sum '/home/tester/up load.bin'");
    assert_eq!(
        want.split_whitespace().next(),
        got.split_whitespace().next()
    );
    let back = d.join("back.bin");
    let v = ok(
        &r,
        "host.copy_from",
        json!({"host_id": h, "remote_path": dst, "local_path": back}),
    );
    assert_eq!(v["verified"], true);
    assert_eq!(std::fs::read(&back).unwrap(), data);

    // Local forward to the container's sshd banner.
    let (lp, f) = open_forward(
        &r,
        json!({"host_id": h, "direction": "local", "target_port": 22}),
    );
    assert_eq!(f["listen"], format!("127.0.0.1:{lp}"));
    let mut s = TcpStream::connect(("127.0.0.1", lp)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut b = [0u8; 8];
    s.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"SSH-2.0-");
    assert_eq!(
        code(
            &r,
            "forward.open",
            json!({"host_id": h, "direction": "local", "listen_port": lp, "target_port": 22})
        ),
        "conflict"
    );

    // Reverse forward: the container reaches a local listener.
    let local = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let lport = local.local_addr().unwrap().port();
    let (rp, rev) = open_forward(
        &r,
        json!({"host_id": h, "direction": "reverse", "target_port": lport}),
    );
    let t = std::thread::spawn(move || {
        let (mut c, _) = local.accept().unwrap();
        c.write_all(b"from-local").unwrap();
    });
    let got = remote(
        l,
        &format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{rp} && head -c 10 <&3'"),
    );
    assert_eq!(got, "from-local");
    t.join().unwrap();

    // Remote port discovery sees sshd on 22 (owned/visible via ss in the container).
    let ports = ok(&r, "host.ports", json!({"host_id": h}));
    assert!(ports.to_string().contains("22"), "{ports}");

    // Forward socket: a unix socket in the container, 0700 dir / 0600 socket locally.
    remote(
        l,
        "(nohup socat UNIX-LISTEN:/tmp/echo.sock,fork,mode=777 EXEC:cat >/dev/null 2>&1 &) ; \
         i=0; while [ ! -S /tmp/echo.sock ] && [ $i -lt 600 ]; do i=$((i+1)); sleep 0.1; done",
    );
    let fs = ok(
        &r,
        "forward.socket",
        json!({"host_id": h, "remote_socket": "/tmp/echo.sock"}),
    );
    let sp = PathBuf::from(fs["socket"].as_str().unwrap());
    assert_eq!(
        std::fs::metadata(&sp).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(sp.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let mut u = UnixStream::connect(&sp).unwrap();
    u.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    u.write_all(b"ping").unwrap();
    let mut b = [0u8; 4];
    u.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"ping");
    ok(&r, "forward.close", json!({"forward_id": fs["forward_id"]}));
    assert!(std::fs::symlink_metadata(&sp).is_err());

    // Disconnect closes every forward it owns; the local port stops listening.
    ok(&r, "host.disconnect", json!({"host_id": h}));
    assert!(
        ok(&r, "forward.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty()
    );
    let _ = rev;
    // The listener is gone once the connection is refused (observed, with a failure deadline).
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while TcpStream::connect(("127.0.0.1", lp)).is_ok() {
        assert!(
            std::time::Instant::now() < end,
            "port {lp} still listening after host.disconnect"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = Path::new("");
}

#[test]
fn live_connection_loss_closes_forwards_and_reconnect_is_independent() {
    let l = need_live!();
    let (r, _d) = rt("loss");
    // A keepalive value unique to this process: the pkill below must match only this test's own
    // ssh master, almost never one of a concurrent run of the same test (another checkout, another job).
    let ka = 100 + std::process::id() % 200; // 100..=299 (profiles cap keepalive at 300)
    let a = add(&r, "a", "livebox", json!({"keepalive_secs": ka}));
    let b = add(
        &r,
        "b",
        "127.0.0.1",
        json!({"port": l.port, "user": "tester", "identity_file": l.dir.join("id").display().to_string()}),
    );
    ok(&r, "host.connect", json!({"host_id": a}));
    ok(&r, "host.connect", json!({"host_id": b}));
    let (lp, _) = open_forward(
        &r,
        json!({"host_id": a, "direction": "local", "target_port": 22}),
    );
    // Network loss for `a` only: its private ssh master (the one with the unique keepalive
    // value) dies; b's master and every other test's connection are untouched.
    assert!(
        Command::new("pkill")
            .args(["-f", &format!("ServerAliveInterval={ka} .*ControlMaster")])
            .status()
            .unwrap()
            .success()
    );
    let mut gone = false;
    for _ in 0..40 {
        ok(&r, "schedule.tick", json!({}));
        let hosts = ok(&r, "host.list", json!({}));
        if hosts
            .as_array()
            .unwrap()
            .iter()
            .any(|host| host["host_id"] == a && host["state"] == "failed")
        {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(gone, "connection loss was not detected");
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": b}))["state"],
        "connected"
    );
    assert!(
        ok(&r, "forward.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty(),
        "forwards die with the connection"
    );
    // The listener is gone once the connection is refused (observed, with a failure deadline).
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while TcpStream::connect(("127.0.0.1", lp)).is_ok() {
        assert!(
            std::time::Instant::now() < end,
            "port {lp} still listening after host.disconnect"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let (down, up) = (a.clone(), b.clone());
    // Reconnect the dropped one; the other is untouched and still works.
    ok(&r, "host.connect", json!({"host_id": down}));
    assert_eq!(
        ok(
            &r,
            "host.exec",
            json!({"host_id": up, "command": "echo ok"})
        )["stdout"]
            .as_str()
            .unwrap()
            .trim(),
        "ok"
    );
    assert_eq!(
        ok(
            &r,
            "host.exec",
            json!({"host_id": down, "command": "echo ok"})
        )["stdout"]
            .as_str()
            .unwrap()
            .trim(),
        "ok"
    );
}
