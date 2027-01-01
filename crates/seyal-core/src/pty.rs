//! A child process on a pseudo-terminal.

use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::Path,
};

use anyhow::Result;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

pub use portable_pty::Child;

mod command_auth;
pub(crate) use command_auth::{CommandAuth, OPT_IN as COMMAND_REPORT_OPT_IN};

pub struct Pty {
    master: Option<Box<dyn MasterPty + Send>>,
    cell_size: Option<(u32, u32)>,
    command_auth: Option<CommandAuth>,
}

pub struct Spawned {
    pub pty: Pty,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Box<dyn Child + Send + Sync>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(1),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Allocates a PTY pair. The system pool is shared by every process and can be momentarily
/// exhausted or contended on a busy machine, so a failure is retried briefly (bounded) before it
/// is reported.
fn open_pty(cols: u16, rows: u16) -> Result<portable_pty::PtyPair> {
    let mut attempt = 0u32;
    loop {
        match native_pty_system().openpty(size(cols, rows)) {
            Ok(pair) => return Ok(pair),
            Err(_) if attempt < 5 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Starts `argv`, or the user's login shell when it is empty, with `env` added.
/// `cwd` defaults to the home directory.
pub fn spawn(
    argv: &[String],
    cols: u16,
    rows: u16,
    cwd: Option<&Path>,
    env: &[(&str, &OsStr)],
) -> Result<Spawned> {
    let pair = open_pty(cols, rows)?;
    let mut command = match argv.split_first() {
        None => CommandBuilder::new_default_prog(),
        Some((program, args)) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            command
        }
    };
    if let Some(cwd) = cwd {
        command.cwd(cwd);
    }
    // Runtime context must come only from this child's explicit environment, not the daemon.
    // This also prevents a resumed or saved-host child inheriting its parent's stale context.
    for name in [
        "SEYAL_TOKEN",
        "SEYAL_PANE_TOKEN",
        "SEYAL_PANE",
        "SEYAL_SESSION",
        "SEYAL_CLI",
        "SEYAL_PANE_CHANNEL",
        crate::pane_route::ENV,
    ] {
        command.env_remove(name);
    }
    // A child never inherits another agent's identity from the daemon's own environment.
    for (name, _) in std::env::vars_os() {
        if name
            .to_str()
            .is_some_and(|n| n.to_ascii_uppercase().starts_with("SEYAL_AGENT_"))
        {
            command.env_remove(name);
        }
    }
    for (name, value) in env {
        command.env(name, value);
    }
    command.env_remove(command_auth::OPT_IN);
    command.env_remove(command_auth::PATH);
    command.env_remove("SEYAL_COMMAND_REPORT_SOCKET");
    let command_auth = env
        .iter()
        .any(|(key, value)| *key == command_auth::OPT_IN && *value == OsStr::new("1"))
        .then(|| command_auth::CommandAuth::create().ok())
        .flatten();
    if let Some(auth) = &command_auth {
        command.env(command_auth::PATH, &auth.path);
    }
    // Remote hosts rarely have a modern terminfo, so claim xterm.
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // Apps started from the Finder have no locale, and programs then assume
    // ASCII.
    if ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .all(|v| std::env::var_os(v).is_none())
    {
        let utf8 = if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        };
        command.env("LANG", utf8);
    }
    crate::childenv::clean_pty(&mut command);
    #[cfg(unix)]
    if argv.is_empty() {
        validate_login_shell_interpreter(&command.get_shell())?;
    }
    let child = pair.slave.spawn_command(command)?;
    // Keeping the slave open would stop the reader ever seeing end of file.
    drop(pair.slave);
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    Ok(Spawned {
        pty: Pty {
            master: Some(pair.master),
            cell_size: None,
            command_auth,
        },
        reader,
        writer,
        child,
    })
}

/// A login shell can be an executable script. On some platforms the PTY child launcher reports
/// that script as started even when the kernel cannot load its shebang interpreter. Check that
/// interpreter before publishing a session so cold restore can keep the pane and report failure.
/// This does not inspect or reinterpret the user's shell command.
#[cfg(unix)]
fn validate_login_shell_interpreter(shell: &str) -> Result<()> {
    use std::{
        ffi::OsStr,
        io::BufRead,
        os::unix::{
            ffi::OsStrExt,
            fs::{OpenOptionsExt, PermissionsExt},
        },
    };

    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(shell)
    {
        Ok(file) => file,
        Err(_) => return Ok(()), // `spawn_command` returns the authoritative error below.
    };
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.file_type().is_file())
    {
        return Ok(());
    }
    let mut line = Vec::with_capacity(128);
    if std::io::BufReader::new(file)
        .take(256)
        .read_until(b'\n', &mut line)
        .is_err()
    {
        return Ok(());
    }
    if !line.starts_with(b"#!") {
        return Ok(());
    }
    if line.len() == 256 && line.last() != Some(&b'\n') {
        return Ok(());
    }
    let command = line[2..]
        .iter()
        .copied()
        .skip_while(u8::is_ascii_whitespace)
        .collect::<Vec<_>>();
    let interpreter = command
        .split(u8::is_ascii_whitespace)
        .find(|part| !part.is_empty())
        .unwrap_or_default();
    if interpreter.is_empty() || !interpreter.starts_with(b"/") {
        return Ok(());
    }
    let path = Path::new(OsStr::from_bytes(interpreter));
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!(
                "login shell interpreter {:?} does not exist",
                path.display()
            );
        }
        Err(_) => return Ok(()),
    };
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        anyhow::bail!(
            "login shell interpreter {:?} is not executable",
            path.display()
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn validate_login_shell_interpreter(_shell: &str) -> Result<()> {
    Ok(())
}

impl Pty {
    pub(crate) fn take_command_auth(&mut self) -> Option<CommandAuth> {
        self.command_auth.take()
    }

    /// The master descriptor, for handing the terminal to a successor daemon.
    pub fn raw_fd(&self) -> Option<std::os::fd::RawFd> {
        self.master.as_ref()?.as_raw_fd()
    }

    /// A poll handle for the reader thread. It shares readiness with the PTY master and is kept
    /// open independently so a handoff can wake and pause the reader without closing the PTY.
    pub(crate) fn duplicate_poll_fd(&self) -> std::io::Result<std::os::fd::OwnedFd> {
        use std::os::fd::BorrowedFd;
        let raw = self
            .raw_fd()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotConnected))?;
        // SAFETY: the borrow of `self` keeps the master alive while its descriptor is cloned.
        // The resulting owned poll descriptor has its own lifetime.
        let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
        borrowed.try_clone_to_owned()
    }

    /// The kernel's idea of the terminal size.
    pub fn size(&self) -> Option<(u16, u16)> {
        self.master
            .as_ref()?
            .get_size()
            .ok()
            .map(|s| (s.cols, s.rows))
    }

    /// The terminal device name the programs in this pane have as their controlling terminal
    /// (`ttys004`, `pts/3`), without the `/dev/` prefix, when the system can say.
    pub fn tty_name(&self) -> Option<String> {
        let path = self.master.as_ref()?.tty_name()?;
        let name = path.to_string_lossy();
        Some(name.strip_prefix("/dev/").unwrap_or(&name).to_owned())
    }

    /// Whether a program in front reads the terminal in raw mode, as a line editor does (not
    /// the line discipline's own canonical line), when the system can say.
    pub(crate) fn line_editor_active(&self) -> Option<bool> {
        let termios = self.master.as_ref()?.get_termios()?;
        Some(termios.local_flags.bits() & libc::ICANON == 0)
    }

    /// The process group currently in front, if the system can say.
    pub fn foreground(&self) -> Option<i32> {
        self.master.as_ref()?.process_group_leader()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        self.resize_with_cell_size(cols, rows, None)
    }

    pub(crate) fn resize_with_cell_size(
        &mut self,
        cols: u16,
        rows: u16,
        cell: Option<(u32, u32)>,
    ) -> Result<()> {
        let cell_size = cell.or(self.cell_size);
        let mut dimensions = size(cols, rows);
        if let Some((width, height)) = cell_size {
            let pixels =
                |count, cell: u32| u16::try_from(u32::from(count) * cell).unwrap_or(u16::MAX);
            dimensions.pixel_width = pixels(dimensions.cols, width);
            dimensions.pixel_height = pixels(dimensions.rows, height);
        }
        self.master
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("PTY master is closed"))?
            .resize(dimensions)?;
        self.cell_size = cell_size;
        Ok(())
    }

    /// Closes the master descriptor during rejected-session disposal. Published PTYs never call
    /// this; the worker owns the remaining cloned reader/writer handles until they finish.
    pub(crate) fn close_master(&mut self) {
        self.master.take();
    }
}

