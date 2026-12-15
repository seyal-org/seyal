//! F09 residual: `ssh -O forward` requests every forward the user's ssh config names for the host,
//! not just the one asked for. Verified here against a real `sshd` and `ssh` (no fake): the host's
//! config carries a `LocalForward`, and only the requested forward may come up.
//! Skipped (visibly) when `sshd`, `ssh` or `ssh-keygen` is missing or `sshd` cannot run unprivileged.
mod common;

use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::runtime::Runtime;

fn which(name: &str) -> Option<PathBuf> {
    [
        "/usr/sbin",
        "/usr/bin",
        "/bin",
        "/usr/local/bin",
        "/opt/homebrew/bin",
    ]
    .iter()
    .map(|d| Path::new(d).join(name))
    .find(|p| p.exists())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok()
}

#[test]
fn a_forward_request_does_not_bring_up_the_forwards_of_the_users_ssh_config() {
    let (Some(sshd), Some(ssh), Some(keygen)) = (which("sshd"), which("ssh"), which("ssh-keygen"))
    else {
        common::skipped("sshd, ssh or ssh-keygen is not installed");
        return;
    };
    let Ok(user) = std::env::var("USER") else {
        common::skipped("USER is not set");
        return;
    };
    let d = common::unique_dir("sshfwd");
    let keys = |name: &str| {
        let p = d.join(name);
        let ok = Command::new(&keygen)
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success());
        (ok, p)
    };
    let (h_ok, hostkey) = keys("hostkey");
    let (u_ok, userkey) = keys("userkey");
    assert!(h_ok && u_ok, "ssh-keygen failed");
    let auth = d.join("authorized_keys");
    std::fs::copy(d.join("userkey.pub"), &auth).unwrap();
    std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (port, cfg_port) = (free_port(), free_port());
    let sshd_cfg = d.join("sshd_config");
    std::fs::write(
        &sshd_cfg,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nAllowTcpForwarding yes\n",
            hostkey.display(),
            d.join("sshd.pid").display(),
            auth.display()
        ),
    )
    .unwrap();
    if !Command::new(&sshd)
        .arg("-t")
        .arg("-f")
        .arg(&sshd_cfg)
        .status()
        .is_ok_and(|s| s.success())
    {
        common::skipped("sshd cannot run unprivileged here (sshd -t failed)");
        return;
    }
    let _sshd = Kill(
        Command::new(&sshd)
            .args(["-D", "-e", "-f"])
            .arg(&sshd_cfg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + Duration::from_secs(30);
    while !listening(port) {
        assert!(Instant::now() < end, "sshd did not start listening");
        std::thread::yield_now();
    }
    // The user's ssh config for every host: a forward of its own, and no host key prompts.
    let user_cfg = d.join("ssh_config");
    std::fs::write(
        &user_cfg,
        format!(
            "Host *\n  StrictHostKeyChecking no\n  UserKnownHostsFile {}\n  LocalForward 127.0.0.1:{cfg_port} 127.0.0.1:{port}\n",
            d.join("known_hosts").display()
        ),
    )
    .unwrap();
    // The program Seyal runs as `ssh`: the real one with that config first, the way a user's own
    // `~/.ssh/config` would be read. A later `-F` (the forward request's) replaces it.
    let wrapper = d.join("ssh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nexec {} -F {} \"$@\"\n",
            ssh.display(),
            user_cfg.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The forward request runs in a child process, so SEYAL_SSH is set for it without touching this
    // process's environment.
    let o = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_forwards",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SEYAL_SSH", &wrapper)
        .env(
            "SEYAL_FWD_CASE",
            format!(
                "{port}|{cfg_port}|{user}|{}|{}",
                userkey.display(),
                d.display()
            ),
        )
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{out}");
    assert!(
        out.contains("FORWARD-CHECKED"),
        "the child did not run: {out}"
    );
}

/// Child mode of the test above: connect through the real ssh and ask for one forward.
#[test]
fn child_forwards() {
    let Ok(case) = std::env::var("SEYAL_FWD_CASE") else {
        return;
    };
    let f: Vec<&str> = case.split('|').collect();
    let (port, cfg_port): (u16, u16) = (f[0].parse().unwrap(), f[1].parse().unwrap());
    let (user, userkey, d) = (f[2], f[3], PathBuf::from(f[4]));
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let h = rt
        .call(
            "host.add",
            json!({"label": "real", "host": "127.0.0.1", "user": user, "port": port, "identity_file": userkey}),
        )
        .unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    rt.call("host.connect", json!({"host_id": h, "timeout_ms": 30000}))
        .unwrap();
    let want = free_port();
    rt.call(
        "forward.open",
        json!({"host_id": h, "direction": "local", "listen_port": want, "target_port": port}),
    )
    .unwrap();
    assert!(listening(want), "the requested forward is up");
    assert!(
        !listening(cfg_port),
        "the config's own LocalForward came up through `-O forward`"
    );
    rt.call("host.disconnect", json!({"host_id": h})).unwrap();
    println!("FORWARD-CHECKED");
}
