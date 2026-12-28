//! The per-root limits a task takes a place under (depth, children, parallel turns) and the
//! root of an agent tree.

use crate::sync::LockExt;
use std::sync::Arc;

use serde_json::Value;

use super::task_scope::TaskScope;
use super::{now_ms, task::TaskExt, team::Task};
use crate::runtime::{Runtime, err};

impl Runtime {
    pub(super) fn root_of(&self, name: &str) -> String {
        let a = self.agents.locked();
        let mut cur = name.to_string();
        for _ in 0..32 {
            match a.get(&cur).and_then(|x| x.parent.clone()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur
    }

    /// Takes a place under the limits of the caller's root (AGT-070: depth, children and parallel
    /// turns, all per root) by inserting a placeholder record in the same step as the count, so
    /// two calls cannot both pass on the last free place. Waiting tasks count. Over a limit the
    /// answer is `approval_required` naming the request, unless a person's earlier yes for exactly
    /// this call is spent now. Returns the task id and the request whose yes was spent, if any.
    pub(super) fn reserve_task(
        self: &Arc<Self>,
        reservation: Reservation<'_>,
    ) -> Result<(String, Option<String>, bool), crate::proto::ErrorBody> {
        let Reservation {
            from,
            from_session,
            enforce,
            creates,
            depth,
            p,
            request,
            scope,
        } = reservation;
        let max_depth = self.setting_u64("agents.spawn_max_depth", 2) as usize;
        let max_children = self.setting_u64("agents.spawn_max_children", 4) as usize;
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let root = self.root_of(from);
        let lead_working_folder = if root == from {
            let lead = self.agents.locked().get(from).map(|agent| {
                (
                    agent.session.clone(),
                    agent.last_display_state == crate::agent::State::Working,
                )
            });
            lead.and_then(|(session, working)| {
                working.then(|| {
                    self.get(&session)
                        .ok()
                        .and_then(|session| crate::runtime::state::verified_cwd(&session))
                })
            })
            .flatten()
            .and_then(|cwd| std::path::Path::new(&cwd).canonicalize().ok())
            .map(|path| {
                crate::vcs::root_of(&path)
                    .ok()
                    .unwrap_or(path)
                    .display()
                    .to_string()
            })
        } else {
            None
        };
        let mut live_sessions: Vec<(String, String, String)> = self
            .agents
            .locked()
            .values()
            .filter(|agent| {
                matches!(
                    agent.last_display_state,
                    crate::agent::State::Working | crate::agent::State::Blocked
                )
            })
            .map(|agent| {
                (
                    agent.name.clone(),
                    agent.session.clone(),
                    agent.run.id.clone(),
                )
            })
            .collect();
        live_sessions.sort();
        let live_writer_folders: Vec<(String, String, String, Option<String>)> = live_sessions
            .iter()
            .cloned()
            .map(|(name, session, run)| {
                let folder = self
                    .get(&session)
                    .ok()
                    .and_then(|session| crate::runtime::state::verified_cwd(&session))
                    .and_then(|cwd| std::path::Path::new(&cwd).canonicalize().ok())
                    .map(|path| {
                        crate::vcs::root_of(&path)
                            .ok()
                            .unwrap_or(path)
                            .display()
                            .to_string()
                    });
                (name, session, run, folder)
            })
            .collect();
        // A tool in a pane is already held to children and depth (and asked about them once) by
        // the pane-spawn gate that wraps its call; asking again would spend one yes twice.
        let creates_limits = creates && crate::pane_spawn::origin().is_none();
        let target_binding = p["to"]
            .as_str()
            .and_then(|name| {
                self.x_session(name)
                    .ok()
                    .map(|session| (name.to_owned(), session))
            })
            .or_else(|| {
                p["thread"].as_str().and_then(|id| {
                    self.x_team(|i| {
                        i.tasks
                            .get(id)
                            .map(|t| (t.child.clone(), t.child_session.clone()))
                    })
                })
            });
        let place = |rt: &Runtime,
                     check: Option<(usize, usize, usize)>|
         -> Result<(String, bool), String> {
            let agents = rt.agents.locked();
            rt.x_team(|i| {
                let mut current_live: Vec<(String, String, String)> = agents
                    .values()
                    .filter(|agent| {
                        matches!(
                            agent.last_display_state,
                            crate::agent::State::Working | crate::agent::State::Blocked
                        )
                    })
                    .map(|agent| (agent.name.clone(), agent.session.clone(), agent.run.id.clone()))
                    .collect();
                current_live.sort();
                if current_live != live_sessions {
                    return Err(
                        "shared_writer: live agent activity changed during admission; retry this call"
                            .to_string(),
                    );
                }
                if let Some((request_id, scope, fingerprint)) = request
                    && let Some((id, t)) = i.tasks.iter().find(|(_, t)| t.ext.as_ref().is_some_and(|e| {
                        e.request_id.as_deref() == Some(request_id) && e.request_scope.as_deref() == Some(scope)
                    })) {
                        let matches = t.ext.as_ref().and_then(|e| e.request_fingerprint.as_deref()) == Some(fingerprint);
                        return if matches { Ok((id.clone(), true)) } else {
                            Err(format!("request_id {request_id} was already used for different arguments"))
                        };
                }
                if i.tasks.len() >= super::orch::MAX_TASKS {
                    super::task_table::evict_finished(i);
                }
                let active = |t: &Task| matches!(t.status.as_str(),
                    "reserving" | "waiting" | "queued" | "running" | "blocked" | "needs_attention" | "cancel_requested" | "uncertain" | "suspended" | "orphaned");
                let owns_writer = |t: &Task| t.ext.as_ref().is_none_or(|e| {
                    !e.access_read && !e.finished && t.delivery != "not_sent"
                });
                let has_writer = i.tasks.values().any(|t| {
                    if !owns_writer(t) { return false; }
                    if target_binding.as_ref().is_some_and(|(name,session)| t.child == *name && t.child_session == *session) { return false; }
                    let Some(ext) = t.ext.as_ref() else { return true; };
                    if ext.access_read { return false; }
                    match (&scope.folder, &ext.folder) {
                        (Some(folder), Some(existing)) => folder == existing,
                        // An older reservation or delivery with no trustworthy folder owns an
                        // unknown slot until it settles. Do not infer that it is harmless.
                        _ => true,
                    }
                });
                let has_live_writer = live_writer_folders.iter().any(|(name, session, _run, folder)| {
                    if (name == from && session == from_session)
                        || target_binding.as_ref().is_some_and(|(target,target_session)| name == target && session == target_session) { return false; }
                    let read_assignment = i.tasks.values().any(|task| active(task)
                        && task.child == *name && task.child_session == *session
                        && task.ext.as_ref().is_some_and(|ext| ext.access_read && ext.submission.is_some()));
                    if read_assignment { return false; }
                    match (&scope.folder, folder) {
                        (Some(candidate), Some(existing)) => candidate == existing,
                        _ => true,
                    }
                });
                if !scope.read_only && (has_writer || has_live_writer) && !scope.share && !scope.separate_worktree {
                    return Err("shared_writer: another task may write in this folder; retry with access:\"read\", worktree:true, or share:true".to_string());
                }
                if i.tasks.len() >= super::orch::MAX_TASKS {
                    return Err("busy: too many live tasks".to_string());
                }
                if let Some((max_depth, max_children, max_parallel)) = check {
                    let in_root = |t: &Task| t.ext.as_ref().is_some_and(|e| e.root == root);
                    let parallel = i
                        .tasks
                        .values()
                        .filter(|t| {
                            in_root(t)
                                && matches!(
                                    t.status.as_str(),
                                    "reserving" | "waiting" | "queued" | "running" | "blocked" | "needs_attention" | "cancel_requested"
                                        | "uncertain" | "suspended"
                                )
                        })
                        .count();
                    // Agents below the root (any depth), plus places reserved for ones being started.
                    let below = agents
                        .values()
                        .filter(|a| {
                            let mut cur = a.parent.clone();
                            for _ in 0..32 {
                                match cur {
                                    Some(c) if c == root => return true,
                                    Some(c) => cur = agents.get(&c).and_then(|x| x.parent.clone()),
                                    None => return false,
                                }
                            }
                            false
                        })
                        .count()
                        + i.tasks
                            .values()
                            .filter(|t| matches!(t.status.as_str(), "reserving" | "uncertain") && t.child.is_empty() && in_root(t) && t.ext.as_ref().is_some_and(|e| e.created))
                            .count();
                    if creates_limits && depth > max_depth {
                        return Err(format!("depth {depth} exceeds agents.spawn_max_depth ({max_depth})"));
                    }
                    if creates_limits && below >= max_children {
                        return Err(format!(
                            "{root} already has {below} agents below it (agents.spawn_max_children is {max_children})"
                        ));
                    }
                    if parallel >= max_parallel {
                        return Err(format!(
                            "{parallel} turns already run under {root} (agents.max_parallel_turns is {max_parallel})"
                        ));
                    }
                }
                i.next_task += 1;
                let id = format!("t{}", i.next_task);
                let writer_warning = !scope.read_only && !scope.share && !scope.separate_worktree
                    && scope.folder.as_ref().is_some_and(|folder| Some(folder) == lead_working_folder.as_ref())
                    && i.writer_warnings.insert(scope.folder.clone().unwrap_or_default());
                i.tasks.insert(
                    id.clone(),
                    Task {
                        parent: from.into(),
                        child: String::new(),
                        parent_session: from_session.into(),
                        child_session: String::new(),
                        depth,
                        status: "reserving".into(),
                        result: None,
                        created_ms: now_ms(),
                        summary: String::new(),
                        delivery: "reserving".into(),
                        kind: "task",
                        ext: Some(Box::new(TaskExt {
                            root: root.clone(),
                            created: creates,
                            request_id: request.map(|x| x.0.to_string()),
                            request_scope: request.map(|x| x.1.to_string()),
                            request_fingerprint: request.map(|x| x.2.to_string()),
                            folder: if scope.separate_worktree { None } else { scope.folder.clone() },
                            access_read: scope.read_only,
                            shared_writer: scope.share,
                            mixed_changes: has_writer || has_live_writer
                                || scope.folder.as_ref().is_some_and(|folder| Some(folder) == lead_working_folder.as_ref()),
                            writer_warning,
                            requested_target: p["to"].as_str().map(String::from)
                                .or_else(|| p["thread"].as_str().map(|x| format!("thread:{x}")))
                                .or_else(|| p["new"].is_object().then(|| format!("new:{}:{}",
                                    p["new"]["kind"].as_str().or_else(|| p["new"]["name"].as_str()).unwrap_or("agent"),
                                    p["new"]["cwd"].as_str().unwrap_or("default cwd")))),
                            ..Default::default()
                        })),
                    },
                );
                Ok((id, false))
            })
        };
        // Inside a call a person's yes already covered (the pane-spawn gate asked and spent it), the
        // limits are not asked about a second time.
        let covered = crate::pane_spawn::call_was_approved();
        let limits = (enforce && !covered).then_some((max_depth, max_children, max_parallel));
        match place(self, limits) {
            // A yes the pane-spawn gate spent is given back by the gate itself.
            Ok((id, replay)) => Ok((id, None, replay)),
            Err(why) if why.starts_with("shared_writer:") => Err(err("shared_writer", why.trim_start_matches("shared_writer: ").to_string())),
            Err(why) if why.starts_with("busy:") => Err(err("busy", why)),
            Err(why) if why.starts_with("request_id ") => Err(err("request_conflict", why)),
            Err(why) => match self.pane_spawn_approval_id("agent.task", p)? {
                crate::approvals::SpawnApproval::Spent(yes) => match place(self, None) {
                    Ok((id, replay)) => Ok((id, Some(yes), replay)),
                    Err(w) => {
                        // Nothing was taken: the yes is still the person's.
                        self.pane_spawn_refund(&yes);
                        Err(err("busy", w))
                    }
                },
                crate::approvals::SpawnApproval::Pending(request) => Err(err(
                    "approval_required",
                    format!(
                        "agent.task: {why}; ask the person to approve request {request}, then repeat the same call (it is not queued)"
                    ),
                )),
            },
        }.and_then(|(id, spent, replay)| {
            if replay { return Ok((id, spent, true)); }
            if let Err(why) = self.persist_task_checked(&id) {
                self.x_team(|i| { i.tasks.remove(&id); });
                if let Some(yes) = &spent { self.pane_spawn_refund(yes); }
                return Err(err("persistence_unavailable", format!("task was not admitted because durable intent could not be synced: {why}")));
            }
            Ok((id, spent, false))
        })
    }
}

pub(super) struct Reservation<'a> {
    pub from: &'a str,
    pub from_session: &'a str,
    pub enforce: bool,
    pub creates: bool,
    pub depth: usize,
    pub p: &'a Value,
    pub request: Option<(&'a str, &'a str, &'a str)>,
    pub scope: &'a TaskScope,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uncertain_launch_keeps_its_parallel_reservation() {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key": "agents.max_parallel_turns", "value": 1, "confirm": true}),
        )
        .unwrap();
        let scope = TaskScope {
            read_only: true,
            ..Default::default()
        };
        let (id, _, replay) = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: true,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: None,
                scope: &scope,
            })
            .unwrap();
        assert!(!replay);
        rt.x_team(|i| {
            let t = i.tasks.get_mut(&id).unwrap();
            t.status = "uncertain".into();
            t.child = "possible-writer".into();
        });
        let denied = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: true,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: None,
                scope: &scope,
            })
            .unwrap_err();
        assert_eq!(denied.code, "approval_required", "{}", denied.message);
    }

    #[test]
    fn writer_reservations_are_atomic_and_read_does_not_release_them() {
        let rt = Runtime::new();
        let call = |scope: &TaskScope| {
            rt.reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: None,
                scope,
            })
        };
        let first = TaskScope {
            folder: Some("/owner/repo".into()),
            ..Default::default()
        };
        call(&first).unwrap();
        let second = TaskScope {
            folder: Some("/owner/repo".into()),
            ..Default::default()
        };
        let denied = call(&second).unwrap_err();
        assert_eq!(denied.code, "shared_writer");
        assert!(denied.message.contains("access:\"read\""));
        let reader = TaskScope {
            folder: Some("/owner/repo".into()),
            read_only: true,
            ..Default::default()
        };
        call(&reader).unwrap();
        assert_eq!(call(&second).unwrap_err().code, "shared_writer");
        let shared = TaskScope {
            folder: Some("/owner/repo".into()),
            share: true,
            ..Default::default()
        };
        let (id, _, _) = call(&shared).unwrap();
        assert!(rt.x_team(|i| i.tasks[&id].ext.as_ref().unwrap().mixed_changes));
    }

    #[test]
    fn simultaneous_writer_admission_has_one_winner() {
        let rt = Arc::new(Runtime::new());
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for _ in 0..2 {
            let rt = rt.clone();
            let barrier = barrier.clone();
            workers.push(std::thread::spawn(move || {
                let scope = TaskScope {
                    folder: Some("/owner/repo".into()),
                    ..Default::default()
                };
                barrier.wait();
                rt.reserve_task(Reservation {
                    from: "lead",
                    from_session: "",
                    enforce: false,
                    creates: true,
                    depth: 1,
                    p: &json!({}),
                    request: None,
                    scope: &scope,
                })
            }));
        }
        barrier.wait();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|r| r.as_ref().is_err_and(|e| e.code == "shared_writer"))
                .count(),
            1
        );
    }

    #[test]
    fn unknown_and_orphaned_writer_ownership_fails_closed() {
        let rt = Runtime::new();
        let unknown = TaskScope::default();
        let (id, _, _) = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: None,
                scope: &unknown,
            })
            .unwrap();
        rt.x_team(|i| i.tasks.get_mut(&id).unwrap().status = "orphaned".into());
        let other = TaskScope {
            folder: Some("/different/checkout".into()),
            ..Default::default()
        };
        let denied = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: None,
                scope: &other,
            })
            .unwrap_err();
        assert_eq!(denied.code, "shared_writer");
    }
}
