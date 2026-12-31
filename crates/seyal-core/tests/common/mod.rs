//! Shared test support: every test binary that declares `mod common;` runs in a private
//! environment, so no test reads, disturbs or depends on the user's running app, default
//! socket, real HOME or state directory.
//!
//! A constructor runs before `main` (single-threaded, before the test harness spawns any
//! thread), points HOME, XDG_*, SEYAL_STATE_DIR and SEYAL_SOCKET at a fresh per-process
//! directory (unique per run, named by pid, time and counter) and removes exactly that directory again at exit. Child processes inherit the same environment.
#![allow(dead_code, reason = "each test binary uses a subset of these helpers")]

pub mod known_fault;
pub mod recorded_cells;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Claude 2.1.352's recorded empty auto composer. Leave upper rows for the stand-in's output.
pub fn claude_composer() -> String {
    let capture: recorded_cells::RecordedCells = serde_json::from_str(include_str!(
        "../fixtures/agents/claude/2.1.352-idle-auto-80.cells.json"
    ))
    .unwrap();
    format!("{}\x1b[H", capture.ansi_from(20))
}

pub const CLAUDE_BASH_APPROVAL: &str =
    include_str!("../fixtures/agents/claude/2.1.352-approval-bash.txt");

/// Records that the calling test returned early without checking anything (a tool or service it
/// needs is missing). cargo hides the output of a passing test, so the line also goes to
/// `<root>/skipped.log`, which `scripts/test-runner.sh` prints and `scripts/test.sh` counts.
/// Never call this for a test that verified its behaviour.
static SKIPPED_LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn skipped(reason: &str) {
    use std::io::Write;
    let name = std::thread::current().name().unwrap_or("?").to_string();
    let reason = reason.trim().replace('\n', " | "); // one line per skip: the runner counts lines
    eprintln!("SEYAL-TEST-SKIPPED: {name}: {reason}");
    let _guard = SKIPPED_LOG_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root().join("skipped.log"))
    {
        let line = format!("{name}: {reason}\n");
        let _ = f.write_all(line.as_bytes());
    }
}

/// The code of a refusal a test expected. Fails with the whole refusal when a device policy holds
/// the pack off: no test expects that but the ones that place a policy, and a core-only run
/// (`scripts/test-core-only.sh`) needs the name of the pack, which `left: "locked"` does not give.
pub fn code(e: seyal_core::proto::ErrorBody) -> String {
    not_locked(&format!("{}: {}", e.code, e.message));
    e.code
}

/// As [`code`], for a refusal that is already text (a client's error).
pub fn not_locked(refusal: &str) {
    let pack = refusal.contains("locked by device policy") && refusal.contains("packs.");
    assert!(!pack, "{refusal}");
}

/// The per-process private root (HOME is `<root>/h`).
pub fn root() -> PathBuf {
    let root =
        PathBuf::from(std::env::var_os("SEYAL_TEST_ROOT").expect("tests/common constructor ran"));
    assert!(
        is_root(&root),
        "{} is not a test root (no {MARKER} marker)",
        root.display()
    );
    root
}

/// The file that makes a directory a test root. The runner and `create_root` write it; a root
/// is adopted from the environment, and deleted inside of, only when it is there, so an exported
/// `SEYAL_TEST_ROOT` pointing at any other directory (a home, a temporary directory) is ignored.
const MARKER: &str = ".seyal-test-root";

/// An absolute path to a real directory (not a symlink to one) holding a marker that is itself
/// a plain file. A relative name or a link is never a root. (A same-user process that can plant
/// a marker can also write anywhere this user can; the marker stops mistakes, not an attacker.)
fn is_root(dir: &Path) -> bool {
    let plain = |p: &Path, dir_wanted: bool| {
        std::fs::symlink_metadata(p)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir() == dir_wanted)
    };
    dir.is_absolute() && plain(dir, true) && plain(&dir.join(MARKER), false)
}

