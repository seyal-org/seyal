//! Qualification: a program's OSC 52 clipboard write reaches Core the same way over every
//! transport, and Seyal changes nothing on the far side to make that so.
//!
//! The transports are real and come from the environment, so the test is ignored by default:
//! `SEYAL_CLIPBOARD_TRANSPORTS` holds one `name=prefix` per line, where the prefix is what runs a
//! command given as its last argument (`sh -c` for local, `ssh ... host` for a container's sshd,
//! `kubectl exec POD -- sh -c` for a pod). `scripts/qualify-clipboard.sh` sets up a disposable sshd container and a
//! pod in OrbStack and runs this. The far side only ever receives the printf below.
mod common;
mod probe;

use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p).unwrap_or_else(|e| panic!("{m}: {e}"))
}

fn events(r: &Arc<Runtime>, kind: &str) -> Vec<Value> {
    r.events_after(0, Duration::from_millis(1))
        .into_iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.data)
        .collect()
}

/// Runs `script` on the far side of `prefix` in a pane and waits for its marker.
fn run_through(r: &Arc<Runtime>, prefix: &str, script: &str) {
    // The script is the last argument. ssh hands it to the far login shell, `sh -c` and
    // `kubectl exec ... -- sh -c` run it as one command.
    let command = format!("{prefix} '{script}; echo QUALIFIED'");
    let sid = ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", command], "cols": 80, "rows": 6}),
    )["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let w = ok(
        r,
        "session.wait",
        json!({"session": sid, "contains": "QUALIFIED", "timeout_ms": 90000}),
    );
    assert_eq!(
        w["matched"], true,
        "the far side never finished: {}",
        w["text"]
    );
}

