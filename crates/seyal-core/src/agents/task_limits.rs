//! The per-root limits a task takes a place under (depth, children, parallel turns) and the
//! root of an agent tree.

use crate::sync::LockExt;
use std::sync::Arc;

use serde_json::Value;

use super::task_scope::{TaskScope, task_legacy_request_key, task_request_key};
use super::{
    now_ms,
    task::{ExpectedSourceIdentity, TaskExt},
    team::{Task, TeamState},
};
use crate::runtime::{Runtime, err};

type Folder = (String, Option<(u64, u64)>);

#[cfg(test)]
type AdmissionHook = Box<dyn FnOnce() + Send>;

#[cfg(test)]
static ADMISSION_HOOK: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<usize, AdmissionHook>>,
> = std::sync::OnceLock::new();

#[cfg(test)]
fn run_admission_hook(rt: &Arc<Runtime>) {
    let owner = Arc::as_ptr(rt) as usize;
    let hook = ADMISSION_HOOK
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .ok()
        .and_then(|mut hooks| hooks.remove(&owner));
    if let Some(hook) = hook {
        hook();
    }
}

#[cfg(test)]
pub(super) fn set_admission_hook(rt: &Arc<Runtime>, hook: impl FnOnce() + Send + 'static) {
    if let Ok(mut hooks) = ADMISSION_HOOK
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
    {
        hooks.insert(Arc::as_ptr(rt) as usize, Box::new(hook));
    }
}

#[derive(Debug)]
enum PlacementError {
    Resample,
    StaleSource,
    MissingTask(String),
    Message(String),
}

impl From<String> for PlacementError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for PlacementError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

impl std::fmt::Display for PlacementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Resample => f.write_str("live agent activity changed during admission"),
            Self::StaleSource => f.write_str("handover source changed after review"),
            Self::MissingTask(id) => write!(f, "no task {id}"),
            Self::Message(message) => f.write_str(message),
        }
    }
}

fn source_identity_matches(
    expected: &ExpectedSourceIdentity,
    agents: &std::collections::HashMap<String, crate::agent::Agent>,
    team: &TeamState,
) -> bool {
    let Some(agent) = agents.get(&expected.agent) else {
        return false;
    };
    if agent.pane.as_deref() != Some(expected.pane.as_str())
        || agent.session != expected.session
        || agent.run.id != expected.run_id
        || agent.submission_generation != expected.submission_generation
    {
        return false;
    }
    let latest = team
        .tasks
        .iter()
        .filter(|(_, task)| {
            task.child == expected.agent
                && task.child_session == expected.session
                && task.status == "done"
                && task.delivery == "delivered"
                && task.ext.as_ref().is_some_and(|ext| {
                    ext.correlate_reply
                        && ext.run_id.as_deref() == Some(expected.run_id.as_str())
                        && ext.submission == Some(expected.submission_generation)
                        && matches!(
                            ext.source.as_str(),
                            "acp" | "hook" | "transcript" | "screen" | "result"
                        )
                })
                && task
                    .result
                    .as_ref()
                    .is_some_and(|(text, _)| !text.trim().is_empty())
        })
        .max_by_key(|(id, task)| {
            (
                task.result.as_ref().map_or(0, |(_, at)| *at),
                task.created_ms,
                (*id).clone(),
            )
        });
    match (expected.reply_task.as_deref(), latest) {
        (None, None) => expected.reply_source == "unavailable" && expected.reply_digest.is_none(),
        (Some(expected_task), Some((task_id, task))) => {
            let Some(ext) = task.ext.as_ref() else {
                return false;
            };
            let Some((text, _)) = task.result.as_ref() else {
                return false;
            };
            task_id == expected_task
                && ext.source == expected.reply_source
                && expected.reply_digest.as_deref()
                    == Some(crate::work::sha256_hex(text.as_bytes()).as_str())
        }
        _ => false,
    }
}

fn live_folder(rt: &Runtime, name: &str, session: &str) -> Option<Folder> {
    let cwd = super::task_scope::target_cwd(rt, name, session)?;
    let path = std::path::Path::new(&cwd).canonicalize().ok()?;
    let owner = crate::vcs::root_of(&path).ok().unwrap_or(path);
    let folder = owner.display().to_string();
    let identity = super::task_scope::physical_identity(&folder);
    Some((folder, identity))
}

