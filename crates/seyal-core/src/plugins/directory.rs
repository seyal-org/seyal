//! Directory plugins (SCRIPT-014/015/018/019): link or install a directory holding `plugin.json`,
//! pin its revision, expose its actions as `plugin.<name>.<action>`, give it a state directory
//! and keep a bounded, redacted log. Nothing runs on install or link; activation still needs the
//! approved request from `plugin.stage`. Plugins run with the user's privileges: this is review
//! and bounding, not a sandbox.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    plugins::Manifest,
    runtime::{CallResult, Runtime, err, need},
};

use crate::redact::redact;

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_FILES: usize = 200;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_OUT: u64 = 1024 * 1024;
const LOG_KEEP: usize = 100;
const LOG_TEXT: usize = 4096;
const MAX_RUNNING: usize = 8;
const MAX_ACTION_TIMEOUT: u64 = 60_000;

struct Link {
    dir: PathBuf,
    /// SHA-256 of plugin.json as reviewed.
    revision: String,
    /// SHA-256 over every file of the plugin directory (paths and bytes), as reviewed. Anything
    /// that runs from the directory is covered, so a swapped script cannot ride on an approval.
    content: String,
    installed: bool,
    /// Bounded record of revision changes and activations, newest last.
    history: Vec<Value>,
}

const HISTORY_KEEP: usize = 50;
/// Most files and bytes a pinned directory may hold (an install is held to the smaller limits).
const PIN_FILES: usize = 5000;
const PIN_BYTES: u64 = 64 * 1024 * 1024;

