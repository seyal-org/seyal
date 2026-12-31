//! Environment hygiene for processes Seyal starts (sessions, jobs, plugin hooks, gate runs).
//!
//! Any same-user process that can reach the daemon socket has every scope (see
//! `docs/security.md`). Children must not be handed the socket's location, so none inherits
//! `SEYAL_SOCKET` (or any `SEYAL_SOCK*` name), and a caller cannot set one explicitly.

use std::{
    ffi::OsStr,
    io::Read,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::{Duration, Instant},
};

use portable_pty::CommandBuilder;

/// The safety floor of the names a workspace's `env` or `terminal.pane_env` may set (BIN-07,
/// AUZ-04). A name starting with one of these prefixes (any case) is refused: Seyal's own context
/// and credentials (`SEYAL_`, which hooks trust) and what the dynamic loader reads.
/// The floor is code, so no setting or saved file can lower it.
pub const REFUSED_ENV_PREFIXES: &[&str] = &["SEYAL_", "LD_", "DYLD_"];

/// Exact names refused for the same reason: they change how a shell, a runtime or git starts
/// the next program, or where Seyal's hook commands are found. A documented default list of
/// the common ones; it is not complete, which is why `pane_env` entries and workspace variables
/// are the user's own and still reviewed by `env_name_ok`.
pub const REFUSED_ENV_NAMES: &[&str] = &[
    "PATH",
    "HOME",
    "SHELL",
    "TERM",
    "IFS",
    "PS4",
    "BASH_ENV",
    "ENV",
    "ZDOTDIR",
    "PROMPT_COMMAND",
    "CDPATH",
    "NODE_OPTIONS",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_EXEC_PATH",
    "GIT_ASKPASS",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_COUNT",
];

/// Whether an environment variable name is on the refused list ([`REFUSED_ENV_PREFIXES`],
/// [`REFUSED_ENV_NAMES`]) or names a socket.
pub fn is_refused_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    REFUSED_ENV_PREFIXES.iter().any(|p| upper.starts_with(p))
        || REFUSED_ENV_NAMES.contains(&upper.as_str())
}

/// Most entries `env.refused_names` may hold.
pub const MAX_EXTRA_REFUSED: usize = 64;

/// The entries of `env.refused_names` (comma or newline separated, or a JSON array of strings):
/// `(valid entries, upper-cased; invalid entries as written)`. An entry is a variable name
/// (`[A-Za-z_][A-Za-z0-9_]*`) or such a name followed by `*`, which refuses every name starting
/// with it. They extend the floor ([`is_refused_env_name`]); nothing here can lower it.
pub fn parse_refused_extra(text: &str) -> (Vec<String>, Vec<String>) {
    let items: Vec<String> =
        serde_json::from_str::<Vec<String>>(text.trim()).unwrap_or_else(|_| {
            text.split([',', '\n'])
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        });
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for item in items {
        let item = item.trim().to_owned();
        let stem = item.strip_suffix('*').unwrap_or(&item);
        let plain = stem
            .chars()
            .enumerate()
            .all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()));
        if plain && !stem.is_empty() {
            ok.push(item.to_ascii_uppercase());
        } else {
            bad.push(item);
        }
    }
    (ok, bad)
}

/// [`is_refused_env_name`] plus the user's own additions (`env.refused_names`, already parsed by
/// [`parse_refused_extra`]): an exact name, or a prefix when the entry ends in `*`.
pub fn is_refused_env_name_with(name: &str, extra: &[String]) -> bool {
    if is_refused_env_name(name) {
        return true;
    }
    let upper = name.to_ascii_uppercase();
    extra.iter().any(|e| match e.strip_suffix('*') {
        Some(prefix) => upper.starts_with(prefix),
        None => upper == *e,
    })
}

/// One `NAME=value` entry, or `None` for a malformed one, a name that is not a plain identifier,
/// a name on the safety floor or in `extra`, or a value holding a NUL.
pub(crate) fn parse_env_entry(entry: &str, extra: &[String]) -> Option<(String, String)> {
    let (name, value) = entry.split_once('=')?;
    let (name, value) = (name.trim(), value.trim());
    let plain = name
        .chars()
        .enumerate()
        .all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()));
    (plain && !name.is_empty() && !is_refused_env_name_with(name, extra) && !value.contains('\0'))
        .then(|| (name.to_string(), value.to_string()))
}