/// The shell `spawn` starts when given no program: `$SHELL`, else the one in
/// the password database, else `/bin/sh`.
pub fn login_shell() -> String {
    CommandBuilder::new_default_prog().get_shell()
}

/// The login shell as a child with `env` added would pick it (`SHELL` in `env` wins).
pub fn login_shell_with(env: &[(&str, &OsStr)]) -> String {
    let mut c = CommandBuilder::new_default_prog();
    for (k, v) in env {
        c.env(k, v);
    }
    c.get_shell()
}

/// A terminal master received from a predecessor daemon (live handoff, STATE-009). The child is
/// not ours to wait on, so exit is detected by the process disappearing and its status is unknown.
mod adopted {
    use std::{
        fs::File,
        io::{Error, Result as IoResult},
        os::fd::{AsRawFd, OwnedFd, RawFd},
        sync::Arc,
        time::Duration,
    };

    use portable_pty::{ChildKiller, ExitStatus, MasterPty, PtySize};

    #[derive(Debug)]
    pub(crate) struct Master(pub Arc<OwnedFd>);

    fn io(e: Error) -> anyhow::Error {
        anyhow::anyhow!(e)
    }

    impl Master {
        fn dup(&self) -> IoResult<File> {
            Ok(File::from(self.0.try_clone()?))
        }
    }

