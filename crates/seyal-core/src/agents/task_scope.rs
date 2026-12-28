//! Canonical folder scope checks for cross-folder agent task hand-offs.

use serde_json::{Value, json};

use crate::runtime::{Runtime, err};
use crate::sync::LockExt;

pub(super) fn task_request_fingerprint(p: &Value) -> String {
    let mut request = p.clone();
    if let Some(object) = request.as_object_mut() {
        object.remove("request_id");
    }
    let bytes = serde_json::to_vec(&request).unwrap_or_default();
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn task_request_scope(from: &str, session: &str) -> String {
    let authority = serde_json::to_vec(&crate::access::current()).unwrap_or_default();
    use sha2::{Digest, Sha256};
    let mut bytes = authority;
    bytes.extend_from_slice(format!("\0{from}\0{session}").as_bytes());
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) struct CrossFolder {
    pub canonical_target: Option<String>,
    pub confirmed: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct TaskScope {
    /// Canonical owning repository or non-Git folder.
    pub folder: Option<String>,
    pub repo: Option<String>,
    pub read_only: bool,
    pub separate_worktree: bool,
    pub share: bool,
}

impl Runtime {
    pub(super) fn task_scope(
        &self,
        from: &str,
        p: &Value,
    ) -> Result<TaskScope, crate::proto::ErrorBody> {
        let access = p["access"].as_str().unwrap_or("write");
        if !matches!(access, "read" | "write") {
            return Err(err("invalid_params", "access is read or write"));
        }
        if !p["share"].is_null() && !p["share"].is_boolean() {
            return Err(err("invalid_params", "share is true or false"));
        }
        let separate_worktree = p["worktree"] == true;
        if !p["worktree"].is_null() && !p["worktree"].is_boolean() {
            return Err(err("invalid_params", "worktree is true or false"));
        }
        if separate_worktree && !p["new"].is_object() {
            return Err(err("invalid_params", "worktree:true requires a new agent"));
        }
        let requested = p["new"]["cwd"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| p["new"]["worktree"]["repo"].as_str().map(str::to_owned))
            .or_else(|| {
                p["to"]
                    .as_str()
                    .and_then(|name| self.x_session(name).ok())
                    .and_then(|session| self.get(&session).ok())
                    .and_then(|session| crate::runtime::state::verified_cwd(&session))
            })
            .or_else(|| {
                p["thread"].as_str().and_then(|id| {
                    self.x_team(|i| {
                        i.tasks
                            .get(id)
                            .and_then(|t| t.ext.as_ref())
                            .and_then(|e| e.cwd.clone())
                    })
                })
            })
            .or_else(|| {
                self.x_session(from)
                    .ok()
                    .and_then(|session| self.get(&session).ok())
                    .and_then(|session| crate::runtime::state::verified_cwd(&session))
            })
            .or_else(|| {
                crate::pane_spawn::origin_session()
                    .or_else(|| {
                        let focused = {
                            let model = self.model.locked();
                            model
                                .workspaces
                                .get(model.active_workspace)
                                .and_then(|w| w.tabs.get(w.active_tab))
                                .and_then(|tab| tab.focus.clone())
                        };
                        focused.and_then(|pane| self.pane_session(&pane))
                    })
                    .and_then(|session| self.get(&session).ok())
                    .and_then(|session| crate::runtime::state::verified_cwd(&session))
            });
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
        let repo = crate::vcs::root_of(&canonical)
            .ok()
            .map(|path| path.canonicalize().unwrap_or(path));
        let folder = repo.as_ref().unwrap_or(&canonical).display().to_string();
        Ok(TaskScope {
            folder: Some(folder),
            repo: repo.map(|path| path.display().to_string()),
            read_only: access == "read",
            separate_worktree,
            share: p["share"] == true,
        })
    }

    fn outside_run_folders(&self, from: &str, requested: &str) -> bool {
        let Ok(target) = std::path::Path::new(requested).canonicalize() else {
            return true;
        };
        let run_id = self.agents.locked().get(from).map(|a| a.run.id.clone());
        let mut roots = run_id.map(|id| self.run_folders(&id)).unwrap_or_default();
        if roots.is_empty()
            && let Ok(session) = self.x_session(from)
            && let Ok(agent) = self.get(&session)
            && let Some(cwd) = crate::runtime::state::verified_cwd(&agent)
        {
            roots.push(cwd);
        }
        if roots.is_empty() {
            let source_session = crate::pane_spawn::origin_session().or_else(|| {
                let focused = {
                    let model = self.model.locked();
                    model
                        .workspaces
                        .get(model.active_workspace)
                        .and_then(|w| w.tabs.get(w.active_tab))
                        .and_then(|tab| tab.focus.clone())
                };
                focused.and_then(|pane| self.pane_session(&pane))
            });
            if let Some(session) = source_session
                && let Ok(agent) = self.get(&session)
                && let Some(cwd) = crate::runtime::state::verified_cwd(&agent)
            {
                roots.push(cwd);
            }
        }
        roots.into_iter().all(|root| {
            std::path::Path::new(&root)
                .canonicalize()
                .is_ok_and(|root| !target.starts_with(root))
        })
    }

    pub(super) fn check_cross_folder(
        self: &std::sync::Arc<Self>,
        from: &str,
        p: &Value,
    ) -> Result<CrossFolder, crate::proto::ErrorBody> {
        let requested = p["new"]["cwd"].as_str();
        let canonical_target = requested
            .and_then(|cwd| std::path::Path::new(cwd).canonicalize().ok())
            .map(|path| path.display().to_string());
        let is_cross = requested.is_some_and(|cwd| self.outside_run_folders(from, cwd));
        if !is_cross {
            return Ok(CrossFolder {
                canonical_target,
                confirmed: false,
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
        let mut confirmed = false;
        if self.caller_agent().is_some() {
            let mut params = p.clone();
            if let Some(canonical) = &canonical_target {
                params["new"]["cwd"] = json!(canonical);
            }
            match self.pane_spawn_approval_id("agent.task", &params)? {
                crate::approvals::SpawnApproval::Spent(_) => confirmed = true,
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
            confirmed,
        })
    }
}
