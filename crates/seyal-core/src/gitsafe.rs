//! Running git without running a repository's own code (SEC-021).
//!
//! A repository can carry programs git will run for it: hooks, `core.fsmonitor`, filters,
//! external diff and textconv drivers, merge drivers, credential helpers, `core.sshCommand`. A
//! clone of someone else's repository must not get to run them just because Seyal asked git for
//! its status. So every git call goes through here:
//! - [`Profile::Read`] (status, diff, log, worktree, checkpoints...) overrides every repository-
//!   local setting that names a program with an empty value, turns hooks off and disables the
//!   file-system monitor. Nothing the repository defines can execute.
//! - [`Profile::Publish`] (commit, push) leaves hooks and filters alone, because required project
//!   hooks must run and are never bypassed; it is only allowed once the repository was explicitly
//!   trusted (see `git.trust`), or when it defines nothing that runs.
//!
//! Settings in the user's own global and system config are theirs and are not touched.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use crate::{childenv::run_bounded, platform::clip, proto::ErrorBody, runtime::err};
use std::io::Read;

use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Read,
    Publish,
}

/// Local config keys that make git run a program (or fetch from somewhere chosen by the repo).
///
/// Built from the variable list of `git help --config`: a key is risky when its name says it
/// holds a command or a program, whatever section it is in (`*.command`, `*.cmd`, `*.program`,
/// `*.helper`, `*.editor`, `*.askpass`, `*.sshcommand`, `*.uploadpack`, `*.receivepack`,
/// `*.proxy`, `*.vcs`, ...), plus the few fixed names and per-driver sections. A denylist can not
/// be proven complete, so the unit test pins the list git documents today (see SEC-021).
fn risky_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    const EXACT: &[&str] = &[
        "core.fsmonitor",
        "core.hookspath",
        "core.sshcommand",
        "core.askpass",
        "core.editor",
        "core.pager",
        "core.gitproxy",
        "core.alternaterefscommand",
        "diff.external",
        "sequence.editor",
        "sendemail.smtpserver",
        "uploadpack.packobjectshook",
        "gc.recentobjectshook",
        "http.proxy",
        "help.browser",
        "instaweb.browser",
        "web.browser",
        "man.viewer",
    ];
    if EXACT.contains(&k.as_str()) {
        return true;
    }
    let Some((head, tail)) = k.rsplit_once('.') else {
        return false;
    };
    let section = k.split('.').next().unwrap_or("");
    // Whatever the section: the name says it is a command or a program.
    if matches!(
        tail,
        "command"
            | "cmd"
            | "program"
            | "helper"
            | "editor"
            | "askpass"
            | "sshcommand"
            | "uploadpack"
            | "receivepack"
            | "proxy"
            | "vcs"
            | "fsmonitor"
            | "hookspath"
            | "textconv"
            | "packobjectshook"
            | "alternaterefscommand"
            | "defaultkeycommand"
            | "recentobjectshook"
            | "cccmd"
            | "tocmd"
            | "headercmd"
            | "difffilter"
    ) {
        return true;
    }
    (section == "filter" && matches!(tail, "clean" | "smudge" | "process"))
        // git-lfs: `lfs.extension.<n>.clean/smudge` and `lfs.customtransfer.<n>.path` run programs.
        || (section == "lfs" && matches!(tail, "clean" | "smudge" | "path"))
        // `submodule.<name>.update = !command` runs a command on `submodule update`.
        || (section == "submodule" && tail == "update")
        || (section == "merge" && matches!(tail, "driver" | "recursive"))
        || (matches!(section, "mergetool" | "difftool" | "browser" | "man" | "guitool")
            && tail == "path")
        // `pager.<cmd>` is a pager program (or a boolean); `hook.<name>.*` are config-defined hooks.
        || (section == "pager" && !head.is_empty())
        || section == "hook"
}

/// What the override for a risky key must be so git still works but runs nothing. (For the
/// `uploadpack`/`receivepack` keys it has no effect on its own: git uses the first value it
/// finds, the repository's; reads pass `--upload-pack` and set `GIT_NO_LAZY_FETCH` instead.)
fn neutral_value(k: &str) -> &'static str {
    let k = k.to_ascii_lowercase();
    if k.ends_with(".uploadpack") {
        "git-upload-pack"
    } else if k.ends_with(".receivepack") {
        "git-receive-pack"
    } else if k.starts_with("hook.") && k.ends_with(".enabled") {
        "false"
    } else if k.starts_with("submodule.") && k.ends_with(".update") {
        "none"
    } else {
        ""
    }
}

/// Public for the regression tests that pin the key list.
pub fn is_risky_key(k: &str) -> bool {
    risky_key(k)
}

/// What a repository defines that would run, from its own config files and hook directory.
#[derive(Clone, Debug, Default)]
pub struct Findings {
    /// Repository-local config keys that name programs.
    pub config: Vec<String>,
    /// Hooks that exist and would run.
    pub hooks: Vec<String>,
    /// Hash over the above (names, values, hook contents): trust is bound to it.
    pub fingerprint: String,
}

impl Findings {
    pub fn runs_code(&self) -> bool {
        !self.config.is_empty() || !self.hooks.is_empty()
    }
}

/// The git program, found once by an absolute path: a relative or empty `PATH` entry would
/// resolve `git` against the repository being read (a `./git` planted in it) after the chdir.
fn git_bin() -> &'static std::ffi::OsString {
    static BIN: LazyLock<std::ffi::OsString> = LazyLock::new(|| {
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .filter(|d| d.is_absolute())
            .map(|d| d.join("git"))
            .find(|g| std::fs::metadata(g).is_ok_and(|m| m.is_file()))
            .map_or_else(|| "git".into(), PathBuf::into_os_string)
    });
    &BIN
}

fn plain(dir: &Path) -> Command {
    let mut c = crate::childenv::command(git_bin());
    c.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ]);
    strip_repo_env(&mut c);
    crate::childenv::clean(&mut c);
    c
}

/// A daemon started with `GIT_DIR`, `GIT_WORK_TREE` and friends in its environment must not
/// aim git at another repository than the directory asked about.
fn strip_repo_env(c: &mut Command) {
    for k in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_CEILING_DIRECTORIES",
        // `GIT_CONFIG` makes `git config --list` read that one file: the scan would see nothing.
        "GIT_CONFIG",
        "GIT_INDEX_FILE",
    ] {
        c.env_remove(k);
    }
}

/// Where git says the repository is: the work tree top (none for a bare repository or from
/// inside the git directory), this work tree's git directory, and the common one (they differ in
/// a linked worktree).
#[derive(Clone)]
struct Layout {
    top: Option<PathBuf>,
    gd: PathBuf,
    common: PathBuf,
}

