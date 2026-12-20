//! Live ssh: seyal-core against a REAL sshd in a docker container (key auth, loopback port).
//! Skips cleanly when docker (or the image build) is unavailable. The real `ssh` client runs
//! through a tiny wrapper (SEYAL_SSH) that only adds `-F <config>` so the test controls
//! known_hosts and aliases without touching the user's ~/.ssh.
mod common;

use std::{
    io::{Read, Write},
    net::TcpStream,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, OnceLock},
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const IMAGE: &str = "seyal-live-sshd:1";
const DOCKERFILE: &str = r#"FROM ubuntu:24.04
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server iproute2 socat >/dev/null \
 && mkdir -p /run/sshd && ssh-keygen -A && useradd -m -s /bin/bash tester \
 && mkdir -p /home/tester/.ssh && chmod 700 /home/tester/.ssh && chown tester /home/tester/.ssh \
 && printf '#!/bin/sh\ncase "$1" in core.info) echo "{\\"protocol\\":1,\\"min_protocol\\":1,\\"version\\":\\"x\\",\\"features\\":[]}";; *) printf "{\\"method\\":\\"%%s\\",\\"params\\":%%s}" "$1" "$2";; esac\n' > /usr/local/bin/seyalctl && chmod 755 /usr/local/bin/seyalctl \
 && printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAuthentication yes\nAllowTcpForwarding yes\nAllowStreamLocalForwarding yes\nAllowAgentForwarding yes\n' >> /etc/ssh/sshd_config
"#;

struct Live {
    dir: PathBuf,
    port: u16,
    cname: String,
}
impl Drop for Live {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.cname])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn live() -> Option<&'static Live> {
    static L: OnceLock<Option<Live>> = OnceLock::new();
    L.get_or_init(setup).as_ref()
}

