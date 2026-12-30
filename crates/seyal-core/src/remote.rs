//! Remote execution and file operations over the system `ssh` (no custom transport).
//! Hosts and paths are untrusted input: hosts are validated, remote arguments are quoted, and
//! `ssh` runs non-interactively (BatchMode) so a missing key fails instead of prompting.

pub(crate) mod audit;
mod calls;
pub mod census;
mod conn;
pub mod copy;
pub mod discover;
pub mod environments;
mod exec_calls;
pub mod forward;
pub mod forward_rules;
mod forwards;
pub(crate) mod grants;
pub(crate) mod host_calls;
pub(crate) use host_calls::{KeyedErr, op_digest, settle_ssh};
pub mod hosts;
pub mod install_key;
pub mod modes;
pub mod ports;
pub mod profile;
mod specs;
pub mod ssh;
pub mod ssh_config;
mod ssh_import;
pub mod sshkeys;
pub mod version;

use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};

type R<T> = Result<T, String>;

/// Largest file `read_file` returns.
pub const MAX_READ: usize = 8 * 1024 * 1024;
/// Largest file `remote.read_file` returns to a caller (the action's reply bound; the spec text
/// states it and a test keeps them equal).
pub const READ_FILE_REPLY_MAX: usize = 1024 * 1024;

pub fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 255
        && !h.starts_with('-')
        && h.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@' | ':' | '[' | ']' | '%')
        })
}

/// Single-quotes `s` for a POSIX shell.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The ssh program; `SEYAL_SSH` overrides it (tests and unusual installs).
pub(crate) fn ssh_program() -> String {
    std::env::var("SEYAL_SSH")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ssh".into())
}

/// What every ssh run of Seyal's carries so the user's ssh config cannot switch these on behind
/// its back: no agent, no X11, no config-defined port or socket forwarding (F09).
pub(crate) const HARDEN: [&str; 6] = [
    "-a",
    "-x",
    "-o",
    "ForwardX11=no",
    "-o",
    "ClearAllForwardings=yes",
];

fn base(host: &str, timeout: Duration) -> R<Command> {
    if !valid_host(host) {
        return Err("invalid host".into());
    }
    // census: remote.exec, remote.read_file, remote.write_file
    let mut c = crate::childenv::command(ssh_program());
    c.args(HARDEN);
    c.args([
        "-o",
        "BatchMode=yes",
        "-o",
        &format!("ConnectTimeout={}", timeout.as_secs().clamp(1, 60)),
        "-o",
        "ServerAliveInterval=15",
        "--",
        host,
    ]);
    Ok(c)
}