/// git's own answer, not a re-implementation of its discovery (symlinked paths, `GIT_DIR`-less
/// layouts, `.git` files). `Ok(None)`: not inside a repository. `Err`: git did not answer in
/// time: the caller refuses.
fn discover(dir: &Path) -> Result<Option<Layout>, ()> {
    let mut c = plain(dir);
    c.args([
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ]);
    let (gd, common) = match run_bounded_out(c) {
        Run::TimedOut => return Err(()),
        Run::Failed => return Ok(None),
        Run::Ok(b) => {
            let t = String::from_utf8_lossy(&b).into_owned();
            let mut l = t.lines();
            match (l.next(), l.next()) {
                (Some(a), Some(b)) => (PathBuf::from(a), PathBuf::from(b)),
                _ => return Err(()),
            }
        }
    };
    let mut c = plain(dir);
    c.args(["rev-parse", "--path-format=absolute", "--show-toplevel"]);
    let top = match run_bounded_out(c) {
        Run::TimedOut => return Err(()),
        Run::Failed => None,
        Run::Ok(b) => {
            let t = String::from_utf8_lossy(&b).trim_end().to_string();
            (!t.is_empty()).then(|| PathBuf::from(t))
        }
    };
    Ok(Some(Layout { top, gd, common }))
}

/// The repository's own config as seen by git: every entry of the local and worktree scopes,
/// following `include.path` and `includeIf` (git only does that when no single file is named, so
/// `--local` would miss them), with the files they came from.
struct LocalConfig {
    entries: Vec<(String, String)>,
    /// Every file that contributed, plus include targets that were named but may not exist yet.
    files: Vec<PathBuf>,
    /// A submodule is a partial clone: its lazy fetches cannot be switched off from here.
    submodule_partial: bool,
    /// Every file an `include.path` or `includeIf.*.path` names, whether or not its condition
    /// holds here: a child git started elsewhere (a new linked worktree, a submodule) can have a
    /// condition that holds there.
    include_targets: Vec<PathBuf>,
    /// An include named in a form that cannot be resolved here (`~user/...`).
    unresolvable: bool,
    /// How many entries came from the repository's own config and its includes (the rest are
    /// submodules' and other worktrees').
    main_len: usize,
    /// Directories a relative origin can be relative to: the one asked about and the work tree
    /// top (git prints origins relative to its own working directory).
    bases: Vec<PathBuf>,
}

/// How long reading the config may take. An include that points at a FIFO or a hung mount
/// would otherwise block every read.
const SCAN_DEADLINE: Duration = Duration::from_secs(5);

/// How a bounded read of git's output ended.
enum Run {
    Ok(Vec<u8>),
    /// git exited non-zero.
    Failed,
    /// It did not finish in time, could not be started, or produced more than was kept.
    TimedOut,
}

/// Most output kept from a read that is not filtered.
const OUT_CAP: usize = 8 << 20;

/// Runs a prepared read with a deadline. The whole output is always drained (a reader that
/// stops early makes git die of SIGPIPE, which would look like a failure); `keep` (NUL-separated
/// records) keeps only the records it accepts, so a huge listing is seen in full; without it more
/// than [`OUT_CAP`] bytes is treated as a failed read.
fn run_bounded_out(c: Command) -> Run {
    run_bounded_filtered(c, None)
}

fn run_bounded_filtered(mut c: Command, keep: Option<fn(&[u8]) -> bool>) -> Run {
    use std::process::Stdio;
    // Its own process group: a timeout ends the whole tree, not only the direct child.
    crate::childenv::own_group(&mut c);
    let Ok(mut child) = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Run::TimedOut;
    };
    let Some(mut out) = child.stdout.take() else {
        return Run::TimedOut;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut buf, mut rec, mut chunk) = (Vec::new(), Vec::new(), [0u8; 65536]);
        let mut over = false;
        while let Ok(n) = out.read(&mut chunk) {
            if n == 0 {
                break;
            }
            match keep {
                Some(f) => {
                    for &b in &chunk[..n] {
                        if b == 0 {
                            if f(&rec) {
                                buf.extend_from_slice(&rec);
                                buf.push(0);
                            }
                            rec.clear();
                        } else if rec.len() < 8192 {
                            rec.push(b);
                        }
                    }
                }
                None if buf.len() + n <= OUT_CAP => buf.extend_from_slice(&chunk[..n]),
                None => over = true,
            }
        }
        let _ = tx.send((buf, over));
    });
    let end = std::time::Instant::now() + SCAN_DEADLINE;
    // The output ends when every holder of the pipe let go. A leftover process that keeps it
    // open must not hold the scan past its deadline: the wait is bounded, the group killed.
    let Ok((buf, over)) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
    else {
        crate::childenv::kill_group(&mut child);
        return Run::TimedOut;
    };
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if std::time::Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(5))
            }
            _ => {
                crate::childenv::kill_group(&mut child);
                return Run::TimedOut;
            }
        }
    };
    match (ok, over) {
        (_, true) => Run::TimedOut,
        (true, false) => Run::Ok(buf),
        (false, false) => Run::Failed,
    }
}

/// A config read: `None` on a failure or a timeout. A failing read (a broken config, an old git
/// without `--show-scope`) is not "nothing to neutralize": the read is refused.
fn run_config(c: Command) -> Option<Vec<u8>> {
    match run_bounded_out(c) {
        Run::Ok(b) => Some(b),
        _ => None,
    }
}

/// Most directories looked at, and most configs kept, below `<common>/modules`.
const MODULE_VISITS: usize = 8192;
const MODULE_CONFIGS: usize = 1024;

/// Config files of absorbed submodules (`<common>/modules/**/config`): git spawns `status` and
/// `diff` inside a submodule, and that child reads the submodule's own config. `None` when there
/// are more than the limits allow: the read is refused rather than partly scanned.
fn module_configs(common: &Path) -> Option<Vec<PathBuf>> {
    let mut out = vec![];
    let mut visits = 0usize;
    let mut todo = vec![(common.join("modules"), 0u8)];
    while let Some((d, depth)) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            // Only directories count: a flood of plain files cannot use the budget up.
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            visits += 1;
            if visits > MODULE_VISITS {
                return None;
            }
            let p = e.path();
            if p.join("config").is_file() {
                if out.len() >= MODULE_CONFIGS {
                    return None;
                }
                out.push(p.join("config"));
                // With `extensions.worktreeConfig` a git directory also reads this one.
                out.push(p.join("config.worktree"));
            }
            if depth < 8 {
                todo.push((p.join("modules"), depth + 1));
                todo.push((p, depth + 1));
            }
        }
    }
    out.sort();
    out.dedup();
    Some(out)
}