fn setup() -> Option<Live> {
    sh("docker", &["info"])?;
    if sh("docker", &["image", "inspect", IMAGE]).is_none() {
        let mut c = Command::new("docker")
            .args(["build", "-q", "-t", IMAGE, "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        c.stdin.take()?.write_all(DOCKERFILE.as_bytes()).ok()?;
        if !c.wait().ok()?.success() {
            return None;
        }
    }
    let dir = std::env::temp_dir().join(format!("sylive-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let key = dir.join("id");
    sh(
        "ssh-keygen",
        &["-q", "-t", "ed25519", "-N", "", "-f", key.to_str()?],
    )?;
    sh(
        "ssh-keygen",
        &[
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-f",
            dir.join("other").to_str()?,
        ],
    )?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let cname = format!("seyal-live-{}-{nonce}", std::process::id());
    sh(
        "docker",
        &[
            "run",
            "-d",
            "--rm",
            "--name",
            &cname,
            "--cidfile",
            &format!("{}/live-ssh.cid", std::env::var("SEYAL_TEST_ROOT").ok()?),
            "-p",
            "127.0.0.1::22",
            IMAGE,
            "/usr/sbin/sshd",
            "-D",
            "-e",
            // Thirteen tests connect at once: the default unauthenticated-connection throttle
            // (10:30:100) would drop some at random and fail them for reasons unrelated to Seyal.
            "-o",
            "MaxStartups=100:30:200",
        ],
    )?;
    // Own only the container created by this invocation, including setup failures below.
    let mut live = Live {
        dir: dir.clone(),
        port: 0,
        cname: cname.clone(),
    };
    let mapped = sh("docker", &["port", &cname, "22/tcp"])?;
    let port: u16 = mapped.lines().next()?.rsplit(':').next()?.parse().ok()?;
    live.port = port;
    sh(
        "docker",
        &[
            "cp",
            dir.join("id.pub").to_str()?,
            &format!("{cname}:/home/tester/.ssh/authorized_keys"),
        ],
    )?;
    sh(
        "docker",
        &[
            "exec",
            &cname,
            "sh",
            "-c",
            "chown tester /home/tester/.ssh/authorized_keys && chmod 600 /home/tester/.ssh/authorized_keys",
        ],
    )?;
    // wait for sshd and collect its host key
    let mut kh = String::new();
    for _ in 0..50 {
        if let Some(k) = sh(
            "ssh-keyscan",
            &[
                "-T",
                "2",
                "-p",
                &port.to_string(),
                "-t",
                "ed25519",
                "127.0.0.1",
            ],
        ) && k.contains("ssh-ed25519")
        {
            kh = k;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if kh.is_empty() {
        return None;
    }
    std::fs::write(dir.join("known_hosts"), format!("{kh}\n")).ok()?;
    // a forged key for the same endpoint, used for the host-key-mismatch test
    let other_pub = std::fs::read_to_string(dir.join("other.pub")).ok()?;
    let ktype_key: Vec<&str> = other_pub.split_whitespace().take(2).collect();
    std::fs::write(
        dir.join("known_hosts_forged"),
        format!("[127.0.0.1]:{port} {}\n", ktype_key.join(" ")),
    )
    .ok()?;
    // an endpoint whose key nobody has ever approved: the known_hosts file is empty
    std::fs::write(dir.join("known_hosts_empty"), "").ok()?;
    std::fs::write(dir.join("known_hosts_resolution"), "").ok()?;
    let conf = |name: &str, kh: &str| {
        format!(
            "Host {name}\n  HostName 127.0.0.1\n  Port {port}\n  User tester\n  IdentityFile {}\n  IdentitiesOnly yes\n  UserKnownHostsFile {}\n  StrictHostKeyChecking yes\n  LogLevel ERROR\n",
            key.display(),
            dir.join(kh).display()
        )
    };
    std::fs::write(
        dir.join("config"),
        conf("livebox", "known_hosts")
            + &conf("lifelinebox", "known_hosts")
            + &conf("paneeditbox", "known_hosts")
            + "  ControlMaster auto\n  ControlPersist 60\n  ConnectTimeout 3\n"
            + &conf("forkbox", "known_hosts")
            + "  ForkAfterAuthentication yes\n  ControlMaster auto\n  ControlPersist 60\n"
            + &conf("freepanebox", "known_hosts")
            + "  ControlMaster auto\n  ControlPersist 60\n  ControlPath freepane.sock\n"
            + &conf("forgedbox", "known_hosts_forged")
            + &conf("unknownbox", "known_hosts_empty")
            + &conf("resolutionbox", "known_hosts_resolution")
            // ssh's own default policy (ask), which BatchMode turns into a refusal.
            + &conf("askbox", "known_hosts_empty").replace("  StrictHostKeyChecking yes\n", "")
            + &format!(
                "Host 127.0.0.1\n  UserKnownHostsFile {}\n  StrictHostKeyChecking yes\n  LogLevel ERROR\n",
                dir.join("known_hosts").display()
            ),
    )
    .ok()?;
    let wrap = dir.join("ssh");
    std::fs::write(
        &wrap,
        format!(
            r#"#!/bin/sh
root="{}"
case " $* " in
  *" -- freepanebox ") cd "$root" || exit 1;;
  *" -- lifelinebox "*)
    for arg do
      case "$arg" in
        ControlPath=*) printf '%s\n' "${{arg#ControlPath=}}" > "$root/lifeline-socket";;
        ControlMaster=yes) printf '%s\n' "$$" > "$root/lifeline-master-pid";;
      esac
    done;;
  *" -- paneeditbox "*)
    for arg do
      case "$arg" in
        ControlPath=*) printf '%s\n' "${{arg#ControlPath=}}" > "$root/pane-socket";;
        ControlMaster=yes) printf '%s\n' "$$" > "$root/pane-master-pid";;
      esac
    done
    case " $* " in
      *" -O exit "*)
        if [ -f "$root/reject-pane-exit" ]; then
          echo "fixture: control exit could not be sent" >&2
          exit 255
        fi
        if [ -f "$root/pause-pane-exit" ]; then
          : > "$root/pane-exit-started"
          while [ -f "$root/pause-pane-exit" ]; do sleep 0.02; done
        fi;;
    esac;;
esac
exec ssh -F "$root/config" "$@"
"#,
            dir.display(),
        ),
    )
    .ok()?;
    std::fs::set_permissions(&wrap, std::fs::Permissions::from_mode(0o755)).ok()?;
    // SAFETY: set once inside OnceLock initialisation before any test uses it.
    unsafe { std::env::set_var("SEYAL_SSH", &wrap) };
    Some(live)
}

macro_rules! need_live {
    () => {
        match live() {
            Some(l) => l,
            None => {
                common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
                return;
            }
        }
    };
}