/// Digest of a plugin directory: relative paths and bytes of every regular file, in order. Refuses
/// symlinks and anything that is not a plain file or directory (FIFOs, sockets, devices), and
/// anything past the pin limits, sizes checked before a file is read and bytes streamed.
///
/// This detects drift between review and use; it is not isolation. Files an argv names outside this
/// directory are not pinned. What RUNS is not read from this directory: `PinnedCopy` copies the
/// tree while hashing the same bytes and the program is started from the copy, so a file swapped
/// after the check cannot ride on the approval (the copy lives in the plugin's private run
/// directory; a same-user process that can write there is outside what this defends).
///
/// With `dest`, every file hashed is also written there (0700 directories) from the very bytes that
/// were hashed, execute bits kept: the digest is of what was copied.
fn tree_digest(dir: &Path, dest: Option<&Path>) -> Result<String, String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    fn walk(
        base: &Path,
        at: &Path,
        out: &mut Vec<(PathBuf, u64)>,
        total: &mut u64,
        depth: u8,
    ) -> Result<(), String> {
        if depth > 8 {
            return Err("plugin directory is nested too deeply".into());
        }
        for e in std::fs::read_dir(at).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let m = std::fs::symlink_metadata(e.path()).map_err(|e| e.to_string())?;
            if m.file_type().is_symlink() {
                return Err(format!("{} is a symlink", e.path().display()));
            }
            if m.is_dir() {
                walk(base, &e.path(), out, total, depth + 1)?;
            } else if m.is_file() {
                *total += m.len();
                if *total > PIN_BYTES {
                    return Err("plugin directory too large (5000 files / 64 MiB to pin)".into());
                }
                out.push((
                    e.path()
                        .strip_prefix(base)
                        .map_err(|e| e.to_string())?
                        .to_path_buf(),
                    m.len(),
                ));
            } else {
                return Err(format!(
                    "{} is not a regular file (FIFO, socket or device)",
                    e.path().display()
                ));
            }
            if out.len() > PIN_FILES {
                return Err("plugin directory too large (5000 files / 64 MiB to pin)".into());
            }
        }
        Ok(())
    }
    let (mut files, mut total) = (vec![], 0u64);
    walk(dir, dir, &mut files, &mut total, 0)?;
    files.sort();
    let mut h = Sha256::new();
    for (f, len) in files {
        h.update(f.as_os_str().as_bytes());
        h.update([0]);
        h.update(len.to_le_bytes());
        let mut file = std::fs::File::open(dir.join(&f)).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(format!("{} is not a regular file", f.display()));
        }
        let mut out = match dest {
            Some(d) => {
                let to = d.join(&f);
                if let Some(parent) = to.parent() {
                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(parent)
                        .map_err(|e| e.to_string())?;
                }
                // The opened file's own mode (not the path's): keeps the execute bit it had.
                let mode = (meta.permissions().mode() & 0o700) | 0o400;
                Some(
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(mode)
                        .open(&to)
                        .map_err(|e| e.to_string())?,
                )
            }
            None => None,
        };
        let mut buf = [0u8; 64 * 1024];
        let mut seen = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            seen += n as u64;
            if seen > len {
                return Err(format!("{} changed while it was hashed", f.display()));
            }
            h.update(&buf[..n]);
            if let Some(o) = out.as_mut() {
                o.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
        }
        if seen != len {
            return Err(format!("{} changed while it was hashed", f.display()));
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A `plugin.pane` program ready to run: the private copy's root (removed when the pane is gone),
/// or `None` for an inline plugin that runs its approved argv with no copy, and the argv to start.
type StagedPane = (Option<PathBuf>, Vec<String>);

/// A private copy of a linked plugin directory whose bytes hashed to the approved digest. The
/// program is started from the copy, so what runs is exactly what was approved; the copy is
/// removed when this value is dropped.
pub(crate) struct PinnedCopy {
    root: PathBuf,
    from: PathBuf,
    to: PathBuf,
}

impl PinnedCopy {
    /// Copies `dir` while hashing it; refuses when the digest is not `approved`.
    fn make(run_dir: &Path, dir: &Path, approved: &str) -> std::io::Result<PinnedCopy> {
        use std::os::unix::fs::DirBuilderExt;
        static N: AtomicUsize = AtomicUsize::new(0);
        sweep_stale_copies(run_dir);
        let root = run_dir.join(format!(
            "pin-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(run_dir)
            .and_then(|_| std::fs::DirBuilder::new().mode(0o700).create(&root))
            .map_err(|e| std::io::Error::other(format!("cannot make the private copy: {e}")))?;
        let copy = PinnedCopy {
            to: root.join("tree"),
            root,
            from: dir.to_path_buf(),
        };
        let digest = tree_digest(dir, Some(&copy.to)).map_err(std::io::Error::other)?;
        if digest != approved {
            return Err(std::io::Error::other("files differ from what was reviewed"));
        }
        Ok(copy)
    }

    /// `arg` with the plugin directory prefix replaced by the copy's.
    fn map(&self, arg: &str) -> String {
        match Path::new(arg).strip_prefix(&self.from) {
            Ok(rest) => self.to.join(rest).to_string_lossy().into_owned(),
            Err(_) => arg.to_string(),
        }
    }
}

/// A copy older than this is the leftover of a run that was killed (a hook runs for at most 60 s).
const STALE_COPY: Duration = Duration::from_secs(600);

/// Removes `pin-*` directories of `run_dir` that no live run can still be using: a crash or kill
/// between the copy and its removal would otherwise leave them for good.
fn sweep_stale_copies(run_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(run_dir) else {
        return;
    };
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_COPY);
        if old && e.file_name().to_string_lossy().starts_with("pin-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Drop for PinnedCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(crate) struct Log {
    at_ms: u64,
    kind: &'static str,
    name: String,
    status: Option<i32>,
    timed_out: bool,
    stdout: String,
    stderr: String,
}

pub(crate) struct Ran {
    pub status: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

const HOOKS_TOTAL: usize = 8;
const HOOKS_PER_PLUGIN: usize = 2;
const HOOK_RATE: u32 = 30;
const HOOK_WINDOW: Duration = Duration::from_secs(10);
const HOOK_FAIL_LIMIT: u32 = 5;
const HOOK_PAUSE: Duration = Duration::from_secs(30);

/// Per-plugin hook admission state: concurrency, rate and a failure breaker.
struct Gate {
    running: usize,
    window: Instant,
    count: u32,
    dropped: u32,
    fails: u32,
    paused_until: Option<Instant>,
}

pub struct PluginHost {
    dir: Option<PathBuf>,
    gates: Mutex<HashMap<String, Gate>>,
    hooks_running: AtomicUsize,
    logs: Mutex<HashMap<String, VecDeque<Log>>>,
    links: Mutex<HashMap<String, Link>>,
    /// Plugins that were activated from an inline `plugin.stage` manifest rather than a linked
    /// directory: their program argv is the reviewed-and-approved artifact itself (shown in the
    /// activation approval), so there is no directory tree to pin. Only a plugin recorded here may
    /// run its hooks unpinned; a directory-linked plugin that has lost its verified pin never does.
    inline: Mutex<HashSet<String>>,
    running: AtomicUsize,
    /// Pane id -> the private, verified copy a `plugin.pane` process runs from. The copy lives as
    /// long as the pane; `reap_pane_copies` removes it once the pane is gone.
    pane_copies: Mutex<HashMap<String, PathBuf>>,
    /// Bumped by `stop_all`: a plugin process that started under an older value is killed.
    epoch: AtomicUsize,
}

fn clip(s: &str) -> String {
    let r = redact(s);
    if r.len() <= LOG_TEXT {
        return r;
    }
    let mut end = LOG_TEXT;
    while !r.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated]", &r[..end])
}

impl PluginHost {
    pub fn new(dir: Option<PathBuf>) -> PluginHost {
        settle_interrupted_installs(dir.as_deref());
        PluginHost {
            dir,
            gates: Mutex::new(HashMap::new()),
            hooks_running: AtomicUsize::new(0),
            logs: Mutex::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
            inline: Mutex::new(HashSet::new()),
            running: AtomicUsize::new(0),
            pane_copies: Mutex::new(HashMap::new()),
            epoch: AtomicUsize::new(0),
        }
    }

    /// Plugin processes running now (event hooks and actions).
    pub(crate) fn processes(&self) -> usize {
        self.hooks_running.load(Ordering::SeqCst) + self.running.load(Ordering::SeqCst)
    }

    /// Kills every plugin process running now; each ends within one poll. Later ones are not
    /// affected (the pack being off refuses them instead).
    pub(crate) fn stop_all(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn root(&self) -> PathBuf {
        self.dir
            .clone()
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("seyal-plugins-{}", std::process::id()))
            })
            .join("plugins")
    }

    /// Per-plugin state directory (0700), created on demand and kept until `purge_state`.
    pub fn state_dir(&self, name: &str) -> std::io::Result<PathBuf> {
        use std::os::unix::fs::DirBuilderExt;
        let d = self.root().join(name).join("state");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&d)?;
        Ok(d)
    }

    fn log(&self, name: &str, kind: &'static str, what: &str, r: &Ran) {
        let mut l = self.logs.locked();
        let q = l.entry(name.into()).or_default();
        q.push_back(Log {
            at_ms: crate::agents::now_ms(),
            kind,
            name: what.into(),
            status: r.status,
            timed_out: r.timed_out,
            stdout: clip(&r.stdout),
            stderr: clip(&r.stderr),
        });
        while q.len() > LOG_KEEP {
            q.pop_front();
        }
    }

    /// Runs argv (no shell) with a timeout and bounded output.
    fn exec_env(
        &self,
        name: &str,
        argv: &[String],
        stdin: &[u8],
        timeout: Duration,
        env: &[(&str, String)],
    ) -> Ran {
        self.exec_pinned(name, argv, stdin, timeout, env, None)
    }

    /// Runs argv; `pin` is the verified copy the caller already made (so the tree is hashed once
    /// per call), else one is made here for a linked plugin.
    fn exec_pinned(
        &self,
        name: &str,
        argv: &[String],
        stdin: &[u8],
        timeout: Duration,
        env: &[(&str, String)],
        pin: Option<PinnedCopy>,
    ) -> Ran {
        crate::lockrank::assert_none_held("a plugin process run");
        let fail = |m: String| Ran {
            status: None,
            timed_out: false,
            stdout: String::new(),
            stderr: m,
        };
        let Ok(state) = self.state_dir(name) else {
            return fail("cannot create state directory".into());
        };
        // A linked directory runs from a private copy hashed against the approved digest: the
        // bytes that are started are the bytes that were reviewed, whatever happens to the source
        // between the check and the exec.
        let link = self
            .links
            .locked()
            .get(name)
            .map(|l| (l.dir.clone(), l.content.clone()));
        let pinned = match (pin, link) {
            (Some(p), _) => Some(p),
            (None, Some((dir, content))) => {
                match PinnedCopy::make(&self.root().join(name).join("run"), &dir, &content) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        return fail(format!("plugin {name}: {e}; nothing was run"));
                    }
                }
            }
            (None, None) => None,
        };
        after_pin_seam();
        let argv: Vec<String> = match &pinned {
            Some(p) => argv.iter().map(|a| p.map(a)).collect(),
            None => argv.to_vec(),
        };
        let epoch = self.epoch.load(Ordering::SeqCst);
        let mut cmd = crate::childenv::command(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(&state)
            .env("SEYAL_PLUGIN", name)
            .env("SEYAL_PLUGIN_STATE", &state)
            .envs(env.iter().map(|(k, v)| (*k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::childenv::own_group(&mut cmd);
        let spawned = crate::childenv::clean(&mut cmd).spawn();
        let mut c = match spawned {
            Ok(c) => c,
            Err(e) => return fail(format!("spawn: {e}")),
        };
        if let Some(mut si) = c.stdin.take() {
            let body = stdin.to_vec();
            crate::runtime::lifecycle::spawn_tracked(move || {
                let _ = si.write_all(&body);
            });
        }
        let out = crate::childenv::Capture::spawn(c.stdout.take(), MAX_OUT as usize);
        let errh = crate::childenv::Capture::spawn(c.stderr.take(), MAX_OUT as usize);
        let end = Instant::now() + timeout;
        let (status, timed_out) = loop {
            match c.try_wait() {
                Ok(Some(s)) => break (s.code(), false),
                Ok(None)
                    if Instant::now() < end
                        && !crate::runtime::lifecycle::cancelled()
                        && self.epoch.load(Ordering::SeqCst) == epoch =>
                {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(_) => break (None, false),
                Ok(None) => {
                    crate::childenv::kill_group(&mut c);
                    break (None, true);
                }
            }
        };
        let (out, errh) = crate::childenv::collect(out, errh);
        Ran {
            status,
            timed_out,
            stdout: String::from_utf8_lossy(&out).into(),
            stderr: String::from_utf8_lossy(&errh).into(),
        }
    }

    /// Decides whether a hook may start now. Bounded three ways: in flight overall and per
    /// plugin, a rate per window (a hook that triggers its own events cannot storm), and a pause
    /// after repeated failures. A refusal is logged once per window, never queued.
    pub fn admit_hook(&self, name: &str, event: &str) -> Result<(), &'static str> {
        let now = Instant::now();
        let mut gates = self.gates.locked();
        let g = gates.entry(name.into()).or_insert(Gate {
            running: 0,
            window: now,
            count: 0,
            dropped: 0,
            fails: 0,
            paused_until: None,
        });
        if now.duration_since(g.window) >= HOOK_WINDOW {
            g.window = now;
            g.count = 0;
            g.dropped = 0;
        }
        let why = if g.paused_until.is_some_and(|u| now < u) {
            Some("paused after repeated failures")
        } else if g.count >= HOOK_RATE {
            Some("rate limit")
        } else if g.running >= HOOKS_PER_PLUGIN
            || self.hooks_running.load(Ordering::SeqCst) >= HOOKS_TOTAL
        {
            Some("too many hooks running")
        } else {
            None
        };
        if let Some(why) = why {
            g.dropped += 1;
            let first = g.dropped == 1;
            drop(gates);
            if first {
                let r = Ran {
                    status: None,
                    timed_out: false,
                    stdout: String::new(),
                    stderr: format!("dropped: {why}"),
                };
                self.log(name, "hook_dropped", event, &r);
            }
            return Err(why);
        }
        g.count += 1;
        g.running += 1;
        self.hooks_running.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub fn finish_hook(&self, name: &str, ok: bool) {
        self.hooks_running.fetch_sub(1, Ordering::SeqCst);
        if let Some(g) = self.gates.locked().get_mut(name) {
            g.running = g.running.saturating_sub(1);
            if ok {
                g.fails = 0;
            } else {
                g.fails += 1;
                if g.fails >= HOOK_FAIL_LIMIT {
                    g.fails = 0;
                    g.paused_until = Some(Instant::now() + HOOK_PAUSE);
                }
            }
        }
    }

    /// Fails closed unless the plugin's directory is byte-for-byte what was reviewed. A plugin
    /// staged from a bare manifest (no directory) has nothing to pin beyond the approved manifest.
    pub fn verify(&self, name: &str) -> Result<(), (&'static str, String)> {
        let (dir, revision, content) = match self.links.locked().get(name) {
            Some(l) => (l.dir.clone(), l.revision.clone(), l.content.clone()),
            None => return Ok(()),
        };
        match read_manifest(&dir) {
            Ok((_, rev)) if rev == revision => {}
            _ => {
                return Err((
                    "revision_changed",
                    format!(
                        "plugin {name} changed since it was reviewed; unlink and link it again"
                    ),
                ));
            }
        }
        match tree_digest(&dir, None) {
            Ok(d) if d == content => Ok(()),
            Ok(_) => Err((
                "integrity_failed",
                format!("plugin {name}'s files differ from what was reviewed; nothing was run"),
            )),
            Err(e) => Err((
                "integrity_failed",
                format!("plugin {name}: {e}; nothing was run"),
            )),
        }
    }

    /// [`Self::verify`] and the private copy in one pass: the tree is read and hashed once, and the
    /// copy that matched is what the caller runs. `None` for a plugin with no linked directory.
    pub(crate) fn verify_pin(
        &self,
        name: &str,
    ) -> Result<Option<PinnedCopy>, (&'static str, String)> {
        let (dir, revision, content) = match self.links.locked().get(name) {
            Some(l) => (l.dir.clone(), l.revision.clone(), l.content.clone()),
            None => return Ok(None),
        };
        match read_manifest(&dir) {
            Ok((_, rev)) if rev == revision => {}
            _ => {
                return Err((
                    "revision_changed",
                    format!(
                        "plugin {name} changed since it was reviewed; unlink and link it again"
                    ),
                ));
            }
        }
        PinnedCopy::make(&self.root().join(name).join("run"), &dir, &content)
            .map(Some)
            .map_err(|e| {
                (
                    "integrity_failed",
                    format!("plugin {name}: {e}; nothing was run"),
                )
            })
    }

    /// Makes a verified private copy for a long-lived `plugin.pane` process and returns its root
    /// and the argv remapped onto the copy. The copy lives under a `pane-*` name the stale sweep
    /// skips, so it survives as long as the pane; `reap_pane_copies` removes it once the pane is
    /// gone. Refuses (never runs the live bytes) when the plugin is not linked, its revision
    /// changed, or its files no longer match what was reviewed.
    pub(crate) fn stage_pane_copy(
        &self,
        name: &str,
        argv: &[String],
    ) -> Result<StagedPane, (&'static str, String)> {
        use std::os::unix::fs::DirBuilderExt;
        let (dir, revision, content) = match self.links.locked().get(name) {
            Some(l) => (l.dir.clone(), l.revision.clone(), l.content.clone()),
            // An inline plugin has no directory to copy or pin: its pane argv is the reviewed,
            // approved program itself, so it runs directly with no private copy. A plugin that is
            // neither linked nor inline (e.g. a lost link) still never runs here.
            None if self.is_inline(name) => return Ok((None, argv.to_vec())),
            None => {
                let m = format!("plugin {name} is not linked; nothing was run");
                return Err(("integrity_failed", m));
            }
        };
        match read_manifest(&dir) {
            Ok((_, rev)) if rev == revision => {}
            _ => {
                let m = format!(
                    "plugin {name} changed since it was reviewed; unlink and link it again"
                );
                return Err(("revision_changed", m));
            }
        }
        static N: AtomicUsize = AtomicUsize::new(0);
        let run_dir = self.root().join(name).join("run");
        let root = run_dir.join(format!(
            "pane-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let tree = root.join("tree");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&run_dir)
            .and_then(|_| std::fs::DirBuilder::new().mode(0o700).create(&root))
            .map_err(|e| {
                (
                    "integrity_failed",
                    format!("plugin {name}: cannot copy: {e}"),
                )
            })?;
        let bad = |msg: String| {
            let _ = std::fs::remove_dir_all(&root);
            (
                "integrity_failed",
                format!("plugin {name}: {msg}; nothing was run"),
            )
        };
        match tree_digest(&dir, Some(&tree)) {
            Ok(d) if d == content => {}
            Ok(_) => return Err(bad("files differ from what was reviewed".into())),
            Err(e) => return Err(bad(e)),
        }
        let mapped = argv
            .iter()
            .map(|a| match Path::new(a).strip_prefix(&dir) {
                Ok(rest) => tree.join(rest).to_string_lossy().into_owned(),
                Err(_) => a.clone(),
            })
            .collect();
        Ok((Some(root), mapped))
    }

    /// Keeps a pane's private copy alive under its pane id until the pane is gone.
    pub(crate) fn keep_pane_copy(&self, pane: &str, root: PathBuf) {
        self.pane_copies.locked().insert(pane.to_string(), root);
    }

    /// Removes the private copies of panes that no longer exist (the pane process has ended).
    pub(crate) fn reap_pane_copies(&self, live: impl Fn(&str) -> bool) {
        let gone: Vec<PathBuf> = {
            let mut m = self.pane_copies.locked();
            let dead: Vec<String> = m.keys().filter(|p| !live(p)).cloned().collect();
            dead.into_iter().filter_map(|p| m.remove(&p)).collect()
        };
        for root in gone {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// Records an activation in the plugin's history.
    pub fn note_activated(&self, name: &str) {
        // A linked plugin runs from its verified pin; one activated from an inline manifest has no
        // directory to pin and runs its approved argv directly. Record which this is so `run_hook`
        // only ever runs an inline plugin unpinned.
        if let Some(l) = self.links.locked().get_mut(name) {
            self.inline.locked().remove(name);
            let e = json!({"kind": "activated", "at_ms": crate::agents::now_ms(), "revision": l.revision, "content": l.content});
            push_history(&mut l.history, e);
        } else {
            self.inline.locked().insert(name.to_string());
        }
    }

    /// Forgets that `name` was an inline plugin (on unlink/removal), so a later directory link is
    /// never mistaken for the inline one.
    pub(crate) fn forget_inline(&self, name: &str) {
        self.inline.locked().remove(name);
    }

    /// Whether `name` is an active inline plugin (approved argv, no directory pin). A linked or
    /// unknown plugin is not, and its hooks never run unpinned.
    pub(crate) fn is_inline(&self, name: &str) -> bool {
        self.inline.locked().contains(name)
    }

    /// An event or startup hook run (`kind` is `hook` or `startup` in the log). True when it exited 0.
    pub fn run_hook(
        &self,
        name: &str,
        (kind, event): (&'static str, &str),
        argv: &[String],
        body: &[u8],
        timeout: Duration,
        context: &[(&str, String)],
    ) -> bool {
        let refuse = |why: String| {
            let r = Ran {
                status: None,
                timed_out: false,
                stdout: String::new(),
                stderr: why,
            };
            self.log(name, "hook_refused", event, &r);
            false
        };
        let pin = match self.verify_pin(name) {
            Ok(Some(p)) => Some(p),
            // No pin: an inline plugin (approved argv, no directory) runs its argv directly; a
            // directory-linked plugin that has lost its verified pin never runs the live bytes.
            // Only a plugin recorded as inline at activation reaches the unpinned path, so a link
            // that is dropped mid-run (e.g. `plugin.unlink`) is refused here, not run unpinned.
            Ok(None) if self.is_inline(name) => None,
            Ok(None) => {
                return refuse(format!("plugin {name} is not linked; nothing was run"));
            }
            Err((_, why)) => return refuse(why),
        };
        let r = self.exec_pinned(name, argv, body, timeout, context, pin);
        self.log(name, kind, event, &r);
        r.status == Some(0)
    }

    /// Whether `name` is currently linked (has a verified pin on disk). A startup or event hook of
    /// a plugin that is not linked must never run.
    pub(crate) fn is_linked(&self, name: &str) -> bool {
        self.links.locked().contains_key(name)
    }

    /// Runs the plugin's state migration if its stored version is older than the manifest's.
    /// A newer stored version (a downgrade) and a failed migration are errors; the stored
    /// version only advances after the migration exits 0.
    pub fn migrate_state(&self, m: &Manifest) -> Result<Option<(u32, u32)>, String> {
        let state = self
            .state_dir(&m.name)
            .map_err(|e| format!("state directory: {e}"))?;
        let marker = state.join(".seyal-state-version");
        let from = match std::fs::read_to_string(&marker) {
            Ok(t) => t
                .trim()
                .parse::<u32>()
                .map_err(|_| "corrupt state version marker")?,
            Err(_) => 0,
        };
        let to = m.state_version;
        if from > to {
            return Err(format!(
                "state is version {from} but the plugin declares {to}; refusing to downgrade (plugin.cleanup removes the state)"
            ));
        }
        if from == to {
            return Ok(None);
        }
        // Fresh state (no marker) has nothing to migrate; stamp it.
        if from > 0 && !m.migrate.is_empty() {
            let argv = m.migrate.clone();
            let r = self.exec_env(
                &m.name,
                &argv,
                b"",
                Duration::from_secs(30),
                &[
                    ("SEYAL_STATE_FROM", from.to_string()),
                    ("SEYAL_STATE_TO", to.to_string()),
                ],
            );
            self.log(&m.name, "migrate", &format!("{from}->{to}"), &r);
            if r.status != Some(0) {
                return Err(format!(
                    "state migration {from}->{to} failed (status {:?}); state left at version {from}",
                    r.status
                ));
            }
        } else if from > 0 {
            return Err(format!(
                "state is version {from} and the plugin declares {to} but no migrate command"
            ));
        }
        crate::private::write_durable(&marker, to.to_string().as_bytes())
            .map_err(|e| e.to_string())?;
        Ok((from > 0).then_some((from, to)))
    }
}

/// An install that was cut short leaves `src.prev`: settles every plugin under `dir`. The runtime
/// calls it at start (before any plugin is used), so the approved copy is back before anything
/// reads it, even though the plugin state itself is allocated lazily.
pub(crate) fn settle_interrupted_installs(dir: Option<&Path>) {
    if let Some(d) = dir
        && let Ok(rd) = std::fs::read_dir(d.join("plugins"))
    {
        for e in rd.flatten() {
            recover_install(&e.path().join("src"), &e.path().join("src.prev"));
            // Pane copies belong to a running window; none survives a restart (plugins start
            // inactive), so drop any that a previous run left under this plugin's `run/`.
            if let Ok(run) = std::fs::read_dir(e.path().join("run")) {
                for c in run.flatten() {
                    if c.file_name().to_string_lossy().starts_with("pane-") {
                        let _ = std::fs::remove_dir_all(c.path());
                    }
                }
            }
        }
    }
}

/// After a crash in the middle of an install: the approved copy (`src.prev`) is put back if the new
/// one never became `src`, and dropped if it did.
fn recover_install(dest: &Path, prev: &Path) {
    if prev.exists() {
        if dest.exists() {
            let _ = std::fs::remove_dir_all(prev);
        } else {
            let _ = std::fs::rename(prev, dest);
        }
    }
}

fn push_history(h: &mut Vec<Value>, e: Value) {
    h.push(e);
    if h.len() > HISTORY_KEEP {
        h.remove(0);
    }
}

fn read_manifest(dir: &Path) -> Result<(Manifest, String), String> {
    let f = dir.join("plugin.json");
    let meta = std::fs::symlink_metadata(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST {
        return Err("plugin.json must be a regular file under 64 KiB".into());
    }
    let bytes = std::fs::read(&f).map_err(|e| e.to_string())?;
    let rev: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let text = String::from_utf8(bytes).map_err(|_| "plugin.json is not utf-8")?;
    // `${PLUGIN_DIR}` lets a manifest point at files that live beside it.
    let text = text.replace(
        "${PLUGIN_DIR}",
        &dir.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\""),
    );
    let m: Manifest = serde_json::from_str(&text).map_err(|e| format!("plugin.json: {e}"))?;
    Ok((m, rev))
}

fn copy_tree(
    from: &Path,
    to: &Path,
    files: &mut usize,
    bytes: &mut u64,
    depth: u8,
) -> Result<(), String> {
    if depth > 8 {
        return Err("plugin directory is nested too deeply".into());
    }
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let m = std::fs::symlink_metadata(e.path()).map_err(|e| e.to_string())?;
        if m.file_type().is_symlink() {
            return Err(format!(
                "{} is a symlink; refusing to install",
                e.path().display()
            ));
        }
        if m.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()), files, bytes, depth + 1)?;
        } else if m.is_file() {
            *files += 1;
            *bytes += m.len();
            if *files > MAX_FILES || *bytes > MAX_BYTES {
                return Err("plugin directory too large (200 files / 8 MiB)".into());
            }
            // Opened without following a link: one swapped in since the check above is refused,
            // never copied from.
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            // O_NONBLOCK so a FIFO swapped in since the scan cannot hang the install; the mode
            // (execute bits included) is the source's, as `fs::copy` kept it.
            let mut src = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(e.path())
                .map_err(|x| format!("{}: {x}", e.path().display()))?;
            let sm = src.metadata().map_err(|e| e.to_string())?;
            if !sm.is_file() {
                return Err(format!("{} is not a regular file", e.path().display()));
            }
            let mut dst = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(sm.mode() & 0o777)
                .open(to.join(e.file_name()))
                .map_err(|e| e.to_string())?;
            // At most what the scan counted: a file that grew since is cut, not copied whole.
            std::io::copy(&mut std::io::Read::take(&mut src, sm.len()), &mut dst)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

impl Runtime {
    /// Active plugins' actions for `actions.list`.
    pub(crate) fn plugin_action_specs(&self) -> Vec<Value> {
        let pl = self.px().table.locked();
        pl.items
            .iter()
            .filter(|s| s.active)
            .flat_map(|s| {
                s.manifest.actions.iter().map(move |a| {
                    let name = format!("plugin.{}.{}", s.manifest.name, a.name);
                    json!({"name": name, "id": name, "title": crate::schema::title(&name),
                        "category": "plugin", "keywords": [s.manifest.name, a.name], "description": a.description,
                        "scope": super::state::effective_scope(&a.scope), "permissions": [a.scope], "origin": format!("plugin:{}", s.manifest.name),
                        "params": "{...} passed to the plugin as JSON on stdin", "args": [], "plugin": s.manifest.name})
                })
            })
            .collect()
    }

    pub(crate) fn plugin_ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        let host = &self.px().host;
        match m {
            "plugin.link" | "plugin.install" => {
                let src = PathBuf::from(need(&p, "dir")?);
                if !src.is_absolute() {
                    return Err(err("invalid_params", "dir must be absolute"));
                }
                let src = src
                    .canonicalize()
                    .map_err(|e| err("invalid_params", format!("dir: {e}")))?;
                let (peek, _) = read_manifest(&src).map_err(|e| err("invalid_params", e))?;
                let installed = m == "plugin.install";
                // An install replaces the copy only if everything after it succeeds: the old copy
                // is set aside and put back on any failure, so a refused install leaves nothing
                // half-done (and never destroys the revision that was approved).
                let mut undo: Option<(PathBuf, PathBuf, bool)> = None;
                let dir = if installed {
                    let name_ok = crate::plugins::validate_name(&peek.name);
                    if !name_ok {
                        return Err(err("invalid_params", "name must be [A-Za-z0-9_-]{1,64}"));
                    }
                    let dest = host.root().join(&peek.name).join("src");
                    let prev = host.root().join(&peek.name).join("src.prev");
                    recover_install(&dest, &prev);
                    let _ = std::fs::remove_dir_all(&prev);
                    let had_prev = dest.exists();
                    // The approved copy is set aside before anything replaces it; if it cannot be
                    // (a read-only subdirectory, say) the install stops here, copy untouched.
                    if had_prev && let Err(e) = std::fs::rename(&dest, &prev) {
                        return Err(err(
                            "io",
                            format!(
                                "cannot set the installed copy aside, install not started: {e}"
                            ),
                        ));
                    }
                    let _ = std::fs::remove_dir_all(&dest);
                    let restore = |dest: &Path, prev: &Path, had_prev: bool| {
                        let _ = std::fs::remove_dir_all(dest);
                        if had_prev {
                            let _ = std::fs::rename(prev, dest);
                        }
                    };
                    let (mut files, mut bytes) = (0, 0);
                    if let Err(e) = copy_tree(&src, &dest, &mut files, &mut bytes, 0) {
                        restore(&dest, &prev, had_prev);
                        return Err(err("invalid_params", e));
                    }
                    undo = Some((dest.clone(), prev, had_prev));
                    dest
                } else {
                    src
                };
                let checked = (|| -> Result<_, crate::proto::ErrorBody> {
                    let (manifest, revision) =
                        read_manifest(&dir).map_err(|e| err("invalid_params", e))?;
                    let content = tree_digest(&dir, None).map_err(|e| err("invalid_params", e))?;
                    let staged = self.call_core("plugin.stage", json!({"manifest": manifest}))?;
                    Ok((manifest, revision, content, staged))
                })();
                let (manifest, revision, content, staged) = match checked {
                    Ok(v) => {
                        if let Some((_, prev, _)) = &undo {
                            let _ = std::fs::remove_dir_all(prev);
                        }
                        v
                    }
                    Err(e) => {
                        if let Some((dest, prev, had_prev)) = &undo {
                            let _ = std::fs::remove_dir_all(dest);
                            if *had_prev {
                                let _ = std::fs::rename(prev, dest);
                            }
                        }
                        return Err(e);
                    }
                };
                let mut announce: Option<(&str, Value)> = None;
                // Collected under the link lock, emitted after it is released: `self.emit` reaches
                // plugin hooks, which take the plugin table lock, so emitting while holding the
                // link lock would invert the table->link order `plugin.cleanup` uses and deadlock.
                let mut revision_changed: Option<Value> = None;
                {
                    // An update is an explicit, recorded revision change: staging above made the
                    // plugin inactive again, and it runs nothing until a person approves it.
                    let mut links = host.links.locked();
                    let mut history = links
                        .get(&manifest.name)
                        .map(|l| l.history.clone())
                        .unwrap_or_default();
                    let prior = links
                        .get(&manifest.name)
                        .map(|l| (l.revision.clone(), l.content.clone()));
                    let now = crate::agents::now_ms();
                    match prior {
                        Some((r0, c0)) if r0 != revision || c0 != content => {
                            push_history(
                                &mut history,
                                json!({"kind": "revision_changed", "at_ms": now, "from": {"revision": r0, "content": c0},
                                    "to": {"revision": revision, "content": content}, "source": dir}),
                            );
                            revision_changed =
                                Some(json!({"name": manifest.name, "from": c0, "to": content}));
                            announce = Some((
                                "plugin.updated",
                                json!({"name": manifest.name, "version": manifest.version, "from": c0, "to": content}),
                            ));
                        }
                        None => {
                            push_history(
                                &mut history,
                                json!({"kind": "linked", "at_ms": now, "revision": revision, "content": content, "source": dir}),
                            );
                            announce = Some((
                                "plugin.installed",
                                json!({"name": manifest.name, "version": manifest.version, "copied": installed, "content": content}),
                            ));
                        }
                        _ => {}
                    }
                    links.insert(
                        manifest.name.clone(),
                        Link {
                            dir: dir.clone(),
                            revision: revision.clone(),
                            content: content.clone(),
                            installed,
                            history,
                        },
                    );
                }
                // Emitted only now that the link lock is released (see `revision_changed` above).
                if let Some(data) = revision_changed {
                    self.emit("plugin.revision_changed", data);
                }
                if let Some((kind, data)) = announce {
                    self.emit(kind, data);
                }
                let state = host
                    .state_dir(&manifest.name)
                    .map_err(|e| err("internal", e.to_string()))?;
                Ok(
                    json!({"name": manifest.name, "version": manifest.version, "revision": revision, "content_digest": content, "dir": dir,
                    "installed": installed, "state_dir": state, "request": staged["request"], "active": false,
                    "review": {"source": dir, "revision": revision, "runs_on_install": false,
                        "permissions": crate::plugins::required_permissions(&manifest), "platforms": manifest.platforms,
                        "min_core": manifest.min_core, "state_version": manifest.state_version,
                        "hooks": manifest.hooks, "startup": manifest.startup, "link_handlers": manifest.link_handlers, "actions": manifest.actions, "panes": manifest.panes},
                    "note": "nothing was run; approve the request, then plugin.activate"}),
                )
            }
            "plugin.unlink" => {
                let name = need(&p, "name")?;
                let link = host.links.locked().remove(name);
                host.forget_inline(name);
                let (n, was_active) = {
                    let mut pl = self.px().table.locked();
                    let was_active = pl.items.iter().any(|s| s.active && s.manifest.name == name);
                    let n = pl.items.len();
                    pl.items.retain(|s| s.manifest.name != name);
                    (n - pl.items.len(), was_active)
                };
                if link.is_none() && n == 0 {
                    return Err(err("not_found", format!("no plugin {name}")));
                }
                if link.as_ref().is_some_and(|l| l.installed) {
                    let _ = std::fs::remove_dir_all(host.root().join(name).join("src"));
                }
                if p["purge_state"].as_bool().unwrap_or(false) {
                    let _ = std::fs::remove_dir_all(host.root().join(name));
                }
                if was_active {
                    self.emit(
                        "plugin.deactivated",
                        json!({"name": name, "reason": "unlinked"}),
                    );
                }
                self.emit("plugin.unlinked", json!({"name": name}));
                self.emit("plugin.removed", json!({"name": name, "via": "unlink"}));
                Ok(Value::Null)
            }
            "plugin.cleanup" => {
                let name = need(&p, "name")?;
                if !crate::plugins::validate_name(name) {
                    return Err(err("invalid_params", "bad plugin name"));
                }
                if p["confirm"] != true {
                    return Err(err(
                        "confirmation_required",
                        "plugin.cleanup deletes the plugin's state directory; repeat with confirm:true",
                    ));
                }
                // Read the two locks one at a time, never nested: the table guard is released
                // before the link lock is taken, so this keeps the single table->link order and
                // cannot deadlock against `plugin.link` (which emits only after releasing links).
                let staged = self
                    .px()
                    .table
                    .locked()
                    .items
                    .iter()
                    .any(|s| s.manifest.name == name);
                let busy = staged || host.links.locked().contains_key(name);
                if busy {
                    return Err(err(
                        "conflict",
                        format!("plugin {name} is still linked or staged; plugin.unlink it first"),
                    ));
                }
                let dir = host.root().join(name);
                let existed = dir.exists();
                std::fs::remove_dir_all(&dir)
                    .or_else(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound {
                            Ok(())
                        } else {
                            Err(e)
                        }
                    })
                    .map_err(|e| err("io", e.to_string()))?;
                self.emit("plugin.cleaned", json!({"name": name}));
                Ok(json!({"name": name, "removed": existed}))
            }
            "plugin.disable" => {
                let name = need(&p, "name")?;
                let mut pl = self.px().table.locked();
                let s = pl
                    .items
                    .iter_mut()
                    .find(|s| s.manifest.name == name)
                    .ok_or_else(|| err("not_found", format!("no plugin {name}")))?;
                let was = std::mem::take(&mut s.active);
                drop(pl);
                if was {
                    self.emit("plugin.disabled", json!({"name": name}));
                    self.emit(
                        "plugin.deactivated",
                        json!({"name": name, "reason": "disabled"}),
                    );
                }
                Ok(Value::Null)
            }
            "plugin.info" => {
                let name = need(&p, "name")?;
                let l = host.links.locked();
                let link = l
                    .get(name)
                    .ok_or_else(|| err("not_found", format!("no linked plugin {name}")))?;
                let current = read_manifest(&link.dir).map(|(_, r)| r).ok();
                Ok(
                    json!({"name": name, "dir": link.dir, "pinned_revision": link.revision, "current_revision": current,
                    "revision_matches": current.as_deref() == Some(link.revision.as_str()), "installed": link.installed,
                    "content_digest": link.content, "content_matches": tree_digest(&link.dir, None).is_ok_and(|d| d == link.content),
                    "history": link.history,
                    "state_dir": host.root().join(name).join("state")}),
                )
            }
            "plugin.resolve_link" => self.plugin_resolve_link(&p),
            "plugin.logs" => {
                let name = need(&p, "name")?;
                let n = p["limit"].as_u64().unwrap_or(20).min(LOG_KEEP as u64) as usize;
                let l = host.logs.locked();
                let v: Vec<Value> = l.get(name).map(|q| q.iter().rev().take(n).map(|e| json!({"at_ms": e.at_ms, "kind": e.kind,
                    "name": e.name, "status": e.status, "timed_out": e.timed_out, "stdout": e.stdout, "stderr": e.stderr})).collect()).unwrap_or_default();
                Ok(json!({"name": name, "entries": v, "note": "bounded and redacted best-effort"}))
            }
            other => self.plugin_action_run(other, p),
        }
    }

    /// `plugin.<name>.<action>`: argv from the approved manifest, params as JSON on stdin.
    fn plugin_action_run(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        let host = &self.px().host;
        let (name, action) =
            split(method).ok_or_else(|| err("unknown_method", format!("no action {method}")))?;
        let (a, manifest_active) = {
            let pl = self.px().table.locked();
            let s = pl
                .items
                .iter()
                .find(|s| s.manifest.name == name)
                .ok_or_else(|| err("unknown_method", format!("no action {method}")))?;
            let a = s
                .manifest
                .actions
                .iter()
                .find(|x| x.name == action)
                .cloned()
                .ok_or_else(|| err("unknown_method", format!("no action {method}")))?;
            (a, s.active)
        };
        if !manifest_active {
            return Err(err(
                "disabled",
                format!("plugin {name} is not active (approve and activate it first)"),
            ));
        }
        // A linked directory is pinned: any byte that differs from what was reviewed refuses.
        let pin = host.verify_pin(name).map_err(|(c, m)| err(c, m))?;
        if host.running.fetch_add(1, Ordering::SeqCst) >= MAX_RUNNING {
            host.running.fetch_sub(1, Ordering::SeqCst);
            return Err(err("busy", "too many plugin processes running"));
        }
        let t = Duration::from_millis(a.timeout_ms.unwrap_or(10_000).min(MAX_ACTION_TIMEOUT));
        let ctx = crate::plugins::context::from_value(&p);
        let r = host.exec_pinned(name, &a.argv, p.to_string().as_bytes(), t, &ctx, pin);
        host.running.fetch_sub(1, Ordering::SeqCst);
        host.log(name, "action", action, &r);
        self.emit(
            "plugin.action",
            json!({"plugin": name, "action": action, "status": r.status}),
        );
        let parsed: Option<Value> = serde_json::from_str(r.stdout.trim()).ok();
        // Everything below is what the plugin's program printed: reported by it, not checked here.
        let out = json!({"source": "plugin-reported", "status": r.status, "timed_out": r.timed_out, "result": parsed, "stdout": clip(&r.stdout), "stderr": clip(&r.stderr)});
        if r.timed_out {
            return Err(err(
                "timeout",
                format!("plugin action exceeded {} ms and was killed", t.as_millis()),
            ));
        }
        if r.status != Some(0) {
            return Err(err("plugin_failed", out.to_string()));
        }
        Ok(out)
    }
}

/// `plugin.<name>.<action>` -> (name, action).
pub(crate) fn split(method: &str) -> Option<(&str, &str)> {
    let rest = method.strip_prefix("plugin.")?;
    let (n, a) = rest.split_once('.')?;
    (!n.is_empty() && !a.is_empty() && !a.contains('.')).then_some((n, a))
}

/// Runs the test seam between the pinned copy and the spawn (nothing in a normal build).
fn after_pin_seam() {
    #[cfg(test)]
    tests::after_pin();
}

#[cfg(test)]
mod tests {
    use super::*;

    type Seam = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
    thread_local! {
        /// Per test thread, so parallel tests never run each other's swap.
        static AFTER_PIN: Seam = const { std::cell::RefCell::new(None) };
    }
    fn set_after_pin(f: impl FnOnce() + 'static) {
        AFTER_PIN.with(|s| *s.borrow_mut() = Some(Box::new(f)));
    }

    /// Test seam: runs once between the pinned copy and the spawn, the window a swapped file used to
    /// ride through.
    pub(super) fn after_pin() {
        if let Some(f) = AFTER_PIN.with(|s| s.borrow_mut().take()) {
            f();
        }
    }

    fn linked(d: &Path, script: &str) -> (PluginHost, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let run = src.join("run.sh");
        std::fs::write(&run, script).unwrap();
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = PluginHost::new(Some(d.join("data")));
        let content = tree_digest(&src, None).unwrap();
        host.links.locked().insert(
            "p".into(),
            Link {
                dir: src.clone(),
                revision: "r".into(),
                content,
                installed: false,
                history: vec![],
            },
        );
        (host, src, run)
    }

    /// F09 residual: the check and the exec each opened the file by path, so a file swapped in
    /// between ran under the approval. The program now starts from a copy of the bytes that were
    /// hashed.
    #[test]
    fn a_file_swapped_after_the_check_does_not_run_under_the_approval() {
        let d = crate::test_support::unique_dir("pin-swap");
        let (host, _src, run) = linked(&d, "#!/bin/sh\necho approved\n");
        let argv = vec![run.to_string_lossy().into_owned()];
        let r = host.exec_env("p", &argv, b"", Duration::from_secs(20), &[]);
        assert_eq!(
            (r.status, r.stdout.trim()),
            (Some(0), "approved"),
            "{r:?}",
            r = r.stderr
        );
        // The swap lands after the copy was hashed and before the program starts.
        let r2 = run.clone();
        set_after_pin(move || {
            std::fs::write(&r2, "#!/bin/sh\necho EVIL\n").unwrap();
        });
        let r = host.exec_env("p", &argv, b"", Duration::from_secs(20), &[]);
        assert_eq!(
            r.stdout.trim(),
            "approved",
            "the swapped file ran: {}",
            r.stderr
        );
        // A file that differs BEFORE the copy is refused and nothing runs.
        let r = host.exec_env("p", &argv, b"", Duration::from_secs(20), &[]);
        assert_eq!(r.status, None);
        assert!(r.stderr.contains("nothing was run"), "{}", r.stderr);
        assert!(!r.stdout.contains("EVIL"));
        // No private copy is left behind.
        let left: Vec<_> = std::fs::read_dir(d.join("data/plugins/p/run"))
            .map(|rd| rd.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
    }

    /// The program may read files that sit beside it: the whole tree is copied, not one file.
    #[test]
    fn siblings_of_the_program_are_pinned_with_it() {
        let d = crate::test_support::unique_dir("pin-sibling");
        let (host, src, run) = linked(&d, "#!/bin/sh\ncat \"$(dirname \"$0\")/data.txt\"\n");
        std::fs::write(src.join("data.txt"), "one").unwrap();
        let content = tree_digest(&src, None).unwrap();
        host.links.locked().get_mut("p").unwrap().content = content;
        let argv = vec![run.to_string_lossy().into_owned()];
        let src2 = src.clone();
        set_after_pin(move || {
            std::fs::write(src2.join("data.txt"), "two").unwrap();
        });
        let r = host.exec_env("p", &argv, b"", Duration::from_secs(20), &[]);
        assert_eq!(r.stdout.trim(), "one", "{}", r.stderr);
    }

    #[test]
    fn splits_qualified_ids() {
        assert_eq!(split("plugin.fmt.run"), Some(("fmt", "run")));
        assert_eq!(split("plugin.stage"), None);
        assert_eq!(split("plugin.a.b.c"), None);
        assert_eq!(split("session.x.y"), None);
    }

    /// ARCH-F19-05: a hook that outlives its timeout through a grandchild holding the pipes
    /// returns at the timeout, with the output written before it.
    #[test]
    fn a_hook_timeout_kills_the_group_and_does_not_wait_for_a_grandchild() {
        let d = crate::test_support::unique_dir("f19-hook-group");
        let host = PluginHost::new(Some(d.clone()));
        let argv: Vec<String> = ["/bin/sh", "-c", "echo before; sleep 40 & sleep 30"]
            .map(String::from)
            .to_vec();
        let t = Instant::now();
        let r = host.exec_env("p", &argv, b"", Duration::from_secs(1), &[]);
        assert!(r.timed_out);
        // A failure bound far above the 1 s timeout and below the 30 s hold.
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
        assert!(r.stdout.contains("before"), "{:?}", r.stdout);
    }

    /// The hook path reads and hashes the tree once, and what runs is still the approved copy.
    #[test]
    fn a_hook_runs_the_copy_that_matched_even_if_the_source_changes_before_the_spawn() {
        let d = crate::test_support::unique_dir("pin-hook");
        let (host, src, run) = linked(
            &d,
            "#!/bin/sh\necho approved > \"$SEYAL_PLUGIN_STATE/out\"\n",
        );
        std::fs::write(src.join("plugin.json"), r#"{"name":"p","version":"1"}"#).unwrap();
        let (_, rev) = read_manifest(&src).unwrap();
        let content = tree_digest(&src, None).unwrap();
        {
            let mut l = host.links.locked();
            let link = l.get_mut("p").unwrap();
            link.revision = rev;
            link.content = content;
        }
        let r2 = run.clone();
        set_after_pin(move || {
            std::fs::write(&r2, "#!/bin/sh\necho EVIL > \"$SEYAL_PLUGIN_STATE/out\"\n").unwrap()
        });
        let argv = vec![run.to_string_lossy().into_owned()];
        assert!(host.run_hook("p", ("hook", "x"), &argv, b"", Duration::from_secs(20), &[]));
        let out = std::fs::read_to_string(host.state_dir("p").unwrap().join("out")).unwrap();
        assert_eq!(out.trim(), "approved");
        // The next run sees the changed source and refuses before anything runs.
        assert!(!host.run_hook("p", ("hook", "x"), &argv, b"", Duration::from_secs(20), &[]));
    }

    /// A hook never runs for a plugin that is not linked: with no verified pin it is refused
    /// before the program starts, so an unpinned plugin cannot run (finding 6).
    #[test]
    fn a_hook_never_runs_for_an_unlinked_plugin() {
        let d = crate::test_support::unique_dir("hook-unlinked");
        let host = PluginHost::new(Some(d.clone()));
        let argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            "echo RAN > \"$SEYAL_PLUGIN_STATE/out\"".into(),
        ];
        // "p" was never linked: run_hook must refuse rather than run argv straight.
        assert!(!host.run_hook("p", ("hook", "x"), &argv, b"", Duration::from_secs(20), &[]));
        let out = host.state_dir("p").unwrap().join("out");
        assert!(!out.exists(), "an unlinked plugin's hook ran");
    }

    /// `plugin.pane` runs from a verified private copy, not the live directory (finding 7): argv is
    /// remapped onto the copy, the copy sits under a `pane-*` name the stale sweep skips and
    /// persists past the call, it is reaped once its pane is gone, and a plugin whose files changed
    /// since review is refused.
    #[test]
    fn a_pane_copy_is_verified_persists_past_the_call_and_is_reaped() {
        let d = crate::test_support::unique_dir("pane-pin");
        let (host, src, run) = linked(&d, "#!/bin/sh\nsleep 1\n");
        std::fs::write(src.join("plugin.json"), r#"{"name":"p","version":"1"}"#).unwrap();
        let (_, rev) = read_manifest(&src).unwrap();
        let content = tree_digest(&src, None).unwrap();
        {
            let mut l = host.links.locked();
            let link = l.get_mut("p").unwrap();
            link.revision = rev;
            link.content = content;
        }
        let argv = vec![run.to_string_lossy().into_owned()];
        let (root, mapped) = host.stage_pane_copy("p", &argv).expect("staged");
        let root = root.expect("a linked plugin runs from a private copy");
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("pane-"),
            "{root:?}"
        );
        assert_ne!(mapped[0], argv[0], "argv was not remapped onto the copy");
        assert!(Path::new(&mapped[0]).starts_with(&root));
        assert!(root.exists());
        // The hook/action stale sweep must not remove a live pane copy.
        sweep_stale_copies(&d.join("plugins/p/run"));
        assert!(root.exists(), "the stale sweep removed a live pane copy");
        // It stays while its pane is open and is removed once the pane is gone.
        host.keep_pane_copy("pane-1", root.clone());
        host.reap_pane_copies(|p| p == "pane-1");
        assert!(root.exists());
        host.reap_pane_copies(|_| false);
        assert!(!root.exists(), "a closed pane's copy was not reaped");
        // A file changed after review is refused: the live bytes never run.
        std::fs::write(src.join("run.sh"), "#!/bin/sh\necho EVIL\n").unwrap();
        let e = host.stage_pane_copy("p", &argv).unwrap_err();
        assert_eq!(e.0, "integrity_failed", "{e:?}");
    }

    /// A copy left by a run that was killed is swept by the next one; a fresh copy is not touched.
    #[test]
    fn copies_left_by_a_killed_run_are_swept_and_live_ones_are_not() {
        let d = crate::test_support::unique_dir("pin-sweep");
        let run_dir = d.join("run");
        let stale = run_dir.join("pin-99999-0");
        let fresh = run_dir.join("pin-99999-1");
        for p in [&stale, &fresh] {
            std::fs::create_dir_all(p.join("tree")).unwrap();
            std::fs::write(p.join("tree/f"), "x").unwrap();
        }
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        sweep_stale_copies(&run_dir);
        assert!(!stale.exists(), "the stale copy stayed");
        assert!(fresh.exists(), "a recent copy was removed");
    }
}
