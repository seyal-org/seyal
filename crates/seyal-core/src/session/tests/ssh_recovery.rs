use super::super::*;
use super::{cursor_line, text};
use std::{
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// A loopback-only sshd, with keys and its pid file inside this test binary's private directory.
#[cfg(unix)]
struct LoopbackSsh {
    child: std::process::Child,
    dir: std::path::PathBuf,
    port: u16,
    user: String,
}

#[cfg(unix)]
impl LoopbackSsh {
    fn start() -> Option<Self> {
        use std::net::TcpListener;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        for tool in ["ssh", "ssh-keygen", "sshd"] {
            if Command::new(tool).arg("-V").output().is_err() {
                crate::test_support::skipped(&format!("{tool} is not installed"));
                return None;
            }
        }
        let dir = crate::test_support::unique_dir("ssh-disconnect");
        let host = dir.join("host_key");
        let client = dir.join("client_key");
        let authorized = dir.join("authorized_keys");
        let generate = |path: &std::path::Path| {
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", ""])
                .arg("-f")
                .arg(path)
                .status()
                .expect("ssh-keygen is present")
                .success()
        };
        assert!(
            generate(&host),
            "ssh-keygen failed to create the loopback host key"
        );
        assert!(
            generate(&client),
            "ssh-keygen failed to create the loopback client key"
        );
        std::fs::copy(client.with_extension("pub"), &authorized).unwrap();
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&client, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&authorized, std::fs::Permissions::from_mode(0o600)).unwrap();
        let config = dir.join("sshd_config");
        let log_path = dir.join("sshd.log");
        let home = dir.join("home");
        let zdotdir = dir.join("zdotdir");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&zdotdir).unwrap();
        std::fs::write(zdotdir.join(".zshenv"), "").unwrap();
        let bash_env = dir.join("bash_env");
        let env_file = dir.join("env");
        std::fs::write(&bash_env, "").unwrap();
        std::fs::write(&env_file, "").unwrap();
        let sshd = std::env::split_paths(&std::env::var_os("PATH").expect("PATH is set"))
            .map(|dir| dir.join("sshd"))
            .find(|path| path.is_file())
            .expect("sshd is present on PATH");
        let user = std::env::var("USER").unwrap_or_else(|_| "nobody".into());
        for _ in 0..8 {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("reserve a loopback port");
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            std::fs::write(
                &config,
                format!(
                    "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPermitTTY yes\nPermitRootLogin yes\nSetEnv HOME={} ZDOTDIR={} BASH_ENV={} ENV={}\nLogLevel ERROR\n",
                    host.display(),
                    dir.join("sshd.pid").display(),
                    authorized.display(),
                    home.display(),
                    zdotdir.display(),
                    bash_env.display(),
                    env_file.display(),
                ),
            )
            .unwrap();
            let log = std::fs::File::create(&log_path).unwrap();
            let mut child = Command::new(&sshd)
                .args(["-D", "-e", "-f"])
                .arg(&config)
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .expect("start private loopback sshd");
            let ready_by = Instant::now() + Duration::from_secs(10);
            loop {
                let port_open = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
                if port_open {
                    let port_text = port.to_string();
                    let check = Command::new("ssh")
                        .args(["-F", "/dev/null", "-p", &port_text, "-i"])
                        .arg(&client)
                        .args([
                            "-o",
                            "IdentitiesOnly=yes",
                            "-o",
                            "StrictHostKeyChecking=no",
                            "-o",
                            "UserKnownHostsFile=/dev/null",
                            "-o",
                            "BatchMode=yes",
                        ])
                        .arg(format!("{user}@127.0.0.1"))
                        .arg("true")
                        .output()
                        .expect("ssh is present");
                    if check.status.success() {
                        return Some(Self {
                            child,
                            dir,
                            port,
                            user,
                        });
                    }
                    panic!(
                        "loopback SSH authentication/startup failed ({}): {}",
                        check.status,
                        String::from_utf8_lossy(&check.stderr).trim()
                    );
                }
                if let Some(status) = child.try_wait().expect("check sshd startup") {
                    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
                    if log.contains("Address already in use") {
                        break;
                    }
                    panic!(
                        "sshd could not start the loopback fixture (status {status}): {}",
                        log.trim()
                    );
                }
                if Instant::now() >= ready_by {
                    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("sshd did not accept loopback SSH: {}", log.trim());
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        panic!("sshd could not reserve a loopback port after 8 retries")
    }

    fn command(&self, remote: &str) -> String {
        format!(
            "ssh -F /dev/null -tt -p {} -i {} -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o BatchMode=yes -o LogLevel=ERROR {} {}",
            self.port,
            shell_quote(self.dir.join("client_key").to_str().unwrap()),
            shell_quote(&format!("{}@127.0.0.1", self.user)),
            shell_quote(remote),
        )
    }
}

#[cfg(unix)]
impl Drop for LoopbackSsh {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Raw SSH carries a remote TUI's mouse and alternate-screen modes into the local shell. While
/// SSH owns the foreground, mouse wheel events still reach it as SGR reports; after the local
/// shell resumes, normal history scrolling takes over again.
#[cfg(unix)]
#[test]
fn interrupted_raw_ssh_restores_shell_mouse_and_alternate_screen_modes() {
    use crate::engine::api::{Key, KeyPress, WheelEvent};
    use crate::platform::{process, sys};
    use rustix::process::Signal;

    let Some(ssh) = LoopbackSsh::start() else {
        return;
    };
    let received = ssh.dir.join("mouse-report");
    let remote_up = ssh.dir.join("remote-up");
    let local_up = ssh.dir.join("local-up");
    let local_down = ssh.dir.join("local-down");
    let remote = format!(
        "stty raw -echo; printf '\\033[?1049h\\033[?1002;1006h\\033[?1h\\033]133;A\\007REMOTE_READY'; dd of={} bs=1 count=10 2>/dev/null; dd of={} bs=1 count=3 2>/dev/null; sleep 60",
        shell_quote(received.to_str().unwrap()),
        shell_quote(remote_up.to_str().unwrap()),
    );
    let startup = ssh.dir.join("shell.rc");
    std::fs::write(
        &startup,
        "stty -echo\nfor i in {1..40}; do echo history-$i; done\nPS1=''\nPROMPT_COMMAND='printf \"\\033]133;D;137\\007\\033]133;A\\007$ \\033]133;B\\007\"'\n",
    )
    .unwrap();
    let argv = [
        "/bin/bash".into(),
        "--noprofile".into(),
        "--rcfile".into(),
        startup.to_string_lossy().into_owned(),
        "-i".into(),
    ];
    let spawned = pty::spawn(&argv, 80, 24, None, &[]).unwrap();
    let mut session = Session::from_spawned(
        spawned,
        false,
        (80, 24),
        &[],
        Start::default(),
        || {},
        false,
    )
    .unwrap();
    // Runtime identifies this after shell setup rewrites the original empty argv.
    session.set_login_shell(true);
    let shell_pid = session.pids().0.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !(session.pids().1 == i32::try_from(shell_pid).ok()
        && matches!(
            session.process_evidence().0,
            ShellPhase::Prompt | ShellPhase::Completed(_)
        ))
    {
        assert!(
            Instant::now() < deadline,
            "login shell did not announce its prompt: {:?}",
            session.process_evidence()
        );
        thread::sleep(Duration::from_millis(10));
    }
    let command = ssh.command(&remote);
    session.write_raw(
        format!("printf '\\033]133;C\\007'; {command}; stty echo; printf '\\033]133;D;137\\007'\n")
            .into_bytes(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !text(&session.snapshot().screen).contains("REMOTE_READY") {
        assert!(
            Instant::now() < deadline,
            "loopback SSH did not start the remote TUI fixture: {}",
            text(&session.snapshot().screen)
        );
        thread::sleep(Duration::from_millis(10));
    }
    let active = session.snapshot().screen;
    assert!(
        active.alt_screen && active.mouse,
        "remote modes were not observed: {active:?}"
    );
    let foreground = session
        .pids()
        .1
        .expect("SSH has a foreground process group");
    assert_ne!(
        u32::try_from(foreground).unwrap(),
        shell_pid,
        "SSH did not take the foreground"
    );

    session.wheel(WheelEvent {
        lines: -1,
        ..WheelEvent::default()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if std::fs::read(&received).is_ok_and(|bytes| bytes == b"\x1b[<64;1;1M") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        std::fs::read(&received).unwrap_or_default(),
        b"\x1b[<64;1;1M"
    );
    session.key(KeyPress {
        key: Key::Up,
        mods: Default::default(),
        text: None,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if std::fs::read(&remote_up).is_ok_and(|bytes| bytes == b"\x1bOA") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(&remote_up).unwrap_or_default(), b"\x1bOA");

    let ssh_argv = process::argv(u32::try_from(foreground).unwrap());
    assert!(
        ssh_argv
            .as_ref()
            .is_some_and(|args| args.first().is_some_and(|arg| {
                std::path::Path::new(arg)
                    .file_name()
                    .is_some_and(|name| name == "ssh")
            })),
        "refusing to interrupt an unverified foreground process: {ssh_argv:?}"
    );
    // A successor can adopt the live PTY before it has published the persisted login-shell flag.
    session.set_login_shell(false);
    sys::signal(foreground, Signal::TERM).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let returned = session.pids().1 == i32::try_from(shell_pid).ok()
            && matches!(
                session.process_evidence().0,
                ShellPhase::Prompt | ShellPhase::Completed(_)
            );
        if returned {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "local shell prompt did not return: shell_pid={shell_pid}, shell_argv={:?}, shell={:?}, foreground={:?}, foreground_argv={:?}",
            process::argv(shell_pid),
            session.process_evidence(),
            session.pids().1,
            session
                .pids()
                .1
                .and_then(|pid| process::argv(u32::try_from(pid).ok()?))
        );
        thread::sleep(Duration::from_millis(10));
    }
    let stale = session.snapshot().screen;
    assert!(
        stale.alt_screen && stale.mouse,
        "fixture did not retain stale modes before login-shell publication: {stale:?}"
    );
    session.set_login_shell(true);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = session.snapshot().screen;
        if !screen.alt_screen && !screen.mouse {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "late login-shell publication did not restore modes: screen={screen:?}, foreground={:?}",
            session.pids().1
        );
        thread::sleep(Duration::from_millis(10));
    }

    session.write_raw(
        format!(
            "printf '\\033]133;C\\007LOCAL_INPUT_READY'; old=$(stty -g); stty raw -echo; dd of={} bs=1 count=3 2>/dev/null; dd of={} bs=1 count=3 2>/dev/null; stty \"$old\"; printf '\\033]133;D;0\\007'; # LOCAL_HISTORY_CHECK\n",
            shell_quote(local_up.to_str().unwrap()),
            shell_quote(local_down.to_str().unwrap()),
        )
        .into_bytes(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !text(&session.snapshot().screen).contains("LOCAL_INPUT_READY") {
        assert!(
            Instant::now() < deadline,
            "local shell did not start the input fixture"
        );
        thread::sleep(Duration::from_millis(10));
    }
    session.key(KeyPress {
        key: Key::Up,
        mods: Default::default(),
        text: None,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !local_down.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    // The second dd starts after the first has consumed Up.
    assert_eq!(std::fs::read(&local_up).unwrap_or_default(), b"\x1b[A");
    session.key(KeyPress {
        key: Key::Down,
        mods: Default::default(),
        text: None,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read(&local_down).is_ok_and(|bytes| bytes == b"\x1b[B")
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(&local_down).unwrap_or_default(), b"\x1b[B");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if session.pids().1 == i32::try_from(shell_pid).ok()
            && matches!(
                session.process_evidence().0,
                ShellPhase::Prompt | ShellPhase::Completed(_)
            )
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "shell prompt did not return after the input fixture"
        );
        thread::sleep(Duration::from_millis(10));
    }
    session.key(KeyPress {
        key: Key::Up,
        mods: Default::default(),
        text: None,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = session.snapshot().screen;
        let line = cursor_line(&screen);
        if line.contains("LOCAL_HISTORY_CHECK") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Up did not recall the previous shell command: {line:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    session.key(KeyPress {
        key: Key::Down,
        mods: Default::default(),
        text: None,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = session.snapshot().screen;
        let line = cursor_line(&screen);
        if !line.contains("LOCAL_INPUT_READY") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Down did not return to the empty shell command line: {line:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }

    session.wheel(WheelEvent {
        lines: -1,
        ..WheelEvent::default()
    });
    assert!(session.snapshot().screen.scroll.history > 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.snapshot().screen.scroll.offset == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        session.snapshot().screen.scroll.offset > 0,
        "normal wheel scrolling did not return to shell history"
    );
}