/// How many times a linked worktree's admin directory was asked of git (tests: the answer is
/// cached with the scan, so a read that changes nothing asks nobody).
static ASKED_GIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[doc(hidden)]
pub fn admin_dirs_asked_of_git() -> u64 {
    ASKED_GIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// The linked worktrees' admin directories (`<common>/worktrees/*`, links followed), listed only:
/// no process is started. `None` beyond the limit.
fn worktree_admins(common: &Path) -> Option<Vec<PathBuf>> {
    let Ok(rd) = std::fs::read_dir(common.join("worktrees")) else {
        return Some(vec![]);
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let admin = e.path();
        if !std::fs::metadata(&admin).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if out.len() >= MODULE_CONFIGS {
            return None;
        }
        out.push(admin);
    }
    out.sort();
    Some(out)
}

/// The `config.worktree` of every linked worktree: `worktree remove` starts `git status` inside
/// the target with that worktree's own config. Each admin directory is asked of git (a missing,
/// odd or padded `commondir` is git's business, not ours to parse): anything but this
/// repository's common directory is a config this scan did not read, so the read is refused.
/// This starts one git per worktree, so it runs only when the cached scan is stale (see
/// `neutralizers`, which stamps every admin directory's `commondir`, `HEAD` and the listing).
fn worktree_configs(common: &Path) -> Option<Vec<PathBuf>> {
    let canon_common = std::fs::canonicalize(common).ok()?;
    let mut out = vec![];
    for admin in worktree_admins(common)? {
        ASKED_GIT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut c = plain(common);
        c.arg("--git-dir").arg(&admin).args([
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ]);
        let Run::Ok(b) = run_bounded_out(c) else {
            return None;
        };
        let theirs = PathBuf::from(String::from_utf8_lossy(&b).trim_end_matches('\n'));
        if std::fs::canonicalize(&theirs).ok().as_ref() != Some(&canon_common) {
            return None;
        }
        out.push(admin.join("config.worktree"));
    }
    out.sort();
    Some(out)
}

/// The common directory git itself uses for `gitdir` (it reads the config of THAT one): the
/// directory when it has no `commondir` file, else what git answers. `commondir` is watched.
fn git_common_of(dir: &Path, gitdir: &Path, watch: &mut Vec<PathBuf>) -> Option<PathBuf> {
    let cd = gitdir.join("commondir");
    watch.push(cd.clone());
    if !cd.exists() {
        return Some(gitdir.to_path_buf());
    }
    let mut c = plain(dir);
    c.arg("--git-dir").arg(gitdir).args([
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ]);
    let Run::Ok(b) = run_bounded_out(c) else {
        return None;
    };
    Some(PathBuf::from(
        String::from_utf8_lossy(&b).trim_end_matches('\n'),
    ))
}

/// Most submodules followed, in total and in depth.
const MAX_SUBMODULES: usize = 256;
const MAX_SUBMODULE_DEPTH: u8 = 4;

/// Where a submodule's git directory is, from the `.git` in its work tree: a directory (an
/// embedded repository) or a file `gitdir: <path>` (a repository kept elsewhere).
fn submodule_gitdir(sub_top: &Path) -> Option<PathBuf> {
    let dot = sub_top.join(".git");
    // `metadata` follows a link: a `.git` that is a link to a directory is that directory.
    let m = std::fs::metadata(&dot).ok()?;
    if m.is_dir() {
        return Some(dot);
    }
    // A submodule's `.git` is a tree a stranger may control: read it bounded and never through a
    // FIFO or device (a link to `/dev/zero` would otherwise hang or exhaust memory).
    let t = crate::private::read_regular(&dot, 4096).and_then(|b| String::from_utf8(b).ok())?;
    let p = PathBuf::from(t.lines().next()?.strip_prefix("gitdir:")?.trim());
    Some(if p.is_absolute() { p } else { sub_top.join(p) })
}

/// The git directories of every submodule below `top` that has been set up, however it is kept
/// (absorbed, embedded, behind a `.git` file, in a linked worktree), found through the gitlinks
/// in the index, and the `.git` entries to watch (one that appears later changes the answer).
/// `None` on a timeout or more submodules than the limits allow: the read is refused.
fn submodule_gitdirs(
    top: &Path,
    depth: u8,
    dirs: &mut Vec<PathBuf>,
    watch: &mut Vec<PathBuf>,
) -> Option<()> {
    let mut c = plain(top);
    c.args(["ls-files", "--stage", "-z", "--full-name"]);
    // Only the gitlinks are kept, however long the listing is; a failure refuses the read.
    let bytes = match run_bounded_filtered(c, Some(|r| r.starts_with(b"160000 "))) {
        Run::Ok(b) => b,
        Run::Failed | Run::TimedOut => return None,
    };
    let text = String::from_utf8_lossy(&bytes);
    for rec in text.split('\0').filter(|r| r.starts_with("160000 ")) {
        let Some(path) = rec.split_once('\t').map(|x| x.1) else {
            continue;
        };
        let sub_top = top.join(path);
        watch.push(sub_top.join(".git"));
        let Some(g) = submodule_gitdir(&sub_top) else {
            continue;
        };
        if dirs.len() >= MAX_SUBMODULES {
            return None;
        }
        if !dirs.contains(&g) {
            dirs.push(g);
        }
        if depth >= MAX_SUBMODULE_DEPTH {
            // Deeper than the scan goes: refused, not skipped.
            return None;
        }
        submodule_gitdirs(&sub_top, depth + 1, dirs, watch)?;
    }
    Some(())
}

/// Every config key in a `--list -z` listing must be valid UTF-8, or the read is refused.
///
/// A config section's subsection name can be any bytes (`[filter "\xff"]`). `--list` is decoded
/// lossily elsewhere, so such a name becomes `filter.<U+FFFD>.clean`; the neutraliser would then
/// set its override for that mangled key while the repository's real `clean`/`process` filter
/// stays live and runs a program on a plain `status`/`diff`. A non-UTF-8 key also cannot be
/// represented faithfully in a `GIT_CONFIG_KEY_n` override. We therefore fail closed on it rather
/// than neutralise the wrong driver. Values (after the first `\n` of a record) may hold any bytes.
fn config_keys_utf8(bytes: &[u8], with_scope: bool) -> bool {
    let stride = if with_scope { 3 } else { 2 };
    let fields: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut i = 0;
    while i + stride <= fields.len() {
        // Only the attacker-controllable local/worktree scopes are neutralised by `parse_config`,
        // so only those gate the refusal. A pathological non-UTF-8 key in the user's OWN
        // global/system gitconfig must not fail-closed every repository they inspect.
        let in_scope = if with_scope {
            let scope = std::str::from_utf8(fields[i]).unwrap_or("");
            scope == "local" || scope == "worktree"
        } else {
            true
        };
        if in_scope {
            let rec = fields[i + stride - 1];
            let key = rec.split(|&b| b == b'\n').next().unwrap_or(rec);
            if std::str::from_utf8(key).is_err() {
                return false;
            }
        }
        i += stride;
    }
    true
}

fn parse_config(text: &str, with_scope: bool, dir: &Path, out: &mut LocalConfig) {
    // Records are `[scope NUL] origin NUL key NL value NUL`.
    let mut parts = text.split('\0');
    loop {
        let scope = if with_scope {
            parts.next()
        } else {
            Some("local")
        };
        let (Some(scope), Some(origin), Some(rec)) = (scope, parts.next(), parts.next()) else {
            break;
        };
        if !matches!(scope, "local" | "worktree") {
            continue;
        }
        let (k, v) = rec.split_once('\n').unwrap_or((rec, ""));
        let file = origin.strip_prefix("file:").map(|f| {
            let f = PathBuf::from(f);
            if f.is_absolute() {
                return f;
            }
            out.bases
                .iter()
                .map(|b| b.join(&f))
                .find(|c| c.exists())
                .unwrap_or_else(|| dir.join(&f))
        });
        if let Some(f) = &file
            && !out.files.contains(f)
        {
            out.files.push(f.clone());
        }
        let lk = k.to_ascii_lowercase();
        if lk == "include.path" || (lk.starts_with("includeif.") && lk.ends_with(".path")) {
            // Named but possibly missing: creating it later must still invalidate the cache.
            let t = if let Some(rest) = v.strip_prefix("~/") {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest))
            } else if v.starts_with('~') {
                // `~user/..`: git expands it, we cannot say to what. Not guessed: the scan fails
                // closed (the read is refused).
                out.unresolvable = true;
                None
            } else {
                let p = PathBuf::from(v);
                Some(if p.is_absolute() {
                    p
                } else {
                    file.as_ref()
                        .and_then(|f| f.parent())
                        .unwrap_or(dir)
                        .join(p)
                })
            };
            if let Some(t) = t {
                if !out.include_targets.contains(&t) {
                    out.include_targets.push(t.clone());
                }
                if !out.files.contains(&t) {
                    out.files.push(t);
                }
            }
        }
        out.entries.push((k.to_string(), v.to_string()));
    }
}

