//! What a shell at its prompt shows on its tile: the project it is in. The marker files are data
//! (the manifest's `@marker` lines); this module looks for them in the shell's folder and the
//! folders above it, off the draw path, and remembers the answer per folder.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

/// Folders searched upward from the shell's: its own and the ones above.
const MAX_DIRS: usize = 8;
/// Directory entries read from one folder; a larger folder is read up to here.
const MAX_ENTRIES: usize = 4096;
/// How long an answer is used before the folder is looked at again.
const TTL: Duration = Duration::from_secs(20);
/// Answers kept; the cache starts over past this.
const MAX_CACHED: usize = 256;

/// Whether the file name `name` is the one a marker line names (`*.ext` matches an ending).
fn matches(marker: &str, name: &str) -> bool {
    match marker.strip_prefix('*') {
        Some(suffix) => name.len() > suffix.len() && name.ends_with(suffix),
        None => marker == name,
    }
}

/// The glyph of the nearest folder, from `cwd` up to `project` (the project's top folder, as
/// Core finds it from `ui.project_markers`; searched itself) or `home` (never looked at itself),
/// that holds a marker file. Within a folder the earlier marker wins. At most `MAX_DIRS` folders
/// and `MAX_ENTRIES` entries each are read.
pub(crate) fn find(
    cwd: &Path,
    home: Option<&Path>,
    project: Option<&Path>,
    markers: &[(String, String)],
) -> Option<String> {
    if markers.is_empty() {
        return None;
    }
    let mut dir = cwd;
    for _ in 0..MAX_DIRS {
        if home == Some(dir) {
            return None;
        }
        let mut best: Option<usize> = None;
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.take(MAX_ENTRIES).flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if let Some(index) = markers.iter().position(|(marker, _)| matches(marker, name)) {
                    best = Some(best.map_or(index, |b| b.min(index)));
                }
            }
        }
        if let Some(index) = best {
            return Some(markers[index].1.clone());
        }
        if project == Some(dir) {
            return None;
        }
        dir = dir.parent()?;
    }
    None
}

/// The cache slot for a folder searched up to `project`: the same folder under another project
/// bound is a different question.
pub(crate) fn key(cwd: &str, project: Option<&str>) -> String {
    match project {
        Some(project) => format!("{cwd}\u{0}{project}"),
        None => cwd.to_owned(),
    }
}

/// Answers by folder. Looked at when panes refresh, never while drawing.
#[derive(Default)]
pub(crate) struct Cache {
    done: HashMap<String, (Instant, Option<String>)>,
    pending: HashSet<String>,
}

impl Cache {
    /// The answer for `cwd` (the last one, however old), and whether it should be looked up now.
    pub(crate) fn get(&mut self, cwd: &str) -> (Option<&Option<String>>, bool) {
        let stale = self.done.get(cwd).is_none_or(|(at, _)| at.elapsed() > TTL);
        let lookup = stale && self.pending.insert(cwd.to_owned());
        (self.done.get(cwd).map(|(_, glyph)| glyph), lookup)
    }

    pub(crate) fn store(&mut self, cwd: String, glyph: Option<String>) {
        self.pending.remove(&cwd);
        if self.done.len() >= MAX_CACHED {
            self.done.clear();
        }
        self.done.insert(cwd, (Instant::now(), glyph));
    }

    /// Forgets a lookup that could not run, so a later refresh asks again.
    pub(crate) fn abandon(&mut self, cwd: &str) {
        self.pending.remove(cwd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_folder_under_another_project_bound_is_cached_apart() {
        assert_eq!(key("/w/a/docs", None), "/w/a/docs");
        assert_ne!(key("/w/a/docs", Some("/w/a")), key("/w/a/docs", None));
        assert_ne!(key("/w/a/docs", Some("/w/a")), key("/w/a/docs", Some("/w")));
        let mut cache = Cache::default();
        cache.store(key("/w/a/docs", Some("/w/a")), Some("rust".into()));
        let (known, lookup) = cache.get(&key("/w/a/docs", None));
        assert!(
            known.is_none() && lookup,
            "a different bound must ask again"
        );
    }

    fn markers() -> Vec<(String, String)> {
        crate::app::process_manifest::Manifest::shipped()
            .markers()
            .to_vec()
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("seyal-tile-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_nearest_folder_with_a_marker_wins_and_the_project_top_stops_the_search() {
        let root = scratch("nearest");
        let repo = root.join("repo");
        let sub = repo.join("web/src");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join("Cargo.toml"), "").unwrap();
        fs::write(repo.join("web/package.json"), "").unwrap();
        // Core reports the repository as the project while it has its marker folder.
        let project = std::cell::RefCell::new(Some(repo.clone()));
        let find = |cwd: &Path| find(cwd, Some(&root), project.borrow().as_deref(), &markers());
        assert_eq!(
            find(&sub).as_deref(),
            Some("node"),
            "the nearer marker wins"
        );
        assert_eq!(
            find(&repo).as_deref(),
            Some("build"),
            "a marker beats .git in one folder"
        );
        fs::remove_file(repo.join("Cargo.toml")).unwrap();
        assert_eq!(find(&repo).as_deref(), Some("git"));
        fs::remove_file(repo.join("web/package.json")).unwrap();
        assert_eq!(find(&sub).as_deref(), Some("git"));
        // Above the repository root is never searched.
        fs::write(root.join("go.mod"), "").unwrap();
        assert_eq!(find(&sub).as_deref(), Some("git"));
        // Above the project's top folder is never searched, whatever marks it.
        fs::remove_dir_all(repo.join(".git")).unwrap();
        assert_eq!(find(&sub), None, "the project top stops it");
        *project.borrow_mut() = None;
        fs::remove_file(root.join("go.mod")).unwrap();
        assert_eq!(find(&sub), None, "the home folder is not searched");
        fs::write(root.join("main.tf"), "").unwrap();
        let other = root.join("infra");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("main.tf"), "").unwrap();
        assert_eq!(
            find(&other).as_deref(),
            Some("cloud"),
            "*.tf matches by ending"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_search_is_bounded_in_folders_and_never_reads_home() {
        let root = scratch("bounded");
        let mut deep = root.clone();
        for level in 0..MAX_DIRS + 2 {
            deep = deep.join(format!("d{level}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(root.join("Cargo.toml"), "").unwrap();
        assert_eq!(
            find(&deep, None, None, &markers()),
            None,
            "too far up to be found"
        );
        assert_eq!(
            find(&root, Some(&root), None, &markers()),
            None,
            "home itself shows the shell"
        );
        assert_eq!(find(&deep, None, None, &[]), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_is_looked_up_once_until_its_answer_goes_stale() {
        let mut cache = Cache::default();
        let (known, lookup) = cache.get("/a");
        assert!(known.is_none() && lookup);
        let (_, again) = cache.get("/a");
        assert!(!again, "a lookup already running is not started twice");
        cache.store("/a".into(), Some("git".into()));
        let (known, lookup) = cache.get("/a");
        assert_eq!(known, Some(&Some("git".to_owned())));
        assert!(!lookup, "a fresh answer is used as it is");
        cache.done.get_mut("/a").unwrap().0 -= TTL * 2;
        let (known, lookup) = cache.get("/a");
        assert!(
            known.is_some() && lookup,
            "a stale answer is shown while it is looked up again"
        );
    }
}
