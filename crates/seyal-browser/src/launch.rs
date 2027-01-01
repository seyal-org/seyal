//! Starting the browser process: a private throwaway profile, the debugging pipe on descriptors
//! 3 (browser reads) and 4 (browser writes), its own process group so closing ends every helper
//! process, and background traffic (updates, sync, telemetry) off.

use crate::util::LockExt;
use std::{
    fs::File,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

/// Bytes of the browser's stderr kept for diagnostics.
const STDERR_TAIL: usize = 4096;

pub(crate) struct Launched {
    pub child: Child,
    /// We write here; the browser reads it as descriptor 3.
    pub to_browser: File,
    /// The browser writes descriptor 4; we read here.
    pub from_browser: File,
    pub stderr_tail: Arc<Mutex<Vec<u8>>>,
    /// False when the browser's own sandbox had to be turned off (running as root).
    pub sandbox: bool,
}

pub struct Options<'a> {
    pub exe: &'a Path,
    pub profile: &'a Path,
    pub headed: bool,
    /// False when running as root, where the browser refuses its sandbox.
    pub sandbox: bool,
    pub extra_args: &'a [String],
    pub width: u32,
    pub height: u32,
}

/// Flags every instance gets. Kept as data so the documentation can list them.
pub const BASE_FLAGS: &[&str] = &[
    "--remote-debugging-pipe",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--disable-default-apps",
    "--disable-extensions",
    "--disable-breakpad",
    "--metrics-recording-only",
    "--disable-client-side-phishing-detection",
    "--disable-domain-reliability",
    "--disable-field-trial-config",
    "--no-service-autorun",
    "--password-store=basic",
    "--use-mock-keychain",
    "--disable-features=Translate,OptimizationHints,OptimizationGuideModelDownloading,OnDeviceModel,\
MediaRouter,AutofillServerCommunication,CertificateTransparencyComponentUpdater,InterestFeedContentSuggestions",
];

/// Flags a setting may not add: they would move the profile out of its private directory, open a
/// debugging port or other network listener, or load code, which undoes what the launch
/// guarantees (BRW-09). Names are canonical (no leading dashes, no `=value`): Chromium accepts a
/// switch with one or two leading dashes, so a single-dash form must not slip past (SEC).
const REFUSED_FLAGS: &[&str] = &[
    "user-data-dir",
    // Covers remote-debugging-port and remote-debugging-address (a network listener) as well as
    // remote-debugging-pipe; the pipe is ours to add, never the caller's.
    "remote-debugging",
    "remote-allow-origins",
    "load-extension",
    "disable-extensions-except",
    "disable-web-security",
    "single-process",
    "no-zygote",
];

/// A switch's canonical name: lower-cased, with surrounding white space and every leading dash
/// stripped and any `=value` cut; `None` for a token the browser does not read as a switch. The
/// browser trims white space first and treats `-foo` and `--foo` alike, so both normalise to the
/// same name and neither can bypass the denylist or the sandbox report (BRW-09). A value in a
/// token of its own (`--name value`) or a bare word never acts as a switch.
fn canonical_flag(a: &str) -> Option<String> {
    a.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b')
        .strip_prefix('-')
        .map(|rest| {
            rest.trim_start_matches('-')
                .split('=')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        })
}

/// Whether a switch would make the browser open a network listener (chiefly a remote-debugging
/// port or address). Such a switch exposes the browser off the private pipe and is refused.
fn opens_network_listener(name: &str) -> bool {
    name.starts_with("remote-debugging-port")
        || name.starts_with("remote-debugging-address")
        || name.starts_with("remote-debugging-targets")
}

/// What is wrong with `browser.extra_args`, if anything, before anything is started.
pub fn extra_args_problem(args: &[String]) -> Option<String> {
    for a in args {
        let Some(name) = canonical_flag(a) else {
            continue;
        };
        if REFUSED_FLAGS.iter().any(|f| name.starts_with(f)) || opens_network_listener(&name) {
            return Some(format!(
                "browser.extra_args may not contain {a}: it would undo the private profile, open a network listener, or defeat the pipe-only debugging"
            ));
        }
    }
    None
}

