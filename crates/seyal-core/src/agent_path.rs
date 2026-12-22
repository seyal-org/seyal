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
    // A login shell that is not interactive first (fast, quiet); the interactive form only when
    // that one reported nothing, since some setups read their PATH from interactive files only.
    for flags in [&["-l", "-c"][..], &["-l", "-i", "-c"][..]] {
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

/// What the last lookup found: when, what, and whether one is running now.
struct ShellCache {
    at: Option<Instant>,
    dirs: Vec<PathBuf>,
    refreshing: bool,
}
static SHELL_CACHE: Mutex<ShellCache> = Mutex::new(ShellCache {
    at: None,
    dirs: Vec::new(),
    refreshing: false,
});
/// A failed lookup is not asked again for this long, so a shell that cannot answer does not
/// cost every start up to two timeouts.
const NEGATIVE_TTL: Duration = Duration::from_secs(30);

/// The login shell's `PATH`, cached. An empty list means the shell gave none; that answer is
/// remembered briefly too. The cache lock is never held while the shell runs: one caller asks,
/// the others meanwhile use the last answer (possibly none) instead of waiting behind it.
fn login_shell_dirs() -> Vec<PathBuf> {
    {
        let Ok(mut g) = SHELL_CACHE.lock() else {
            return vec![];
        };
        let ttl = if g.dirs.is_empty() {
            NEGATIVE_TTL
        } else {
            CACHE_TTL
        };
        if g.at.is_some_and(|at| at.elapsed() < ttl) || g.refreshing {
            return g.dirs.clone();
        }
        g.refreshing = true;
    }
    let dirs = ask_login_shell();
    if let Ok(mut g) = SHELL_CACHE.lock() {
        g.at = Some(Instant::now());
        g.refreshing = false;
        // A failed lookup keeps the older good answer while it lasts.
        if !dirs.is_empty() {
            g.dirs = dirs;
        }
        return g.dirs.clone();
    }
    dirs
}

/// The `PATH` an agent process is started with: the `agents.command_path` directories, then the
/// login shell's, then this process's, without repeats. A launcher script that names its
/// interpreter through `env` finds it wherever the program itself was found.
pub(crate) fn child_path(setting: &str) -> Option<String> {
    let mut dirs = dirs_of_setting(setting);
    dirs.extend(login_shell_dirs());
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs.truncate(MAX_DIRS);
    std::env::join_paths(dirs).ok()?.into_string().ok()
}

/// The directories to search, first to last, without repeats.
pub(crate) fn search_dirs(setting: &str, with_login_shell: bool) -> Vec<PathBuf> {
    let mut dirs = dirs_of_setting(setting);
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    if with_login_shell {
        dirs.extend(login_shell_dirs());
    }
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
}