    impl MasterPty for Master {
        fn resize(&self, size: PtySize) -> Result<(), anyhow::Error> {
            let ws = rustix::termios::Winsize {
                ws_row: size.rows,
                ws_col: size.cols,
                ws_xpixel: size.pixel_width,
                ws_ypixel: size.pixel_height,
            };
            rustix::termios::tcsetwinsize(&*self.0, ws).map_err(|e| io(Error::from(e)))
        }

        fn get_size(&self) -> Result<PtySize, anyhow::Error> {
            let ws = rustix::termios::tcgetwinsize(&*self.0).map_err(|e| io(Error::from(e)))?;
            Ok(PtySize {
                rows: ws.ws_row,
                cols: ws.ws_col,
                pixel_width: ws.ws_xpixel,
                pixel_height: ws.ws_ypixel,
            })
        }

        fn try_clone_reader(&self) -> Result<Box<dyn std::io::Read + Send>, anyhow::Error> {
            Ok(Box::new(self.dup().map_err(io)?))
        }

        fn take_writer(&self) -> Result<Box<dyn std::io::Write + Send>, anyhow::Error> {
            Ok(Box::new(self.dup().map_err(io)?))
        }

        fn process_group_leader(&self) -> Option<libc::pid_t> {
            let g = rustix::termios::tcgetpgrp(&*self.0).ok()?.as_raw_pid();
            (g > 0).then_some(g)
        }

        fn as_raw_fd(&self) -> Option<RawFd> {
            Some(self.0.as_raw_fd())
        }

        fn tty_name(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    /// A handed-over child, known only by its pid. Once it has been seen gone it stays gone
    /// (shared by every killer cloned from it): a later process reusing the pid is never taken
    /// for it, signalled, or reported as running.
    #[derive(Debug, Clone)]
    pub(crate) struct Adopted {
        pid: i32,
        gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Adopted {
        pub(crate) fn new(pid: i32) -> Self {
            Self {
                pid,
                gone: Default::default(),
            }
        }

        fn exists(&self) -> bool {
            use std::sync::atomic::Ordering;
            if self.gone.load(Ordering::Acquire) {
                return false;
            }
            let exists = crate::platform::sys::exists(self.pid);
            if !exists {
                self.gone.store(true, Ordering::Release);
            }
            exists
        }
    }

    impl ChildKiller for Adopted {
        fn kill(&mut self) -> IoResult<()> {
            if !self.exists() {
                return Ok(());
            }
            // A pid we were handed; a stale one fails with ESRCH.
            crate::platform::sys::signal(self.pid, rustix::process::Signal::HUP)?;
            // As for a child started here: one that ignores the hangup is killed after a short
            // grace, so a closed pane cannot keep its terminal and session slot indefinitely.
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(50));
                if !self.exists() {
                    return Ok(());
                }
            }
            // The handed-over child leads its own terminal session. A pid reused since the last
            // check (50 ms) would also have to lead a new session of that same id: possible in
            // principle, negligible in practice.
            let leads_own_session = rustix::process::Pid::from_raw(self.pid)
                .and_then(|pid| rustix::process::getsid(Some(pid)).ok())
                .is_some_and(|sid| sid.as_raw_nonzero().get() == self.pid);
            if leads_own_session {
                crate::platform::sys::signal(self.pid, rustix::process::Signal::KILL)?;
            }
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(self.clone())
        }
    }

