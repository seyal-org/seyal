//! Canonical folder scope checks for cross-folder agent task hand-offs.

use serde_json::{Value, json};

use crate::runtime::{Runtime, err};
use crate::sync::LockExt;

pub(super) fn expected_target_identity(
    p: &Value,
) -> Result<Option<(u64, u64)>, crate::proto::ErrorBody> {
    let value = &p["expected_target_identity"];
    if value.is_null() {
        return Ok(None);
    }
    let Some(identity) = value.as_array().filter(|identity| identity.len() == 2) else {
        return Err(err(
            "invalid_params",
            "expected_target_identity must be [device, inode]",
        ));
    };
    Ok(Some((
        identity[0]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "invalid target device identity"))?,
        identity[1]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "invalid target inode identity"))?,
    )))
}

pub(super) fn physical_identity(path: &str) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let path = std::path::Path::new(path);
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_dir() && path.is_absolute() && std::fs::canonicalize(path).ok()?.as_path() == path)
        .then_some((meta.dev(), meta.ino()))
}

/// A generated worktree has a different directory identity from its approved source. Verify the
/// generated directory is its own checkout and shares Git's common directory with that source.
pub(super) fn worktree_belongs_to(source: &str, worktree: &str) -> bool {
    let source = std::path::Path::new(source);
    let worktree = std::path::Path::new(worktree);
    let Ok(source_root) = crate::vcs::root_of(source) else {
        return false;
    };
    let Ok(worktree_root) = crate::vcs::root_of(worktree) else {
        return false;
    };
    if worktree.canonicalize().ok().as_deref() != Some(worktree_root.as_path()) {
        return false;
    }
    let common = |root: &std::path::Path| {
        let value = crate::vcs::git(root, &["rev-parse", "--git-common-dir"], None).ok()?;
        let path = std::path::PathBuf::from(value);
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        path.canonicalize().ok()
    };
    let Some(source_common) = common(&source_root) else {
        return false;
    };
    Some(source_common) == common(&worktree_root)
}

pub(super) fn launch_directory_matches(
    scope: &TaskScope,
    expected: Option<(u64, u64)>,
    created: bool,
    cwd: Option<&str>,
    identity: Option<(u64, u64)>,
) -> bool {
    let selected_matches = expected.is_none_or(|expected| {
        if scope.separate_worktree && created {
            scope.target_path.as_deref().is_some_and(|source| {
                physical_identity(source) == Some(expected)
                    && scope.repo.as_deref().is_some_and(|repo| {
                        cwd.is_some_and(|worktree| worktree_belongs_to(repo, worktree))
                    })
            })
        } else {
            identity == Some(expected)
        }
    });
    let worktree_matches = !scope.separate_worktree
        || !created
        || scope
            .repo
            .as_deref()
            .is_some_and(|repo| cwd.is_some_and(|worktree| worktree_belongs_to(repo, worktree)));
    selected_matches && worktree_matches
}

pub(super) fn target_cwd(rt: &Runtime, name: &str, session: &str) -> Option<String> {
    if rt.is_acp(name) {
        rt.agent_places(name, session)["home"]["path"]
            .as_str()
            .map(str::to_owned)
    } else {
        rt.get(session)
            .ok()
            .and_then(|s| crate::runtime::state::verified_cwd(&s))
    }
}

pub(super) fn task_request_fingerprint(p: &Value) -> String {
    let mut request = p.clone();
    if let Some(object) = request.as_object_mut() {
        object.remove("request_id");
    }
    let bytes = serde_json::to_vec(&request).unwrap_or_default();
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn task_request_scope(_from: &str, _session: &str) -> String {
    let caller = crate::access::current();
    let authority = if let Some(grant) = caller.grant() {
        format!("grant:{grant}")
    } else if caller.unlimited() {
        "person".to_owned()
    } else {
        let bytes = serde_json::to_vec(&caller).unwrap_or_default();
        format!("restricted:{}", hash(&bytes))
    };
    format!("v2:{}", hash(authority.as_bytes()))
}

pub(super) fn task_request_key(scope: &str, request_id: &str) -> String {
    hash(format!("{scope}\0{request_id}").as_bytes())
}

pub(super) fn task_legacy_request_key(request_id: &str) -> String {
    hash(format!("legacy-request-id\0{request_id}").as_bytes())
}

fn hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) struct CrossFolder {
    pub canonical_target: Option<String>,
    approved: Option<(std::sync::Arc<Runtime>, String)>,
}

impl CrossFolder {
    pub(super) fn confirmed(&self) -> bool {
        self.approved.is_some()
    }

    pub(super) fn consume(&mut self) {
        self.approved = None;
    }
}