/// Whether an environment variable name carries the socket path.
pub fn is_socket_var(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|n| n.to_ascii_uppercase().starts_with("SEYAL_SOCK"))
}

fn is_pane_route_var(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|n| n.eq_ignore_ascii_case(crate::pane_route::ENV))
}

fn is_managed_service_var(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|n| n.eq_ignore_ascii_case(crate::managed_service::ENV))
}

fn inherited_socket_and_manager_vars() -> Vec<std::ffi::OsString> {
    std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| is_socket_var(k) || is_managed_service_var(k))
        .collect()
}

/// Whether an environment variable name carries a Seyal credential: the token an adapter or CLI
/// presents (`SEYAL_TOKEN`) or a pane's own (`SEYAL_PANE_TOKEN`). Only a session's own shell is
/// handed its pane token (`pane_env`); no other child inherits one by accident.
pub fn is_credential_var(name: &OsStr) -> bool {
    name.to_str().is_some_and(|n| {
        matches!(
            n.to_ascii_uppercase().as_str(),
            "SEYAL_TOKEN" | "SEYAL_PANE_TOKEN"
        )
    })
}

/// A process to start (`Command::new`) for every place the runtime launches one. A ranked lock
/// held while a child is started and waited for would stall everything behind it, so (while the
/// lock-order checker is on) starting one with a ranked lock held panics.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    crate::lockrank::assert_none_held("starting a process");
    Command::new(program)
}

/// Removes socket and credential variables from `c`, whether inherited or set on it. Call after
/// setting env. For jobs, plugin hooks and actions, gate and git runs: none holds any authority
/// over the daemon by way of its environment.
pub fn clean(c: &mut Command) -> &mut Command {
    for k in inherited_socket_and_manager_vars().into_iter().chain(
        std::env::vars_os()
            .map(|(k, _)| k)
            .filter(|k| is_credential_var(k) || is_pane_route_var(k)),
    ) {
        c.env_remove(k);
    }
    for k in c
        .get_envs()
        .map(|(k, _)| k.to_owned())
        .filter(|k| {
            is_socket_var(k)
                || is_credential_var(k)
                || is_pane_route_var(k)
                || is_managed_service_var(k)
        })
        .collect::<Vec<_>>()
    {
        c.env_remove(k);
    }
    c
}

/// The same for a PTY command.
pub fn clean_pty(c: &mut CommandBuilder) {
    let mut names = inherited_socket_and_manager_vars();
    names.extend(
        c.iter_full_env_as_str()
            .map(|(k, _)| std::ffi::OsString::from(k))
            .filter(|k| is_socket_var(k) || is_managed_service_var(k)),
    );
    for k in names {
        c.env_remove(k);
    }
}

/// Result of a bounded process run.
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
    pub timed_out: bool,
}

/// How long reader threads get to finish after the process is gone (or killed) before whatever
/// they already read is returned and they are left to end on their own (a descendant that left
/// the group may hold the pipe open for a long time).
const READER_GRACE: Duration = Duration::from_millis(250);

/// The most a reader gets to take what is already in its pipe. On a busy machine it can fall
/// behind by more than the grace, and output cut there would pass for the whole of it.
const READER_DRAIN: Duration = Duration::from_secs(2);

const PIPE_OPEN: u8 = 0;
const PIPE_EOF: u8 = 1;
const PIPE_ERROR: u8 = 2;
const PIPE_OVERFLOW: u8 = 3;

/// Starts `c` in its own process group, so a timeout can end the whole tree.
pub fn own_group(c: &mut Command) -> &mut Command {
    std::os::unix::process::CommandExt::process_group(c, 0)
}

