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
    /// The worktree Core created for the agent: its name and branch.
    pub worktree: Option<(String, String)>,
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
                worktree: None,
            });
        }
    }

    /// A descendant can establish observed evidence, but cannot replace the agent's
    /// launch home, last foreground directory or task delivery folder.
    #[cfg(test)]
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
            "home": self.home.as_ref().map(|h| json!({
                "path": h.path, "repo": h.repo,
                "worktree": h.worktree.as_ref().map(|(name, branch)| json!({"name": name, "branch": branch})),
            })),
            "repos": self.repos,
            "repos_more": self.more,
        })
    }
}

impl Runtime {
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
        // Its repository is known from the start, even if the process has left it by the time
        // anyone looks.
        let repo = crate::vcs::repo_of(Path::new(path)).map(|(r, _)| r.display().to_string());
        let home = Home {
            path: path.to_owned(),
            repo,
            worktree,
        };
        self.x_per(name, session, |per| per.places.set_home(home));
        self.run_places(name, session);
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
    pub(crate) fn observe_agent_dir(&self, name: &str, session: &str) {
        let remote = self
            .st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.host.is_some());
        if remote {
            return;
        }
        if let Some(dir) = self
            .session(session)
            .and_then(|s| crate::runtime::state::verified_cwd(&s))
        {
            self.note_agent_dir(name, session, &dir);
        }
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
}