impl Drop for CrossFolder {
    fn drop(&mut self) {
        if let Some((runtime, request)) = self.approved.take() {
            runtime.pane_spawn_refund(&request);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct TaskScope {
    /// Canonical owning repository or non-Git folder.
    pub folder: Option<String>,
    pub target_path: Option<String>,
    pub target_identity: Option<(u64, u64)>,
    pub repo: Option<String>,
    pub read_only: bool,
    pub separate_worktree: bool,
    pub share: bool,
}

impl Runtime {
    pub(super) fn task_scope(
        &self,
        from: &str,
        from_session: &str,
        p: &Value,
    ) -> Result<TaskScope, crate::proto::ErrorBody> {
        let access = p["access"].as_str().unwrap_or("write");
        if !matches!(access, "read" | "write") {
            return Err(err("invalid_params", "access is read or write"));
        }
        if !p["share"].is_null() && !p["share"].is_boolean() {
            return Err(err("invalid_params", "share is true or false"));
        }
        let separate_worktree = p["worktree"] == true || !p["new"]["worktree"].is_null();
        if p["worktree"] == false && separate_worktree {
            return Err(err(
                "invalid_params",
                "worktree:false conflicts with new.worktree",
            ));
        }
        if !p["worktree"].is_null() && !p["worktree"].is_boolean() {
            return Err(err("invalid_params", "worktree is true or false"));
        }
        if separate_worktree && !p["new"].is_object() {
            return Err(err("invalid_params", "worktree:true requires a new agent"));
        }
        let requested = if p["new"].is_object() {
            let requested = &p["new"];
            for path in [&requested["cwd"], &requested["worktree"]["repo"]] {
                if !path.is_null()
                    && !path
                        .as_str()
                        .is_some_and(|s| std::path::Path::new(s).is_absolute())
                {
                    return Err(err("invalid_params", "task folders must be absolute paths"));
                }
            }
            let cwd = requested["cwd"].as_str();
            let repo = requested["worktree"]["repo"].as_str();
            // Use the source session even if this is an ordinary shell without a registered agent.
            // Worktree creation resolves an explicit repo before cwd. Admission must agree.
            repo.or(cwd).map(str::to_owned).or_else(|| {
                (self.setting_str("mux.cwd_inherit") == "source" && !from_session.is_empty())
                    .then(|| target_cwd(self, from, from_session))
                    .flatten()
            })
        } else if let Some(name) = p["to"].as_str() {
            self.x_session(name)
                .ok()
                .and_then(|session| target_cwd(self, name, &session))
        } else if let Some(id) = p["thread"].as_str() {
            let child = self.x_team(|i| i.tasks.get(id).map(|t| t.child.clone()));
            child.and_then(|name| {
                self.x_session(&name)
                    .ok()
                    .and_then(|session| target_cwd(self, &name, &session))
            })
        } else {
            None
        };
        let Some(requested) = requested else {
            return Ok(TaskScope {
                read_only: access == "read",
                share: p["share"] == true,
                separate_worktree,
                ..Default::default()
            });
        };
        let canonical = std::path::Path::new(&requested)
            .canonicalize()
            .map_err(|_| err("invalid_params", "task folder must be an existing path"))?;
        if !canonical.is_dir() {
            return Err(err("invalid_params", "task folder must be a directory"));
        }
        let folder = canonical.display().to_string();
        Ok(TaskScope {
            folder: Some(folder),
            target_identity: Some(
                physical_identity(canonical.to_str().unwrap_or_default()).ok_or_else(|| {
                    err("invalid_params", "task directory identity is unavailable")
                })?,
            ),
            target_path: Some(canonical.display().to_string()),
            repo: None,
            read_only: access == "read",
            separate_worktree,
            share: p["share"] == true,
        })
    }

    /// Resolve Git roots only after `check_cross_folder` has established that the selected
    /// destination is in the caller's run scope or the person has approved the hand-off.
    pub(super) fn resolve_task_repo(
        &self,
        p: &Value,
        scope: &mut TaskScope,
    ) -> Result<(), crate::proto::ErrorBody> {
        let root = |path: &str| {
            let canonical = std::path::Path::new(path).canonicalize().ok()?;
            crate::vcs::root_of(&canonical)
                .ok()
                .map(|root| root.canonicalize().unwrap_or(root))
        };
        if let (Some(cwd), Some(repo)) = (
            p["new"]["cwd"].as_str(),
            p["new"]["worktree"]["repo"].as_str(),
        ) {
            let cwd_root = root(cwd);
            let repo_root = root(repo);
            if cwd_root.is_none() || cwd_root != repo_root {
                return Err(err(
                    "invalid_params",
                    "cwd and worktree.repo must select the same repository",
                ));
            }
        }
        let repo = scope.target_path.as_deref().and_then(root);
        scope.repo = repo.as_ref().map(|path| path.display().to_string());
        if let Some(repo) = repo {
            scope.folder = Some(repo.display().to_string());
        }
        Ok(())
    }

    fn outside_run_folders(&self, from: &str, from_session: &str, requested: &str) -> bool {
        let Ok(target) = std::path::Path::new(requested).canonicalize() else {
            return true;
        };
        let run_id = self
            .agents
            .locked()
            .get(from)
            .filter(|a| a.session == from_session)
            .map(|a| a.run.id.clone());
        let mut roots = run_id.map(|id| self.run_folders(&id)).unwrap_or_default();
        if roots.is_empty()
            && !from_session.is_empty()
            && let Some(cwd) = target_cwd(self, from, from_session)
        {
            roots.push(cwd);
        }
        if roots.is_empty() {
            return true;
        }
        for root in roots {
            let Ok(root) = std::path::Path::new(&root).canonicalize() else {
                return true;
            };
            if target.starts_with(root) {
                return false;
            }
        }
        true
    }

    pub(super) fn check_cross_folder(
        self: &std::sync::Arc<Self>,
        from: &str,
        from_session: &str,
        p: &Value,
        scope: &TaskScope,
    ) -> Result<CrossFolder, crate::proto::ErrorBody> {
        let requested = scope.target_path.as_deref();
        let canonical_target = requested.map(str::to_owned);
        let is_cross = match requested {
            Some(cwd) => self.outside_run_folders(from, from_session, cwd),
            None => !from_session.is_empty(),
        };
        if !is_cross {
            return Ok(CrossFolder {
                canonical_target,
                approved: None,
            });
        }
        let target = canonical_target
            .as_deref()
            .or(requested)
            .unwrap_or("unknown folder");
        let enabled = self
            .settings
            .locked()
            .get("agents.cross_workspace")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        if !enabled {
            return Err(err(
                "cross_workspace_disabled",
                "agents.cross_workspace is off; this hand-off did not start an agent or send content",
            ));
        }
        let mut approved = None;
        if self.caller_agent().is_some() {
            let mut params = p.clone();
            // The approval is scoped to this physical directory, including for existing
            // workers. Replacing a folder at the same pathname invalidates the grant.
            params["target_directory"] =
                json!({"path":canonical_target,"identity":scope.target_identity});
            if p["new"].is_object()
                && let Some(canonical) = &canonical_target
            {
                params["new"]["cwd"] = json!(canonical);
            }
            match self.pane_spawn_approval_id("agent.task", &params)? {
                crate::approvals::SpawnApproval::Spent(id) => approved = Some((self.clone(), id)),
                crate::approvals::SpawnApproval::Pending(request) => {
                    let kind = p["new"]["kind"].as_str().unwrap_or("profiled agent");
                    let selected = p["context"]["files"].as_array().map_or_else(
                        || {
                            usize::from(
                                p["context"]["files"]
                                    .as_str()
                                    .is_some_and(|s| !s.is_empty()),
                            )
                        },
                        |files| files.len(),
                    ) + usize::from(
                        p["context"]["notes"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()),
                    ) + usize::from(!p["context"]["git"].is_null())
                        + usize::from(p["context"]["recap"] == true);
                    return Err(err(
                        "approval_required",
                        format!(
                            "cross-folder hand-off needs the person's confirmation (request {request}): folder {target}, kind {kind}, task text and {selected} explicitly selected content item(s); retry the exact request after approval"
                        ),
                    ));
                }
            }
        }
        Ok(CrossFolder {
            canonical_target,
            approved,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Caller, with_caller};

    #[test]
    fn request_namespace_survives_mutable_grant_permissions() {
        let mut first = Caller::full();
        first.token = Some("stable-grant".into());
        first.scopes = vec!["task".into()];
        first.actions = Some(vec!["agent.task".into()]);
        let mut changed = first.clone();
        changed.scopes = vec!["control".into()];
        changed.actions = Some(vec!["agent.task".into(), "agent.read".into()]);
        let before = with_caller(Some(first), || task_request_scope("lead", "old-session"));
        let after = with_caller(Some(changed), || task_request_scope("lead", "new-session"));
        assert_eq!(before, after);
    }

    #[test]
    fn scope_capture_defers_git_root_until_the_authorized_resolution_step() {
        let rt = Runtime::new();
        let cwd =
            std::env::temp_dir().join(format!("seyal-task-scope-git-root-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&cwd);
        std::fs::create_dir_all(&cwd).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q", "--template="])
                .current_dir(&cwd)
                .status()
                .unwrap()
                .success()
        );
        let params = json!({"new":{"cwd":cwd},"access":"read"});
        let mut scope = rt.task_scope("", "", &params).unwrap();
        let canonical = cwd.canonicalize().unwrap();
        assert_eq!(scope.repo, None);
        assert_eq!(scope.folder.as_deref(), canonical.to_str());
        assert_eq!(
            scope.target_identity,
            physical_identity(canonical.to_str().unwrap())
        );

        rt.resolve_task_repo(&params, &mut scope).unwrap();
        assert!(scope.repo.is_some());
        assert_eq!(scope.folder, scope.repo);
    }
}