/// Writes an executable for a test to start. A child process writes it: a descriptor open for
/// writing in this process could be taken along by another test's fork, and starting the file
/// would then fail ("Text file busy").
pub fn write_program(path: &std::path::Path, body: impl AsRef<[u8]>) {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt;
    let mut writer = std::process::Command::new("/bin/sh")
        .args(["-c", "exec /bin/cat > \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = writer.stdin.take().unwrap();
    input.write_all(body.as_ref()).unwrap();
    drop(input);
    assert!(writer.wait().unwrap().success(), "{}", path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Puts a stub `ssh` first on PATH and in `SEYAL_SSH` once for the calling test binary (the
/// tests are hermetic: nothing real is contacted). The stub records that it started, per host, in
/// [`ssh_started`]`(host)` (a host of the form `stubhost-<letters, digits, dashes>`), then sleeps
/// far longer than any test. One marker per host, so two tests in one binary never see each
/// other's. Returns its directory.
pub fn stub_ssh() -> PathBuf {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let dir = root().join("stubbin");
    ONCE.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        let sh = dir.join("ssh");
        write_program(
            &sh,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in stubhost-*) touch '{}'/started-\"$a\";; esac; done\nexec sleep 60\n",
                dir.display()
            ),
        );
        first_on_path(&dir);
        // `ssh_program` prefers SEYAL_SSH over PATH, so a parallel test that starts a process
        // cannot race a PATH rewrite and pick up the system ssh.
        set_test_env("SEYAL_SSH", &sh);
    });
    dir
}

/// Makes `program` the ssh of this test binary (`SEYAL_SSH`), for a stand-in of its own. Call it
/// once per binary, before any of its tests starts a program.
pub fn use_ssh(program: &Path) {
    set_test_env("SEYAL_SSH", program);
}

/// Sets one process environment variable for this test binary. Call it from the pre-main
/// constructor, or from a test before that binary starts a program that reads the name.
fn set_test_env(k: &str, v: impl AsRef<std::ffi::OsStr>) {
    // SAFETY: callers run before any test thread of this binary starts a program that reads
    // the name, or from the pre-main constructor before any other thread exists.
    unsafe { std::env::set_var(k, v) }
}

/// Integration-test binaries that start the stub `ssh`. Installed before `main`, so a parallel
/// test cannot observe PATH or `SEYAL_SSH` change while it is spawning a process.
fn install_ssh_stub_if_needed() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(stem) = exe.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let needed = [
        "caller_continuity",
        "launch_authority",
        "shutdown",
        "outside_waits",
    ]
    .iter()
    .any(|name| stem == *name || stem.starts_with(&format!("{name}-")));
    if needed {
        stub_ssh();
    }
}

/// Puts `dir` first on this process's PATH, so a stand-in program there is the one started. Call it
/// once per binary, before any of its tests starts a program.
pub fn first_on_path(dir: &Path) {
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    set_test_env("PATH", path);
}

/// The file the stub `ssh` creates when it is started for `host` (see [`stub_ssh`]).
pub fn ssh_started(host: &str) -> PathBuf {
    root().join("stubbin").join(format!("started-{host}"))
}

/// Joins `h`, failing the test if the thread has not ended within `within`: a thread that should
/// have been woken by shutdown must fail the test, not make it wait out its own long timeout.
pub fn join_within<T: Send + 'static>(
    h: std::thread::JoinHandle<T>,
    within: std::time::Duration,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(h.join());
    });
    match rx.recv_timeout(within) {
        Ok(Ok(v)) => v,
        Ok(Err(_)) => panic!("the thread panicked"),
        Err(_) => panic!("the thread did not end within {within:?}"),
    }
}

/// A runtime error is a cancellation (the outside wait was ended by shutdown), not a refusal.
pub fn is_cancelled(code: &str, message: &str) -> bool {
    format!("{code} {message}")
        .to_lowercase()
        .contains("cancel")
}

/// A plugin action that was stopped before it finished: a run reported as timed out or with no
/// exit status, or an error naming a cancellation or a timeout. A completed run (a status) and a
/// refusal do not count.
pub fn plugin_was_stopped<E: std::fmt::Debug>(out: &Result<serde_json::Value, E>) -> bool {
    match out {
        Ok(v) => v["timed_out"] == serde_json::json!(true) || v["status"].is_null(),
        Err(e) => {
            let t = format!("{e:?}").to_lowercase();
            t.contains("cancel") || t.contains("timed out") || t.contains("timeout")
        }
    }
}