    impl portable_pty::Child for Adopted {
        fn try_wait(&mut self) -> IoResult<Option<ExitStatus>> {
            Ok((!self.exists())
                .then(|| ExitStatus::with_signal("exit status unavailable after live handoff")))
        }

        fn wait(&mut self) -> IoResult<ExitStatus> {
            loop {
                if let Some(s) = self.try_wait()? {
                    return Ok(s);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn process_id(&self) -> Option<u32> {
            u32::try_from(self.pid).ok()
        }
    }
}

/// Takes over a terminal master whose child `pid` keeps running (live handoff).
pub fn adopt(fd: std::os::fd::OwnedFd, pid: i32, cols: u16, rows: u16) -> Result<Spawned> {
    let master = adopted::Master(std::sync::Arc::new(fd));
    let cell_size = master.get_size().ok().and_then(|size| {
        let width = size.pixel_width.checked_div(size.cols)?;
        let height = size.pixel_height.checked_div(size.rows)?;
        (width > 0 && height > 0).then_some((u32::from(width), u32::from(height)))
    });
    let mut pty = Pty {
        master: Some(Box::new(master)),
        cell_size,
        command_auth: None,
    };
    let _ = pty.resize(cols, rows);
    let master = pty
        .master
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("new PTY master is absent"))?;
    let reader = master.try_clone_reader()?;
    let writer = master.take_writer()?;
    Ok(Spawned {
        pty,
        reader,
        writer,
        child: Box::new(adopted::Adopted::new(pid)),
    })
}

/// The text the PTY library gives for a child ended by `signal`: the library formats it with the
/// C library's `strsignal`, and building the status the same way it does gives the identical
/// wording on this system with no foreign call here.
#[cfg(unix)]
pub(crate) fn signal_text(signal: i32) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    // A wait status whose low bits are the signal number says "killed by that signal".
    let status = std::process::ExitStatus::from_raw(signal);
    portable_pty::ExitStatus::from(status)
        .signal()
        .map(str::to_owned)
}

/// Whether `description` (the text for the signal that ended a child, as the PTY library passes
/// it on) is exactly the text of SIGHUP, SIGINT or SIGTERM on this system. An exact comparison
/// with this system's own wording: a different text, another system's wording, or a signal that
/// merely looks similar never matches.
#[cfg(unix)]
pub(crate) fn is_interrupt_signal(description: &str) -> bool {
    [libc::SIGHUP, libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .any(|signal| signal_text(signal).as_deref() == Some(description))
}

#[cfg(not(unix))]
pub(crate) fn signal_text(_signal: i32) -> Option<String> {
    None
}

#[cfg(not(unix))]
pub(crate) fn is_interrupt_signal(_description: &str) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use portable_pty::ChildKiller;
    use std::io::Read;
    use std::time::{Duration, Instant};

    #[test]
    fn a_handed_over_child_that_ignores_the_hangup_is_still_killed() {
        let argv = ["/bin/sh", "-c", "trap '' HUP; echo ready; exec sleep 300"].map(String::from);
        let mut spawned = super::spawn(&argv, 80, 24, None, &[]).unwrap();
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !String::from_utf8_lossy(&seen).contains("ready") {
            let n = spawned.reader.read(&mut buf).unwrap();
            assert!(n > 0, "child ended before it was ready");
            seen.extend_from_slice(&buf[..n]);
        }
        let pid = i32::try_from(spawned.child.process_id().unwrap()).unwrap();

        super::adopted::Adopted::new(pid).kill().unwrap();

        let until = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = spawned.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < until,
                "a child ignoring SIGHUP survived the kill"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(!status.success());
    }
}