pub struct Output {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Most stdout/stderr bytes kept from one ssh run; the process is killed past this.
const MAX_OUT: usize = MAX_READ + 1;

pub(crate) fn run(mut c: Command, input: Option<&[u8]>, timeout: Duration) -> R<Output> {
    crate::lockrank::assert_none_held("an ssh run (network and subprocess wait)");
    // The caller's socket and token variables never reach ssh or what it runs (EXT-07).
    crate::childenv::clean(&mut c);
    c.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    crate::childenv::own_group(&mut c);
    let mut child = c.spawn().map_err(|e| format!("ssh: {e}"))?;
    if let (Some(data), Some(mut si)) = (input, child.stdin.take()) {
        // Off-thread, so a remote that never reads cannot stall us past the timeout.
        let data = data.to_vec();
        crate::runtime::lifecycle::spawn_tracked(move || {
            let _ = si.write_all(&data);
        });
    }
    let out = crate::childenv::Capture::spawn(child.stdout.take(), MAX_OUT);
    let errh = crate::childenv::Capture::spawn(child.stderr.take(), MAX_OUT);
    let end = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s.code();
        }
        // Both streams closing is usually the process exiting, not output cut at the cap: give
        // it a moment to be reaped before treating it as cut (killing it would lose its status).
        if out.is_finished() && errh.is_finished() {
            let grace = std::time::Instant::now() + Duration::from_millis(250);
            let mut exited = None;
            while std::time::Instant::now() < grace && exited.is_none() {
                exited = child.try_wait().map_err(|e| e.to_string())?;
                if exited.is_none() {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            if let Some(s) = exited {
                break s.code();
            }
        }
        // Output at the cap means the stream was cut: stop the process.
        let stopped = crate::runtime::lifecycle::cancelled();
        if stopped || std::time::Instant::now() >= end || out.is_finished() && errh.is_finished() {
            crate::childenv::kill_group(&mut child);
            if stopped {
                return Err("cancelled: the runtime is shutting down".into());
            }
            if std::time::Instant::now() >= end {
                return Err("timed out".into());
            }
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let (stdout, stderr) = crate::childenv::collect(out, errh);
    let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn exec(host: &str, command: &str, timeout: Duration) -> R<Output> {
    let mut c = base(host, timeout)?;
    c.arg(command);
    run(c, None, timeout)
}

pub fn read_file(host: &str, path: &str, timeout: Duration) -> R<Vec<u8>> {
    let mut c = base(host, timeout)?;
    c.arg(format!("head -c {} -- {}", MAX_READ + 1, quote(path)));
    let o = run(c, None, timeout)?;
    if o.status != Some(0) {
        return Err(if o.stderr.is_empty() {
            "read failed".into()
        } else {
            o.stderr
        });
    }
    if o.stdout.len() > MAX_READ {
        return Err(format!("file larger than {MAX_READ} bytes"));
    }
    Ok(o.stdout)
}

/// Writes atomically: to a temporary name, then renamed into place. The ssh run itself, so a
/// caller can tell ssh's own failure (exit 255) from the remote shell's answer.
pub fn write_file_run(host: &str, path: &str, data: &[u8], timeout: Duration) -> R<Output> {
    let mut c = base(host, timeout)?;
    c.arg(write_script(path, data.len()));
    run(c, Some(data), timeout)
}

/// The remote shell program for an atomic `remote.write_file`: write stdin to a temporary name,
/// confirm the file received exactly `len` bytes, copy the target's mode, then rename into place.
///
/// The byte-count check is what keeps a dropped link from replacing the target with a truncated
/// file: `cat` cannot tell a connection cut mid-upload from a clean end of input, so without it a
/// short write would still reach the final `mv`. A mismatch removes the temporary file and fails
/// (exit 4), leaving the target untouched. A symlink target is refused (the rename would replace
/// the link, not its target). An existing file keeps its mode: `mktemp` makes 0600, so the mode is
/// copied onto the new file before it takes the place (GNU `stat -c`, else BSD `stat -f`).
fn write_script(path: &str, len: usize) -> String {
    // A name starting with a dash is a name, not an option of the tools it is handed to.
    let p = if path.starts_with('-') {
        quote(&format!("./{path}"))
    } else {
        quote(path)
    };
    format!(
        "p={p}; n={len}; if [ -h \"$p\" ]; then echo 'refusing to replace a symlink' >&2; exit 3; fi; \
         t=$(mktemp \"$p.XXXXXX\") || exit 1; cat > \"$t\"; \
         set -- $(wc -c < \"$t\"); \
         if [ \"$1\" != \"$n\" ]; then rm -f \"$t\"; echo 'incomplete transfer; target left unchanged' >&2; exit 4; fi; \
         m=$(stat -c %a \"$p\" 2>/dev/null || stat -f %Lp \"$p\" 2>/dev/null); \
         if [ -n \"$m\" ]; then chmod \"$m\" \"$t\" || {{ rm -f \"$t\"; exit 1; }}; fi; \
         mv -f \"$t\" \"$p\""
    )
}

/// Argv that opens an interactive remote session in a PTY.
pub fn session_argv(host: &str) -> R<Vec<String>> {
    if !valid_host(host) {
        return Err("invalid host".into());
    }
    // census: remote.session
    let mut a = vec![ssh_program(), "-tt".to_string()];
    a.extend(HARDEN.iter().map(|s| s.to_string()));
    a.extend(
        ["-o", "ServerAliveInterval=15", "--", host]
            .iter()
            .map(|s| s.to_string()),
    );
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_quoting_resist_injection() {
        assert!(valid_host("user@build-1.example.com") && valid_host("[::1]"));
        for bad in ["-oProxyCommand=x", "", "a b", "a;b", "a$(b)", "a\nb"] {
            assert!(!valid_host(bad), "{bad}");
        }
        assert_eq!(quote("a'b; rm -rf /"), "'a'\\''b; rm -rf /'");
        assert_eq!(session_argv("h").unwrap().last().unwrap(), "h");
        assert!(session_argv("-x").is_err());
    }

    /// Runs only where `ssh localhost` works non-interactively; otherwise reports and passes.
    #[test]
    fn live_roundtrip_when_localhost_ssh_is_available() {
        let t = Duration::from_secs(8);
        match exec("localhost", "echo ok", t) {
            Ok(o) if o.status == Some(0) => {}
            other => {
                crate::test_support::skipped(&format!(
                    "no non-interactive ssh to localhost ({:?})",
                    other.map(|o| o.stderr)
                ));
                return;
            }
        }
        let path = format!("/tmp/seyal-remote-{}", std::process::id());
        assert_eq!(
            write_file_run("localhost", &path, b"it's \"fine\"\n", t)
                .unwrap()
                .status,
            Some(0)
        );
        assert_eq!(
            read_file("localhost", &path, t).unwrap(),
            b"it's \"fine\"\n"
        );
        exec("localhost", &format!("rm -f {}", quote(&path)), t).unwrap();
    }

    /// EXT-07: the ssh runner never hands the caller's token or socket variables on.
    #[test]
    fn an_ssh_run_drops_credential_and_socket_variables() {
        let mut c = Command::new("/bin/sh");
        c.args([
            "-c",
            "printf '%s|%s' \"${SEYAL_TOKEN-gone}\" \"${SEYAL_SOCKET-gone}\"",
        ])
        .env("SEYAL_TOKEN", "secret")
        .env("SEYAL_SOCKET", "/x");
        let o = run(c, None, Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "gone|gone");
    }

    /// A dropped link mid-upload (fewer bytes than promised reach `cat`) must not rename a
    /// truncated file over the target: the byte-count check fails and the target is untouched.
    #[test]
    fn write_script_leaves_the_target_untouched_on_a_short_upload() {
        let d = crate::test_support::unique_dir("sywf");
        std::fs::create_dir_all(&d).unwrap();
        let target = d.join("target.txt");
        std::fs::write(&target, b"ORIGINAL").unwrap();
        let run_script = |len: usize, input: &[u8]| {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(write_script(target.to_str().unwrap(), len));
            run(c, Some(input), Duration::from_secs(5)).unwrap()
        };
        // Promised 100 bytes, only 5 arrive (the link dropped): the write fails, target intact.
        let o = run_script(100, b"short");
        assert_ne!(o.status, Some(0), "a short upload must fail");
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"ORIGINAL",
            "the target must not be replaced by a truncated file"
        );
        // No stray temp file is left behind.
        let strays: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("target.txt."))
            .collect();
        assert!(
            strays.is_empty(),
            "a failed write left a temp file: {strays:?}"
        );
        // A full write (all promised bytes arrive) replaces the target.
        let full = b"the whole payload";
        let o = run_script(full.len(), full);
        assert_eq!(o.status, Some(0), "a complete upload must succeed");
        assert_eq!(std::fs::read(&target).unwrap(), full);
        let _ = crate::test_support::remove_own(&d);
    }

    /// The write script under every POSIX-style login shell present: a complete, empty or large
    /// input replaces the target and keeps its mode; a short one changes nothing and leaves no
    /// temporary file. Names with spaces, quotes or a leading dash are plain names.
    #[test]
    fn write_script_behaves_the_same_under_each_shell() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::test_support::unique_dir("sywsh");
        std::fs::create_dir_all(&d).unwrap();
        let large = vec![b'x'; 3 * 1024 * 1024 + 7];
        let names = [
            "plain.txt",
            "with space.txt",
            "it's \"quoted\" $(x) `y`.txt",
            "-leading",
            "--two dashes",
        ];
        let mut ran = 0;
        for shell in ["sh", "dash", "bash", "zsh"] {
            if Command::new(shell).args(["-c", "true"]).output().is_err() {
                continue;
            }
            ran += 1;
            for name in names {
                let target = d.join(name);
                let go = |len: usize, input: &[u8]| {
                    let mut c = Command::new(shell);
                    c.current_dir(&d).arg("-c").arg(write_script(name, len));
                    run(c, Some(input), Duration::from_secs(20)).unwrap()
                };
                let at = format!("{shell} {name}");
                let o = go(3, b"new");
                assert_eq!(o.status, Some(0), "{at}: {}", o.stderr);
                assert_eq!(std::fs::read(&target).unwrap(), b"new", "{at}");
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
                for (len, input) in [(100, &b"short"[..]), (1, &b""[..]), (large.len(), b"x")] {
                    let o = go(len, input);
                    assert_eq!(o.status, Some(4), "{at} {len}: {}", o.stderr);
                    assert_eq!(std::fs::read(&target).unwrap(), b"new", "{at}");
                }
                for data in [&large[..], &b""[..]] {
                    let o = go(data.len(), data);
                    assert_eq!(o.status, Some(0), "{at}: {}", o.stderr);
                    assert_eq!(std::fs::read(&target).unwrap(), data, "{at}");
                    let mode = std::fs::metadata(&target).unwrap().permissions().mode();
                    assert_eq!(mode & 0o777, 0o640, "{at}");
                }
                std::fs::remove_file(&target).unwrap();
                let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
                assert!(left.is_empty(), "{at}: {left:?}");
            }
            // A directory that is not there: nothing is created and the failure is reported.
            let mut c = Command::new(shell);
            c.arg("-c")
                .arg(write_script(d.join("no/such").to_str().unwrap(), 1));
            let o = run(c, Some(b"x"), Duration::from_secs(20)).unwrap();
            assert_ne!(o.status, Some(0), "{shell}");
        }
        assert!(ran > 0);
        let _ = crate::test_support::remove_own(&d);
    }

    /// ARCH-F19-05: the ssh runner shares the bounded-wait helpers: a timeout kills the group
    /// and returns without waiting for a descendant that holds the pipes.
    #[test]
    fn a_timeout_does_not_wait_for_a_grandchild_holding_the_pipes() {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "sleep 40 & sleep 30"]);
        let t = std::time::Instant::now();
        let r = run(c, None, Duration::from_secs(1));
        assert_eq!(r.err().as_deref(), Some("timed out"));
        // A failure bound far above the 1 s timeout and below the 30 s hold.
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    }
}
