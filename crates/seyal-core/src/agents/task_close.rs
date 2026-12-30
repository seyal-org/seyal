//! Close-after-completion checks for a task-created worker.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{sanitize, task::is_terminal, task_model::TaskExt, task_scope::physical_identity};
use crate::runtime::Runtime;

fn admitted_scope_matches(ext: &TaskExt) -> bool {
    let Some(cwd) = ext.cwd.as_deref() else {
        return false;
    };
    let Some(directory_identity) = ext.directory_identity else {
        return false;
    };
    physical_identity(cwd) == Some(directory_identity)
        && match (ext.folder.as_deref(), ext.folder_identity) {
            (Some(folder), Some(identity)) => physical_identity(folder) == Some(identity),
            (None, None) => true,
            _ => false,
        }
}

fn verified_session_cwd(rt: &Runtime, session: &str) -> Option<String> {
    let live = rt.get(session).ok()?;
    crate::runtime::state::verified_cwd(&live)
}

fn exact_acp_child(rt: &Runtime, child: &str, session: &str, ext: &TaskExt) -> bool {
    let Some(run_id) = ext.run_id.as_deref() else {
        return false;
    };
    rt.run_identity_has_driver(run_id, child, session, "acp")
}

impl Runtime {
    /// Close only when the exact admitted checkout and observed cwd stay clean and unchanged.
    pub(super) fn close_when_clean(
        self: &Arc<Self>,
        id: &str,
        child: &str,
        session: &str,
        ext: &TaskExt,
    ) -> Value {
        let keep = |why: String| json!({"closed": false, "kept": true, "why": why});
        if !ext.created {
            return keep("this task did not start the agent, so it is not closed".into());
        }
        let scope_matches = || admitted_scope_matches(ext);
        let busy_now = || {
            self.x_team(|i| {
                i.tasks.iter().any(|(k, t)| {
                    k != id
                        && t.child == child
                        && t.child_session == session
                        && !is_terminal(&t.status)
                })
            })
        };
        if busy_now() {
            return keep("another task is still using this agent".into());
        }
        if !scope_matches() {
            return keep("the task's admitted working directory changed identity; kept".into());
        }
        let acp_child = exact_acp_child(self, child, session, ext);
        let now_dir = if acp_child {
            None
        } else {
            let Some(dir) = verified_session_cwd(self, session) else {
                return keep(
                    "the live PTY working directory is unavailable, so uncommitted work cannot be ruled out".into(),
                );
            };
            Some(dir)
        };
        let mut dirs: Vec<(String, (u64, u64))> = Vec::new();
        if let Some(dir) = now_dir.clone() {
            let Some(identity) = physical_identity(&dir) else {
                return keep(format!("{dir} changed identity; kept"));
            };
            dirs.push((dir, identity));
        }
        if let (Some(dir), Some(identity)) = (&ext.cwd, ext.directory_identity)
            && !dirs.iter().any(|(path, _)| path == dir)
        {
            dirs.push((dir.clone(), identity));
        }
        if dirs.is_empty() {
            return keep("the agent's working directory is not known, so uncommitted work cannot be ruled out".into());
        }
        for (dir, identity) in &dirs {
            if !scope_matches() || physical_identity(dir) != Some(*identity) {
                return keep(format!("{dir} changed identity; kept"));
            }
            match super::git_out(std::path::Path::new(dir), &["status", "--porcelain"]) {
                Err(error) => {
                    return keep(format!(
                        "{dir} is not a readable git working tree ({}); kept",
                        sanitize(&error, 120, false)
                    ));
                }
                Ok(status) if !status.trim().is_empty() => {
                    return keep(format!(
                        "{} uncommitted change(s) in {dir}; kept",
                        status.lines().count()
                    ));
                }
                Ok(_) => {}
            }
            if !scope_matches() || physical_identity(dir) != Some(*identity) {
                return keep(format!("{dir} changed identity during the Git check; kept"));
            }
            if now_dir.is_some() && verified_session_cwd(self, session) != now_dir {
                return keep(
                    "the verified PTY working directory changed during the Git check; kept".into(),
                );
            }
        }
        if busy_now() {
            return keep("another task is still using this agent".into());
        }
        if !scope_matches()
            || dirs
                .iter()
                .any(|(dir, identity)| physical_identity(dir) != Some(*identity))
            || (now_dir.is_some() && verified_session_cwd(self, session) != now_dir)
        {
            return keep("the task's working directory changed identity; kept".into());
        }
        match crate::access::as_embedding(|| self.x_close(&json!({"agent": child}), Some(session)))
        {
            Ok(_) => json!({"closed": true, "why": "its working tree has no uncommitted change"}),
            Err(error) => keep(format!("close refused: {}", error.message)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::admitted_scope_matches;
    use crate::agents::{task_model::TaskExt, task_scope::physical_identity};

    #[test]
    fn close_requires_exact_admitted_root_and_subdirectory_identities() {
        let base = crate::test_support::unique_dir("close-identity");
        let root = base.join("checkout");
        let cwd = root.join("subdir");
        std::fs::create_dir_all(&cwd).unwrap();
        let root = root.canonicalize().unwrap();
        let cwd = cwd.canonicalize().unwrap();
        let root_text = root.to_string_lossy().into_owned();
        let cwd_text = cwd.to_string_lossy().into_owned();
        let mut ext = TaskExt {
            created: true,
            cwd: Some(cwd_text.clone()),
            directory_identity: physical_identity(&cwd_text),
            folder: Some(root_text.clone()),
            folder_identity: physical_identity(&root_text),
            ..TaskExt::default()
        };
        assert!(admitted_scope_matches(&ext));

        let old = base.join("checkout-old");
        std::fs::rename(&root, old).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        assert!(!admitted_scope_matches(&ext));

        ext.directory_identity = None;
        assert!(!admitted_scope_matches(&ext));
    }
}