fn folders_overlap(
    a: Option<&str>,
    aid: Option<(u64, u64)>,
    b: Option<&str>,
    bid: Option<(u64, u64)>,
) -> bool {
    if aid.is_some() && aid == bid {
        return true;
    }
    let (Some(a), Some(b)) = (a, b) else {
        return true;
    };
    let a = std::path::Path::new(a);
    let b = std::path::Path::new(b);
    if a == b || a.starts_with(b) || b.starts_with(a) {
        // Equal paths with a changed inode indicate replacement while the reservation lived.
        return true;
    }
    if aid.is_some() && bid.is_some() {
        return false;
    }
    // Missing physical identity is not evidence that different-looking paths are unrelated.
    true
}

fn same_worker(task: &Task, name: &str, session: &str, run: &str, submission: u64) -> bool {
    task.child == name
        && task.child_session == session
        && task.ext.as_ref().is_some_and(|ext| {
            ext.run_id.as_deref() == Some(run) && ext.submission == Some(submission)
        })
}

fn exact_read_assignment<'a>(
    mut tasks: impl Iterator<Item = &'a Task>,
    name: &str,
    session: &str,
    run: &str,
    submission: u64,
) -> bool {
    tasks.any(|task| {
        matches!(
            task.status.as_str(),
            "running" | "blocked" | "needs_attention" | "cancel_requested" | "result_ready"
        ) && task.ext.as_ref().is_some_and(|ext| {
            ext.access_read
                && same_worker(task, name, session, run, submission)
                && ext.submission == Some(submission)
        })
    })
}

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
        self.reserve_task_attempt(reservation, 0)
    }

    fn reserve_task_attempt(
        self: &Arc<Self>,
        reservation: Reservation<'_>,
        attempt: u8,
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
        let expected_source_identity =
            ExpectedSourceIdentity::parse(&p["expected_source_identity"])?;
        let max_depth = self.setting_u64("agents.spawn_max_depth", 2) as usize;
        let max_children = self.setting_u64("agents.spawn_max_children", 4) as usize;
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let root = self.root_of(from);
        let lead_identity = {
            let agents = self.agents.locked();
            agents.get(&root).and_then(|agent| {
                matches!(
                    agent.last_display_state,
                    crate::agent::State::Working | crate::agent::State::Blocked
                )
                .then(|| {
                    (
                        agent.name.clone(),
                        agent.session.clone(),
                        agent.run.id.clone(),
                    )
                })
            })
        };
        let lead = lead_identity.map(|(name, session, run)| {
            let folder = live_folder(self, &name, &session);
            (name, session, run, folder)
        });
        let lead_working_folder = lead.as_ref().and_then(|(_, _, _, folder)| folder.clone());
        let mut live_sessions: Vec<(String, String, String, u64)> = self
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
                    agent.submission_generation,
                )
            })
            .collect();
        live_sessions.sort();
        let live_writer_folders: Vec<(String, String, String, u64, Option<Folder>)> = live_sessions
            .iter()
            .cloned()
            .map(|(name, session, run, submission)| {
                let folder = live_folder(self, &name, &session);
                (name, session, run, submission, folder)
            })
            .collect();
        let admission_sessions: Vec<(String, String, String, u64)> = {
            let agents = self.agents.locked();
            agents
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
                        agent.submission_generation,
                    )
                })
                .collect()
        };
        let admission_live: Vec<(String, String, String, u64, Option<Folder>)> = admission_sessions
            .into_iter()
            .map(|(name, session, run, submission)| {
                let folder = live_folder(self, &name, &session);
                (name, session, run, submission, folder)
            })
            .collect();
        let lead_working_folder = admission_live
            .iter()
            .find(|(name, _, _, _, _)| name == &root)
            .and_then(|(_, _, _, _, folder)| folder.clone())
            .or(lead_working_folder);
        // A tool in a pane is already held to children and depth (and asked about them once) by
        // the pane-spawn gate that wraps its call; asking again would spend one yes twice.
        let creates_limits = creates && crate::pane_spawn::origin().is_none();
        let candidate_identity = scope
            .folder
            .as_deref()
            .and_then(super::task_scope::physical_identity);
        let place = |rt: &Runtime,
                     check: Option<(usize, usize, usize)>|
         -> Result<(String, bool), PlacementError> {
            // Resolve the verified OS CWD and its physical identity immediately before taking
            // the admission locks. The locked phase below checks the exact agent incarnation
            // and reply; it never performs filesystem IO.
            let source_directory_matches =
                expected_source_identity.as_ref().is_none_or(|expected| {
                    let current =
                        super::task_scope::target_cwd(rt, &expected.agent, &expected.session);
                    current.as_deref() == Some(expected.source_cwd.as_str())
                        && current
                            .as_deref()
                            .and_then(super::task_scope::physical_identity)
                            == Some(expected.source_directory_identity)
                });
            let agents = rt.agents.locked();
            rt.x_team(|i| {
                if !source_directory_matches || expected_source_identity
                    .as_ref()
                    .is_some_and(|expected| !source_identity_matches(expected, &agents, i))
                {
                    return Err(PlacementError::StaleSource);
                }
                if i.task_erase_in_progress {
                    return Err("persistence_unavailable: task history is being erased".into());
                }
                if i.request_store_untrusted {
                    return Err("persistence_unavailable: task request receipts need repair".into());
                }
                if i.task_sequence_untrusted {
                    return Err("persistence_unavailable: durable task identity sequence needs repair".into());
                }
                let mut current_live: Vec<(String, String, String, u64)> = agents
                    .values()
                    .filter(|agent| {
                        matches!(
                            agent.last_display_state,
                            crate::agent::State::Working | crate::agent::State::Blocked
                        )
                    })
                        .map(|agent| (agent.name.clone(), agent.session.clone(), agent.run.id.clone(), agent.submission_generation))
                    .collect();
                current_live.sort();
                let unseen_live_race = !scope.read_only && current_live.iter().any(|binding| {
                    !live_sessions.contains(binding)
                        && !admission_live.iter().any(|(name, session, run, submission, _)| {
                            (name, session, run, submission) == (&binding.0, &binding.1, &binding.2, &binding.3)
                        })
                        && !exact_read_assignment(
                            i.tasks.values(),
                            &binding.0,
                            &binding.1,
                            &binding.2,
                            binding.3,
                        )
                        && binding.0 != root
                });
                let changed_overlapping_live_writer = !scope.read_only
                    && (live_writer_folders.iter().any(|(name, session, run, submission, folder)| {
                        let binding = (name.clone(), session.clone(), run.clone(), *submission);
                        if current_live.contains(&binding)
                            || lead.as_ref().is_some_and(|(lead_name, lead_session, _, _)| name == lead_name && session == lead_session)
                        { return false; }
                        let Some((existing, identity)) = folder else { return true };
                        folders_overlap(scope.folder.as_deref(), candidate_identity, Some(existing), *identity)
                    }) || admission_live.iter().any(|(name, session, run, submission, folder)| {
                        let binding = (name.clone(), session.clone(), run.clone(), *submission);
                        if live_sessions.contains(&binding) || current_live.contains(&binding)
                            || lead.as_ref().is_some_and(|(lead_name, lead_session, _, _)| name == lead_name && session == lead_session)
                        { return false; }
                        let Some((existing, identity)) = folder else { return true };
                        folders_overlap(scope.folder.as_deref(), candidate_identity, Some(existing), *identity)
                    }));
                if unseen_live_race || changed_overlapping_live_writer {
                    return Err(PlacementError::Resample);
                }
                if let Some((request_id, scope, fingerprint)) = request {
                    let key = task_request_key(scope, request_id);
                    let legacy_key = task_legacy_request_key(request_id);
                    if let Some(receipt) = i
                        .request_receipts
                        .get(&key)
                        .or_else(|| i.request_receipts.get(&legacy_key))
                    {
                        return if receipt.outcome == "pending" {
                            Err(format!("request_pending: request_id {request_id} admission is still pending durable sync").into())
                        } else if receipt.fingerprint == fingerprint {
                            Ok((receipt.task_id.clone(), true))
                        } else {
                            Err(format!("request_conflict: request_id {request_id} was already used for different arguments").into())
                        };
                    }
                    if i.request_receipts.len() >= super::task_model::MAX_REQUEST_RECEIPTS {
                        return Err("request_capacity: durable task request receipt capacity is full".into());
                    }
                }
                for task_id in p["after"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(p["context"]["results"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .chain(p["thread"].as_str())
                {
                    if !i.tasks.contains_key(task_id) {
                        return Err(PlacementError::MissingTask(task_id.to_owned()));
                    }
                }
                if i.task_eviction_syncing.is_some() {
                    return Err("busy: a task reservation is still syncing".into());
                }
                if i.tasks.len() > super::orch::MAX_TASKS {
                    return Err("busy: the task table is reconciling after a pinned reservation".into());
                }
                let incoming_named: std::collections::HashSet<String> = p["after"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(p["context"]["results"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .chain(p["thread"].as_str())
                    .map(str::to_owned)
                    .collect();
                let has_writer = i.tasks.iter().any(|(id, t)| {
                    if !super::task_table::writer_held(id, t) { return false; }
                    let Some(ext) = t.ext.as_ref() else { return true; };
                    folders_overlap(scope.folder.as_deref(), candidate_identity, ext.folder.as_deref(), ext.folder_identity)
                });
                let has_live_writer = admission_live.iter().any(|(name, session, run, submission, folder)| {
                    if name == &root || lead.as_ref().is_some_and(|(lead_name, lead_session, _, _)| name == lead_name && session == lead_session) { return false; }
                    let read_assignment = exact_read_assignment(i.tasks.values(), name, session, run, *submission);
                    if read_assignment { return false; }
                    let Some((existing, identity)) = folder else { return true };
                        folders_overlap(scope.folder.as_deref(), candidate_identity, Some(existing), *identity)
                });
                let lead_overlap = lead_working_folder.as_ref().is_some_and(|(folder, identity)| folders_overlap(
                    scope.folder.as_deref(), candidate_identity,
                    Some(folder), *identity));
                let unknown_lead_folder = lead.as_ref().is_some_and(|(_, _, _, folder)| folder.is_none());
                if !scope.read_only
                    && (has_writer || has_live_writer || unknown_lead_folder)
                    && !scope.share
                    && !scope.separate_worktree
                {
                    return Err("shared_writer: another task may write in this folder; retry with access:\"read\", worktree:true, or share:true".into());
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
                        return Err(format!("depth {depth} exceeds agents.spawn_max_depth ({max_depth})").into());
                    }
                    if creates_limits && below >= max_children {
                        return Err(format!(
                            "{root} already has {below} agents below it (agents.spawn_max_children is {max_children})"
                        ).into());
                    }
                    if parallel >= max_parallel {
                        return Err(format!(
                            "{parallel} turns already run under {root} (agents.max_parallel_turns is {max_parallel})"
                        ).into());
                    }
                }
                let next_task = i.next_task.checked_add(1).ok_or_else(|| {
                    PlacementError::Message("persistence_unavailable: durable task identity sequence is exhausted".into())
                })?;
                let eviction_syncing = i.tasks.len() >= super::orch::MAX_TASKS;
                if eviction_syncing {
                    let victim_count = super::task_table::eviction_plan(i, &incoming_named).len();
                    if i.tasks.len().saturating_sub(victim_count) >= super::orch::MAX_TASKS {
                        return Err("busy: too many live tasks".into());
                    }
                    // Keep all candidate rows until this reservation itself syncs. At most one
                    // admission may be over capacity while this exact id owns the syncing fence.
                }
                i.next_task = next_task;
                let id = format!("t{next_task}");
                if eviction_syncing {
                    i.task_eviction_syncing = Some(id.clone());
                }
                if let Some((request_id, scope, fingerprint)) = request {
                    i.request_receipts.insert(
                        task_request_key(scope, request_id),
                        super::task_model::RequestReceipt {
                            fingerprint: fingerprint.to_owned(),
                            task_id: id.clone(),
                            outcome: "pending".into(),
                            erased: false,
                        },
                    );
                }
                let writer_warning_key = candidate_identity
                    .map(|(dev, ino)| format!("physical:{dev}:{ino}"))
                    .or_else(|| scope.folder.clone())
                    .unwrap_or_default();
                let writer_warning = !scope.read_only && !scope.share && !scope.separate_worktree
                    && lead_overlap
                    && i.writer_warnings.insert(writer_warning_key);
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
                            folder_identity: if scope.separate_worktree { None } else { candidate_identity },
                            access_read: scope.read_only,
                            thread: p["thread"].as_str().map(str::to_owned),
                            after: p["after"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                            results: p["context"]["results"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                            writer_held: Some(!scope.read_only),
                            admission_pending: true,
                            shared_writer: scope.share,
                            mixed_changes: !scope.read_only && (has_writer || has_live_writer || lead_overlap),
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
        #[cfg(test)]
        run_admission_hook(self);
        match place(self, limits) {
            // A yes the pane-spawn gate spent is given back by the gate itself.
            Ok((id, replay)) => Ok((id, None, replay)),
            Err(PlacementError::Resample) if attempt < 2 => {
                self.reserve_task_attempt(
                    Reservation {
                        from,
                        from_session,
                        enforce,
                        creates,
                        depth,
                        p,
                        request,
                        scope,
                    },
                    attempt + 1,
                )
            }
            Err(PlacementError::Resample) => Err(err(
                "busy",
                "live agent activity kept changing during task admission; retry this call",
            )),
            Err(PlacementError::StaleSource) => Err(err(
                "stale_preview",
                "the hand-off source or its reviewed reply changed before admission",
            )),
            Err(PlacementError::MissingTask(id)) => Err(err(
                "not_found",
                format!("no task {id} (after and context.results name tasks)"),
            )),
            Err(PlacementError::Message(why)) if why.starts_with("persistence_unavailable:") => Err(err(
                "persistence_unavailable",
                why.trim_start_matches("persistence_unavailable: ").to_string(),
            )),
            Err(PlacementError::Message(why)) if why.starts_with("shared_writer:") => Err(err("shared_writer", why.trim_start_matches("shared_writer: ").to_string())),
            Err(PlacementError::Message(why)) if why.starts_with("busy:") => Err(err("busy", why)),
            Err(PlacementError::Message(why)) if why.starts_with("request_capacity:") => Err(err("request_capacity", why.trim_start_matches("request_capacity: ").to_string())),
            Err(PlacementError::Message(why)) if why.starts_with("request_pending:") => Err(err("persistence_unavailable", why.trim_start_matches("request_pending: ").to_string())),
            Err(PlacementError::Message(why)) if why.starts_with("request_conflict:") => Err(err("request_conflict", why.trim_start_matches("request_conflict: ").to_string())),
            Err(PlacementError::Message(why)) => match self.pane_spawn_approval_id("agent.task", p)? {
                crate::approvals::SpawnApproval::Spent(yes) => match place(self, None) {
                    Ok((id, replay)) => Ok((id, Some(yes), replay)),
                    Err(w) => {
                        // Nothing was taken: the yes is still the person's.
                        self.pane_spawn_refund(&yes);
                        Err(err("busy", w.to_string()))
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
                self.x_team(|i| {
                    i.tasks.remove(&id);
                    if i.task_eviction_syncing.as_deref() == Some(id.as_str()) {
                        i.task_eviction_syncing = None;
                    }
                    if let Some((request_id, scope, _)) = request {
                        let key = task_request_key(scope, request_id);
                        if i.request_receipts.get(&key).is_some_and(|receipt| {
                            receipt.task_id == id && receipt.outcome == "pending"
                        }) {
                            i.request_receipts.remove(&key);
                        }
                    }
                });
                if let Some(yes) = &spent { self.pane_spawn_refund(yes); }
                return Err(err("persistence_unavailable", format!("task was not admitted because durable intent could not be synced: {why}")));
            }
            // The durable reservation now contains its dependency edges. Recompute the plan
            // under Teamwork after the write so an await that pinned a victim meanwhile wins.
            self.x_team(|i| {
                if i.task_eviction_syncing.as_deref() == Some(id.as_str()) {
                    super::task_table::finish_reservation_eviction(i);
                    i.task_eviction_syncing = None;
                }
            });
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

    fn start_for_admission(rt: &Arc<Runtime>, name: &str, cwd: &std::path::Path) {
        let workspace = rt.call("workspace.create", json!({"name":name})).unwrap();
        rt.call(
            "agent.start",
            json!({"name":name,"kind":"worker","workspace":workspace["workspace"],"cwd":cwd,
                "placement":"tab","argv":["/bin/sh","-c","sleep 60"]}),
        )
        .unwrap();
    }

    fn finished_task(id: usize, held: bool) -> Task {
        Task {
            parent: "lead".into(),
            child: "worker".into(),
            parent_session: "lead-session".into(),
            child_session: "worker-session".into(),
            depth: 1,
            status: "done".into(),
            result: None,
            created_ms: id as u64,
            summary: String::new(),
            delivery: "delivered".into(),
            kind: "task",
            ext: Some(Box::new(TaskExt {
                finished: true,
                writer_held: Some(held),
                ..Default::default()
            })),
        }
    }

    fn reserve_read(
        rt: &Arc<Runtime>,
        p: &Value,
    ) -> Result<(String, Option<String>, bool), crate::proto::ErrorBody> {
        rt.reserve_task(Reservation {
            from: "lead",
            from_session: "lead-session",
            enforce: false,
            creates: false,
            depth: 1,
            p,
            request: None,
            scope: &TaskScope {
                read_only: true,
                ..Default::default()
            },
        })
    }

    #[test]
    fn full_admission_keeps_named_dependencies_and_the_new_row() {
        let rt = Runtime::new();
        let max = super::super::orch::MAX_TASKS;
        rt.x_team(|team| {
            for n in 0..max {
                team.tasks.insert(format!("t{n}"), finished_task(n, false));
            }
            team.next_task = max as u64;
        });
        let (id, _, replay) = reserve_read(
            &rt,
            &json!({"thread":"t2","after":["t0"],"context":{"results":["t1"]}}),
        )
        .unwrap();
        assert!(!replay);
        rt.x_team(|team| {
            assert!(team.tasks.contains_key("t0"));
            assert!(team.tasks.contains_key("t1"));
            assert!(team.tasks.contains_key("t2"));
            let task = team.tasks.get(&id).unwrap();
            let ext = task.ext.as_ref().unwrap();
            assert_eq!(ext.after, vec!["t0"]);
            assert_eq!(ext.results, vec!["t1"]);
            assert_eq!(ext.thread.as_deref(), Some("t2"));
            assert_eq!(team.tasks.len(), max * 3 / 4 + 1);
            assert!(team.task_eviction_syncing.is_none());
        });
    }

    #[test]
    fn a_full_table_without_evictable_history_fails_without_consuming_an_id() {
        let rt = Runtime::new();
        let max = super::super::orch::MAX_TASKS;
        rt.x_team(|team| {
            for n in 0..max {
                team.tasks.insert(format!("t{n}"), finished_task(n, true));
            }
            team.next_task = max as u64;
            team.orch
                .awaiting
                .push((1, None, (0..max).map(|n| format!("t{n}")).collect()));
        });
        let before = rt.x_team(|team| (team.tasks.len(), team.next_task));
        assert_eq!(reserve_read(&rt, &json!({})).unwrap_err().code, "busy");
        assert_eq!(rt.x_team(|team| (team.tasks.len(), team.next_task)), before);
        assert!(rt.x_team(|team| team.task_eviction_syncing.is_none()));
    }

    #[test]
    fn dependency_ids_are_rechecked_inside_reservation_before_allocating() {
        let rt = Runtime::new();
        let before = rt.x_team(|team| (team.tasks.len(), team.next_task));
        let error = reserve_read(
            &rt,
            &json!({"thread":"t1","after":["t2"],"context":{"results":["t3"]}}),
        )
        .unwrap_err();
        assert_eq!(error.code, "not_found");
        assert!(error.message.contains("t2"));
        assert_eq!(rt.x_team(|team| (team.tasks.len(), team.next_task)), before);
    }

    #[test]
    fn failed_durable_reservation_keeps_staged_victims_and_clears_its_fence() {
        let dir = std::env::temp_dir().join(format!(
            "seyal-task-eviction-fail-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        let max = super::super::orch::MAX_TASKS;
        rt.x_team(|team| {
            for n in 0..max {
                team.tasks.insert(format!("t{n}"), finished_task(n, false));
            }
            team.next_task = max as u64;
        });
        std::fs::create_dir_all(dir.join("runs/tasks.jsonl")).unwrap();
        let error = reserve_read(&rt, &json!({})).unwrap_err();
        assert_eq!(error.code, "persistence_unavailable", "{}", error.message);
        rt.x_team(|team| {
            assert_eq!(team.tasks.len(), max);
            assert!(team.tasks.contains_key("t0"));
            assert!(!team.tasks.contains_key(&format!("t{}", max + 1)));
            assert_eq!(team.next_task, max as u64 + 1, "ids stay monotonic");
            assert!(team.task_eviction_syncing.is_none());
        });
        let _ = rt.shutdown(std::time::Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn overfull_table_refuses_new_admission_until_pin_sweep() {
        let rt = Runtime::new();
        let max = super::super::orch::MAX_TASKS;
        rt.x_team(|team| {
            for n in 0..=max {
                team.tasks.insert(format!("t{n}"), finished_task(n, false));
            }
            team.next_task = max as u64 + 1;
        });
        let before = rt.x_team(|team| (team.tasks.len(), team.next_task));
        assert_eq!(reserve_read(&rt, &json!({})).unwrap_err().code, "busy");
        assert_eq!(rt.x_team(|team| (team.tasks.len(), team.next_task)), before);
    }

    fn set_working_on_snapshot(rt: Arc<Runtime>, name: &'static str) {
        let callback_rt = rt.clone();
        if let Some(agent) = rt.agents.locked().get_mut(name) {
            agent.last_display_state = crate::agent::State::Idle;
        }
        set_admission_hook(&rt, move || {
            if let Some(agent) = callback_rt.agents.locked().get_mut(name) {
                agent.last_display_state = crate::agent::State::Working;
            }
        });
    }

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
    fn same_key_reserves_once_and_returns_its_receipt_after_sync() {
        let rt = Runtime::new();
        let scope = TaskScope {
            read_only: true,
            ..Default::default()
        };
        let request = ("same-key", "stable-scope", "a".repeat(64));
        let reserve = || {
            rt.reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: Some((request.0, request.1, &request.2)),
                scope: &scope,
            })
        };
        let (original, _, replay) = reserve().unwrap();
        assert!(!replay);
        rt.x_team(|team| {
            let key = task_request_key(request.1, request.0);
            team.request_receipts.get_mut(&key).unwrap().outcome = "pending".into();
        });
        assert_eq!(reserve().unwrap_err().code, "persistence_unavailable");
        rt.x_team(|team| {
            let key = task_request_key(request.1, request.0);
            team.request_receipts.get_mut(&key).unwrap().outcome = "reserved".into();
        });
        let (retry, _, replay) = reserve().unwrap();
        assert_eq!(retry, original);
        assert!(replay);
        assert_eq!(rt.x_team(|team| team.tasks.len()), 1);
        rt.x_team(|team| {
            team.tasks.clear();
            let key = task_request_key(request.1, request.0);
            team.request_receipts.get_mut(&key).unwrap().erased = true;
        });
        let (archived, _, replay) = reserve().unwrap();
        assert_eq!(archived, original);
        assert!(replay);
        assert!(rt.x_team(|team| team.tasks.is_empty()));
        rt.x_team(|team| team.request_store_untrusted = true);
        let error = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: Some(("fresh-key", request.1, &request.2)),
                scope: &scope,
            })
            .unwrap_err();
        assert_eq!(error.code, "persistence_unavailable");
    }

    #[test]
    fn request_receipt_capacity_fails_before_a_task_is_reserved() {
        let rt = Runtime::new();
        rt.x_team(|team| {
            for n in 0..super::super::task_model::MAX_REQUEST_RECEIPTS {
                team.request_receipts.insert(
                    format!("{n:064x}"),
                    super::super::task_model::RequestReceipt {
                        fingerprint: "a".repeat(64),
                        task_id: format!("t{n}"),
                        outcome: "reserved".into(),
                        erased: false,
                    },
                );
            }
        });
        let scope = TaskScope {
            read_only: true,
            ..Default::default()
        };
        let fingerprint = "b".repeat(64);
        let denied = rt
            .reserve_task(Reservation {
                from: "lead",
                from_session: "",
                enforce: false,
                creates: true,
                depth: 1,
                p: &json!({}),
                request: Some(("new-key", "stable-scope", &fingerprint)),
                scope: &scope,
            })
            .unwrap_err();
        assert_eq!(denied.code, "request_capacity");
        assert_eq!(rt.x_team(|team| team.tasks.len()), 0);
    }

    #[test]
    fn simultaneous_writer_admission_has_one_winner() {
        let rt = Runtime::new();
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
    fn activity_change_resamples_and_allows_a_proven_disjoint_writer() {
        let live =
            std::env::temp_dir().join(format!("seyal-admission-live-{}", std::process::id()));
        let candidate =
            std::env::temp_dir().join(format!("seyal-admission-other-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&live);
        let _ = crate::test_support::remove_own(&candidate);
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&candidate).unwrap();
        let live = std::fs::canonicalize(live).unwrap();
        let candidate = std::fs::canonicalize(candidate).unwrap();
        let rt = Runtime::new();
        start_for_admission(&rt, "newly_working", &live);
        set_working_on_snapshot(rt.clone(), "newly_working");
        let scope = TaskScope {
            folder: Some(candidate.display().to_string()),
            ..Default::default()
        };
        let result = rt.reserve_task(Reservation {
            from: "lead",
            from_session: "",
            enforce: false,
            creates: true,
            depth: 1,
            p: &json!({}),
            request: None,
            scope: &scope,
        });
        assert!(
            result.is_ok(),
            "the retry observes unrelated work: {result:?}"
        );
        let _ = rt.call(
            "agent.close",
            json!({"agent":"newly_working","confirm":true}),
        );
        let _ = crate::test_support::remove_own(&live);
        let _ = crate::test_support::remove_own(&candidate);
    }

    #[test]
    fn activity_change_resamples_and_refuses_an_overlapping_writer() {
        let live =
            std::env::temp_dir().join(format!("seyal-admission-overlap-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&live);
        std::fs::create_dir_all(&live).unwrap();
        let live = std::fs::canonicalize(live).unwrap();
        let rt = Runtime::new();
        start_for_admission(&rt, "newly_working", &live);
        set_working_on_snapshot(rt.clone(), "newly_working");
        let scope = TaskScope {
            folder: Some(live.display().to_string()),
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
                scope: &scope,
            })
            .unwrap_err();
        assert_eq!(denied.code, "shared_writer");
        assert_eq!(rt.x_team(|team| team.tasks.len()), 0);
        let _ = rt.call(
            "agent.close",
            json!({"agent":"newly_working","confirm":true}),
        );
        let _ = crate::test_support::remove_own(&live);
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

    #[test]
    fn physical_aliases_and_nested_unknown_folders_overlap_conservatively() {
        assert!(folders_overlap(
            Some("/canonical/repo"),
            Some((7, 9)),
            Some("/alias/repo"),
            Some((7, 9))
        ));
        assert!(folders_overlap(
            Some("/workspace"),
            Some((7, 9)),
            Some("/workspace/nested"),
            Some((7, 10))
        ));
        assert!(folders_overlap(
            Some("/one"),
            None,
            Some("/two"),
            Some((7, 10))
        ));
        assert!(!folders_overlap(
            Some("/one"),
            Some((7, 9)),
            Some("/two"),
            Some((7, 10))
        ));
    }

    #[test]
    fn read_assignments_are_bound_to_full_worker_and_submission_identity() {
        let task = Task {
            parent: "lead".into(),
            child: "same-name".into(),
            parent_session: "p".into(),
            child_session: "session-1".into(),
            depth: 1,
            status: "running".into(),
            result: None,
            created_ms: 1,
            summary: String::new(),
            delivery: "delivered".into(),
            kind: "task",
            ext: Some(Box::new(TaskExt {
                access_read: true,
                run_id: Some("run-1".into()),
                submission: Some(7),
                ..Default::default()
            })),
        };
        assert!(exact_read_assignment(
            std::iter::once(&task),
            "same-name",
            "session-1",
            "run-1",
            7
        ));
        assert!(!exact_read_assignment(
            std::iter::once(&task),
            "same-name",
            "session-1",
            "run-2",
            7
        ));
        assert!(!exact_read_assignment(
            std::iter::once(&task),
            "same-name",
            "session-1",
            "run-1",
            8
        ));
        let mut replaced = task;
        replaced.child_session = "session-2".into();
        assert!(!exact_read_assignment(
            std::iter::once(&replaced),
            "same-name",
            "session-1",
            "run-1",
            7
        ));
    }
}
