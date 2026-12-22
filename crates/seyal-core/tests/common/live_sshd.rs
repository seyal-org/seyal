//! The docker sshd harness the live ssh tests share: a REAL sshd in a container (key auth,
//! loopback port), and an ssh wrapper (SEYAL_SSH) that only adds `-F <config>`, so the test
//! controls known_hosts and aliases without touching the user's ~/.ssh. `start` returns None when
//! docker (or the image build) is unavailable; the caller records the skip.
//!
//! Included with `#[path = "common/live_sshd.rs"] mod live_sshd;` next to `mod common;`. No CI
//! workflow runs docker today: these tests run locally only.
#![allow(
    dead_code,
    reason = "each live test binary uses a subset of the harness"
)]

use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

/// Bumped whenever DOCKERFILE changes, so a stale local image is never reused.
const IMAGE: &str = "seyal-live-sshd:2";
const DOCKERFILE: &str = r#"FROM ubuntu:24.04
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server iproute2 socat >/dev/null \
 && mkdir -p /run/sshd && ssh-keygen -A && useradd -m -s /bin/bash tester \
 && mkdir -p /home/tester/.ssh && chmod 700 /home/tester/.ssh && chown tester /home/tester/.ssh \
 && printf '#!/bin/sh\ncase "$1" in core.info) echo "{\\"protocol\\":1,\\"min_protocol\\":1,\\"version\\":\\"x\\",\\"features\\":[]}";; *) printf "{\\"method\\":\\"%%s\\",\\"params\\":%%s}" "$1" "$2";; esac\n' > /usr/local/bin/seyalctl && chmod 755 /usr/local/bin/seyalctl \
 && printf '#!/bin/sh\nif [ -n "$SSH_ORIGINAL_COMMAND" ]; then printf "exec %%s\\n" "$SSH_ORIGINAL_COMMAND" >> /tmp/seyal-exec.log; exec "$SHELL" -c "$SSH_ORIGINAL_COMMAND"; fi\nprintf "login-shell\\n" >> /tmp/seyal-exec.log\nexec "$SHELL" -l\n' > /usr/local/bin/seyal-exec-log && chmod 755 /usr/local/bin/seyal-exec-log \
 && printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAuthentication yes\nAllowTcpForwarding yes\nAllowStreamLocalForwarding yes\nAllowAgentForwarding yes\n' >> /etc/ssh/sshd_config
"#;

pub struct Live {
    pub dir: PathBuf,
    pub port: u16,
    pub cname: String,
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

pub fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Starts the container. `sshd_opts` are extra `-o` settings for its sshd; with `exec_log`, every
/// session goes through `seyal-exec-log`, which appends `exec <command>` or `login-shell` to
/// `/tmp/seyal-exec.log` before running it, and sshd logs at VERBOSE (see `sshd_log`).
pub fn start(sshd_opts: &[&str], exec_log: bool) -> Option<Live> {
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
    let _ = crate::common::remove_own(&dir);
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
    let mut extra: Vec<String> = Vec::new();
    for o in sshd_opts {
        extra.extend(["-o".to_string(), o.to_string()]);
    }
    if exec_log {
        extra.extend(
            [
                "-o",
                "ForceCommand=/usr/local/bin/seyal-exec-log",
                "-o",
                "LogLevel=VERBOSE",
            ]
            .map(String::from),
        );
    }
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
        ]
        .into_iter()
        .chain(extra.iter().map(String::as_str))
        .collect::<Vec<_>>(),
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
            "#!/bin/sh\nexec ssh -F \"{}/config\" \"$@\"\n",
            dir.display()
        ),
    )
    .ok()?;
    std::fs::set_permissions(&wrap, std::fs::Permissions::from_mode(0o755)).ok()?;
    // SAFETY: set once inside OnceLock initialisation before any test uses it.
    unsafe { std::env::set_var("SEYAL_SSH", &wrap) };
    Some(live)
}

impl Live {
    /// Runs a shell script in the container as root and returns its trimmed stdout.
    pub fn remote(&self, script: &str) -> String {
        sh("docker", &["exec", &self.cname, "sh", "-c", script]).unwrap_or_default()
    }

    /// The sessions sshd started, in order: `exec <command>` or `login-shell` (needs `exec_log`).
    pub fn exec_log(&self) -> Vec<String> {
        self.remote("cat /tmp/seyal-exec.log 2>/dev/null")
            .lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// sshd's own log (stderr of the container).
    pub fn sshd_log(&self) -> String {
        Command::new("docker")
            .args(["logs", &self.cname])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
            })
            .unwrap_or_default()
    }
}

pub fn remote(l: &Live, script: &str) -> String {
    l.remote(script)
}