/// Most files followed when every include is scanned whatever its condition says.
const MAX_INCLUDE_FILES: usize = 128;

/// Reads each of `seeds` and every file they include, unconditionally (an `includeIf` whose
/// condition is false for this checkout can be true for a child git: `onbranch:` in the worktree
/// `worktree add` creates, `gitdir:` for a submodule), adding their entries to `out`. A file that
/// is missing or not a regular file is skipped (git skips a missing include too). `None` on a
/// failed read or more files than the limit.
fn include_closure(dir: &Path, seeds: Vec<PathBuf>, out: &mut LocalConfig) -> Option<()> {
    let mut queue = seeds;
    let mut seen: Vec<PathBuf> = vec![];
    while let Some(f) = queue.pop() {
        if seen.contains(&f) {
            continue;
        }
        if seen.len() >= MAX_INCLUDE_FILES {
            return None;
        }
        seen.push(f.clone());
        if !std::fs::metadata(&f).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let mut c = plain(dir);
        c.args([
            "config",
            "--list",
            "-z",
            "--no-includes",
            "--show-origin",
            "--file",
        ])
        .arg(&f);
        let bytes = run_config(c)?;
        if !config_keys_utf8(&bytes, false) {
            // A non-UTF-8 key in an included file: fail closed (see `config_keys_utf8`).
            out.unresolvable = true;
            return None;
        }
        let mut part = LocalConfig {
            entries: vec![],
            files: vec![],
            submodule_partial: false,
            include_targets: vec![],
            unresolvable: false,
            main_len: 0,
            bases: out.bases.clone(),
        };
        parse_config(&String::from_utf8_lossy(&bytes), false, dir, &mut part);
        if part.unresolvable {
            out.unresolvable = true;
        }
        queue.extend(part.include_targets);
        for fl in part.files {
            if !out.files.contains(&fl) {
                out.files.push(fl);
            }
        }
        out.entries.extend(part.entries);
    }
    Some(())
}

/// The repository's config, and its submodules', or `None` when it could not be read in time or
/// there are too many submodules to scan.
fn local_config(dir: &Path, layout: &Option<Layout>) -> Option<LocalConfig> {
    let mut out = LocalConfig {
        entries: vec![],
        files: vec![],
        submodule_partial: false,
        include_targets: vec![],
        unresolvable: false,
        main_len: 0,
        bases: vec![],
    };
    let mut c = plain(dir);
    c.args([
        "config",
        "--list",
        "-z",
        "--includes",
        "--show-origin",
        "--show-scope",
    ]);
    out.bases = vec![dir.to_path_buf()];
    if let Some(top) = layout.as_ref().and_then(|l| l.top.clone()) {
        out.bases.push(top);
    }
    let bytes = run_config(c)?;
    if !config_keys_utf8(&bytes, true) {
        // A non-UTF-8 config key cannot be neutralised safely: refuse the read (see
        // `config_keys_utf8`).
        return None;
    }
    parse_config(&String::from_utf8_lossy(&bytes), true, dir, &mut out);
    // Every include, followed here or not.
    include_closure(dir, out.include_targets.clone(), &mut out)?;
    out.main_len = out.entries.len();
    if out.unresolvable {
        return None;
    }
    if let Some(l) = layout {
        let mut cfgs = module_configs(&l.common)?;
        if l.gd != l.common {
            cfgs.extend(module_configs(&l.gd)?);
        }
        if let Some(top) = &l.top {
            let (mut dirs, mut watch) = (vec![], vec![]);
            submodule_gitdirs(top, 0, &mut dirs, &mut watch)?;
            let mut gitdirs: Vec<PathBuf> = dirs;
            gitdirs.extend(
                cfgs.iter()
                    .filter_map(|c| c.parent().map(Path::to_path_buf)),
            );
            gitdirs.sort();
            gitdirs.dedup();
            for g in gitdirs {
                cfgs.push(g.join("config"));
                cfgs.push(g.join("config.worktree"));
                // A submodule git directory with its own `commondir` reads another config.
                let c = git_common_of(dir, &g, &mut watch)?;
                if c != g {
                    cfgs.push(c.join("config"));
                    cfgs.push(c.join("config.worktree"));
                }
            }
            out.files.extend(watch);
        }
        cfgs.extend(worktree_configs(&l.common)?);
        cfgs.sort();
        cfgs.dedup();
        for m in cfgs {
            if !out.files.contains(&m) {
                out.files.push(m.clone());
            }
            // The submodule's own config and everything it includes, unconditionally (its
            // `includeIf gitdir:` is judged in its own context, not the superproject's).
            let before = out.entries.len();
            include_closure(dir, vec![m], &mut out)?;
            if out.entries[before..].iter().any(|(k, _)| is_partial_key(k)) {
                out.submodule_partial = true;
            }
        }
    }
    if out.unresolvable {
        return None;
    }
    Some(out)
}

fn is_partial_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    k.ends_with(".promisor") || k == "extensions.partialclone"
}

/// A repository-local config value, read without running anything (`git config` executes
/// nothing). Unlike reads through [`command`], it is not overridden.
pub fn local_value(dir: &Path, key: &str) -> Option<String> {
    let mut c = plain(dir);
    c.args(["config", "--local", "--get", key]);
    let Run::Ok(out) = run_bounded_out(c) else {
        return None;
    };
    Some(String::from_utf8_lossy(&out).trim().to_string())
}

