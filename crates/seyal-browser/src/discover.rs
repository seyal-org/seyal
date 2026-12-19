//! Which browser executable to run. Order: the `browser.executable` setting, the `SEYAL_BROWSER`
//! environment variable, then the documented default candidates below (data, not special cases):
//! program names searched on PATH, then standard install locations. Any Chromium-family browser
//! that accepts the debugging pipe works; the person can point at any other with the setting.

use std::path::{Path, PathBuf};

/// Program names looked up on PATH, in order.
pub const DEFAULT_NAMES: &[&str] = &[
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "chrome",
    "microsoft-edge",
    "microsoft-edge-stable",
    "brave-browser",
    "brave",
];

/// Absolute install locations tried after PATH (a leading `~/` is the home directory).
pub const DEFAULT_PATHS: &[&str] = &[
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    "~/Applications/Chromium.app/Contents/MacOS/Chromium",
    "~/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/snap/bin/chromium",
    "/usr/lib/chromium/chromium",
];

/// The executable to run, or the list of places tried (for the error).
pub fn find(setting: &str) -> Result<PathBuf, Vec<String>> {
    let env = std::env::var("SEYAL_BROWSER").unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve(setting, &env, &path, home.as_deref(), is_executable)
}

/// Pure resolution over explicit inputs (tested without touching the real system).
pub fn resolve(
    setting: &str,
    env: &str,
    path: &std::ffi::OsStr,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Result<PathBuf, Vec<String>> {
    let mut tried = vec![];
    for (what, explicit) in [
        ("setting browser.executable", setting),
        ("SEYAL_BROWSER", env),
    ] {
        let explicit = explicit.trim();
        if explicit.is_empty() {
            continue;
        }
        // An explicit choice is final: a typo must not silently fall back to another browser.
        return match lookup(explicit, path, &exists) {
            Some(p) => Ok(p),
            None => Err(vec![format!("{what} = {explicit} (not an executable)")]),
        };
    }
    for name in DEFAULT_NAMES {
        if let Some(p) = lookup(name, path, &exists) {
            return Ok(p);
        }
        tried.push(format!("{name} on PATH"));
    }
    for raw in DEFAULT_PATHS {
        let p = match (raw.strip_prefix("~/"), home) {
            (Some(rest), Some(h)) => h.join(rest),
            (Some(_), None) => continue,
            (None, _) => PathBuf::from(raw),
        };
        if exists(&p) {
            return Ok(p);
        }
        tried.push(p.display().to_string());
    }
    Err(tried)
}

/// Every browser the default candidates find on this machine, in candidate order, without
/// repeats. For a list the person chooses from; `find` still picks the first.
pub fn installed(
    path: &std::ffi::OsStr,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let named = DEFAULT_NAMES
        .iter()
        .filter_map(|n| lookup(n, path, &exists));
    let placed = DEFAULT_PATHS
        .iter()
        .filter_map(|raw| match (raw.strip_prefix("~/"), home) {
            (Some(rest), Some(h)) => Some(h.join(rest)),
            (Some(_), None) => None,
            (None, _) => Some(PathBuf::from(raw)),
        });
    for p in named.chain(placed.filter(|p| exists(p))) {
        if !found.contains(&p) {
            found.push(p);
        }
    }
    found
}

/// [`installed`] over the real PATH, home directory and file system.
pub fn installed_here() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    installed(&path, home.as_deref(), is_executable)
}

fn lookup(name: &str, path: &std::ffi::OsStr, exists: &impl Fn(&Path) -> bool) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return exists(&p).then_some(p);
    }
    std::env::split_paths(path)
        .map(|d| d.join(name))
        .find(|p| exists(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_choice_wins_and_never_falls_back() {
        let has = |p: &Path| p == Path::new("/bin/chromium") || p == Path::new("/opt/b");
        let path = std::ffi::OsStr::new("/bin");
        assert_eq!(
            resolve("/opt/b", "", path, None, has).unwrap(),
            PathBuf::from("/opt/b")
        );
        assert!(resolve("/opt/typo", "", path, None, has).is_err());
        assert_eq!(
            resolve("", "", path, None, has).unwrap(),
            PathBuf::from("/bin/chromium")
        );
    }

    #[test]
    fn lists_every_browser_that_exists_once() {
        let has = |p: &Path| {
            matches!(
                p.to_str(),
                Some(
                    "/bin/chromium"
                        | "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"
                )
            )
        };
        let found = installed(std::ffi::OsStr::new("/bin"), None, has);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], PathBuf::from("/bin/chromium"));
        assert!(installed(std::ffi::OsStr::new("/bin"), None, |_| false).is_empty());
    }

    #[test]
    fn reports_everything_tried() {
        let tried = resolve("", "", std::ffi::OsStr::new("/bin"), None, |_| false).unwrap_err();
        assert!(tried.iter().any(|t| t.contains("chromium on PATH")));
        assert!(tried.len() >= DEFAULT_NAMES.len());
    }
}
