//! Where an agent's program is looked for: the user's own command path, not the app's.
//!
//! A desktop app is often started with a short `PATH` that lacks the directories the user's shell
//! adds (a package manager's bin directory, a language toolchain). The program of an agent is
//! searched in this order, and the first executable wins:
//!
//! 1. the directories of the `agents.command_path` setting (the user's override),
//! 2. this process's `PATH`,
//! 3. the `PATH` the user's login shell reports (asked once, cached for a few minutes).
//!
//! The started agent gets the same directories as its `PATH` (setting, login shell, this process),
//! so a launcher that needs an interpreter through `env` finds it too.
//!
//! Nothing here names a tool or a directory. A refusal lists every directory searched.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const BEGIN: &str = "__SEYAL_PATH_BEGIN__";
const END: &str = "__SEYAL_PATH_END__";
/// How long the login shell may take to report its `PATH`.
const SHELL_TIMEOUT: Duration = Duration::from_secs(4);
/// How long a reported `PATH` is trusted before the shell is asked again.
const CACHE_TTL: Duration = Duration::from_secs(300);
/// The most directories one search covers and one refusal lists.
const MAX_DIRS: usize = 64;
const LISTED: usize = 24;

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The directories of a setting value: a JSON array of strings, or names separated by commas or
/// the platform's path separator.
pub(crate) fn dirs_of_setting(value: &str) -> Vec<PathBuf> {
    let value = value.trim();
    if value.is_empty() {
        return vec![];
    }
    let items: Vec<String> = serde_json::from_str(value).unwrap_or_else(|_| {
        value
            .split([',', ':'])
            .map(|s| s.trim().to_string())
            .collect()
    });
    items
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect()
}

/// The `PATH` a shell printed between the markers, if it printed one. Anything else the shell
/// wrote (a greeting, rc-file output) is ignored.
pub(crate) fn parse_shell_path(out: &str) -> Option<Vec<PathBuf>> {
    let body = out.rsplit_once(BEGIN)?.1.split_once(END)?.0;
    let dirs: Vec<PathBuf> = std::env::split_paths(body.trim())
        .filter(|p| p.is_absolute())
        .collect();
    (!dirs.is_empty()).then_some(dirs)
}

fn ask_login_shell() -> Vec<PathBuf> {
    let shell = crate::pty::login_shell();
    let script = format!("printf '%s%s%s' '{BEGIN}' \"$PATH\" '{END}'");
    // Use the PATH of a login shell as seen in a terminal. A noninteractive login shell can
    // answer without the directories added by interactive startup files.
    for flags in [&["-l", "-i", "-c"][..], &["-l", "-c"][..]] {
        let mut argv: Vec<&str> = vec![&shell];
        argv.extend(flags);
        argv.push(&script);
        if let Some(dirs) = crate::childenv::run_bounded(&argv, None, SHELL_TIMEOUT, 64 * 1024)
            .and_then(|r| parse_shell_path(&r.out))
        {
            return dirs;
        }
    }
    vec![]
}

/// What the lookups of the login shell's `PATH` found, shared by everything that starts an agent.
struct ShellPathCache {
    state: Mutex<ShellCache>,
    done: std::sync::Condvar,
}

/// What the last lookup found: when, what, and whether one is running now.
struct ShellCache {
    at: Option<Instant>,
    dirs: Vec<PathBuf>,
    refreshing: bool,
}

static SHELL_CACHE: ShellPathCache = ShellPathCache::new();
/// A failed lookup is not asked again for this long, so a shell that cannot answer does not
/// cost every start up to two timeouts.
const NEGATIVE_TTL: Duration = Duration::from_secs(30);
/// The longest a caller waits for a lookup that another caller is running and that has never
/// answered (two shell attempts and a little more).
const WAIT_FOR_FIRST: Duration = Duration::from_secs(10);

impl ShellPathCache {
    const fn new() -> ShellPathCache {
        ShellPathCache {
            state: Mutex::new(ShellCache {
                at: None,
                dirs: Vec::new(),
                refreshing: false,
            }),
            done: std::sync::Condvar::new(),
        }
    }

    fn cached(&self) -> Vec<PathBuf> {
        self.state
            .lock()
            .map_or_else(|_| vec![], |g| g.dirs.clone())
    }