/// The bare git directory a local URL means, the way git finds it: `<path>/.git`, `<path>`,
/// `<path>/.git/.git`, `<path>.git` in that order (`enter_repo`), the first that git itself
/// accepts as a git directory. A candidate that is a regular file (a `gitdir:` file) or a
/// repository with a work tree cannot be told apart from what git would really do here: `Err`,
/// and the push is refused. Only a plain bare repository is classified.
fn bare_destination(dir: &Path, path: &str) -> Result<PathBuf, ErrorBody> {
    let base = dir.join(path);
    for suffix in ["/.git", "", "/.git/.git", ".git"] {
        let cand = PathBuf::from(format!("{}{suffix}", base.display()));
        let Ok(meta) = std::fs::metadata(&cand) else {
            continue;
        };
        if meta.is_file() {
            return Err(err(
                "denied",
                format!("{} is a file (a gitdir link?)", cand.display()),
            ));
        }
        let mut c = plain(dir);
        c.arg("--git-dir")
            .arg(&cand)
            .args(["rev-parse", "--is-bare-repository"]);
        match run_bounded_out(c) {
            Run::Ok(b) if String::from_utf8_lossy(&b).trim() == "true" => {
                return std::fs::canonicalize(&cand).map_err(|e| err("io", e.to_string()));
            }
            Run::Ok(_) => return plain_checkout(dir, &cand),
            Run::Failed => continue, // not a git directory: git moves on to the next candidate
            Run::TimedOut => {
                return Err(err(
                    "denied",
                    format!("{} could not be inspected", cand.display()),
                ));
            }
        }
    }
    Err(err(
        "denied",
        format!("{path} is not a bare repository git can find"),
    ))
}

/// A non-bare destination (an ordinary clone's `.git`) is accepted only when a push to it cannot
/// check anything out or reach another repository: the usual layout (`<work>/.git`), no
/// `receive.denyCurrentBranch=updateInstead`, no `core.worktree`, no submodules (no
/// `.gitmodules`, no `modules/`). Its hooks and program keys are looked at like a bare one's
/// (`push-to-checkout` is a hook). Anything else is refused: pushing there may update a work tree.
fn plain_checkout(dir: &Path, gitdir: &Path) -> Result<PathBuf, ErrorBody> {
    let refuse = |why: &str| {
        Err(err(
            "denied",
            format!("{} has a work tree and {why}", gitdir.display()),
        ))
    };
    let canon = std::fs::canonicalize(gitdir).map_err(|e| err("io", e.to_string()))?;
    if canon.file_name().is_none_or(|n| n != ".git") {
        return refuse("is not in the usual `<work tree>/.git` layout");
    }
    let value = |key: &str| {
        let mut c = plain(dir);
        c.arg("--git-dir")
            .arg(&canon)
            .args(["config", "--get", key]);
        match run_bounded_out(c) {
            Run::Ok(b) => Ok(Some(
                String::from_utf8_lossy(&b).trim().to_ascii_lowercase(),
            )),
            // Exit 1: the key is not set. A timeout says nothing: refuse.
            Run::Failed => Ok(None),
            Run::TimedOut => Err(()),
        }
    };
    let Ok(deny) = value("receive.denycurrentbranch") else {
        return refuse("git did not answer in time");
    };
    if deny.is_some_and(|v| v == "updateinstead") {
        return refuse("a push may check the branch out (`updateInstead`)");
    }
    let Ok(wt) = value("core.worktree") else {
        return refuse("git did not answer in time");
    };
    if wt.is_some() {
        return refuse("names its work tree elsewhere (`core.worktree`)");
    }
    let work = canon.parent().map(Path::to_path_buf).unwrap_or_default();
    if work.join(".gitmodules").exists() || canon.join("modules").exists() {
        return refuse("has submodules");
    }
    Ok(canon)
}

/// What a push to a local destination would run there: the hooks and config of the bare
/// (or ordinary, see [`plain_checkout`]) repository each URL of the remote names (fetch and push URLs, however many, after `insteadOf`
/// and `pushInsteadOf` rewriting; `pre-receive`, `update`, ... run there, and `git.trust` of the
/// pushing repository says nothing about them). A local destination that is not a plain bare
/// repository git resolves the ordinary way is refused, not modelled. `None` when every URL is
/// remote or runs nothing.
pub fn local_remote_runs_code(dir: &Path, remote: &str) -> Option<Vec<String>> {
    let mut urls: Vec<String> = vec![];
    for flags in [&["--all"][..], &["--push", "--all"][..]] {
        let mut c = plain(dir);
        c.args(["remote", "get-url"]).args(flags).arg(remote);
        if let Run::Ok(b) = run_bounded_out(c) {
            urls.extend(
                String::from_utf8_lossy(&b)
                    .lines()
                    .map(|l| l.trim().to_string()),
            );
        }
    }
    if urls.is_empty() {
        urls.push(remote.to_string()); // not a remote name: a URL given directly
    }
    urls.sort();
    urls.dedup();
    let mut found: Vec<String> = vec![];
    for url in urls.into_iter().filter(|u| !u.is_empty()) {
        let path = match url.strip_prefix("file://") {
            Some(p) => p.to_string(),
            None if url.contains("://") => continue, // a network transport
            // `host:path` / `user@host:path` (a colon before any slash) is ssh.
            None if url.split('/').next().is_some_and(|h| h.contains(':')) => continue,
            None => url.clone(),
        };
        match bare_destination(dir, &path) {
            Ok(repo) => {
                let f = inspect(&repo);
                if f.runs_code() {
                    found.extend(f.hooks);
                    found.extend(f.config);
                }
            }
            Err(why) => found.push(format!("unclassified destination: {}", why.message)),
        }
    }
    found.sort();
    found.dedup();
    (!found.is_empty()).then_some(found)
}

/// Resolves a `core.hooksPath` to a directory the way git does for the common shapes: a leading
/// `~/`, or a bare `~`, is the user's home; anything else is used as given, absolute or relative
/// to the repository. `~user` is not expanded here (that needs a passwd lookup); git would expand
/// it, so hooks under such a path are not covered by the fingerprint — a known residual gap.
fn expand_hooks_path(p: &str, dir: &Path) -> PathBuf {
    let home_rel = p.strip_prefix("~/").or_else(|| (p == "~").then_some(""));
    if let Some(rest) = home_rel
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    let pb = PathBuf::from(p);
    if pb.is_absolute() { pb } else { dir.join(pb) }
}

/// Reads a hook's bytes for the trust fingerprint. Unlike other repository-controlled reads this
/// follows a symlink — git executes whatever the link points at — but only to a regular file,
/// with the same size cap and non-blocking so a device or FIFO target cannot stall the scan.
fn read_hook_bytes(path: &Path, cap: u64) -> Vec<u8> {
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    else {
        return Vec::new();
    };
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = f.take(cap).read_to_end(&mut buf);
    buf
}