/// Whether the browser runs with its own sandbox: not when the caller turned it off, nor when
/// `extra_args` did (BRW-09: what is reported is read from the final argument list).
pub(crate) fn sandboxed(requested: bool, extra_args: &[String]) -> bool {
    requested
        && !extra_args.iter().any(|a| {
            matches!(
                canonical_flag(a).as_deref(),
                Some("no-sandbox" | "disable-setuid-sandbox" | "disable-gpu-sandbox")
            )
        })
}

/// Environment names that carry the daemon socket or a Seyal token.
fn is_authority_var(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|n| {
        let n = n.to_ascii_uppercase();
        n.starts_with("SEYAL_SOCK") || n == "SEYAL_TOKEN" || n == "SEYAL_PANE_TOKEN"
    })
}

/// What a child does between fork and exec (see [`after_fork`]). Each step is async-signal-safe.
pub enum AfterFork {
    /// Makes the directory the working directory (`fchdir`), so the child starts in the exact
    /// directory that was opened and checked, not in whatever the path names by then.
    Directory(std::os::fd::OwnedFd),
    /// Places the two DevTools pipe ends, which the parent keeps open until `spawn` returns, on
    /// descriptors 3 and 4.
    PipeEnds {
        reads: std::os::fd::RawFd,
        writes: std::os::fd::RawFd,
    },
    /// Writes one byte to the stream, then waits for one byte from it: holds the child in the
    /// fork-to-exec window until the other end lets it go. For tests of a stalled start.
    Hold(std::os::fd::OwnedFd),
}

/// Runs `steps`, in order, in the child between fork and exec. The one place a start hooks into
/// that window, so no caller writes `unsafe` for it.
pub fn after_fork(cmd: &mut Command, steps: Vec<AfterFork>) {
    use std::os::fd::AsFd;
    // SAFETY: the closure runs in the forked child before exec and calls only async-signal-safe
    // functions (fcntl, dup2, close, fchdir, read, write) and neither allocates nor takes a lock.
    // `Directory` and `Hold` own their descriptors, which stay open in the child until exec.
    // `PipeEnds` names descriptors open in the child because the parent keeps both open until
    // `spawn` returns. Each is first copied to 10 or above with close-on-exec, so the dup2 onto 3
    // and 4 never overwrites the other end and is never a no-op that would keep close-on-exec
    // set. The copies are closed afterwards so they cannot survive exec even if close-on-exec did
    // not apply; a helper that inherited them would keep the pipe open after the browser process
    // itself has died.
    unsafe {
        cmd.pre_exec(move || {
            for step in &steps {
                match step {
                    AfterFork::Directory(fd) => rustix::process::fchdir(fd)?,
                    AfterFork::PipeEnds { reads, writes } => {
                        let (a, b) = (
                            libc::fcntl(*reads, libc::F_DUPFD_CLOEXEC, 10),
                            libc::fcntl(*writes, libc::F_DUPFD_CLOEXEC, 10),
                        );
                        if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        // `a` and `b` are at least 10, so closing them cannot drop 3 or 4.
                        if libc::close(a) < 0 || libc::close(b) < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    AfterFork::Hold(fd) => {
                        rustix::io::write(fd.as_fd(), &[1])?;
                        let mut release = [0];
                        rustix::io::read(fd.as_fd(), &mut release)?;
                    }
                }
            }
            Ok(())
        });
    }
}

pub(crate) fn launch(o: &Options) -> std::io::Result<Launched> {
    use std::os::fd::AsRawFd;
    // Both ends are close-on-exec; the child moves its two ends onto 3 and 4 just before exec.
    let (browser_reads, we_write) = std::io::pipe()?;
    let (we_read, browser_writes) = std::io::pipe()?;
    let (cin, cout) = (browser_reads.as_raw_fd(), browser_writes.as_raw_fd());

    let mut cmd = Command::new(o.exe);
    cmd.args(BASE_FLAGS)
        .arg(format!("--user-data-dir={}", o.profile.display()))
        .arg(format!("--window-size={},{}", o.width, o.height));
    if !o.headed {
        cmd.arg("--headless=new");
    }
    if !o.sandbox {
        // The browser refuses to start its sandbox as root; reported to the caller as sandbox:false.
        cmd.arg("--no-sandbox");
    }
    cmd.args(o.extra_args)
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // The browser (and every page script's renderer) gets no authority over the daemon by its
    // environment: no socket location and no token (the rule `childenv::clean` states in Core).
    for name in std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| is_authority_var(k))
    {
        cmd.env_remove(name);
    }
    // Its own process group, so closing ends every helper process it started.
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    after_fork(
        &mut cmd,
        vec![AfterFork::PipeEnds {
            reads: cin,
            writes: cout,
        }],
    );
    let mut child = cmd.spawn()?;
    drop((browser_reads, browser_writes));

    let stderr_tail = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut err) = child.stderr.take() {
        let tail = stderr_tail.clone();
        let _ = std::thread::Builder::new()
            .name("seyal-browser-stderr".into())
            .spawn(move || {
                let mut b = [0u8; 4096];
                while let Ok(n) = err.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    let mut t = tail.locked();
                    t.extend_from_slice(&b[..n]);
                    let over = t.len().saturating_sub(STDERR_TAIL);
                    t.drain(..over);
                }
            });
    }
    Ok(Launched {
        child,
        to_browser: File::from(std::os::fd::OwnedFd::from(we_write)),
        from_browser: File::from(std::os::fd::OwnedFd::from(we_read)),
        stderr_tail,
        sandbox: sandboxed(o.sandbox, o.extra_args),
    })
}