/// Kills the child's whole process group (see [`own_group`]), then reaps the child. Call it only
/// for a child that has not been reaped (`try_wait` returned `None` or was never called).
pub fn kill_group(child: &mut std::process::Child) {
    // Signals the group `own_group` made. The child is not reaped yet (the caller's contract),
    // so even an exited leader still holds its pid as a zombie and the group id cannot have been
    // given to anyone else.
    let _ = crate::platform::sys::signal_group(child.id() as i32, rustix::process::Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads one pipe on its own thread, keeping what arrives (at most `cap` bytes) where the owner
/// can take it at any time, so a pipe that never closes cannot hold the result back.
pub struct Capture {
    buf: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    pipe: std::sync::Arc<AtomicU8>,
    /// A second handle on the pipe, to see whether anything is left in it. The reader closes it
    /// when it ends, so a writer past the cap still finds the pipe closed.
    watch: std::sync::Arc<std::sync::Mutex<Option<OwnedFd>>>,
    /// Set while the reader holds bytes it has taken from the pipe and not stored yet.
    busy: std::sync::Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

/// Whether `fd` has something to read or has ended; waits for it when `wait` is set.
fn readable(fd: BorrowedFd<'_>, wait: bool) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
    poll(&mut fds, (!wait).then_some(&now)).is_ok_and(|n| n > 0)
}

impl Capture {
    pub fn spawn(r: Option<impl Read + AsFd + Send + 'static>, cap: usize) -> Capture {
        let watch = r.as_ref().and_then(|r| r.as_fd().try_clone_to_owned().ok());
        Capture::start(r, watch, cap)
    }

    fn start(r: Option<impl Read + Send + 'static>, watch: Option<OwnedFd>, cap: usize) -> Capture {
        let waits = watch.as_ref().and_then(|fd| fd.try_clone().ok());
        let watch = std::sync::Arc::new(std::sync::Mutex::new(watch));
        let closes = watch.clone();
        let busy = std::sync::Arc::new(AtomicBool::new(false));
        let taking = busy.clone();
        let buf = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mine = buf.clone();
        let pipe = std::sync::Arc::new(AtomicU8::new(PIPE_OPEN));
        let status = pipe.clone();
        let read = move || {
            let Some(mut r) = r else {
                status.store(PIPE_ERROR, Ordering::Release);
                return;
            };
            let mut chunk = [0u8; 8192];
            loop {
                let room = cap.saturating_sub(mine.lock().map_or(cap, |b| b.len()));
                if room == 0 {
                    status.store(PIPE_OVERFLOW, Ordering::Release);
                    return;
                }
                if let Some(fd) = &waits {
                    readable(fd.as_fd(), true);
                }
                taking.store(true, Ordering::SeqCst);
                match r.read(&mut chunk[..room.min(8192)]) {
                    Ok(0) => {
                        status.store(PIPE_EOF, Ordering::Release);
                        return;
                    }
                    Err(_) => {
                        status.store(PIPE_ERROR, Ordering::Release);
                        return;
                    }
                    Ok(n) => {
                        if let Ok(mut b) = mine.lock() {
                            b.extend_from_slice(&chunk[..n]);
                        } else {
                            status.store(PIPE_ERROR, Ordering::Release);
                            return;
                        }
                        taking.store(false, Ordering::SeqCst);
                    }
                }
            }
        };
        let thread = std::thread::spawn(move || {
            read();
            closes.lock().unwrap_or_else(|e| e.into_inner()).take();
        });
        Capture {
            buf,
            pipe,
            watch,
            busy,
            thread,
        }
    }

    /// Whether everything written to the pipe so far has been stored. The pipe is looked at
    /// before `busy`: bytes no longer in it are then either stored or still being taken.
    fn drained(&self) -> bool {
        let left = self
            .watch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|fd| readable(fd.as_fd(), false));
        !left && !self.busy.load(Ordering::SeqCst)
    }

    /// Whether the pipe has closed (or the cap was reached).
    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    fn pipe_finished(&self) -> bool {
        self.pipe.load(Ordering::Acquire) != PIPE_OPEN
    }

    /// What was read so far, after waiting up to `wait` for the pipe to close. A reader still
    /// blocked after that is left running; it ends when the pipe closes.
    pub fn finish(self, wait: Duration) -> Vec<u8> {
        let end = Instant::now() + wait;
        while !self.thread.is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
        if self.thread.is_finished() {
            let _ = self.thread.join();
        }
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Returns bytes and whether the reader reached EOF without a read error or output overflow.
    /// `cap` is the accepted payload ceiling; the caller captures one extra byte to detect overflow.
    fn finish_complete(self, wait: Duration, cap: usize) -> (Vec<u8>, bool) {
        let end = Instant::now() + wait;
        while self.pipe.load(Ordering::Acquire) == PIPE_OPEN && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
        let status = self.pipe.load(Ordering::Acquire);
        if self.thread.is_finished() {
            let _ = self.thread.join();
        }
        let bytes = std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()));
        let complete = status == PIPE_EOF && bytes.len() <= cap;
        let mut bytes = bytes;
        bytes.truncate(cap);
        (bytes, complete)
    }
}

/// After the child has exited or been killed: gives both readers a short grace to reach end of
/// file and returns what they have read. A descendant that still holds a pipe (and survived the
/// group kill, or the child exited on its own) is not waited for and not signalled: its group may
/// be gone and its id reused once the child is reaped, so nothing here sends a signal. What the
/// child wrote is still taken when a reader has fallen behind, within [`READER_DRAIN`].
pub fn collect(o: Capture, e: Capture) -> (Vec<u8>, Vec<u8>) {
    settle(&o, &e, Capture::is_finished);
    (o.finish(Duration::ZERO), e.finish(Duration::ZERO))
}

fn settle(o: &Capture, e: &Capture, finished: fn(&Capture) -> bool) {
    let begun = Instant::now();
    while !(finished(o) && finished(e)) {
        let waited = begun.elapsed();
        let drained = || (finished(o) || o.drained()) && (finished(e) || e.drained());
        if waited >= READER_DRAIN || (waited >= READER_GRACE && drained()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn collect_complete(o: Capture, e: Capture, cap: usize) -> (Vec<u8>, Vec<u8>, bool) {
    settle(&o, &e, Capture::pipe_finished);
    let (out, out_complete) = o.finish_complete(Duration::ZERO, cap);
    let (err, err_complete) = e.finish_complete(Duration::ZERO, cap);
    (out, err, out_complete && err_complete)
}

/// Runs argv without a shell, killing its whole process group after `timeout`; output is capped
/// at `cap` bytes. It never waits longer than the timeout plus a short grace, even when a
/// descendant keeps the output pipes open.
pub fn run_bounded(argv: &[&str], cwd: Option<&str>, timeout: Duration, cap: usize) -> Option<Ran> {
    crate::lockrank::assert_none_held("a bounded subprocess run");
    let mut c = crate::childenv::command(argv.first()?);
    c.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    own_group(&mut c);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = crate::childenv::clean(&mut c).spawn().ok()?;
    let o = Capture::spawn(child.stdout.take(), cap);
    let e = Capture::spawn(child.stderr.take(), cap);
    let end = Instant::now() + timeout;
    let (mut code, mut timed_out) = (None, false);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                code = s.code();
                break;
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            // `kill_group` only for a child known not to be reaped: an error from `try_wait`
            // leaves that unknown, so nothing is signalled.
            Err(_) => break,
            Ok(None) => {
                timed_out = true;
                kill_group(&mut child);
                break;
            }
        }
    }
    let (mut out, err) = collect(o, e);
    out.extend(err);
    Some(Ran {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        timed_out,
    })
}

/// Deadlines of the runtime's own helper processes (`ps`, local git, anything that may reach a
/// network) and the most output kept from one.
pub const PS_TIMEOUT: Duration = Duration::from_secs(5);
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);
pub const OUTPUT_CAP: usize = 64 * 1024 * 1024;

/// What a bounded run of a prepared command produced (separate streams, like `Output`).
pub struct Finished {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The deadline passed and the whole process group was killed.
    pub timed_out: bool,
    /// Both streams reached EOF within the grace period, without read errors or exceeding `cap`.
    /// Independent of the process exit status and timeout flag.
    pub complete: bool,
}

impl Finished {
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Runs a prepared command with stdin closed, capturing at most `cap` bytes per stream. It never
/// waits longer than `timeout` plus a short grace. At the deadline it kills the process group;
/// callers must check `complete` before treating output as a full result. An error means the
/// process could not be started. Never call it with a ranked lock held.
pub fn run_output(c: Command, timeout: Duration, cap: usize) -> std::io::Result<Finished> {
    run_output_from(c, Stdio::null(), timeout, cap)
}

/// As `run_output`, with an already prepared input file. Nothing writes to a potentially
/// blocked child pipe on the caller's thread.
pub(crate) fn run_output_from(
    mut c: Command,
    input: Stdio,
    timeout: Duration,
    cap: usize,
) -> std::io::Result<Finished> {
    crate::lockrank::assert_none_held("a bounded subprocess run");
    c.stdin(input).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut c);
    let mut child = c.spawn()?;
    // One extra byte distinguishes an exact-limit stream from a truncated one.
    let read_cap = cap.saturating_add(1);
    let o = Capture::spawn(child.stdout.take(), read_cap);
    let e = Capture::spawn(child.stderr.take(), read_cap);
    let end = Instant::now() + timeout;
    let (mut code, mut timed_out) = (None, false);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                code = s.code();
                break;
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
            Ok(None) => {
                timed_out = true;
                kill_group(&mut child);
                break;
            }
        }
    }
    let (stdout, stderr, readers_complete) = collect_complete(o, e, cap);
    Ok(Finished {
        code,
        stdout,
        stderr,
        timed_out,
        complete: readers_complete && !timed_out,
    })
}

