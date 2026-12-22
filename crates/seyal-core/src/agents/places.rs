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
}

impl Places {
    /// Notes the process's verified directory and, when it is in a repository, that repository.
    /// `root` is the repository of `dir`, read by the caller before taking any lock.
    pub(crate) fn enter(&mut self, dir: &str, root: Option<&str>) {
        if self.last_dir.as_deref() == Some(dir) {
            return;
        }
        self.last_dir = Some(dir.to_owned());
        if self.home.is_none() {
            self.home = Some(Home {
                path: dir.to_owned(),
                worktree: None,
            });
        }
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

    pub(crate) fn view(&self) -> Value {
        json!({
            "home": self.home.as_ref().map(|h| json!({
                "path": h.path,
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
        let Some(path) = path else {
            return;
        };
        let worktree = p["worktree_created"].as_object().map(|w| {
            let text = |k: &str| {
                w.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            (text("name"), text("branch"))
        });
        let home = Home {
            path: path.to_owned(),
            worktree,
        };
        // Its repository is listed from the start, even if the process has left it by the time
        // anyone looks.
        let root = crate::panel_api::repo_of(Path::new(path)).map(|(r, _)| r.display().to_string());
        self.x_per(name, session, |per| {
            per.places.home = Some(home);
            if let Some(root) = root {
                per.places.repos.push(root);
            }
        });
    }

    /// Notes where an agent's process is now (its verified directory). Reading the repository
    /// happens here, outside the agents' lock, and only when the directory changed.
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
        let root = crate::panel_api::repo_of(Path::new(dir)).map(|(r, _)| r.display().to_string());
        self.x_per_of(name, session, |per| per.places.enter(dir, root.as_deref()));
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