    /// The cached answer, asking with `ask` when there is none or it is stale. The cache lock is
    /// never held while `ask` runs. Callers that arrive while the very first lookup runs wait for
    /// it (there is nothing to serve yet); once an answer exists, others get it while a refresh
    /// runs. A lookup that panics still clears the running mark, so the next caller asks again.
    fn get(&self, ask: impl FnOnce() -> Vec<PathBuf>) -> Vec<PathBuf> {
        let Ok(mut g) = self.state.lock() else {
            return vec![];
        };
        let deadline = Instant::now() + WAIT_FOR_FIRST;
        loop {
            let ttl = if g.dirs.is_empty() {
                NEGATIVE_TTL
            } else {
                CACHE_TTL
            };
            if g.at.is_some_and(|at| at.elapsed() < ttl) {
                return g.dirs.clone();
            }
            if !g.refreshing {
                break;
            }
            if g.at.is_some() {
                // Stale, and someone is refreshing it: the stale answer is better than waiting.
                return g.dirs.clone();
            }
            // The first lookup is running: wait for it.
            // One deadline across wakeups: a spurious one does not restart the wait.
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return g.dirs.clone();
            }
            let Ok((guard, _)) = self.done.wait_timeout(g, left) else {
                return vec![];
            };
            g = guard;
        }
        g.refreshing = true;
        drop(g);
        struct Done<'a>(&'a ShellPathCache);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                if let Ok(mut g) = self.0.state.lock() {
                    g.refreshing = false;
                }
                self.0.done.notify_all();
            }
        }
        let _done = Done(self);
        let dirs = ask();
        let mut g = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return dirs,
        };
        g.at = Some(Instant::now());
        // A failed lookup keeps the older good answer while it lasts.
        if !dirs.is_empty() {
            g.dirs = dirs;
        }
        g.dirs.clone()
    }
}

/// The login shell's `PATH`, cached (see [`ShellPathCache::get`]).
fn login_shell_dirs() -> Vec<PathBuf> {
    SHELL_CACHE.get(ask_login_shell)
}

/// The `PATH` an agent process is started with: the `agents.command_path` directories, then the
/// login shell's, then this process's, without repeats. A launcher script that names its
/// interpreter through `env` finds it wherever the program itself was found.
pub(crate) fn child_path(setting: &str) -> Option<String> {
    child_path_for(setting, false)
}

/// Profile launchers receive only absolute PATH entries so a checkout-local `.` or relative
/// directory cannot shadow the manifest-resolved executable's helper programs. Explicit argv
/// keeps the caller's existing environment lookup behavior.
pub(crate) fn child_path_for(setting: &str, profile_launch: bool) -> Option<String> {
    let mut dirs = dirs_of_setting(setting);
    dirs.extend(login_shell_dirs());
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(inherited_path_dirs(&p, profile_launch));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs.truncate(MAX_DIRS);
    std::env::join_paths(dirs).ok()?.into_string().ok()
}

fn inherited_path_dirs(path: &std::ffi::OsStr, absolute_only: bool) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| !absolute_only || dir.is_absolute())
        .collect()
}

/// The directories to search, first to last, without repeats.
pub(crate) fn search_dirs(setting: &str, with_login_shell: bool) -> Vec<PathBuf> {
    search_dirs_for(setting, with_login_shell, false)
}

pub(crate) fn search_dirs_for(
    setting: &str,
    with_login_shell: bool,
    absolute_only: bool,
) -> Vec<PathBuf> {
    let login = if with_login_shell {
        login_shell_dirs()
    } else {
        vec![]
    };
    search_with(setting, login, absolute_only)
}

fn search_with(setting: &str, login: Vec<PathBuf>, absolute_only: bool) -> Vec<PathBuf> {
    let mut dirs = dirs_of_setting(setting);
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(inherited_path_dirs(&p, absolute_only));
    }
    dirs.extend(login);
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs.truncate(MAX_DIRS);
    dirs
}

/// Where `cmd` is: itself when it is a path to an executable file, else the first executable of
/// that name in `dirs`.
pub(crate) fn find_in(cmd: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if cmd.contains('/') {
        return is_executable(Path::new(cmd)).then(|| PathBuf::from(cmd));
    }
    dirs.iter().map(|d| d.join(cmd)).find(|p| is_executable(p))
}

/// Find an agent program with the same precedence as agent.start.
pub(crate) fn find(cmd: &str, setting: &str) -> Option<PathBuf> {
    if cmd.contains('/') {
        return find_in(cmd, &[]);
    }
    find_in(cmd, &search_dirs(setting, false)).or_else(|| find_in(cmd, &search_dirs(setting, true)))
}

/// Inventory may use the shell-path cache, but a read-only call never runs shell startup code.
pub(crate) fn find_for_inventory(cmd: &str, setting: &str) -> Option<PathBuf> {
    if crate::access::current().has("control") {
        return find(cmd, setting);
    }
    find_in(cmd, &search_with(setting, SHELL_CACHE.cached(), false))
}

/// Inventory-only resolution that never starts a login shell, even for an owner. Uses the
/// configured path, process PATH, and an already cached login-shell path when available.
pub(crate) fn find_cached_for_inventory(cmd: &str, setting: &str) -> Option<PathBuf> {
    if cmd.contains('/') {
        return find_in(cmd, &[]);
    }
    find_in(cmd, &search_with(setting, SHELL_CACHE.cached(), false))
}

/// Agent CLIs may print help or version information on either stream.
pub(crate) fn probe(
    executable: &Path,
    args: &[&str],
    setting: &str,
    timeout: Duration,
    cap: usize,
) -> Option<String> {
    let path = child_path(setting);
    let mut cmd = command(executable, path.as_deref());
    cmd.args(args);
    let run = crate::childenv::run_output(cmd, timeout, cap).ok()?;
    if !run.complete || run.timed_out {
        return None;
    }
    Some(run.stdout_text() + &run.stderr_text())
}