/// Ends the browser and every process it started (its own process group), then reaps it. It is
/// first given up to two seconds to exit after `Browser.close`, watched through `exited` (its pipe
/// closing), never by reaping: the group may only be signalled while the leader is unreaped.
pub(crate) fn terminate(child: &mut Child, exited: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !exited() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Signals the group `process_group(0)` made at launch. The child is not reaped yet (reaping
    // happens just below), so even an exited leader still holds its pid as a zombie and the group
    // id cannot have been given to anyone else.
    if let Some(pgid) = rustix::process::Pid::from_raw(child.id() as i32) {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A fresh owner-only profile directory below `base`, created atomically: an existing directory
/// (another runtime's live browser) is never reused or removed.
pub fn profile_dir(base: &Path, id: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    crate::util::create_private_dir(base)?;
    loop {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = base.join(format!("{id}-{}-{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_that_undo_the_launch_are_refused() {
        // BRW-09
        for bad in [
            "--user-data-dir=/home/x",
            "--remote-debugging-port=9222",
            "--remote-allow-origins=*",
            "--load-extension=/x",
            "--disable-web-security",
        ] {
            assert!(
                extra_args_problem(&args(&["--lang=en", bad])).is_some(),
                "{bad}"
            );
        }
        assert!(extra_args_problem(&args(&["--lang=en", "--force-dark-mode"])).is_none());
    }

    #[test]
    fn single_dash_switches_cannot_bypass_the_denylist_or_open_a_port() {
        // SEC/BRW-09: Chromium accepts `-foo` as well as `--foo`. A network-opening switch (and
        // every other refused flag) must be refused in either form, so neither can open a TCP
        // DevTools port or move the profile.
        for bad in [
            "-remote-debugging-port=0",
            "--remote-debugging-port=0",
            "-remote-debugging-port=9222",
            "-remote-debugging-address=0.0.0.0",
            "-user-data-dir=/tmp/x",
            "-load-extension=/x",
            "-disable-web-security",
            "-single-process",
        ] {
            assert!(
                extra_args_problem(&args(&["--lang=en", bad])).is_some(),
                "{bad}"
            );
        }
        // A harmless single-dash switch is still allowed.
        assert!(extra_args_problem(&args(&["-force-dark-mode"])).is_none());
    }

    #[test]
    fn sandbox_is_read_from_the_final_argument_list() {
        assert!(sandboxed(true, &args(&["--lang=en"])));
        assert!(!sandboxed(true, &args(&["--no-sandbox"])));
        // A single-dash form turns the sandbox off just the same, so the report must say so too.
        assert!(!sandboxed(true, &args(&["-no-sandbox"])));
        assert!(!sandboxed(true, &args(&["-disable-setuid-sandbox"])));
        assert!(!sandboxed(false, &[]));
    }

    #[test]
    fn authority_variables_are_recognised() {
        use std::ffi::OsStr;
        assert!(is_authority_var(OsStr::new("SEYAL_SOCKET")));
        assert!(is_authority_var(OsStr::new("seyal_sock_path")));
        assert!(is_authority_var(OsStr::new("SEYAL_TOKEN")));
        assert!(!is_authority_var(OsStr::new("PATH")));
    }

    #[test]
    fn the_child_inherits_the_pipe_only_on_descriptors_3_and_4() {
        use std::os::unix::fs::PermissionsExt;
        // Hold extra files so leftover pipe copies would land well above 19 if they leaked.
        let held: Vec<_> = (0..40).map(|_| File::open("/dev/null").unwrap()).collect();
        let dir = std::env::temp_dir().join(format!(
            "seyal-browser-fds-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("fds");
        let exe = dir.join("list-fds");
        // Identity comes from fstat, not /dev/fd names: `/bin/sh` may keep the helper script
        // itself open, and that extra descriptor is not a leftover pipe copy.
        let script = r#"#!/usr/bin/env python3
import os, time
out = "OUTPATH"
rows = []
for i in range(81):
    try:
        st = os.fstat(i)
    except OSError:
        continue
    rows.append(f"{i} {st.st_dev} {st.st_ino}")
tmp = out + ".tmp"
with open(tmp, "w") as f:
    f.write("\n".join(rows) + "\n")
os.replace(tmp, out)
time.sleep(30)
"#
        .replace("OUTPATH", &list.display().to_string());
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let profile = dir.join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        let mut launched = launch(&Options {
            exe: &exe,
            profile: &profile,
            headed: false,
            sandbox: false,
            extra_args: &[],
            width: 800,
            height: 600,
        })
        .unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !list.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let opened: Vec<(i32, u64, u64)> = std::fs::read_to_string(&list)
            .unwrap()
            .lines()
            .map(|l| {
                let mut p = l.split_whitespace();
                (
                    p.next().unwrap().parse().unwrap(),
                    p.next().unwrap().parse().unwrap(),
                    p.next().unwrap().parse().unwrap(),
                )
            })
            .collect();
        terminate(&mut launched.child, || true);
        drop(held);
        let ids: Vec<_> = opened.iter().map(|(fd, _, _)| *fd).collect();
        assert!(ids.contains(&3) && ids.contains(&4), "pipe ends: {ids:?}");
        let pipe_ids: Vec<_> = opened
            .iter()
            .filter(|(fd, _, _)| *fd == 3 || *fd == 4)
            .map(|(_, dev, ino)| (*dev, *ino))
            .collect();
        let extra: Vec<_> = opened
            .iter()
            .filter(|(fd, dev, ino)| *fd != 3 && *fd != 4 && pipe_ids.contains(&(*dev, *ino)))
            .map(|(fd, _, _)| *fd)
            .collect();
        assert!(
            extra.is_empty(),
            "the child inherited leftover pipe copies: {extra:?} (all {ids:?})"
        );
    }
}

#[cfg(test)]
mod switch_tests {
    use super::*;

    fn refused(a: &str) -> bool {
        extra_args_problem(&[a.to_owned()]).is_some()
    }

    #[test]
    fn only_switches_are_judged_in_every_form_the_browser_reads() {
        for a in [
            "--remote-debugging-port=1",
            "-remote-debugging-port=1",
            "--Remote-Debugging-Port=1",
            " --remote-debugging-port=1",
            "\t-remote-debugging-port=1 ",
            "\n--user-data-dir=/x",
            "\x0b--no-zygote",
        ] {
            assert!(refused(a), "{a:?}");
        }
        for a in [
            "remote-debugging-notes",
            "single-process-note",
            "--lang=de",
            "de",
        ] {
            assert!(!refused(a), "{a:?}");
        }
        assert!(!sandboxed(true, &[" --no-sandbox".to_owned()]));
        assert!(sandboxed(true, &["no-sandbox".to_owned()]));
    }
}