#[path = "live_ssh/fork_after_authentication.rs"]
mod fork_after_authentication;

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("sylr-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn add(r: &Arc<Runtime>, label: &str, host: &str, extra: Value) -> String {
    let mut p = json!({"label": label, "host": host});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    ok(r, "host.add", p)["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}
/// Opens a local forward on a port nobody holds right now, trying another when another process
/// takes it between the probe and the open (the machine is shared). Returns the port and the answer.
fn open_forward(r: &Arc<Runtime>, params: Value) -> (u16, Value) {
    let mut last = String::new();
    for _ in 0..20 {
        let p = free_port();
        let mut q = params.clone();
        q["listen_port"] = json!(p);
        match r.call("forward.open", q) {
            Ok(v) => return (p, v),
            Err(e) if e.code == "port_in_use" => last = format!("{}: {}", e.code, e.message),
            // Another process can take the port after the runtime's own probe and before ssh binds
            // it (or, for a reverse forward, the remote side can hold it): ssh then refuses.
            Err(e) if e.code == "forward_failed" => last = format!("{}: {}", e.code, e.message),
            Err(e) => panic!("forward.open: {} {}", e.code, e.message),
        }
    }
    panic!("forward.open: no free port after 20 tries; last error: {last}");
}

fn assert_forwarded_ssh_banner(port: u16) {
    let mut stream = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(3),
    )
    .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut prefix = [0; 4];
    stream.read_exact(&mut prefix).unwrap();
    assert_eq!(&prefix, b"SSH-");
}

fn free_port() -> u16 {
    // Unique within this process (tests run in parallel) and free at the OS level.
    static USED: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    loop {
        let p = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut u = USED.lock().unwrap();
        if !u.contains(&p) {
            u.push(p);
            return p;
        }
    }
}
fn remote(l: &Live, script: &str) -> String {
    sh("docker", &["exec", &l.cname, "sh", "-c", script]).unwrap_or_default()
}

#[test]
fn live_connect_exec_reuse_and_user_config() {
    let _l = need_live!();
    let (r, _d) = rt("conn");
    // "livebox" exists only in the user's ssh config: Seyal must honor it.
    let h = add(&r, "live", "livebox", json!({"keepalive_secs": 20}));
    let c = ok(&r, "host.connect", json!({"host_id": h}));
    assert_eq!(c["state"], "connected");
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "id -un; echo err >&2; exit 3"}),
    );
    assert_eq!(o["status"], 3);
    assert_eq!(o["stdout"].as_str().unwrap().trim(), "tester");
    // Agent forwarding is off by default: the remote sees no SSH_AUTH_SOCK.
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo \"[${SSH_AUTH_SOCK}]\""}),
    );
    assert_eq!(o["stdout"].as_str().unwrap().trim(), "[]");
    ok(&r, "host.disconnect", json!({"host_id": h}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "disconnected"
    );
}

