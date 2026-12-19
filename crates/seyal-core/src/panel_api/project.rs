//! The project a directory belongs to: the nearest ancestor that holds one of the project
//! markers (`ui.project_markers`; the default names the common version-control directories).
//!
//! Clients use it to name a tab after the project instead of after whatever folder a shell is in.
//! The walk is bounded, never crosses the home directory or the filesystem root, does not
//! resolve symlinks (the path the shell reports is the path that is walked), and a short-lived
//! cache keeps a busy panel refresh from repeating the same stats.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// The markers when the setting is empty (`docs/config.md`).
pub(crate) const DEFAULT_MARKERS: &str = ".git,.hg,.jj,.svn";
/// Ancestors looked at, nearest first.
const MAX_DEPTH: usize = 32;
/// How many markers and how long a marker name may be.
const MAX_MARKERS: usize = 16;
const MAX_MARKER_LEN: usize = 64;
/// A verdict is trusted this long: a new repository shows up within a few seconds.
const TTL: Duration = Duration::from_secs(5);
const CACHE_LIMIT: usize = 256;

/// The marker names a setting value lists: comma separated, each one a single path component.
/// Anything with a separator or a `..` is dropped (a marker is a name, never a path).
pub(crate) fn parse_markers(setting: &str) -> Vec<String> {
    let text = if setting.trim().is_empty() {
        DEFAULT_MARKERS
    } else {
        setting
    };
    text.split(',')
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && name.len() <= MAX_MARKER_LEN
                && *name != "."
                && *name != ".."
                && !name.contains(['/', '\\', '\0'])
        })
        .take(MAX_MARKERS)
        .map(str::to_owned)
        .collect()
}

/// The nearest ancestor of `dir` (itself included) holding a marker, never `home` or anything
/// above it. The check is `symlink_metadata`: a marker that is a link still counts, and nothing
/// is followed.
pub(crate) fn project_root(dir: &Path, markers: &[String], homes: &[PathBuf]) -> Option<PathBuf> {
    if markers.is_empty() {
        return None;
    }
    for ancestor in dir.ancestors().take(MAX_DEPTH) {
        if ancestor.parent().is_none() || homes.iter().any(|home| ancestor == home.as_path()) {
            return None;
        }
        if markers
            .iter()
            .any(|name| std::fs::symlink_metadata(ancestor.join(name)).is_ok())
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

type Key = (PathBuf, Vec<String>);
type Verdicts = HashMap<Key, (Instant, Option<PathBuf>)>;
static CACHE: LazyLock<Mutex<Verdicts>> = LazyLock::new(Default::default);

/// [`project_root`] with the short-lived cache.
pub(crate) fn cached_project_root(dir: &Path, setting: &str) -> Option<PathBuf> {
    let markers = parse_markers(setting);
    let key = (dir.to_path_buf(), markers);
    let now = Instant::now();
    if let Ok(cache) = CACHE.lock()
        && let Some((at, found)) = cache.get(&key)
        && now.saturating_duration_since(*at) < TTL
    {
        return found.clone();
    }
    let homes = homes();
    let found = project_root(dir, &key.1, &homes);
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() >= CACHE_LIMIT {
            cache.retain(|_, (at, _)| now.saturating_duration_since(*at) < TTL);
            if cache.len() >= CACHE_LIMIT {
                cache.clear();
            }
        }
        cache.insert(key, (now, found.clone()));
    }
    found
}

/// The home directories a project cannot be: the one the environment names and the account's.
fn homes() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        out.push(PathBuf::from(home));
    }
    #[allow(deprecated)]
    if let Some(home) = std::env::home_dir()
        && !out.contains(&home)
    {
        out.push(home);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("seyal-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn markers_are_names_with_a_default_and_a_bound() {
        assert_eq!(parse_markers(""), [".git", ".hg", ".jj", ".svn"]);
        assert_eq!(parse_markers(" Cargo.toml , .git "), ["Cargo.toml", ".git"]);
        assert_eq!(parse_markers("../x,a/b,c\\d,.,..,ok"), ["ok"]);
        assert_eq!(parse_markers(&"m,".repeat(40)).len(), MAX_MARKERS);
    }

    #[test]
    fn the_nearest_marker_wins_and_a_subfolder_finds_its_project() {
        let base = scratch("nearest");
        let outer = base.join("system-setup");
        let inner = outer.join("vendor/lib");
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        std::fs::create_dir_all(inner.join("src")).unwrap();
        let markers = parse_markers("");
        let deep = outer.join("docs");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(project_root(&deep, &markers, &[]), Some(outer.clone()));
        assert_eq!(project_root(&outer, &markers, &[]), Some(outer.clone()));
        // A nested project is its own.
        std::fs::write(inner.join(".jj"), "").unwrap();
        assert_eq!(project_root(&inner.join("src"), &markers, &[]), Some(inner));
        assert_eq!(project_root(&base, &markers, &[]), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_marker_in_the_home_directory_is_not_a_project() {
        let home = scratch("home");
        std::fs::create_dir_all(home.join(".git")).unwrap();
        let cwd = home.join("Downloads");
        std::fs::create_dir_all(&cwd).unwrap();
        let markers = parse_markers("");
        assert_eq!(project_root(&cwd, &markers, std::slice::from_ref(&home)), None);
        assert_eq!(project_root(&cwd, &markers, &[]), Some(home.clone()));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_custom_marker_replaces_the_default_and_a_link_is_not_followed() {
        let base = scratch("custom");
        let project = base.join("app");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        std::fs::write(project.join("Cargo.toml"), "").unwrap();
        assert_eq!(
            project_root(&project.join("sub"), &parse_markers("Cargo.toml"), &[]),
            Some(project.clone())
        );
        assert_eq!(project_root(&project.join("sub"), &parse_markers(".git"), &[]), None);
        // The walk goes up the path it was given: a symlinked folder is not resolved.
        let link = base.join("link");
        std::os::unix::fs::symlink(&project, &link).unwrap();
        assert_eq!(
            project_root(&link.join("sub"), &parse_markers("Cargo.toml"), &[]),
            Some(link)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_walk_is_bounded() {
        let mut deep = PathBuf::from("/nonexistent-seyal-root");
        for i in 0..(MAX_DEPTH + 8) {
            deep.push(format!("d{i}"));
        }
        assert_eq!(project_root(&deep, &parse_markers(""), &[]), None);
    }
}