/// A process-unique counter value for naming directories and sockets (clock-derived names
/// collide when parallel tests start within one clock tick).
pub fn unique_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Waits (up to 30 s) until a client can connect to the socket at `path`; panics otherwise.
/// Stronger than waiting for the file: a path can exist before the server accepts.
pub fn wait_ready(path: &Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < end {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!(
        "nothing accepted connections on {} within 30 s",
        path.display()
    );
}

/// A fresh directory (mode 0700) unique to this call; sockets inside stay short enough for
/// `sun_path`.
pub fn unique_dir(name: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = root().join(format!("{}-{name}", N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).unwrap();
    restrict(&d);
    d
}

/// A unique private socket path (inside a fresh 0700 directory).
pub fn unique_socket(name: &str) -> PathBuf {
    unique_dir(name).join("core.sock")
}

pub fn restrict(d: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// Set only in the process that created the root; a re-executed child of a test inherits the
/// root through the environment and must neither replace nor delete it.
static OWNER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The exact directory this process created (never re-derived from the environment).
static CREATED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Removes `path` (a file, symlink or directory tree) and nothing else, and only when it lies
/// inside this run's private root. A path outside the root (or the root itself) is a bug in the
/// test and panics instead of deleting. Removing a symlink removes the link, never its target.
/// This and `cleanup` are the only recursive deletions a test may perform
/// (`scripts/check-test-hygiene.py` fails the build on any other).
pub fn remove_own(path: impl AsRef<Path>) -> std::io::Result<()> {
    let p = path.as_ref();
    let name = p
        .file_name()
        .filter(|_| p.is_absolute() && p.parent().is_some());
    let (Some(name), Some(parent)) = (name, p.parent()) else {
        panic!(
            "remove_own: {} is not an absolute path to an entry",
            p.display()
        );
    };
    let root = std::fs::canonicalize(root()).expect("the private root exists"); // asserts the marker
    // Resolve the parent only: the entry itself may be a symlink that must not be followed.
    let parent = match std::fs::canonicalize(parent) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let target = parent.join(name);
    assert!(
        target.starts_with(&root) && target != root,
        "remove_own: {} is outside the test root {}",
        p.display(),
        root.display()
    );
    match std::fs::symlink_metadata(&target) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&target),
        Ok(_) => std::fs::remove_file(&target),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

extern "C" fn cleanup() {
    if !OWNER.load(Ordering::Relaxed) {
        return;
    }
    // Exactly the directory `init` created, and only if it still has its marker.
    if let Some(r) = CREATED
        .get()
        .filter(|r| r.join(".seyal-test-root").is_file())
    {
        let _ = std::fs::remove_dir_all(r);
    }
}

/// A new private root next to nothing else: `create_dir` (never `create_dir_all`) fails if the
/// name exists, so a run can neither reuse nor delete another run's directory. The name carries
/// the pid, the start time and a counter.
fn create_root() -> PathBuf {
    // Transcript fixtures need a physical path even when the system temp path uses an alias.
    let base = socket_safe_temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    // Short on purpose: scratch paths under the root must stay inside one terminal row and a
    // socket path limit. A collision moves to the next name.
    for attempt in 0..4096u128 {
        let root = base.join(format!(
            "s{}-{:x}",
            std::process::id(),
            (nanos + attempt) & 0xfff
        ));
        match std::fs::create_dir(&root) {
            Ok(()) => return root,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create the test root {}: {e}", root.display()),
        }
    }
    panic!("no free test root name in {}", base.display());
}

/// The physical temporary directory, or `/tmp` when that path is short enough for a Unix socket.
/// macOS `TMPDIR` is `/private/var/folders/.../T`; a test subdirectory under it can exceed
/// `sun_path`. `/tmp` resolves to `/private/tmp`.
fn socket_safe_temp_dir() -> PathBuf {
    let base = std::env::temp_dir()
        .canonicalize()
        .expect("the temp directory exists");
    if base.as_os_str().len() > 40
        && let Ok(short) = Path::new("/tmp").canonicalize()
        && short.as_os_str().len() < base.as_os_str().len()
    {
        return short;
    }
    base
}

/// Points the process environment at `root`: every variable that decides where a test reads or
/// writes is set from it, whether the root was just created or supplied by the runner.
///
/// With `adopted` (the runner's root, or a test's re-executed child) a variable that already
/// points below the root is kept, so a test can pass its child a different socket or home inside
/// the root; any other value (a forged root named next to the user's real HOME) is replaced.
fn isolate(root: &Path, adopted: bool) {
    for sub in ["h", "state", "run", "data", "cfg"] {
        let d = root.join(sub);
        std::fs::create_dir_all(&d).unwrap();
        restrict(&d);
    }
    restrict(root);
    let set = |k: &str, v: PathBuf| {
        if adopted
            && std::env::var_os(k)
                .is_some_and(|cur| Path::new(&cur).starts_with(root) && Path::new(&cur) != root)
        {
            return;
        }
        // SAFETY: runs from a pre-main constructor, before any other thread exists.
        unsafe { std::env::set_var(k, v) }
    };
    set("HOME", root.join("h"));
    // Scratch directories a test makes with `std::env::temp_dir()` land inside the root and go
    // with it: nothing is left in the shared temporary directory.
    set("TMPDIR", root.to_path_buf());
    set("XDG_RUNTIME_DIR", root.join("run"));
    set("XDG_DATA_HOME", root.join("data"));
    set("XDG_STATE_HOME", root.join("state"));
    set("XDG_CONFIG_HOME", root.join("cfg"));
    set(
        "SEYAL_CONFIG",
        root.join("cfg")
            .join(seyal_client::channel::DIR)
            .join("config.toml"),
    );
    // The user's own git config (identity, includes, helpers) neither helps nor hurts a test.
    set("GIT_CONFIG_GLOBAL", PathBuf::from("/dev/null"));
    set("GIT_CONFIG_NOSYSTEM", PathBuf::from("1"));
    set("SEYAL_STATE_DIR", root.join("state"));
    set("SEYAL_SOCKET", root.join("run").join("core.sock"));
    // SAFETY: the pre-main constructor owns the environment before any other thread exists.
    unsafe {
        if std::env::var_os("SEYAL_PANE_ROUTE")
            .is_some_and(|route| !Path::new(&route).starts_with(root))
        {
            std::env::remove_var("SEYAL_PANE_ROUTE");
        }
        // Every test runs under the runtime's lock-order checker (see `seyal_core::lockrank`).
        std::env::set_var("SEYAL_LOCK_RANK", "1");
    }
    set("SEYAL_TEST_ROOT", root.to_path_buf());
    install_ssh_stub_if_needed();
}

fn init() {
    // A child process started by a test, or the test runner script, supplies the root; it is
    // neither replaced nor removed here (its creator removes it), but the environment is set
    // from it all the same, so a root with a forged marker cannot leave HOME or TMPDIR elsewhere.
    if let Some(r) = std::env::var_os("SEYAL_TEST_ROOT").map(PathBuf::from)
        && is_root(&r)
    {
        isolate(&r, true);
        return;
    }
    OWNER.store(true, Ordering::Relaxed);
    let root = create_root();
    let _ = CREATED.set(root.clone());
    std::fs::write(root.join(MARKER), b"").unwrap();
    isolate(&root, false);
    // SAFETY: registers a plain C function that only removes the private directory.
    unsafe { libc::atexit(cleanup) };
}

#[used]
#[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
#[cfg_attr(not(target_os = "macos"), unsafe(link_section = ".init_array"))]
static INIT: extern "C" fn() = {
    extern "C" fn ctor() {
        init();
    }
    ctor
};

/// A daemon this test started. Dropping it (the test ending, or panicking) kills it and every
/// extra pid registered (a live-handoff successor is not our child), so no `seyald` outlives
/// the test.
pub struct Daemon {
    pub child: std::process::Child,
    pub extra: Vec<i64>,
}

impl std::ops::Deref for Daemon {
    type Target = std::process::Child;
    fn deref(&self) -> &std::process::Child {
        &self.child
    }
}

impl std::ops::DerefMut for Daemon {
    fn deref_mut(&mut self) -> &mut std::process::Child {
        &mut self.child
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        for p in &self.extra {
            // SAFETY: a pid this test was told about; SIGKILL has no memory effects.
            unsafe { libc::kill(*p as i32, libc::SIGKILL) };
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `agent.report` as a stand-in agent's report reaches Core in a test: from the embedding
/// application, which acts for the person at the window (the one caller besides the agent's own
/// token and its own pane that Core takes a state from). A test cannot read the token a started
/// agent keeps in its environment, so the token and own-pane paths have their own tests
/// (`agent_identity`); a test of an outsider must assert the refusal instead of using this.
pub fn report_as(
    rt: &std::sync::Arc<seyal_core::runtime::Runtime>,
    params: serde_json::Value,
) -> seyal_core::runtime::CallResult {
    seyal_core::access::as_embedding(|| rt.call("agent.report", params))
}

/// [`report_as`] that must succeed, returning the reply.
pub fn report_ok(
    rt: &std::sync::Arc<seyal_core::runtime::Runtime>,
    params: serde_json::Value,
) -> serde_json::Value {
    report_as(rt, params).unwrap_or_else(|e| panic!("agent.report: {} {}", e.code, e.message))
}

/// A private Git ref written by the build channel under test.
pub fn channel_ref(name: impl std::fmt::Display) -> String {
    format!("refs/{}/{name}", seyal_client::channel::DIR)
}

/// The default checkout location, including the channel directory for local builds.
pub fn channel_worktree(repo: &Path, name: &str) -> PathBuf {
    let worktrees = repo.join("worktrees");
    if seyal_client::channel::RELEASE {
        worktrees.join(name)
    } else {
        worktrees
            .join(format!(".{}", seyal_client::channel::DIR))
            .join(name)
    }
}