#[test]
fn live_ssh_sessions_reuse_only_the_master_for_their_connection_settings() {
    let l = need_live!();
    let (r, _d) = rt("pane-profile");
    let host = "paneeditbox";
    let id = add(&r, "pane profile", host, json!({}));
    let open = || {
        ok(
            &r,
            "remote.open_session",
            json!({"host": host, "host_id": id}),
        )["session"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let interactive = |session: &str| {
        ok(
            &r,
            "session.send_text",
            json!({"session": session, "text": "printf 'PANE_%s\\n' READY\r"}),
        );
        let ready = ok(
            &r,
            "session.wait",
            json!({"session": session, "contains": "PANE_READY", "timeout_ms": 10_000}),
        );
        assert_eq!(ready["matched"], true, "{ready}");
    };
    let socket = || {
        PathBuf::from(
            std::fs::read_to_string(l.dir.join("pane-socket"))
                .unwrap()
                .trim(),
        )
    };

    let free_socket = l.dir.join("freepane.sock");
    let free = ok(&r, "remote.open_session", json!({"host": "freepanebox"}));
    interactive(free["session"].as_str().unwrap());
    assert!(
        !free_socket.exists(),
        "a free-form pane must not start a master from the SSH config"
    );
    ok(&r, "session.close", json!({"session": free["session"]}));

    // Both commands inherit a config that asks for an automatic persistent master.
    // They can connect directly without ever listening on Seyal's private control path.
    let checked = ok(&r, "host.check", json!({"host_id": id}));
    for name in ["link", "host_trust", "authentication"] {
        assert!(
            checked["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["check"] == name && check["ok"] == true),
            "{checked}"
        );
    }
    let check_socket = socket();
    assert!(
        !check_socket.exists(),
        "a disconnected check created a master"
    );
    let command = ok(&r, "host.exec", json!({"host_id": id, "command": "whoami"}));
    assert_eq!(command["stdout"].as_str().unwrap().trim(), "tester");
    assert!(
        !check_socket.exists(),
        "a disconnected command created a master"
    );
    let edited = ok(&r, "host.edit", json!({"host_id": id, "port": l.port}));
    assert_eq!(edited["disconnected_for_edit"], false);
    assert!(
        !check_socket.exists(),
        "the edit stranded the old control socket"
    );

    let cold = open();
    interactive(&cold);
    let old_socket = socket();
    assert!(!old_socket.exists(), "the pane must not create a master");
    ok(&r, "session.close", json!({"session": cold}));
    ok(&r, "host.connect", json!({"host_id": id}));
    assert!(old_socket.exists(), "Core owns a live master");
    let warm = open();
    interactive(&warm);
    assert_eq!(socket(), old_socket);

    // Pause retirement and verify the new profile is published only after the old master exits.
    // The new endpoint is reserved locally so it cannot be an sshd.
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let new_port = other.local_addr().unwrap().port();
    let competing = add(&r, "competing profile", host, json!({}));
    struct ResumeMasterExit(PathBuf);
    impl Drop for ResumeMasterExit {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    std::thread::scope(|s| {
        let hold = ResumeMasterExit(l.dir.join("pause-pane-exit"));
        std::fs::write(&hold.0, "").unwrap();
        let edit = s.spawn(|| {
            ok(
                &r,
                "host.edit",
                json!({"host_id": id, "port": new_port, "label": "renamed profile"}),
            )
        });
        let started = l.dir.join("pane-exit-started");
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while !started.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let old_alive = old_socket.exists();
        let hosts = ok(&r, "host.list", json!({}));
        assert!(started.exists());
        assert_eq!(hosts[0]["port"], l.port);
        assert_eq!(hosts[0]["state"], "connected");
        assert_eq!(
            code(
                &r,
                "host.edit",
                json!({"host_id": competing, "label":"renamed profile"})
            ),
            "conflict"
        );
        assert_eq!(
            code(
                &r,
                "host.add",
                json!({"host": host, "label":"renamed profile"})
            ),
            "conflict"
        );
        drop(hold);
        let edited = edit.join().unwrap();
        assert_eq!(edited["port"], new_port);
        assert_eq!(edited["label"], "renamed profile");
        assert_eq!(edited["state"], "disconnected");
        let changed = open();
        let ended = ok(
            &r,
            "session.wait",
            json!({"session": changed, "until_exit": true, "timeout_ms": 6000}),
        );
        let new_socket = socket();
        assert!(
            started.exists() && old_alive,
            "the old master must still be live during the edit"
        );
        assert_ne!(new_socket, old_socket);
        assert_eq!(
            ended["exit_code"], 255,
            "the new endpoint cannot supply a shell: {ended}"
        );
    });
    // The warm pane used the master that Core just retired. A direct connection would stay open.
    let ended = ok(
        &r,
        "session.wait",
        json!({"session": warm, "until_exit": true, "timeout_ms": 10_000}),
    );
    assert_eq!(ended["timed_out"], false, "{ended}");

    ok(&r, "host.edit", json!({"host_id": id, "port": l.port}));
    ok(&r, "host.connect", json!({"host_id": id}));
    let (forward_port, forward) = open_forward(
        &r,
        json!({"host_id":id,"direction":"local","target_port":22}),
    );
    assert_forwarded_ssh_banner(forward_port);
    let master_pid: i32 = std::fs::read_to_string(l.dir.join("pane-master-pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(socket().exists());
    let reject = ResumeMasterExit(l.dir.join("reject-pane-exit"));
    std::fs::write(&reject.0, "").unwrap();
    assert_eq!(
        code(
            &r,
            "host.edit",
            json!({"host_id": id, "port": new_port, "label": "released label"})
        ),
        "remote_failed"
    );
    assert!(socket().exists());
    assert_eq!(
        ok(&r, "forward.list", json!({}))[0]["forward_id"],
        forward["forward_id"]
    );
    assert_forwarded_ssh_banner(forward_port);
    assert_eq!(
        ok(
            &r,
            "host.edit",
            json!({"host_id": competing, "label": "released label"})
        )["label"],
        "released label"
    );
    let report = r.shutdown(Duration::from_secs(5));
    assert_eq!(report.ssh_masters_stopped, 1, "{report:?}");
    assert_eq!(report.ssh_masters_pending, 0, "{report:?}");
    assert!(!socket().exists());
    let pid = rustix::process::Pid::from_raw(master_pid).unwrap();
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    );
}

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
fn live_agent_forwarding_needs_opt_in() {
    let _l = need_live!();
    let (r, d) = rt("agent");
    // A throwaway agent holding the test key.
    let sock = d.join("agent.sock");
    let ag = Command::new("ssh-agent")
        .args(["-D", "-a"])
        .arg(&sock)
        .stdout(Stdio::null())
        .spawn();
    let Ok(mut ag) = ag else { return };
    for _ in 0..50 {
        if sock.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let h = add(&r, "fwd", "livebox", json!({"forward_agent": true}));
    // SAFETY: this test is the only one touching SSH_AUTH_SOCK; read by child ssh at spawn.
    unsafe { std::env::set_var("SSH_AUTH_SOCK", &sock) };
    ok(&r, "host.connect", json!({"host_id": h}));
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo \"[${SSH_AUTH_SOCK}]\""}),
    );
    assert!(o["stdout"].as_str().unwrap().contains("/tmp/ssh-"), "{o}");
    // Revoking drops the connection; the next one has no agent.
    let e = ok(
        &r,
        "host.edit",
        json!({"host_id": h, "forward_agent": false}),
    );
    assert_eq!(e["disconnected_for_edit"], true);
    ok(&r, "host.connect", json!({"host_id": h}));
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": h, "command": "echo \"[${SSH_AUTH_SOCK}]\""}),
    );
    assert_eq!(o["stdout"].as_str().unwrap().trim(), "[]");
    let _ = ag.kill();
}

