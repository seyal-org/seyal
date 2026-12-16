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
        .stderr(Stdio::piped())
        .env_remove("SEYAL_SOCKET")
        .env_remove("SEYAL_PANE_TOKEN");
    // Its own process group, so closing ends every helper process it started.
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // SAFETY: the closure runs in the forked child before exec and calls only async-signal-safe
    // functions (fcntl, dup2) on `cin`/`cout`, which are open in the child: the parent keeps both
    // open until `spawn` returns. Each is first copied to 10 or above, so the dup2 onto 3 and 4
    // never overwrites the other end and is never a no-op that would keep close-on-exec set.
    unsafe {
        cmd.pre_exec(move || {
            let (a, b) = (
                libc::fcntl(cin, libc::F_DUPFD, 10),
                libc::fcntl(cout, libc::F_DUPFD, 10),
            );
            if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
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
        sandbox: o.sandbox,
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