/// Prepare an agent CLI probe or configuration command with the same PATH as an agent launch.
pub(crate) fn command(program: &Path, path: Option<&str>) -> std::process::Command {
    let mut cmd = crate::childenv::command(program);
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    crate::childenv::clean(&mut cmd);
    cmd
}

/// The refusal for a program that was not found: it names every directory searched.
pub(crate) fn not_found_message(cmd: &str, dirs: &[PathBuf]) -> String {
    let shown: Vec<String> = dirs
        .iter()
        .take(LISTED)
        .map(|d| d.display().to_string())
        .collect();
    let more = dirs.len().saturating_sub(LISTED);
    let searched = if cmd.contains('/') {
        "a path is used as given".to_string()
    } else if shown.is_empty() {
        "no directories to search".to_string()
    } else {
        format!(
            "searched {}{}",
            shown.join(":"),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        )
    };
    format!(
        "{cmd} is not an executable file or on PATH ({searched}); nothing was started. Install it, or add its directory to the agents.command_path setting"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_lists_take_json_commas_and_colons_and_keep_absolute_directories() {
        let want = vec![PathBuf::from("/a/bin"), PathBuf::from("/b")];
        assert_eq!(dirs_of_setting(r#"["/a/bin","/b","rel"]"#), want);
        assert_eq!(dirs_of_setting("/a/bin, /b ,rel"), want);
        assert_eq!(dirs_of_setting("/a/bin:/b"), want);
        assert!(dirs_of_setting("  ").is_empty());
    }

    #[test]
    fn a_shell_path_is_read_between_the_markers_and_noise_is_ignored() {
        let out = format!("welcome\nmotd {BEGIN}/x/bin:/y/bin{END}\ntrailing");
        assert_eq!(
            parse_shell_path(&out),
            Some(vec![PathBuf::from("/x/bin"), PathBuf::from("/y/bin")])
        );
        assert_eq!(parse_shell_path("no markers"), None);
        assert_eq!(parse_shell_path(&format!("{BEGIN}{END}")), None);
    }

    #[test]
    fn profile_launch_path_discards_empty_and_relative_inherited_entries() {
        let inherited = std::env::join_paths([
            PathBuf::new(),
            PathBuf::from("relative-bin"),
            PathBuf::from("/safe/bin"),
        ])
        .unwrap();
        let profile = inherited_path_dirs(&inherited, true);
        assert_eq!(profile, vec![PathBuf::from("/safe/bin")]);
        let explicit = inherited_path_dirs(&inherited, false);
        assert_eq!(explicit.len(), 3);
        assert_eq!(explicit[1], PathBuf::from("relative-bin"));
    }

    #[test]
    fn the_first_directory_with_an_executable_wins_and_a_refusal_lists_them_all() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("sagp-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        for d in [&a, &b] {
            let f = d.join("tool-x");
            std::fs::write(&f, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let plain = b.join("plain");
        std::fs::write(&plain, "x").unwrap();
        let dirs = vec![a.clone(), b.clone()];
        assert_eq!(find_in("tool-x", &dirs), Some(a.join("tool-x")));
        assert_eq!(find_in("plain", &dirs), None, "not executable");
        assert_eq!(
            find_in(a.join("tool-x").to_str().unwrap(), &[]),
            Some(a.join("tool-x"))
        );
        let msg = not_found_message("nope", &dirs);
        assert!(msg.contains("not an executable file or on PATH"), "{msg}");
        assert!(
            msg.contains(a.to_str().unwrap()) && msg.contains(b.to_str().unwrap()),
            "{msg}"
        );
        let _ = crate::test_support::remove_own(&root);
    }

    #[test]
    fn concurrent_callers_during_the_first_lookup_wait_for_it_and_a_panic_does_not_wedge_it() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let cache = Arc::new(ShellPathCache::new());
        let asked = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let (c, n) = (cache.clone(), asked.clone());
                std::thread::spawn(move || {
                    c.get(|| {
                        n.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(300));
                        vec![PathBuf::from("/opt/login/bin")]
                    })
                })
            })
            .collect();
        for h in handles {
            assert_eq!(
                h.join().unwrap(),
                vec![PathBuf::from("/opt/login/bin")],
                "nobody got an empty list"
            );
        }
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "one shell served all of them"
        );
        // A lookup that panics clears the running mark; the next caller asks again.
        let c2 = Arc::new(ShellPathCache::new());
        let c3 = c2.clone();
        assert!(
            std::thread::spawn(move || c3.get(|| panic!("shell exploded")))
                .join()
                .is_err()
        );
        assert_eq!(
            c2.get(|| vec![PathBuf::from("/x/bin")]),
            vec![PathBuf::from("/x/bin")]
        );
    }
}