#[test]
fn live_auth_and_host_key_failures_are_classified_and_not_retried() {
    let l = need_live!();
    let (r, _d) = rt("auth");
    // Wrong identity file → auth_failed, then no silent retry.
    let bad = add(
        &r,
        "badkey",
        "127.0.0.1",
        json!({"port": l.port, "user": "tester", "identity_file": l.dir.join("other").display().to_string()}),
    );
    assert_eq!(
        code(&r, "host.connect", json!({"host_id": bad})),
        "auth_failed"
    );
    let e = r
        .call("host.exec", json!({"host_id": bad, "command": "true"}))
        .unwrap_err();
    assert_eq!(e.code, "auth_failed");
    assert!(e.message.contains("force:true"));
    // A healthy second host is unaffected by the first one's failure.
    let good = add(
        &r,
        "good",
        "127.0.0.1",
        json!({"port": l.port, "user": "tester",
        "identity_file": l.dir.join("id").display().to_string()}),
    );
    ok(&r, "host.connect", json!({"host_id": good}));
    let st: Vec<_> = ok(&r, "host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["state"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(st, ["auth_failed", "connected"]);
    // Auth failure shows in host.check without an exception.
    let v = ok(&r, "host.check", json!({"host_id": bad, "force": true}));
    assert_eq!(v["ok"], false);
    // Reconnecting `good` doesn't touch `bad`.
    ok(&r, "host.disconnect", json!({"host_id": good}));
    ok(&r, "host.connect", json!({"host_id": good}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": bad}))["state"],
        "auth_failed"
    );
}

#[test]
fn live_host_key_mismatch_is_refused() {
    let _l = need_live!();
    let (r, _d) = rt("hostkey");
    let h = add(&r, "forged", "forgedbox", json!({}));
    let e = r.call("host.connect", json!({"host_id": h})).unwrap_err();
    assert_eq!(e.code, "host_key", "{e:?}");
    let v = ok(&r, "host.check", json!({"host_id": h, "force": true}));
    let trust = v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check"] == "host_trust")
        .unwrap()
        .clone();
    assert_eq!(trust["ok"], false);
    // Not retried without force.
    let e = r
        .call("host.exec", json!({"host_id": h, "command": "true"}))
        .unwrap_err();
    assert_eq!(e.code, "host_key");
}

#[test]
fn live_unknown_host_key_is_refused_and_nothing_is_added_to_known_hosts() {
    let l = need_live!();
    let (r, _d) = rt("unknownkey");
    let h = add(&r, "unk", "unknownbox", json!({}));
    let e = r.call("host.connect", json!({"host_id": h})).unwrap_err();
    assert_eq!(e.code, "host_key", "{e:?}");
    let e = r
        .call("host.exec", json!({"host_id": h, "command": "true"}))
        .unwrap_err();
    assert_eq!(e.code, "host_key");
    assert!(e.message.contains("force:true"), "{}", e.message);
    // Seyal trusted nothing on the user's behalf: the user's known_hosts file is still empty.
    assert_eq!(
        std::fs::read_to_string(l.dir.join("known_hosts_empty")).unwrap(),
        ""
    );
}

#[test]
fn live_unknown_host_key_succeeds_after_explicit_known_hosts_resolution() {
    let l = need_live!();
    let (r, _d) = rt("trustresolve");
    let h = add(&r, "resolve", "resolutionbox", json!({}));
    let e = r.call("host.connect", json!({"host_id": h})).unwrap_err();
    assert_eq!(e.code, "host_key", "{e:?}");
    let approved = std::fs::read_to_string(l.dir.join("known_hosts")).unwrap();
    std::fs::write(l.dir.join("known_hosts_resolution"), approved).unwrap();
    ok(&r, "host.connect", json!({"host_id": h, "force": true}));
}

#[test]
fn live_unknown_host_key_under_ssh_defaults_fails_closed_too() {
    let l = need_live!();
    let (r, _d) = rt("askkey");
    let h = add(&r, "ask", "askbox", json!({}));
    let e = r.call("host.connect", json!({"host_id": h})).unwrap_err();
    assert_eq!(e.code, "host_key", "{e:?}");
    assert_eq!(
        std::fs::read_to_string(l.dir.join("known_hosts_empty")).unwrap(),
        "",
        "nothing was trusted automatically"
    );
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

#[test]
fn live_port_discovery_reports_process_owner() {
    let l = need_live!();
    let (r, _d) = rt("ports");
    let h = add(&r, "p", "livebox", json!({}));
    remote(
        l,
        "su tester -c 'nohup socat TCP-LISTEN:34567,bind=127.0.0.1,fork EXEC:cat >/dev/null 2>&1 &'; i=0; while ! (ss -H -ltn | grep -q ':34567 '); do i=$((i+1)); [ $i -ge 600 ] && break; sleep 0.1; done",
    );
    let v = ok(&r, "host.ports", json!({"host_id": h}));
    assert_eq!(v["supported"], true);
    let ports = v["ports"].as_array().unwrap();
    let mine = ports
        .iter()
        .find(|p| p["port"] == 34567)
        .unwrap_or_else(|| panic!("{v}"));
    assert!(mine.to_string().contains("socat"), "{mine}");
    assert!(ports.iter().any(|p| p["port"] == 22));
}

#[test]
fn live_service_ssh_config_runs_a_key_only_loopback_sshd() {
    let l = need_live!();
    let (r, d) = rt("svc");
    let keys = d.join("authorized_keys");
    std::fs::copy(l.dir.join("id.pub"), &keys).unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o600)).unwrap();
    let v = ok(
        &r,
        "service.ssh_config",
        json!({"authorized_keys": keys, "port": 2222}),
    );
    assert_eq!(v["public_listener"], false);
    assert_eq!(v["listener_started"], false);
    assert_eq!(
        code(
            &r,
            "service.ssh_config",
            json!({"authorized_keys": keys, "mode": "ephemeral"})
        ),
        "unsupported"
    );
    assert_eq!(
        code(
            &r,
            "service.ssh_config",
            json!({"authorized_keys": keys, "listen": "0.0.0.0"})
        ),
        "denied"
    );
    // Adapt the host-side paths to the container, then let a REAL sshd validate and run it.
    let cfg = v["config"]
        .as_str()
        .unwrap()
        .replace(keys.to_str().unwrap(), "/home/tester/.ssh/authorized_keys");
    let cfg: String = cfg
        .lines()
        .filter(|l| !l.starts_with("AllowUsers"))
        .map(|l| format!("{l}\n"))
        .collect::<String>()
        + "UsePAM yes\nAllowUsers tester\nHostKey /etc/ssh/ssh_host_ed25519_key\nPidFile /tmp/svc-sshd.pid\n";
    let cp = d.join("svc_sshd.conf");
    std::fs::write(&cp, &cfg).unwrap();
    sh(
        "docker",
        &[
            "cp",
            cp.to_str().unwrap(),
            &format!("{}:/tmp/svc_sshd.conf", l.cname),
        ],
    )
    .unwrap();
    assert_eq!(
        remote(l, "/usr/sbin/sshd -t -f /tmp/svc_sshd.conf && echo valid"),
        "valid"
    );
    remote(
        l,
        "/usr/sbin/sshd -f /tmp/svc_sshd.conf -E /tmp/svc.log; i=0; while [ ! -s /tmp/svc-sshd.pid ] && [ $i -lt 600 ]; do i=$((i+1)); sleep 0.1; done",
    );
    // Listens on loopback only, never on a public address.
    let listen = remote(l, "ss -H -ltn");
    assert!(listen.contains("127.0.0.1:2222"), "{listen}");
    assert!(
        !listen.contains("0.0.0.0:2222") && !listen.contains("[::]:2222"),
        "{listen}"
    );
    // Key auth works; password/keyboard-interactive does not.
    let base = "ssh -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR";
    sh(
        "docker",
        &[
            "cp",
            l.dir.join("id").to_str().unwrap(),
            &format!("{}:/tmp/svc_id", l.cname),
        ],
    )
    .unwrap();
    remote(l, "chmod 600 /tmp/svc_id");
    assert_eq!(
        remote(
            l,
            &format!("{base} -i /tmp/svc_id tester@127.0.0.1 echo hello")
        ),
        "hello"
    );
    let methods = remote(
        l,
        &format!(
            "{base} -o PreferredAuthentications=password,keyboard-interactive tester@127.0.0.1 true 2>&1; true"
        ),
    );
    assert!(
        methods.contains("Permission denied (publickey)"),
        "{methods}"
    );
}

#[test]
fn live_remote_files_and_urls_open_only_on_explicit_requests() {
    let l = need_live!();
    let (r, d) = rt("open");
    let h = add(&r, "o", "livebox", json!({}));
    remote(
        l,
        "echo hello-remote > /home/tester/note.txt && chown tester /home/tester/note.txt",
    );
    let fetch = |origin: &str| {
        r.call(
            "remote.fetch_open",
            json!({"host_id": h, "remote_path": "/home/tester/note.txt", "origin": origin}),
        )
    };
    assert_eq!(fetch("terminal_output").unwrap_err().code, "denied");
    let v = fetch("explicit").unwrap();
    assert_eq!(
        std::fs::read_to_string(v["local_path"].as_str().unwrap())
            .unwrap()
            .trim(),
        "hello-remote"
    );
    assert_eq!(
        (v["opened"].clone(), v["executed"].clone()),
        (json!(false), json!(false))
    );
    assert!(
        v["local_path"]
            .as_str()
            .unwrap()
            .starts_with(d.to_str().unwrap())
    );
    // URLs: a remote web server on the remote's loopback becomes reachable locally.
    let web = d.join("web.sh");
    std::fs::write(
        &web,
        "#!/bin/sh\nprintf 'HTTP/1.0 200 OK\\r\\n\\r\\nweb-ok'\n",
    )
    .unwrap();
    std::fs::set_permissions(&web, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh(
        "docker",
        &[
            "cp",
            web.to_str().unwrap(),
            &format!("{}:/tmp/web.sh", l.cname),
        ],
    )
    .unwrap();
    remote(
        l,
        "su tester -c 'nohup socat TCP-LISTEN:38080,bind=127.0.0.1,fork EXEC:/tmp/web.sh >/dev/null 2>&1 &'; i=0; while ! (ss -H -ltn | grep -q ':38080 '); do i=$((i+1)); [ $i -ge 600 ] && break; sleep 0.1; done",
    );
    ok(&r, "host.connect", json!({"host_id": h}));
    let u = |url: &str, origin: &str| {
        r.call(
            "remote.open_url",
            json!({"host_id": h, "url": url, "origin": origin}),
        )
    };
    assert_eq!(
        u("http://localhost:38080/x", "terminal_output")
            .unwrap_err()
            .code,
        "denied"
    );
    assert_eq!(
        u("http://example.com:38080/", "explicit").unwrap_err().code,
        "denied"
    );
    assert_eq!(
        u("http://127.0.0.1.evil.com/", "explicit")
            .unwrap_err()
            .code,
        "denied"
    );
    assert_eq!(
        u("http://user@127.0.0.1:38080/", "explicit")
            .unwrap_err()
            .code,
        "denied"
    );
    assert_eq!(
        u("file:///etc/passwd", "explicit").unwrap_err().code,
        "invalid_params"
    );
    assert_eq!(
        u("http://127.0.0.1:0/", "explicit").unwrap_err().code,
        "invalid_params"
    );
    let v = u("http://localhost:38080/p?q=1", "explicit").unwrap();
    assert_eq!(v["opened"], false);
    let lu = v["local_url"].as_str().unwrap();
    let port: u16 = lu
        .split(':')
        .nth(2)
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        lu.starts_with("http://127.0.0.1:") && lu.ends_with("/p?q=1"),
        "{lu}"
    );
    // The forward and the service behind it become ready independently: ask until the answer
    // arrives (a failure deadline, not a delay), keeping the last answer for the message.
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let mut body = String::new();
    while !body.contains("web-ok") {
        assert!(
            std::time::Instant::now() < end,
            "no answer through the forward: {body:?}"
        );
        body.clear();
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let _ = s.write_all(b"GET / HTTP/1.0\r\n\r\n");
            let _ = s.read_to_string(&mut body);
        }
        if !body.contains("web-ok") {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let e = r.call("remote.open_url", json!({"host_id": h, "url": "http://localhost:38080/", "origin": "explicit", "open": true})).unwrap_err();
    assert_eq!(e.code, "confirm_required");
}

#[test]
fn live_copy_escapes_hostile_names_and_enforces_limits() {
    let l = need_live!();
    let (r, d) = rt("names");
    let h = add(&r, "n", "livebox", json!({}));
    let src = d.join("src.txt");
    std::fs::write(&src, b"payload").unwrap();
    for name in [
        "a b.txt",
        "q'uote.txt",
        "$(touch pwn).txt",
        "semi;colon.txt",
        "-dash.txt",
        "uni\u{e9}.txt",
    ] {
        let dst = format!("/home/tester/{name}");
        let v = ok(
            &r,
            "host.copy_to",
            json!({"host_id": h, "local_path": src, "remote_path": dst}),
        );
        assert_eq!(v["verified"], true, "{name}");
    }
    assert_eq!(
        remote(l, "ls /home/tester | grep -c '^pwn$'; true"),
        "0",
        "no command substitution"
    );
    assert_eq!(remote(l, "cat '/home/tester/q'\\''uote.txt'"), "payload");
    // size limit: a transfer over max_bytes stops short and says so
    let big = d.join("big.bin");
    std::fs::write(&big, vec![7u8; 50_000]).unwrap();
    let v = ok(
        &r,
        "host.copy_to",
        json!({"host_id": h, "local_path": big, "remote_path": "/home/tester/big.bin", "max_bytes": 10_000}),
    );
    assert_eq!(v["complete"], false);
    // relative / traversal destinations refused, nothing created
    for bad in ["rel.txt", "/home/tester/../../tmp/escape.txt"] {
        assert_eq!(
            code(
                &r,
                "host.copy_to",
                json!({"host_id": h, "local_path": src, "remote_path": bad})
            ),
            "copy_failed"
        );
    }
    assert_eq!(
        remote(l, "ls /tmp/escape.txt 2>&1 | grep -c 'No such'"),
        "1"
    );
    // explicit exposure: only with expose:true does the listener leave loopback, and it is observed
    ok(&r, "host.connect", json!({"host_id": h}));
    let (_lp, safe) = open_forward(
        &r,
        json!({"host_id": h, "direction": "local", "target_port": 22}),
    );
    assert_eq!(safe["exposed"], false);
    assert_eq!(safe["listening_observed"], true);
    let (_wp, wide) = open_forward(
        &r,
        json!({"host_id": h, "direction": "local", "target_port": 22, "expose": true}),
    );
    assert_eq!(wide["exposed"], true);
    assert_eq!(wide["listening_observed"], true);
    assert!(
        wide["note"]
            .as_str()
            .unwrap()
            .contains("Not verified secure")
    );
}

#[test]
fn live_composed_items_call_through_their_own_host() {
    let _l = need_live!();
    let (r, _d) = rt("compose");
    let h = add(&r, "c", "livebox", json!({}));
    let item = ok(
        &r,
        "compose.attach",
        json!({"host": h, "kind": "session", "target": "s3", "title": "build"}),
    );
    assert!(item["title"].as_str().unwrap().starts_with(&h));
    // The call crosses a real sshd to the remote seyalctl stand-in, which echoes what it got.
    let v = ok(
        &r,
        "compose.call",
        json!({"id": item["id"], "action": "session.read"}),
    );
    assert_eq!(v["execution_host"], h.as_str(), "{v}");
    assert!(v.to_string().contains("session.read"), "{v}");
}