/// Looks at a repository without running anything it defines.
pub fn inspect(dir: &Path) -> Findings {
    let mut f = Findings::default();
    let mut h = Sha256::new();
    // A config that could not be read in time is treated as hostile: it counts as code.
    let layout = discover(dir).ok().flatten();
    let scanned = local_config(dir, &layout);
    if scanned.is_none() {
        f.config.push("config.unreadable".to_string());
        h.update("cfg\0config.unreadable\0");
    }
    let (cfg, main_len) = scanned.map_or_else(|| (vec![], 0), |c| (c.entries, c.main_len));
    let mut hooks_path: Option<String> = None;
    for (i, (k, v)) in cfg.iter().enumerate() {
        if risky_key(k) {
            f.config.push(k.to_ascii_lowercase());
            h.update(format!("cfg\0{k}\0{v}\0"));
            // Only the repository's own config says where its hooks are: a submodule's or another
            // worktree's `core.hooksPath` is theirs.
            if k.eq_ignore_ascii_case("core.hookspath") && i < main_len {
                hooks_path = Some(v.clone());
            }
        }
    }
    f.config.sort();
    f.config.dedup();
    // The configured hooks directory, and the default one as well (hashed both: whichever the
    // repository ends up using, editing a hook in either withdraws trust).
    let mut hook_dirs: Vec<PathBuf> = vec![];
    if let Some(p) = &hooks_path {
        hook_dirs.push(expand_hooks_path(p, dir));
    }
    if let Some(l) = &layout {
        let d = l.common.join("hooks");
        if !hook_dirs.contains(&d) {
            hook_dirs.push(d);
        }
    }
    for hd in hook_dirs {
        let Ok(rd) = std::fs::read_dir(&hd) else {
            continue;
        };
        let mut names: Vec<_> = rd.flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            // Samples never run; only an executable file does.
            let exec = {
                use std::os::unix::fs::PermissionsExt;
                // `metadata` of the path follows a link: a symlinked hook runs too.
                std::fs::metadata(e.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            };
            if name.ends_with(".sample") || !exec {
                continue;
            }
            h.update(format!("hook\0{name}\0"));
            // A hook may be a symlink (git follows it to run it). Bind the link target path into
            // the hash so repointing the link withdraws trust, and read the resolved content
            // (following the link) so editing the target file withdraws trust too. `read_regular`
            // refuses to follow a link, which would otherwise hash an empty body for every
            // symlinked hook and leave its edits invisible to the trust check.
            if let Ok(target) = std::fs::read_link(e.path()) {
                use std::os::unix::ffi::OsStrExt;
                h.update(b"hooklink\0");
                h.update(target.as_os_str().as_bytes());
                h.update(b"\0");
            }
            h.update(read_hook_bytes(&e.path(), 8 << 20));
            if !f.hooks.contains(&name) {
                f.hooks.push(name);
            }
        }
    }
    f.fingerprint = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    f
}

/// The installed git's (major, minor); (0, 0) when it cannot be told.
fn git_version() -> (u32, u32) {
    static V: LazyLock<(u32, u32)> = LazyLock::new(|| {
        let mut c = crate::childenv::command(git_bin());
        c.arg("--version");
        let Run::Ok(out) = run_bounded_out(c) else {
            return (0, 0);
        };
        let text = String::from_utf8_lossy(&out);
        let ver = text
            .split_whitespace()
            .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or("");
        let mut n = ver.split('.').map(|x| {
            x.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0)
        });
        (n.next().unwrap_or(0), n.next().unwrap_or(0))
    });
    *V
}

/// Why a read must be refused for this git version, if it must. The overrides travel in
/// `GIT_CONFIG_COUNT/KEY/VALUE` (2.31+, which keeps a key and its value apart: a driver named with
/// `=` cannot be set through `-c`), and the scan needs `--show-scope` (2.26+). On anything older
/// nothing could be neutralized, so nothing is run.
fn read_refusal(v: (u32, u32)) -> Option<&'static str> {
    (v < (2, 31)).then_some("git 2.31 or newer is needed to read a repository safely")
}

/// `GIT_NO_LAZY_FETCH` (2.45+) stops a partial clone from fetching a missing object, which would
/// run the repository's `remote.<name>.uploadpack`.
fn lazy_fetch_switch_supported() -> bool {
    git_version() >= (2, 45)
}

/// A command that only fails, saying why: what a read becomes when it cannot be made safe.
fn refusal(dir: &Path, why: &str) -> Command {
    let mut refuse = crate::childenv::command("sh");
    refuse
        .args(["-c", "echo \"git read refused: $1\" >&2; exit 1", "sh", why])
        .current_dir(dir);
    refuse
}

/// A stamp that never equals another: what is stamped cannot be compared, so the entry holding it
/// is never served from the cache (git is asked again on every read).
fn volatile_stamp() -> [u8; 32] {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let mut s = [0u8; 32];
    s[..8].copy_from_slice(b"VOLATILE");
    s[8..16].copy_from_slice(
        &N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .to_le_bytes(),
    );
    s
}

fn is_volatile(s: &[u8; 32]) -> bool {
    &s[..8] == b"VOLATILE"
}

/// A content hash of a config file (absent files hash to a fixed value): a rewrite of the same
/// size with the modification time put back still changes it. Only regular files are read, and
/// without blocking: a FIFO or device named by an include is never opened for reading here.
fn content_stamp(p: &Path) -> [u8; 32] {
    use std::os::unix::fs::OpenOptionsExt;
    let mut h = Sha256::new();
    // git's answer for a `commondir` is the real path of what it names, which depends on every
    // link along the way (also the admin directory's own): re-pointing a link must change the
    // stamp. Only paths are resolved, no process is started.
    if p.file_name().is_some_and(|n| n == "commondir") {
        use std::os::unix::ffi::OsStrExt;
        let admin = p.parent().unwrap_or(Path::new("."));
        // git's parsing is not repeated here: only the plainest content (one line without CR or
        // NUL, an optional final newline) is followed. Anything else, or a path that does not
        // resolve, is never cached: git is asked again on every read.
        // Read the pointer bounded and never through a FIFO or device (a `commondir` that is a
        // link to `/dev/zero`, or a FIFO, would otherwise hang or exhaust memory here). A genuinely
        // absent file means "no pointer"; anything present but unreadable this way is treated as
        // volatile (git is asked again) rather than cached.
        let named = match crate::private::read_regular(p, 4096) {
            Some(b) => {
                let line = b.strip_suffix(b"\n").unwrap_or(&b);
                if line.is_empty() || line.iter().any(|c| matches!(c, b'\r' | b'\n' | 0)) {
                    return volatile_stamp();
                }
                Some(admin.join(std::ffi::OsStr::from_bytes(line)))
            }
            None if p.symlink_metadata().is_err() => None,
            None => return volatile_stamp(),
        };
        for q in [Some(admin.to_path_buf()), named] {
            match q.map(std::fs::canonicalize) {
                Some(Ok(r)) => h.update(r.as_os_str().as_bytes()),
                Some(Err(_)) => return volatile_stamp(),
                None => h.update(b"unnamed"),
            }
            h.update(b"\0");
        }
    }
    match std::fs::symlink_metadata(p) {
        Err(_) => h.update(b"absent\0"),
        Ok(m) if m.file_type().is_symlink() || m.is_file() => {
            // Follows a link (git does), but never blocks on what it leads to.
            let f = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(p);
            match f {
                Ok(f) if f.metadata().is_ok_and(|m| m.is_file()) => {
                    let mut buf = Vec::new();
                    let _ = f.take(8 << 20).read_to_end(&mut buf);
                    h.update(b"file\0");
                    h.update(&buf);
                }
                _ => h.update(b"special\0"),
            }
        }
        // The admin-directory list of linked worktrees: which ones exist is what matters.
        Ok(m) if m.is_dir() && p.file_name().is_some_and(|n| n == "worktrees") => {
            let mut names: Vec<_> = std::fs::read_dir(p)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            names.sort();
            h.update(b"listing\0");
            for n in names {
                h.update(n.as_encoded_bytes());
                h.update(b"\0");
            }
        }
        Ok(_) => h.update(b"special\0"),
    }
    h.finalize().into()
}