#[test]
#[ignore = "needs real transports: run scripts/qualify-clipboard.sh"]
fn osc52_behaves_the_same_over_local_ssh_and_kubernetes() {
    let spec = std::env::var("SEYAL_CLIPBOARD_TRANSPORTS")
        .expect("SEYAL_CLIPBOARD_TRANSPORTS is set by scripts/qualify-clipboard.sh");
    let mut seen = 0;
    for line in spec.lines().filter(|l| !l.trim().is_empty()) {
        let (name, prefix) = line.split_once('=').expect("name=prefix");
        seen += 1;
        // Default: a program's write is refused whatever carries it, and nothing is placed.
        let off = Runtime::new();
        run_through(&off, prefix, r#"printf "\033]52;c;aGVsbG8=\007""#);
        probe::until(&format!("{name}: refusal recorded"), || {
            !events(&off, "clipboard.denied").is_empty()
        });
        assert_eq!(
            ok(&off, "clipboard.latest", json!({}))["text"],
            Value::Null,
            "{name}"
        );
        assert!(events(&off, "clipboard.written").is_empty(), "{name}");
        // Allowed: whole text, once; an over-limit request after it replaces nothing.
        let on = Runtime::new();
        ok(
            &on,
            "settings.set",
            json!({"key": "clipboard.remote_write", "value": true}),
        );
        run_through(
            &on,
            prefix,
            r#"printf "\033]52;c;aGVsbG8gd29ybGQ=\007"; printf "\033]52;c;"; head -c 1600000 /dev/zero | tr "\0" A | base64 | tr -d "\n"; printf "\007""#,
        );
        probe::until(&format!("{name}: the allowed write"), || {
            ok(&on, "clipboard.latest", json!({}))["text"] == "hello world"
        });
        std::thread::sleep(Duration::from_millis(500));
        let written: Vec<u64> = events(&on, "clipboard.written")
            .iter()
            .map(|e| e["bytes"].as_u64().unwrap())
            .collect();
        assert_eq!(written, [11], "{name}: exactly the one valid write");
        eprintln!("clipboard transport {name}: ok");
    }
    assert!(seen > 0, "no transport named");
}

// ---- a real ssh session, with nothing to install --------------------------------------------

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

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program that sshd runs for every session: it records what the client asked for, then
/// runs it. Nothing else on the far side is Seyal's doing, so the log is the whole of it.
const FORCED: &str = "#!/bin/sh\nprintf 'exec %s\\n' \"${SSH_ORIGINAL_COMMAND:-<login shell>}\" >> \"$SEYAL_QUALIFY_LOG\"\nexec /bin/sh -c \"${SSH_ORIGINAL_COMMAND:-exit 0}\"\n";

#[test]
fn a_program_in_a_real_ssh_session_sets_the_clipboard_and_the_far_side_sees_only_its_own_command() {
    let (Some(sshd), Some(ssh), Some(keygen)) = (which("sshd"), which("ssh"), which("ssh-keygen"))
    else {
        common::skipped("sshd, ssh or ssh-keygen is not installed");
        return;
    };
    let Ok(user) = std::env::var("USER") else {
        common::skipped("USER is not set");
        return;
    };
    let d = common::unique_dir("clipssh");
    let key = |name: &str| {
        let p = d.join(name);
        let ok = Command::new(&keygen)
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "ssh-keygen failed");
        p
    };
    let (hostkey, userkey) = (key("hostkey"), key("userkey"));
    let auth = d.join("authorized_keys");
    std::fs::copy(d.join("userkey.pub"), &auth).unwrap();
    std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o600)).unwrap();
    let log = d.join("far-side.log");
    let forced = d.join("forced.sh");
    std::fs::write(&forced, FORCED).unwrap();
    std::fs::set_permissions(&forced, std::fs::Permissions::from_mode(0o755)).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let cfg = d.join("sshd_config");
    std::fs::write(
        &cfg,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nForceCommand {}\nSetEnv SEYAL_QUALIFY_LOG={}\n",
            hostkey.display(),
            d.join("sshd.pid").display(),
            auth.display(),
            forced.display(),
            log.display()
        ),
    )
    .unwrap();
    if !Command::new(&sshd)
        .arg("-t")
        .arg("-f")
        .arg(&cfg)
        .status()
        .is_ok_and(|s| s.success())
    {
        common::skipped("sshd cannot run unprivileged here (sshd -t failed)");
        return;
    }
    let _sshd = Kill(
        Command::new(&sshd)
            .args(["-D", "-e", "-f"])
            .arg(&cfg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + Duration::from_secs(30);
    while TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_err()
    {
        assert!(Instant::now() < end, "sshd did not start listening");
    }
    let prefix = format!(
        "{} -F /dev/null -o StrictHostKeyChecking=no -o UserKnownHostsFile={} -o BatchMode=yes -o SendEnv=- -i {} -p {port} {user}@127.0.0.1",
        ssh.display(),
        d.join("known_hosts").display(),
        userkey.display()
    );
    let script_off = r#"printf "\033]52;c;aGVsbG8=\007""#;
    let script_on = r#"printf "\033]52;c;aGVsbG8gd29ybGQ=\007"; printf "\033]52;c;"; head -c 1600000 /dev/zero | tr "\0" A | base64 | tr -d "\n"; printf "\007""#;
    let off = Runtime::new();
    run_through(&off, &prefix, script_off);
    probe::until("the refusal", || {
        !events(&off, "clipboard.denied").is_empty()
    });
    assert_eq!(ok(&off, "clipboard.latest", json!({}))["text"], Value::Null);
    let on = Runtime::new();
    ok(
        &on,
        "settings.set",
        json!({"key": "clipboard.remote_write", "value": true}),
    );
    run_through(&on, &prefix, script_on);
    probe::until("the allowed write", || {
        ok(&on, "clipboard.latest", json!({}))["text"] == "hello world"
    });
    // The far side ran exactly the two commands that were typed, one session each.
    let far = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = far.lines().collect();
    assert_eq!(
        lines,
        [
            format!("exec {script_off}; echo QUALIFIED"),
            format!("exec {script_on}; echo QUALIFIED")
        ],
        "Seyal asked the far side for nothing else"
    );
}
