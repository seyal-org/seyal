//! Where an agent works: the home it was started in and the few repositories its process
//! entered since. Core owns both; clients read them in the agent's view (`home`, `repos`).
//!
//! The home is fixed at start: the worktree Core made for the agent, else the folder it was
//! started in (else the first folder its process is seen in). The repositories come from the
//! process directory Core already reads for each pane (`panel.state`); nothing is watched, and a
//! program's own claim about its directory is never used. The list is bounded and belongs to the
//! agent's record (it ends with it).

use super::*;
use std::path::Path;

/// The most distinct repositories kept for one agent; later ones are counted, not listed.
pub(crate) const MAX_REPOS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Home {
    pub path: String,
    /// The repository `path` is in (a worktree is its own), when it is in one.
    pub repo: Option<String>,
    pub branch: Option<String>,
    /// The worktree Core created for the agent: its name and branch.
    pub worktree: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub(crate) struct RepoCache {
    directory: String,
    directory_identity: (u64, u64),
    root: String,
    root_identity: (u64, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GitMarkerEvidence {
    identity: (u64, u64),
    is_file: bool,
    is_dir: bool,
}

#[derive(Default)]
pub(crate) struct PlacesRequestCache {
    entries: std::collections::HashMap<String, RepoCache>,
    identities: std::collections::HashMap<String, Option<(u64, u64)>>,
    markers: std::collections::HashMap<String, Option<GitMarkerEvidence>>,
    staged: Vec<(String, String, RepoCache)>,
}

impl PlacesRequestCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn identity(&mut self, path: &str) -> Option<(u64, u64)> {
        *self
            .identities
            .entry(path.to_owned())
            .or_insert_with(|| super::task_scope::physical_identity(path))
    }

    fn marker(&mut self, path: &Path) -> Option<GitMarkerEvidence> {
        let key = path.to_str()?.to_owned();
        *self.markers.entry(key).or_insert_with(|| {
            let meta = std::fs::symlink_metadata(path).ok()?;
            use std::os::unix::fs::MetadataExt;
            Some(GitMarkerEvidence {
                identity: (meta.dev(), meta.ino()),
                is_file: meta.is_file(),
                is_dir: meta.is_dir(),
            })
        })
    }

    /// A list may reuse path evidence while assembling rows, then validates every unique path
    /// once before exposing the combined projection. A path change invalidates the whole view.
    pub(crate) fn still_current(&self) -> bool {
        self.identities
            .iter()
            .all(|(path, expected)| super::task_scope::physical_identity(path) == *expected)
            && self.markers.iter().all(|(path, expected)| {
                let current = std::fs::symlink_metadata(path).ok().map(|meta| {
                    use std::os::unix::fs::MetadataExt;
                    GitMarkerEvidence {
                        identity: (meta.dev(), meta.ino()),
                        is_file: meta.is_file(),
                        is_dir: meta.is_dir(),
                    }
                });
                current == *expected
            })
    }

    pub(crate) fn validate_and_commit(&mut self, rt: &Runtime) -> bool {
        if !self.still_current() {
            self.staged.clear();
            return false;
        }
        for (name, session, evidence) in self.staged.drain(..) {
            rt.cache_checkout_root(&name, &session, evidence);
        }
        true
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Places {
    pub home: Option<Home>,
    /// Repository roots the process was seen in, oldest first, without repeats.
    pub repos: Vec<String>,
    /// How many further repositories were entered after the list filled.
    pub more: u64,
    /// The directory last looked at, so an unmoved process costs nothing.
    last_dir: Option<String>,
    /// Exact OS-qualified directories, kept separately from the display-only repo list.
    /// Run evidence checks authority before it performs repository discovery on these paths.
    observed_dirs: Vec<String>,
    /// Metadata-only discovery cache. Every use rechecks identities and caller scope.
    repo_cache: Vec<RepoCache>,
}

impl Places {
    /// Notes the process's verified directory and, when it is in a repository, that repository.
    /// `root` is the repository of `dir`, read by the caller before taking any lock.
    #[cfg(test)]
    pub(crate) fn enter(&mut self, dir: &str, root: Option<&str>) {
        if self.last_dir.as_deref() == Some(dir) {
            return;
        }
        self.last_dir = Some(dir.to_owned());
        if self.home.is_none() {
            self.home = Some(Home {
                path: dir.to_owned(),
                repo: root.map(str::to_owned),
                branch: None,
                worktree: None,
            });
        }
        self.record_repo(root);
    }

    fn observe_dir(&mut self, dir: &str) {
        if self.observed_dirs.iter().any(|known| known == dir) {
            return;
        }
        if self.observed_dirs.len() < MAX_REPOS {
            self.observed_dirs.push(dir.to_owned());
        }
        if self.home.is_none() {
            self.home = Some(Home {
                path: dir.to_owned(),
                repo: None,
                branch: None,
                worktree: None,
            });
        }
    }

    /// A descendant can establish observed evidence, but cannot replace the agent's
    /// launch home, last foreground directory or task delivery folder.
    fn record_repo(&mut self, root: Option<&str>) {
        let Some(root) = root else {
            return;
        };
        if self.repos.iter().any(|r| r == root) {
            return;
        }
        if self.repos.len() < MAX_REPOS {
            self.repos.push(root.to_owned());
        } else {
            self.more = self.more.saturating_add(1);
        }
    }

    /// Sets the home known at start and lists its repository first.
    fn set_home(&mut self, home: Home) {
        if let Some(repo) = &home.repo
            && !self.repos.contains(repo)
        {
            self.repos.insert(0, repo.clone());
            self.repos.truncate(MAX_REPOS);
        }
        self.home = Some(home);
    }

    /// The bounded view clients read: the home and the repositories entered.
    pub(crate) fn view(&self) -> Value {
        json!({
            "home": self.home.as_ref().map(Home::view),
            "repos": self.repos,
            "repos_more": self.more,
        })
    }
}

impl Home {
    fn view(&self) -> Value {
        let mut out = json!({
            "path": self.path, "repo": self.repo,
            "worktree": self.worktree.as_ref().map(|(name, branch)| json!({"name": name, "branch": branch})),
        });
        if let Some(branch) = &self.branch {
            out["branch"] = json!(branch);
        }
        out
    }
}

impl Runtime {
    pub(crate) fn set_scoped_agent_list_places(view: &mut Value, places: Value) {
        let Some(object) = view.as_object_mut() else {
            return;
        };
        object.insert(
            "home".into(),
            places.get("home").cloned().unwrap_or(Value::Null),
        );
        object.insert(
            "repos".into(),
            places.get("repos").cloned().unwrap_or_else(|| json!([])),
        );
        object.insert(
            "repos_more".into(),
            places
                .get("repos_more")
                .cloned()
                .unwrap_or_else(|| json!(0)),
        );
        if let Some(dir) = places.get("current_dir") {
            object.insert("current_dir".into(), dir.clone());
        } else {
            object.remove("current_dir");
        }
    }

    /// Finds the nearest checkout using only bounded `.git` metadata. Callers must authorize the
    /// exact directory before invoking this; the returned root is authorized again before it is
    /// exposed or passed to a Git reader.
    pub(crate) fn authorized_checkout_root(&self, path: &Path) -> Option<String> {
        let path = std::fs::canonicalize(path).ok()?;
        self.authorize_repo(&path).ok()?;
        let mut current = path;
        for _ in 0..32 {
            self.authorize_repo(&current).ok()?;
            let git = current.join(".git");
            if let Ok(meta) = std::fs::symlink_metadata(&git)
                && (meta.is_dir() || meta.is_file())
            {
                let authorized = self.authorize_repo(&current).ok()?;
                let resolved = std::fs::canonicalize(&current).ok()?;
                if authorized != resolved {
                    return None;
                }
                return Some(resolved.display().to_string());
            }
            if !current.pop() {
                break;
            }
        }
        None
    }

    fn cached_checkout_root(
        &self,
        path: &Path,
        cache: &[RepoCache],
        request_cache: &mut PlacesRequestCache,
    ) -> Option<String> {
        let path = path.to_str()?;
        let entry = cache.iter().find(|entry| entry.directory == path)?;
        if request_cache.identity(path) != Some(entry.directory_identity)
            || request_cache.identity(&entry.root) != Some(entry.root_identity)
        {
            return None;
        }
        let authorized_dir = self.authorize_repo(Path::new(path)).ok()?;
        let authorized_root = self.authorize_repo(Path::new(&entry.root)).ok()?;
        let git = request_cache.marker(&Path::new(&entry.root).join(".git"))?;
        if authorized_dir != Path::new(path)
            || authorized_root != Path::new(&entry.root)
            || !(git.is_dir || git.is_file)
        {
            return None;
        }
        Some(entry.root.clone())
    }

    fn resolve_checkout_root(
        &self,
        path: &Path,
        cache: &[RepoCache],
        request_cache: &mut PlacesRequestCache,
    ) -> Option<String> {
        let key = path.to_str()?.to_owned();
        let found = request_cache
            .entries
            .get(&key)
            .cloned()
            .and_then(|entry| {
                self.cached_checkout_root(path, std::slice::from_ref(&entry), request_cache)
            })
            .or_else(|| self.cached_checkout_root(path, cache, request_cache))
            .or_else(|| self.authorized_checkout_root(path));
        let root = found?;
        let (Some(directory_identity), Some(root_identity)) =
            (request_cache.identity(&key), request_cache.identity(&root))
        else {
            request_cache.entries.remove(&key);
            return None;
        };
        let marker = request_cache.marker(&Path::new(&root).join(".git"))?;
        if !(marker.is_dir || marker.is_file) {
            return None;
        }
        request_cache.entries.insert(
            key.clone(),
            RepoCache {
                directory: key,
                directory_identity,
                root: root.clone(),
                root_identity,
            },
        );
        Some(root)
    }

    fn cache_checkout_root(&self, name: &str, session: &str, evidence: RepoCache) {
        let root = evidence.root.clone();
        let mut new_repo = false;
        self.x_per_of(name, session, |per| {
            let unchanged = per.places.repo_cache.iter().any(|entry| {
                entry.directory == evidence.directory
                    && entry.directory_identity == evidence.directory_identity
                    && entry.root == evidence.root
                    && entry.root_identity == evidence.root_identity
            });
            if unchanged {
                return;
            }
            new_repo =
                per.places.repos.len() < MAX_REPOS && !per.places.repos.contains(&evidence.root);
            if new_repo {
                per.places.record_repo(Some(&evidence.root));
            }
            let cache = &mut per.places.repo_cache;
            if let Some(previous) = cache
                .iter_mut()
                .find(|entry| entry.directory == evidence.directory)
            {
                *previous = evidence;
            } else if cache.len() < MAX_REPOS {
                cache.push(evidence);
            }
        });
        if new_repo {
            self.run_places(name, session);
            self.remember_verified_agent_checkout(name, session, &root);
        }
    }

    fn remember_verified_agent_checkout(&self, name: &str, session: &str, repo: &str) {
        let run = self
            .agents
            .locked()
            .get(name)
            .filter(|agent| agent.session == session)
            .map(|agent| agent.run.id.clone());
        if let Some(run) = run {
            self.remember_run_checkout(&run, repo);
        }
    }

    fn current_verified_dir(&self, name: &str, session: &str) -> Option<String> {
        let bound = self
            .agents
            .locked()
            .get(name)
            .is_some_and(|agent| agent.session == session);
        if !bound {
            return None;
        }
        let current = self.session(session)?;
        if current.exit_recorded() {
            return None;
        }
        let dir = crate::runtime::state::verified_cwd(&current)?;
        let still_bound = self
            .agents
            .locked()
            .get(name)
            .is_some_and(|agent| agent.session == session);
        still_bound.then_some(dir)
    }

    /// Projects locations only after checking the current caller's repository scope. Saved
    /// observations are display hints and never grant access to a repository.
    pub(crate) fn scoped_agent_places(&self, name: &str, session: &str) -> Value {
        let mut request_cache = PlacesRequestCache::new();
        let view = self.scoped_agent_places_cached(name, session, &mut request_cache);
        if request_cache.validate_and_commit(self) {
            view
        } else {
            Places::default().view()
        }
    }

    pub(crate) fn scoped_agent_places_cached(
        &self,
        name: &str,
        session: &str,
        request_cache: &mut PlacesRequestCache,
    ) -> Value {
        let current_dir = self.current_verified_dir(name, session);
        self.scoped_agent_places_cached_at(name, session, request_cache, current_dir.as_deref())
    }

    pub(crate) fn scoped_agent_places_cached_at(
        &self,
        name: &str,
        session: &str,
        request_cache: &mut PlacesRequestCache,
        current_dir: Option<&str>,
    ) -> Value {
        let Some((mut home, known, observed, cache, stored_more)) = self.x_inner(|inner| {
            inner
                .per
                .get(name)
                .filter(|per| per.session == session)
                .map(|per| {
                    (
                        per.places.home.clone(),
                        per.places.repos.clone(),
                        per.places.observed_dirs.clone(),
                        per.places.repo_cache.clone(),
                        per.places.more,
                    )
                })
        }) else {
            return Places::default().view();
        };
        if let Some(saved) = &mut home {
            request_cache.identity(&saved.path);
            if self.authorize_repo(Path::new(&saved.path)).is_err() {
                home = None;
            } else {
                saved.repo = saved.repo.as_deref().and_then(|repo| {
                    self.resolve_checkout_root(Path::new(repo), &cache, request_cache)
                });
            }
        }

        let mut candidates = Vec::new();
        if let Some(repo) = home.as_ref().and_then(|saved| saved.repo.clone()) {
            candidates.push(repo);
        }
        for repo in known {
            if let Some(root) = self.resolve_checkout_root(Path::new(&repo), &cache, request_cache)
                && !candidates.contains(&root)
            {
                candidates.push(root);
            }
        }
        for dir in observed {
            if let Some(root) = self.resolve_checkout_root(Path::new(&dir), &cache, request_cache) {
                if !candidates.contains(&root) {
                    candidates.push(root.clone());
                }
                if let Some(evidence) = request_cache.entries.get(&dir).cloned() {
                    request_cache
                        .staged
                        .push((name.to_owned(), session.to_owned(), evidence));
                }
            }
        }
        // A current OS-qualified directory can be shown to this caller after exact session
        // occupancy and repository authorization checks. It is never read from screen text.
        let mut visible_dir = None;
        if let Some(dir) = current_dir {
            let dir = dir.to_string();
            let root = self.resolve_checkout_root(Path::new(&dir), &cache, request_cache);
            let still_bound = self
                .agents
                .locked()
                .get(name)
                .is_some_and(|agent| agent.session == session);
            if still_bound && let Some(root) = root {
                visible_dir = Some(dir.clone());
                if !candidates.contains(&root) {
                    candidates.push(root.clone());
                }
                if let Some(evidence) = request_cache.entries.get(&dir).cloned() {
                    request_cache
                        .staged
                        .push((name.to_owned(), session.to_owned(), evidence));
                }
            }
        }
        let caller = crate::access::current();
        let more = candidates.len().saturating_sub(MAX_REPOS) as u64;
        candidates.truncate(MAX_REPOS);
        if let Some(saved) = &mut home
            && saved
                .repo
                .as_ref()
                .is_none_or(|repo| !candidates.contains(repo))
        {
            home = None;
        }
        json!({
            "home": home.as_ref().map(Home::view),
            "repos": candidates,
            "repos_more": if caller.unlimited() { stored_more.max(more) } else { more },
            "current_dir": visible_dir,
        })
    }

    /// Fixes a new agent's home from its start: the worktree made for it, else its folder.
    pub(crate) fn note_agent_home(&self, name: &str, session: &str, p: &Value) {
        let path = p["worktree_created"]["path"]
            .as_str()
            .or_else(|| p["cwd"].as_str());
        // Resolved, so a link to the folder and the folder are one place.
        let Some(path) = path
            .and_then(|p| std::fs::canonicalize(p).ok())
            .map(|p| p.display().to_string())
        else {
            return;
        };
        let path = path.as_str();
        let worktree = p["worktree_created"].as_object().map(|w| {
            let text = |k: &str| {
                w.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            (text("name"), text("branch"))
        });
        // Its repository is fixed from the authorized launch folder using only `.git` metadata,
        // even if the process has left it by the time anyone looks.
        let repo = self.authorized_checkout_root(Path::new(path));
        let branch = worktree
            .as_ref()
            .map(|(_, branch)| branch.clone())
            .or_else(|| self.launch_branch(repo.as_deref()?));
        let home = Home {
            path: path.to_owned(),
            repo: repo.clone(),
            branch,
            worktree,
        };
        self.x_per(name, session, |per| per.places.set_home(home));
        self.run_places(name, session);
        if let Some(repo) = repo {
            self.remember_verified_agent_checkout(name, session, &repo);
        }
    }

    pub(crate) fn launch_branch(&self, root: &str) -> Option<String> {
        let root = Path::new(root);
        let git_dir = crate::vcs::checkout_git_dir(root)?.canonicalize().ok()?;
        if self.authorize_repo(&git_dir).is_err()
            && !crate::vcs::worktree_points_back(root, &git_dir)
        {
            return None;
        }
        let head = crate::vcs::read_head(&git_dir.join("HEAD"))?;
        let head = head.trim_end();
        let branch = head.strip_prefix("ref: refs/heads/").is_some_and(|name| {
            !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control())
        });
        let detached = matches!(head.len(), 40 | 64) && head.bytes().all(|c| c.is_ascii_hexdigit());
        (branch || detached).then(|| crate::vcs::branch_from_head(head))
    }

    /// Notes where an agent's process is now. This is an OS-qualified path observation only;
    /// repository discovery belongs to the run scanner after its authority fence.
    pub(crate) fn note_agent_dir(&self, name: &str, session: &str, dir: &str) {
        let unchanged = self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == session)
                .is_none_or(|p| p.places.last_dir.as_deref() == Some(dir))
        });
        if unchanged {
            return;
        }
        self.x_per_of(name, session, |per| {
            per.places.last_dir = Some(dir.to_owned());
            per.places.observe_dir(dir);
        });
        self.run_places(name, session);
    }

    pub(crate) fn observed_agent_dirs(&self, name: &str, session: &str) -> Vec<String> {
        self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == session)
                .map(|p| p.places.observed_dirs.clone())
        })
        .unwrap_or_default()
    }

    /// Looks at where the agent's process is now, for a caller with no panel to ask (the CLI,
    /// a tool): the same verified folder `panel.state` reads. A remote session has none.
    pub(crate) fn observe_agent_dir(&self, name: &str, session: &str) -> Option<String> {
        let remote = self
            .st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.host.is_some());
        if remote {
            return None;
        }
        let dir = self.current_verified_dir(name, session)?;
        if !dir.is_empty() {
            self.note_agent_dir(name, session, &dir);
        }
        Some(dir)
    }

    /// Only a Git evidence scan takes the bounded process snapshots. Ordinary
    /// status reads must not run ps or walk descendants. A second, independent
    /// sample checks ancestry and OS process start identity after reading the OS working directories.
    pub(super) fn observe_agent_descendants(&self, name: &str, session_id: &str) {
        let Some(session) = self.session(session_id) else {
            return;
        };
        let Some(root) = session.leader_pid() else {
            return;
        };
        if session.exit_recorded() || crate::platform::process::session_of(root) != Some(root) {
            return;
        }
        let Some(leader) = crate::platform::process::start_identity(root as u32) else {
            return;
        };
        let Some(first) = crate::activity::process_rows() else {
            return;
        };
        let candidates: Vec<_> = crate::activity::Tree::new(&first)
            .descendants(root, 32)
            .into_iter()
            .filter(|child| crate::platform::process::session_of(child.pid) == Some(root))
            .filter_map(|child| {
                let start = crate::platform::process::start_identity(child.pid as u32)?;
                let dir = crate::platform::process::cwd(child.pid as u32)?;
                Some((child, start, dir))
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let Some(last) = crate::activity::process_rows() else {
            return;
        };
        if session.leader_pid() != Some(root)
            || crate::platform::process::start_identity(root as u32) != Some(leader)
            || session.exit_recorded()
            || crate::platform::process::session_of(root) != Some(root)
        {
            return;
        }
        let current = crate::activity::Tree::new(&last).descendants(root, 32);
        let mut seen = std::collections::BTreeSet::new();
        for (child, start, dir) in candidates {
            let matches = current
                .iter()
                .any(|now| (now.pid, now.ppid, now.pgid) == (child.pid, child.ppid, child.pgid));
            if matches
                && crate::platform::process::session_of(child.pid) == Some(root)
                && crate::platform::process::cwd(child.pid as u32).as_ref() == Some(&dir)
                && crate::platform::process::start_identity(child.pid as u32) == Some(start)
                && seen.insert(dir.clone())
            {
                self.record_observed_process_path(name, session_id, child.pid, &dir);
                self.x_per_of(name, session_id, |p| p.places.observe_dir(&dir));
                self.run_places(name, session_id);
            }
        }
    }

    /// An agent's places for its view; empty when it has none yet.
    pub(crate) fn agent_places(&self, name: &str, session: &str) -> Value {
        self.x_inner(|i| {
            i.per
                .get(name)
                .filter(|p| p.session == session)
                .map(|p| p.places.view())
        })
        .unwrap_or_else(|| Places::default().view())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scoped_repo(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "seyal-agent-places-scope-{name}-{}",
            std::process::id()
        ));
        let _ = crate::test_support::remove_own(&path);
        std::fs::create_dir_all(path.join(".git")).unwrap();
        path
    }

    fn start(rt: &std::sync::Arc<Runtime>, name: &str, cwd: &Path) -> String {
        let workspace = rt.call("workspace.create", json!({"name": name})).unwrap();
        rt.call(
            "agent.start",
            json!({"name":name,"kind":"worker","workspace":workspace["workspace"],"cwd":cwd,
                "placement":"tab","argv":["/bin/sh","-c","sleep 60"]}),
        )
        .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn the_first_folder_is_the_home_when_none_was_set_and_repeats_are_kept_once() {
        let mut p = Places::default();
        p.enter("/a/web", Some("/a/web"));
        p.enter("/a/web", Some("/a/web"));
        p.enter("/a/web/src", Some("/a/web"));
        p.enter("/b/api", Some("/b/api"));
        p.enter("/tmp", None);
        assert_eq!(p.home.as_ref().map(|h| h.path.as_str()), Some("/a/web"));
        assert_eq!(p.repos, ["/a/web", "/b/api"]);
    }

    #[test]
    fn the_list_is_bounded_and_counts_the_rest() {
        let mut p = Places::default();
        for n in 0..MAX_REPOS + 3 {
            let dir = format!("/r/{n}");
            p.enter(&dir, Some(&dir));
        }
        assert_eq!(p.repos.len(), MAX_REPOS);
        assert_eq!(p.more, 3);
    }

    #[test]
    fn a_scoped_caller_does_not_learn_a_foreign_agents_repo_or_count() {
        let allowed = scoped_repo("allowed");
        let foreign = scoped_repo("foreign");
        let rt = Runtime::new();
        let caller_session = start(&rt, "scope-caller", &allowed);
        let target_session = start(&rt, "scope-target", &foreign);
        let full = rt.scoped_agent_places("scope-target", &target_session);
        assert_eq!(full["home"]["repo"], foreign.display().to_string());
        assert_eq!(full["repos"], json!([foreign.display().to_string()]));
        // A current process location is projected only after the same checkout/scope check.
        let mut cache = PlacesRequestCache::new();
        let current = rt.scoped_agent_places_cached_at(
            "scope-target",
            &target_session,
            &mut cache,
            foreign.to_str(),
        );
        assert_eq!(current["current_dir"], foreign.display().to_string());

        let mut caller = crate::access::Caller::full();
        caller.sessions = Some(vec![caller_session]);
        let scoped = crate::access::with_caller(Some(caller.clone()), || {
            rt.scoped_agent_places("scope-target", &target_session)
        });
        assert!(scoped["home"].is_null(), "foreign home is hidden: {scoped}");
        assert_eq!(scoped["repos"], json!([]), "foreign list is filtered");
        assert_eq!(
            scoped["repos_more"], 0,
            "hidden entries do not affect counts"
        );
        let scoped_dir = crate::access::with_caller(Some(caller), || {
            let mut cache = PlacesRequestCache::new();
            rt.scoped_agent_places_cached_at(
                "scope-target",
                &target_session,
                &mut cache,
                foreign.to_str(),
            )
        });
        assert!(
            scoped_dir["current_dir"].is_null(),
            "foreign current directory is hidden: {scoped_dir}"
        );
        let _ = rt.call(
            "agent.close",
            json!({"agent":"scope-caller","confirm":true}),
        );
        let _ = rt.call(
            "agent.close",
            json!({"agent":"scope-target","confirm":true}),
        );
        let _ = crate::test_support::remove_own(&allowed);
        let _ = crate::test_support::remove_own(&foreign);
    }

    #[test]
    fn core_and_teamwork_lists_use_only_the_scoped_place_projection() {
        let allowed = scoped_repo("list-allowed");
        let foreign = scoped_repo("list-foreign");
        let rt = Runtime::new();
        let caller_session = start(&rt, "list-caller", &allowed);
        let _target_session = start(&rt, "list-target", &foreign);
        let mut caller = crate::access::Caller::full();
        caller.sessions = Some(vec![caller_session]);
        let mut malformed = json!({"agent":"broken","home":{"path":"unscoped"},"repos":["unscoped"],"repos_more":7,"current_dir":"unscoped"});
        let empty = Places::default().view();
        Runtime::set_scoped_agent_list_places(&mut malformed, empty);
        assert!(malformed["home"].is_null());
        assert_eq!(malformed["repos"], json!([]));
        assert_eq!(malformed["repos_more"], 0);
        assert!(malformed["current_dir"].is_null());
        for view in [
            crate::access::with_caller(Some(caller.clone()), || {
                rt.ext_call("agent.list", json!({})).unwrap()
            }),
            crate::access::with_caller(Some(caller), || {
                rt.agent_call("agent.list", json!({})).unwrap()
            }),
        ] {
            let target = view
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["agent"] == "list-target")
                .unwrap();
            assert!(target["home"].is_null(), "foreign home leaked: {target}");
            assert_eq!(target["repos"], json!([]), "foreign repo leaked: {target}");
            assert_eq!(target["repos_more"], 0, "foreign count leaked: {target}");
        }
        let _ = rt.call("agent.close", json!({"agent":"list-caller","confirm":true}));
        let _ = rt.call("agent.close", json!({"agent":"list-target","confirm":true}));
        let _ = crate::test_support::remove_own(&allowed);
        let _ = crate::test_support::remove_own(&foreign);
    }

    #[test]
    fn one_list_projection_reuses_checkout_walks_but_rechecks_replaced_paths() {
        let path = scoped_repo("request-cache");
        let rt = Runtime::new();
        let mut request_cache = PlacesRequestCache::new();
        let key = path.display().to_string();
        let first = rt
            .resolve_checkout_root(&path, &[], &mut request_cache)
            .unwrap();
        let first_identity = request_cache.entries[&key].directory_identity;
        let unique_paths = request_cache.identities.len();
        let second = rt
            .resolve_checkout_root(&path, &[], &mut request_cache)
            .unwrap();
        assert_eq!(first, second);
        assert_eq!(request_cache.entries.len(), 1, "same path was duplicated");
        assert_eq!(
            request_cache.entries[&key].directory_identity,
            first_identity
        );
        assert_eq!(request_cache.identities.len(), unique_paths);

        let old_path = path.with_file_name(format!(
            "{}-old-{}",
            path.file_name().unwrap().to_string_lossy(),
            std::process::id()
        ));
        std::fs::rename(&path, &old_path).unwrap();
        std::fs::create_dir_all(path.join(".git")).unwrap();
        let replacement_identity = super::super::task_scope::physical_identity(&key).unwrap();
        assert_ne!(replacement_identity, first_identity);
        assert!(
            !request_cache.still_current(),
            "a request detects replacement"
        );
        let mut next_request = PlacesRequestCache::new();
        let replaced = rt
            .resolve_checkout_root(&path, &[], &mut next_request)
            .unwrap();
        assert_eq!(replaced, key);
        assert_eq!(
            next_request.entries[&key].directory_identity, replacement_identity,
            "replaced path retained a stale request cache identity"
        );
        crate::test_support::remove_own(path.join(".git")).unwrap();
        assert!(
            rt.resolve_checkout_root(&path, &[], &mut PlacesRequestCache::new())
                .is_none(),
            "a vanished checkout marker cannot preserve an earlier root"
        );
        crate::test_support::remove_own(&path).unwrap();
        crate::test_support::remove_own(&old_path).unwrap();
    }
}