/// Config overrides for a read, and whether the repository is a partial clone.
type Overrides = (Vec<(String, String)>, Partial);

/// What lazy fetching can reach: nothing, this repository, or a submodule too.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Partial {
    No,
    Here,
    Submodule,
}

/// (key, value) overrides for every risky repository-local setting, cached while every config
/// file that contributed (the repository's, the worktree's and everything they include) has the
/// same content.
fn neutralizers(dir: &Path) -> Option<Overrides> {
    type Stamps = Vec<(PathBuf, [u8; 32])>;
    type Cache = Mutex<HashMap<PathBuf, (Stamps, Overrides)>>;
    static CACHE: LazyLock<Cache> = LazyLock::new(Default::default);
    // git's own answer about where the repository is; a timeout refuses the read.
    let layout = discover(dir).ok()?;
    let stamps = |files: &[PathBuf]| -> Stamps {
        files
            .iter()
            .map(|f| (f.clone(), content_stamp(f)))
            .collect()
    };
    let mut base: Vec<PathBuf> = vec![];
    if let Some(l) = &layout {
        base.extend([
            l.common.join("config"),
            l.gd.join("config.worktree"),
            l.gd.join("HEAD"),
            l.gd.join("index"),
        ]);
        // More submodules than the scan allows: refuse (the refusal is remembered for 5 s).
        base.extend(module_configs(&l.common)?);
        // Stamped, not asked: the answer is cached with the scan and only asked again when an
        // admin directory's `commondir`, `HEAD`, `config.worktree` or the listing changes.
        base.push(l.common.join("worktrees"));
        for admin in worktree_admins(&l.common)? {
            base.extend([
                admin.join("commondir"),
                admin.join("HEAD"),
                admin.join("config.worktree"),
            ]);
        }
        if l.gd != l.common {
            base.extend(module_configs(&l.gd)?);
        }
    }
    // A refusal is remembered for a few seconds (the same stamps): a repository the scan cannot
    // take (too many submodules) would otherwise cost the whole scan on every poll.
    type Refusals = Mutex<HashMap<PathBuf, (Stamps, std::time::Instant)>>;
    static REFUSED: LazyLock<Refusals> = LazyLock::new(Default::default);
    if layout.is_some() {
        let known = REFUSED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(dir)
            .cloned();
        if let Some((old, at)) = known {
            let files: Vec<PathBuf> = old.iter().map(|(f, _)| f.clone()).collect();
            if at.elapsed() < Duration::from_secs(5) && old == stamps(&files) {
                return None;
            }
        }
    }
    // The lock is released before any file is read: a slow file must not stall every read.
    let cached = if layout.is_some() {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(dir)
            .cloned()
    } else {
        None
    };
    let cached_files: Vec<PathBuf> = cached
        .as_ref()
        .map(|(old, _)| old.iter().map(|(f, _)| f.clone()).collect())
        .unwrap_or_default();
    if let Some((old, v)) = cached {
        let files: Vec<PathBuf> = old.iter().map(|(f, _)| f.clone()).collect();
        if base.iter().all(|b| files.contains(b)) && old == stamps(&files) {
            return Some(v);
        }
    }
    // Stamped before the scan (the cached entry's files too, when there is one) and compared
    // after it: a file rewritten while git was being asked is not cached as the answer to the old
    // content. One more try when something moved; if it still does not settle, the read is
    // refused rather than answered from a possibly stale scan.
    let known_files: Vec<PathBuf> = cached_files;
    for _attempt in 0..2 {
        let mut watch = base.clone();
        for f in &known_files {
            if !watch.contains(f) {
                watch.push(f.clone());
            }
        }
        let before = stamps(&watch);
        let Some(cfg) = local_config(dir, &layout) else {
            if layout.is_some() {
                let mut r = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
                if r.len() >= 64 {
                    r.clear();
                }
                r.insert(
                    dir.to_path_buf(),
                    (stamps(&base), std::time::Instant::now()),
                );
            }
            return None;
        };
        let mut out: Vec<(String, String)> = vec![];
        let partial = if cfg.submodule_partial {
            Partial::Submodule
        } else if cfg.entries.iter().any(|(k, _)| is_partial_key(k)) {
            Partial::Here
        } else {
            Partial::No
        };
        let mut add = |k: String, v: &str| {
            if !out.iter().any(|(ok, _)| *ok == k) {
                out.push((k, v.to_string()));
            }
        };
        for (k, _) in &cfg.entries {
            if risky_key(k)
                && !k.eq_ignore_ascii_case("core.hookspath")
                && !k.eq_ignore_ascii_case("core.fsmonitor")
            {
                add(k.clone(), neutral_value(k));
                let lower = k.to_ascii_lowercase();
                // An empty value clears the program; `required` filters must not turn that into an
                // error, and a config-defined hook is switched off by name.
                if lower.starts_with("filter.")
                    && let Some(base) = k.rsplit_once('.').map(|x| x.0)
                {
                    add(format!("{base}.required"), "false");
                }
                if lower.starts_with("hook.")
                    && let Some(base) = k.rsplit_once('.').map(|x| x.0)
                    && base.len() > "hook".len()
                {
                    add(format!("{base}.enabled"), "false");
                }
            }
        }
        if layout.is_none() {
            return Some((out, partial));
        }
        let mut files = cfg.files;
        for b in &base {
            if !files.contains(b) {
                files.push(b.clone());
            }
        }
        let after = stamps(&files);
        // Stamps that cannot be compared (see `volatile_stamp`) never settle nor cache.
        // Files of an earlier scan that this one no longer lists (a removed worktree) do not count.
        let settled = before
            .iter()
            .all(|b| is_volatile(&b.1) || !files.contains(&b.0) || after.contains(b));
        if settled {
            let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if c.len() >= 64 {
                c.clear();
            }
            c.insert(dir.to_path_buf(), (after, (out.clone(), partial)));
            return Some((out, partial));
        }
    }
    None
}