/// The reply for a run that hit its deadline: a typed `timeout`.
pub fn timeout_error(what: &str, timeout: Duration) -> crate::proto::ErrorBody {
    crate::runtime::err(
        "timeout",
        format!(
            "{what} did not finish within {} s and was stopped",
            timeout.as_secs()
        ),
    )
}

pub fn pid_alive(pid: i32) -> bool {
    pid > 0
        && crate::childenv::command("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    fn sh(script: &str, timeout: Duration) -> (Ran, Duration) {
        let t = Instant::now();
        let r = run_bounded(&["/bin/sh", "-c", script], None, timeout, 64 * 1024).unwrap();
        (r, t.elapsed())
    }

    /// Waits (with a deadline) for `pid` to be gone.
    fn gone(pid: i32, within: Duration) -> bool {
        let end = Instant::now() + within;
        while pid_alive(pid) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        !pid_alive(pid)
    }

    /// ARCH-F19-05: the timeout is a bound. A grandchild that holds the pipes open used to keep
    /// the call for its whole life (6 s here), and the whole group is killed, not just the child.
    #[test]
    fn a_timeout_ends_the_whole_group_and_returns_promptly() {
        let (r, took) = sh(
            "echo before; sleep 60 & echo $!; sleep 5",
            Duration::from_secs(1),
        );
        assert!(r.timed_out);
        assert!(took < Duration::from_secs(3), "took {took:?}");
        assert!(
            r.out.contains("before"),
            "output up to the kill: {:?}",
            r.out
        );
        let pid: i32 = r.out.lines().nth(1).unwrap().trim().parse().unwrap();
        assert!(
            gone(pid, Duration::from_secs(5)),
            "the grandchild survived the group kill"
        );
    }

    /// A descendant that left the group (setsid) keeps the pipes: the reader wait still has a
    /// deadline, so the call returns near the timeout, not when that process ends.
    #[test]
    fn a_descendant_outside_the_group_does_not_hold_the_call() {
        let (r, took) = sh(
            "command -v perl >/dev/null || { echo SKIPPED; exit 0; }; perl -MPOSIX -e 'POSIX::setsid(); sleep 6' & sleep 5",
            Duration::from_secs(1),
        );
        if r.out.starts_with("SKIPPED") {
            crate::test_support::skipped(
                "perl is not installed; the descendant-outside-the-group case was not tested",
            );
            return;
        }
        assert!(r.timed_out);
        assert!(took < Duration::from_secs(3), "took {took:?}");
    }

    /// The child exits at once but leaves a background process holding the pipes: the call
    /// returns with what was written. Nothing is signalled after the child is reaped (its group
    /// id could be reused), so the leftover is not killed.
    #[test]
    fn an_exited_child_with_a_background_grandchild_returns_with_its_output() {
        let (r, took) = sh("sleep 3 & echo $!; echo done", Duration::from_secs(10));
        assert!(!r.timed_out);
        assert_eq!(r.code, Some(0));
        assert!(took < Duration::from_secs(2), "took {took:?}");
        assert!(r.out.contains("done"));
        let pid: i32 = r.out.lines().next().unwrap().trim().parse().unwrap();
        assert!(
            gone(pid, Duration::from_secs(10)),
            "the short-lived background process ends on its own"
        );
    }

    #[test]
    fn ordinary_output_and_exit_codes_are_unchanged() {
        let (r, _) = sh("echo out; echo err >&2; exit 3", Duration::from_secs(5));
        assert_eq!(r.code, Some(3));
        assert!(!r.timed_out);
        assert!(r.out.contains("out") && r.out.contains("err"));
        let (r, _) = sh("yes | head -c 200000", Duration::from_secs(5));
        assert_eq!(r.out.len(), 64 * 1024, "capped at the cap");
    }

    fn output(script: &str, cap: usize) -> Finished {
        let mut c = command("/bin/sh");
        c.args(["-c", script]);
        run_output(c, Duration::from_secs(5), cap).unwrap()
    }

    #[test]
    fn bounded_output_distinguishes_exact_limit_from_one_byte_over() {
        let exact = output("printf 1234", 4);
        assert!(exact.complete);
        assert!(exact.success());
        assert_eq!(exact.stdout, b"1234");

        let over = output("printf 12345", 4);
        assert!(!over.complete);
        assert!(
            over.success(),
            "process exit and output completeness are separate"
        );
        assert_eq!(over.stdout, b"1234");
    }

    #[test]
    fn a_reader_error_makes_captured_output_incomplete() {
        struct Fails;
        impl Read for Fails {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("fixture read failure"))
            }
        }
        let capture = Capture::start(Some(Fails), None, 8);
        let (bytes, complete) = capture.finish_complete(Duration::from_secs(1), 8);
        assert!(bytes.is_empty());
        assert!(!complete);
    }

    /// A reader that gets no processor time for longer than the grace still delivers all the
    /// child wrote, also while a descendant keeps the pipe open; a quiet pipe is not waited for.
    #[test]
    fn a_reader_that_falls_behind_does_not_cut_the_output() {
        struct Late(std::process::ChildStdout, Duration);
        impl Read for Late {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(std::mem::take(&mut self.1));
                self.0.read(&mut buf[..1]) // slowly, in many steps
            }
        }
        impl AsFd for Late {
            fn as_fd(&self) -> BorrowedFd<'_> {
                self.0.as_fd()
            }
        }
        for (late, within) in [(700, 1900), (0, 600)] {
            let mut child = Command::new("/bin/sh")
                .args(["-c", "sleep 5 & echo first; echo last"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let out = Late(child.stdout.take().unwrap(), Duration::from_millis(late));
            let o = Capture::spawn(Some(out), 64);
            let e = Capture::spawn(child.stderr.take(), 64);
            child.wait().unwrap();
            let begun = Instant::now();
            let (out, _) = collect(o, e);
            assert_eq!(String::from_utf8_lossy(&out), "first\nlast\n", "{late}");
            assert!(begun.elapsed() < Duration::from_millis(within), "{late}");
        }
    }

    #[test]
    fn eof_completes_before_reader_thread_returns() {
        use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

        struct PausedAfterEof {
            dropped: SyncSender<()>,
            release: Receiver<()>,
        }
        impl Read for PausedAfterEof {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Ok(0)
            }
        }
        impl Drop for PausedAfterEof {
            fn drop(&mut self) {
                let _ = self.dropped.send(());
                let _ = self.release.recv();
            }
        }

        struct ReleaseOnDrop(SyncSender<()>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }

        let (dropped_tx, dropped_rx) = sync_channel(1);
        let (release_tx, release_rx) = sync_channel(1);
        let release = ReleaseOnDrop(release_tx);
        let capture = Capture::start(
            Some(PausedAfterEof {
                dropped: dropped_tx,
                release: release_rx,
            }),
            None,
            8,
        );
        assert!(dropped_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(!capture.is_finished());
        let (bytes, complete) = capture.finish_complete(Duration::ZERO, 8);
        assert!(bytes.is_empty());
        assert!(complete);
        drop(release);
    }

    #[test]
    fn bounded_output_marks_a_pipe_held_open_after_the_reader_grace_incomplete() {
        let out = output("sleep 2 & printf '%s\\n' $!; exit 0", 64);
        assert_eq!(out.code, Some(0));
        assert!(!out.timed_out);
        assert!(!out.complete);
        let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        assert!(
            gone(pid, Duration::from_secs(5)),
            "fixture process survived"
        );
    }
}