/// A git command for `dir` under `profile`. The caller adds the subcommand and arguments.
pub fn command(dir: &Path, profile: Profile) -> Command {
    let mut c = crate::childenv::command(git_bin());
    c.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_ASKPASS")
        .env_remove("GIT_PAGER")
        .env_remove("PAGER")
        .env_remove("GIT_CONFIG_PARAMETERS");
    strip_repo_env(&mut c);
    c.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.pager=cat",
        // No descent into submodules: a push, a reset or a pull that recurses runs git (and its
        // hooks and filters) in them, with their own config.
        "-c",
        "submodule.recurse=false",
        "-c",
        "push.recurseSubmodules=no",
    ]);
    if profile == Profile::Read {
        if let Some(why) = read_refusal(git_version()) {
            return refusal(dir, why);
        }
        // `diff.submodule=diff` makes git run `git diff` inside a submodule, a child that reads the
        // submodule's own config and gets none of our `--no-ext-diff`/`--no-textconv`: a
        // command-line value beats the repository's and reaches children.
        c.args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "diff.submodule=short",
            // `status.submoduleSummary=true` makes `git status` run `git submodule summary`, whose
            // `git log` inside a submodule reads that submodule's config (`log.showSignature`
            // with a `gpg.program`): off, on the command line, whatever the repository says.
            "-c",
            "status.submoduleSummary=false",
            // A forged `gpgsig` header makes `log`/`show` run a verifier from PATH: never here.
            "-c",
            "log.showSignature=false",
        ]);
        // A partial clone fetches missing objects on demand, from `remote.<name>.uploadpack`,
        // and that setting takes its first value (the repository's), so it cannot be overridden:
        // lazy fetching is switched off instead.
        c.env("GIT_NO_LAZY_FETCH", "1");
        let Some((ov, partial)) = neutralizers(dir) else {
            return refusal(
                dir,
                "the repository's config could not be read safely (timeout, error or too many submodules)",
            );
        };
        if partial == Partial::Submodule {
            return refusal(
                dir,
                "a submodule that is a partial clone cannot be read safely",
            );
        }
        if partial == Partial::Here && !lazy_fetch_switch_supported() {
            return refusal(
                dir,
                "a partial clone needs git 2.45 or newer to be read safely",
            );
        }
        c.env("GIT_CONFIG_COUNT", ov.len().to_string());
        for (i, (k, v)) in ov.iter().enumerate() {
            c.env(format!("GIT_CONFIG_KEY_{i}"), k)
                .env(format!("GIT_CONFIG_VALUE_{i}"), v);
        }
    }
    crate::childenv::clean(&mut c);
    c
}

/// Arguments for a read, so that no program runs even if one slipped past the config scan:
/// - `diff`, `show`, `log`: `--no-ext-diff --no-textconv`;
/// - `status`, `diff`: `--ignore-submodules=dirty` (no descent into a submodule's work tree; this
///   intentionally hides uncommitted changes inside submodules from status, the changes panel and
///   `tree_state`, while a changed submodule commit still shows);
/// - `ls-remote`, `fetch`, `pull`: the real upload-pack, and no recursion into submodules.
///
/// A new caller of `blame`, `grep` or `cat-file --textconv` must add its own flags.
pub fn read_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut v = args.to_vec();
    if matches!(v.first(), Some(&("diff" | "show" | "log"))) {
        v.splice(1..1, ["--no-ext-diff", "--no-textconv"]);
    }
    if matches!(v.first(), Some(&("show" | "log"))) {
        v.insert(1, "--no-show-signature");
    }
    if v.first() == Some(&"blame") {
        v.insert(1, "--no-textconv");
    }
    // `status` and `diff` run git inside submodules (their own config); `dirty` stops the descent
    // (a command-line option beats a local `submodule.<name>.ignore`, `-c` does not).
    if matches!(v.first(), Some(&("status" | "diff"))) {
        v.insert(1, "--ignore-submodules=dirty");
    }
    // `remote.<name>.uploadpack` takes the first value given, so a later empty override cannot
    // replace the repository's: name the real program on the command line instead.
    if matches!(v.first(), Some(&("ls-remote" | "fetch" | "pull"))) {
        v.insert(1, "--upload-pack=git-upload-pack");
    }
    // fetch and pull would otherwise fetch into submodules on demand, with their own remote
    // settings (an `uploadpack` there takes its first value too).
    if matches!(v.first(), Some(&("fetch" | "pull"))) {
        v.insert(1, "--no-recurse-submodules");
    }
    v
}

/// The argv prefix (`[env ...] git ... -C dir`) for callers that run commands through an argv
/// list. Config overrides travel in the environment, so they are written as `env NAME=value`.
pub fn argv(dir: &str, profile: Profile) -> Vec<String> {
    let c = command(Path::new(dir), profile);
    let mut v = vec![];
    // Everything the command sets or removes in its environment travels with the argv (the
    // process that runs it inherits the daemon's, which may hold `GIT_DIR` and friends).
    // (`env` takes its options, `-u NAME`, before the assignments.)
    let (mut unset, mut set): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for (k, val) in c.get_envs() {
        let k = k.to_string_lossy();
        match val {
            Some(val) => set.push(format!("{k}={}", val.to_string_lossy())),
            None => unset.extend(["-u".to_string(), k.into_owned()]),
        }
    }
    let mut envs = unset;
    envs.extend(set);
    if !envs.is_empty() {
        v.push("env".to_string());
        v.extend(envs);
    }
    // A refused command (git too old) keeps its own program.
    v.push(c.get_program().to_string_lossy().into_owned());
    v.extend(c.get_args().map(|a| a.to_string_lossy().into_owned()));
    if c.get_program() == git_bin().as_os_str() {
        v.push("-C".into());
        v.push(dir.into());
    }
    v
}

pub fn git(dir: &str, args: &[&str]) -> Result<String, ErrorBody> {
    if !Path::new(dir).is_dir() {
        return Err(err("not_found", format!("{dir} is not a directory")));
    }
    let mut owned = crate::gitsafe::argv(dir, crate::gitsafe::Profile::Read);
    owned.extend(read_args(args).iter().map(|a| a.to_string()));
    let argv: Vec<&str> = owned.iter().map(String::as_str).collect();
    let r = run_bounded(&argv, None, Duration::from_secs(20), 4 << 20)
        .ok_or_else(|| err("unsupported", "git is not available"))?;
    if r.code == Some(0) {
        Ok(r.out)
    } else {
        Err(err("git_failed", clip(r.out.trim(), 400)))
    }
}

/// (HEAD, fingerprint of HEAD plus uncommitted changes): evidence is valid for exactly this.
pub fn tree_state(dir: &str) -> Result<(String, String), ErrorBody> {
    use sha2::{Digest, Sha256};
    let head = git(dir, &["rev-parse", "HEAD"])?.trim().to_string();
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    h.update(git(dir, &["status", "--porcelain", "--untracked-files=all"])?.as_bytes());
    h.update(git(dir, &["diff", "HEAD"])?.as_bytes());
    // Untracked files are not in the diff: their content is part of the fingerprint.
    let listed = git(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    crate::untracked::hash_untracked(&mut h, Path::new(dir), &listed)?;
    Ok((
        head,
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

#[cfg(test)]
#[path = "gitsafe_tests.rs"]
mod tests;
