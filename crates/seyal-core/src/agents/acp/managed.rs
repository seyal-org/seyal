//! Core-owned headless ACP occupancies. This state is separate from provider session IDs and
//! always joined back to one `Agent` identity before an effect.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::Arc,
    time::Instant,
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::takeover_support::{safe_provider_session, validate_resolved_argv};
use super::{Binding, CancelHandle, Driver, Error, Event, PermissionDecision, PermissionError};
#[path = "managed_events.rs"]
mod managed_events;
#[path = "managed_permit.rs"]
mod managed_permit;
#[path = "managed_reply.rs"]
mod managed_reply;
#[path = "managed_revoke.rs"]
mod managed_revoke;
#[path = "managed_start.rs"]
mod managed_start;
#[path = "managed_status.rs"]
mod managed_status;
#[path = "managed_takeover.rs"]
mod managed_takeover;
use crate::{
    agent::{Agent, Lifetime, State, TurnRecord, next_submission_generation},
    agents::runs::Identity,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};
pub(crate) use managed_permit::PaneTaskGrant;
pub(crate) use managed_permit::pane_token_matches;
use managed_reply::append_reply_chunk;
pub(crate) use managed_status::Status;

const EVENT_LIMIT: usize = 128;
const REPLY_LIMIT: usize = 64 * 1024;

pub(crate) struct Managed {
    pub(crate) name: String,
    pub(crate) run: Identity,
    pub(crate) session: String,
    pub(crate) connection_id: String,
    pane_task: Option<PaneTaskGrant>,
    provider_session: String,
    driver: Arc<Driver>,
    cancel: CancelHandle,
    control: Arc<std::sync::Mutex<()>>,
    pub(crate) generation: u64,
    pub(crate) status: Status,
    stop_reason: Option<String>,
    reply: String,
    reply_truncated: bool,
    reply_message_id: Option<String>,
    seen_reply_message_ids: HashSet<String>,
    events: VecDeque<Value>,
    updated_ms: u64,
}

#[derive(Default)]
pub(crate) struct Registry {
    pub(crate) by_run: HashMap<String, Managed>,
    starting: HashMap<String, managed_start::Starting>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartAcp {
    name: String,
    kind: String,
    cwd: String,
    parent: Option<String>,
    role: Option<String>,
    #[serde(default)]
    lifetime: Lifetime,
}
#[derive(Deserialize)]
struct PromptAcp {
    agent: String,
    text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResumeAcp {
    run_id: String,
    agent: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakeoverAcp {
    run_id: String,
    agent: Option<String>,
}

impl Runtime {
    pub(crate) fn start_acp(self: &Arc<Self>, p: Value) -> CallResult {
        self.start_acp_with_pane_task(p, None)
    }

    pub(crate) fn start_acp_with_pane_task(
        self: &Arc<Self>,
        p: Value,
        pane_task: Option<PaneTaskGrant>,
    ) -> CallResult {
        self.grant_work_admit()?;
        let a: StartAcp = params(p)?;
        if !crate::agent::valid_name(&a.name) {
            return Err(err(
                "invalid_params",
                "name must match [a-z][a-z0-9_-]{0,31}",
            ));
        }
        let cwd = Path::new(&a.cwd);
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err(err(
                "invalid_params",
                "cwd must be an existing absolute directory",
            ));
        }
        let cwd = std::fs::canonicalize(cwd)
            .map_err(|_| err("invalid_params", "cwd cannot be resolved"))?;
        let authorized_cwd = self.authorize_repo(&cwd)?;
        let authorized_cwd = std::fs::canonicalize(authorized_cwd)
            .map_err(|_| err("stale", "authorized ACP cwd changed before launch"))?;
        if authorized_cwd != cwd {
            return Err(err("stale", "authorized ACP cwd changed before launch"));
        }
        if let Some(permit) = pane_task.as_ref()
            && !self.pane_task_grant_active(permit, &a, &cwd)
        {
            return Err(err("denied", "pane task grant expired before ACP launch"));
        }
        let parent_run = {
            let agents = self.agents.locked();
            if agents.contains_key(&a.name) {
                return Err(err("conflict", format!("agent {} already exists", a.name)));
            }
            match a.parent.as_deref() {
                Some(name) => Some(
                    agents
                        .get(name)
                        .ok_or_else(|| err("not_found", format!("no parent agent {name}")))?
                        .run
                        .clone(),
                ),
                None => None,
            }
        };
        let mut profile = self
            .ext
            .inner
            .locked()
            .manifest
            .active
            .manifest
            .kinds
            .get(&a.kind)
            .and_then(|kind| kind.profile.as_ref())
            .and_then(|meta| meta.acp.clone())
            .ok_or_else(|| {
                err(
                    "unsupported_driver",
                    format!("kind {} has no ACP profile", a.kind),
                )
            })?;
        profile
            .validate()
            .map_err(|e| err("invalid_profile", e.to_string()))?;
        profile.command[0] =
            self.resolve_program(&profile.command[0], super::super::launch::Origin::Kind)?;
        let run_id = crate::private::random_hex(16)
            .map_err(|_| err("internal", "cannot reserve a run identity"))?;
        let run = Identity::new(run_id.clone(), parent_run.as_ref());
        let session = format!(
            "acp-{}",
            crate::private::random_hex(16)
                .map_err(|_| err("internal", "cannot reserve an ACP session identity"))?
        );
        let connection_id = crate::private::random_hex(16)
            .map_err(|_| err("internal", "cannot reserve an ACP connection identity"))?;
        let token = crate::agents::random_token()
            .map_err(|_| err("internal", "cannot reserve a pane-less agent token"))?;
        let mut env = HashMap::new();
        if let Some(path) =
            crate::agent_path::child_path_for(&self.setting_str("agents.command_path"), true)
        {
            env.insert("PATH".into(), path);
        }
        if let Some(home) = std::env::var_os("HOME") {
            env.insert("HOME".into(), home.to_string_lossy().into_owned());
        }
        env.insert("SEYAL_RUN".into(), run_id.clone());
        env.insert("SEYAL_AGENT_NAME".into(), a.name.clone());
        env.insert("SEYAL_AGENT_KIND".into(), a.kind.clone());
        env.insert("SEYAL_AGENT_TOKEN".into(), token.clone());
        env.insert("SEYAL_AGENT_PROTOCOL".into(), "1".into());
        let driver = Arc::new(
            Driver::spawn(&profile, &cwd.to_string_lossy(), &env, &self.redactions())
                .map_err(driver_error)?,
        );
        // A pane-spawn approval is spent once the adapter process exists, even if later
        // initialization or publication fails and we must stop it.
        self.mark_spawn_effect_started();
        {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            if registry.starting.contains_key(&run.id) || registry.by_run.contains_key(&run.id) {
                drop(registry);
                let _ = driver.stop_and_confirm();
                return Err(err("conflict", "ACP run id collision"));
            }
            registry.starting.insert(
                run.id.clone(),
                managed_start::Starting {
                    name: a.name.clone(),
                    session: session.clone(),
                    connection_id: connection_id.clone(),
                    driver: driver.clone(),
                    control: Arc::new(std::sync::Mutex::new(())),
                    revoked: false,
                },
            );
        }
        if let Some(permit) = pane_task.as_ref() {
            self.note_owned_for(&permit.token_id, "agent", &a.name, Some(session.clone()));
        } else {
            self.note_owned("agent", &a.name, Some(session.clone()));
        }
        let caps = match driver.initialize() {
            Ok(c) => c,
            Err(e) => {
                if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver)
                {
                    return Err(driver_error(stop));
                }
                return Err(driver_error(e));
            }
        };
        // `session/new` has no timeout surface in the wire contract. Keep the process scoped and
        // single in-flight; parent cancellation/daemon shutdown can still stop the child.
        let provider_session = match driver.new_session(&cwd.to_string_lossy()) {
            Ok(s) => s,
            Err(e) => {
                if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver)
                {
                    return Err(driver_error(stop));
                }
                return Err(driver_error(e));
            }
        };
        if provider_session.len() > 1024 {
            if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver) {
                return Err(driver_error(stop));
            }
            return Err(err("adapter_error", "ACP session id exceeded its bound"));
        }
        if let Some(permit) = pane_task.as_ref()
            && !self.pane_task_grant_active(permit, &a, &cwd)
        {
            if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver) {
                return Err(driver_error(stop));
            }
            return Err(err("denied", "pane task grant expired during ACP startup"));
        }
        let now = Instant::now();
        let record = Agent {
            run: run.clone(),
            name: a.name.clone(),
            kind: a.kind.clone(),
            pane: None,
            session: session.clone(),
            discovered_pgid: None,
            parent: a.parent.clone(),
            role: a.role.clone(),
            lifetime: a.lifetime,
            report: None,
            approval_guard: None,
            submission_generation: 0,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            turn_record: TurnRecord::default(),
            conversation: Default::default(),
            provider_session: Some(provider_session.clone()),
            observed_provider_session: None,
            transcript: None,
            created: now,
            state_since: now,
            observed_work_ended: None,
            last_state: State::Idle,
            last_display_state: State::Idle,
            last_wait: None,
            wait_since: now,
        };
        let managed = Managed {
            name: a.name.clone(),
            run: run.clone(),
            session: session.clone(),
            connection_id: connection_id.clone(),
            pane_task: pane_task.clone(),
            provider_session,
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver: driver.clone(),
            generation: 0,
            status: Status::Idle,
            stop_reason: None,
            reply: String::new(),
            reply_truncated: false,
            reply_message_id: None,
            seen_reply_message_ids: HashSet::new(),
            events: VecDeque::new(),
            updated_ms: crate::agents::now_ms(),
        };
        // Publish with the common order (agents, then pack-owned ACP registry). No process I/O is
        // performed while either lock is held.
        let mut agents = self.agents.locked();
        if agents.contains_key(&a.name)
            || a.parent
                .as_ref()
                .is_some_and(|name| agents.get(name).map(|x| &x.run) != parent_run.as_ref())
            || pane_task
                .as_ref()
                .is_some_and(|permit| !self.grant_alive(&permit.token_id))
        {
            drop(agents);
            if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver) {
                return Err(driver_error(stop));
            }
            return Err(err(
                "agent_replaced",
                "agent, parent or pane authority changed during ACP startup",
            ));
        }
        let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        if registry.by_run.contains_key(&run.id)
            || !managed_start::starting_matches(&registry, &run.id, &session, &connection_id)
        {
            drop(registry);
            drop(agents);
            if let Err(stop) = self.abort_acp_start(&run.id, &session, &connection_id, &driver) {
                return Err(driver_error(stop));
            }
            return Err(err("conflict", "ACP run id collision"));
        }
        registry.starting.remove(&run.id);
        self.register_run(&record, "acp");
        agents.insert(a.name.clone(), record);
        registry.by_run.insert(run.id.clone(), managed);
        drop(registry);
        drop(agents);
        // ACP has no PTY, but its opaque Core session still counts as a child of the exact
        // pane-spawn origin that authorized this call. This consumes that origin reservation.
        self.record_headless_child(&session);
        self.x_per(&a.name, &session, |per| per.token = token);
        self.emit("agent.started",json!({"agent":a.name,"session":session,"run_id":run.id,"driver":"acp","pane":null,"protocol_version":1,"capabilities":{"resume":caps.resume,"load":caps.load_session,"close":caps.close}}));
        self.bind_acp_home(&run.id, &cwd);
        Ok(
            json!({"agent":a.name,"kind":a.kind,"driver":"acp","session":session,"run_id":run.id,"parent_run_id":run.parent,"root_run_id":run.root,"pane":null,"state":"idle"}),
        )
    }

    pub(crate) fn is_acp(&self, name: &str) -> bool {
        let Some(run) = self.agents.locked().get(name).map(|a| a.run.id.clone()) else {
            return false;
        };
        self.acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .contains_key(&run)
    }

    pub(crate) fn acp_view(&self, name: &str, expected: Option<&str>) -> CallResult {
        let (run, session, parent, root, kind) = {
            let agents = self.agents.locked();
            let agent = agents
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            if expected.is_some_and(|s| s != agent.session) {
                return Err(err("agent_replaced", "agent session changed"));
            }
            (
                agent.run.clone(),
                agent.session.clone(),
                agent.run.parent.clone(),
                agent.run.root.clone(),
                agent.kind.clone(),
            )
        };
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        let managed = registry
            .by_run
            .get(&run.id)
            .filter(|m| m.session == session)
            .ok_or_else(|| err("agent_replaced", "ACP run changed"))?;
        let exited = !managed.driver.process_is_running().map_err(driver_error)?;
        let state = if exited && !managed.status.terminal() {
            "unknown"
        } else {
            managed.status.projected()
        };
        let mut view = json!({"agent":name,"kind":kind,"driver":"acp","run_id":run.id,"parent_run_id":parent,"root_run_id":root,
            "session":session,"state":state,"lifecycle_state":state,"lifecycle_source":"acp","source":"acp",
            "submission":{"session":session,"generation":managed.generation},"submission_settled":managed.status.submission_settled(),
            "process":{"pid":managed.driver.process_id(),"exited":exited},"updated_ms":managed.updated_ms,"events":managed.events});
        if managed.status.submission_settled() && managed.status != Status::PromptFailed {
            view["reply"] = json!({"text":managed.reply,"source":"acp"});
        }
        if let Some(reason) = &managed.stop_reason {
            view["stop_reason"] = json!(reason);
        }
        if managed.status == Status::AdapterError {
            let stderr = managed.driver.stderr_excerpt();
            if !stderr.is_empty() {
                view["diagnostics"] = json!({
                    "stderr": crate::agents::sanitize(&self.scrub_text(&stderr), 2048, false),
                    "source": "adapter_stderr"
                });
            }
        }
        Ok(view)
    }

    pub(crate) fn prompt_acp(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        grant: Option<&str>,
        task_id: Option<&str>,
    ) -> CallResult {
        let a: PromptAcp = params(p)?;
        let task_id = task_id.map(str::to_owned);
        if a.text.is_empty() || a.text.len() > 256 * 1024 {
            return Err(err("invalid_params", "text must be 1..=262144 bytes"));
        }
        let (run, session, kind, parent, pane) = {
            let agents = self.agents.locked();
            let agent = agents
                .get(&a.agent)
                .ok_or_else(|| err("not_found", format!("no agent {}", a.agent)))?;
            if expected.is_some_and(|s| s != agent.session) {
                return Err(err("agent_replaced", "agent session changed"));
            }
            (
                agent.run.clone(),
                agent.session.clone(),
                agent.kind.clone(),
                agent.parent.clone(),
                agent.pane.clone(),
            )
        };
        let pane_task = {
            let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            registry
                .by_run
                .get(&run.id)
                .filter(|m| m.session == session)
                .and_then(|m| m.pane_task.clone())
        };
        if grant.is_some() {
            let Some(permit) = pane_task.as_ref().filter(|permit| {
                Some(permit.token_id.as_str()) == grant
                    && permit.task_id.as_deref() == task_id.as_deref()
                    && permit.parent.as_str() == parent.as_deref().unwrap_or("")
            }) else {
                return Err(err(
                    "unsupported",
                    "ACP permission grants are not qualified for this task",
                ));
            };
            let launch = StartAcp {
                name: a.agent.clone(),
                kind,
                cwd: permit.cwd.clone(),
                parent: Some(permit.parent.clone()),
                role: None,
                lifetime: Lifetime::default(),
            };
            if pane.as_deref().is_some()
                || !self.pane_task_grant_active(permit, &launch, Path::new(&permit.cwd))
            {
                return Err(err("denied", "pane task grant is no longer active"));
            }
        }
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&run.id)
            .filter(|m| m.session == session)
            .map(|m| m.control.clone())
            .ok_or_else(|| err("unsupported_driver", "agent is not running under ACP"))?;
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let (driver, binding, generation) = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let m = registry
                .by_run
                .get_mut(&run.id)
                .filter(|m| m.session == session)
                .ok_or_else(|| err("unsupported_driver", "agent is not running under ACP"))?;
            if !m.status.can_prompt() {
                return Err(err("busy", "ACP run is not idle"));
            }
            let generation = next_submission_generation()
                .ok_or_else(|| err("limit", "submission generation exhausted"))?;
            m.generation = generation;
            m.status = Status::Working;
            m.reply.clear();
            m.reply_truncated = false;
            m.reply_message_id = None;
            m.seen_reply_message_ids.clear();
            m.stop_reason = None;
            m.updated_ms = crate::agents::now_ms();
            (
                m.driver.clone(),
                Binding {
                    run_id: run.id.clone(),
                    connection_id: m.connection_id.clone(),
                    session: m.session.clone(),
                    provider_session: m.provider_session.clone(),
                    generation,
                },
                generation,
            )
        };
        {
            let mut agents = self.agents.locked();
            let agent = agents
                .get_mut(&a.agent)
                .filter(|agent| agent.run == run && agent.session == session)
                .ok_or_else(|| err("agent_replaced", "ACP run changed before prompt"))?;
            agent.submission_generation = generation;
            agent.report_generation = generation;
            agent.submission_report = None;
            agent.submission_seq = 0;
            agent.completion_emitted = false;
            agent.turn_record = TurnRecord::default();
            agent.last_state = State::Working;
            agent.last_display_state = State::Working;
            agent.last_wait = None;
            agent.state_since = Instant::now();
        }
        self.record_acp_prompt(&run.id, generation, &a.text);
        let runtime = self.clone();
        let name = a.agent.clone();
        let worker_name = name.clone();
        let run_id = run.id.clone();
        let event_binding = binding.clone();
        let worker_driver = driver.clone();
        let event_pane_task = pane_task.clone();
        let event_task_id = task_id.clone();
        let (admitted_tx, admitted_rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name(format!("seyal-acp-{}", &run_id[..8]))
            .spawn(move || {
                let mut admitted_tx = Some(admitted_tx);
                let result = worker_driver.prompt_with_admission_guarded(
                    &event_binding,
                    &a.text,
                    || {
                        if let Some(tx) = admitted_tx.take() {
                            let _ = tx.send(true);
                        }
                    },
                    |send| {
                        if let Some(permit) = event_pane_task.as_ref() {
                            runtime
                                .with_grant_effect(&permit.token_id, send)
                                .ok_or(Error::Permission(PermissionError::RunEnded))?
                        } else {
                            send()
                        }
                    },
                    |request, selected, write| {
                        runtime.write_acp_permission(
                            &event_binding,
                            event_pane_task.as_ref(),
                            request,
                            selected,
                            write,
                        )
                    },
                    |event| runtime.acp_event(&worker_name, &event_binding, event),
                );
                if let Some(tx) = admitted_tx.take() {
                    let _ = tx.send(false);
                }
                match result {
                    Ok(turn) => {
                        match runtime.publish_acp_turn(&worker_name, &event_binding, &turn) {
                            managed_events::TurnCompletion::Ignore => {}
                            managed_events::TurnCompletion::CancelRequested => {
                                runtime.finish_cancelled_acp_prompt(
                                    &worker_name,
                                    &event_binding,
                                    &worker_driver,
                                    event_task_id.as_deref(),
                                    turn.stop_reason != "cancelled",
                                );
                            }
                            managed_events::TurnCompletion::Published => {}
                        }
                    }
                    Err(Error::PromptFailed) => {
                        match runtime.publish_prompt_error(
                            &worker_name,
                            &event_binding,
                            "prompt_error",
                        ) {
                            managed_events::ErrorCompletion::Published => {
                                if worker_driver.stop_and_confirm().is_ok() {
                                    runtime.confirm_stopped(&run_id);
                                    if let Some(task_id) = event_task_id.as_deref() {
                                        runtime.release_task_writer_after_provider_stop(
                                            task_id,
                                            &event_binding.session,
                                            &event_binding.run_id,
                                            generation,
                                        );
                                    }
                                }
                            }
                            managed_events::ErrorCompletion::CancelRequested => {
                                runtime.finish_cancelled_acp_prompt(
                                    &worker_name,
                                    &event_binding,
                                    &worker_driver,
                                    event_task_id.as_deref(),
                                    true,
                                );
                            }
                            managed_events::ErrorCompletion::Ignore => {}
                        }
                    }
                    Err(_) => {
                        match runtime.publish_prompt_error(
                            &worker_name,
                            &event_binding,
                            "adapter_error",
                        ) {
                            managed_events::ErrorCompletion::Published => {
                                let stopped = worker_driver.stop_and_confirm().is_ok();
                                if stopped {
                                    runtime.confirm_stopped(&run_id);
                                    if let Some(task_id) = event_task_id.as_deref() {
                                        runtime.release_task_writer_after_provider_stop(
                                            task_id,
                                            &event_binding.session,
                                            &event_binding.run_id,
                                            generation,
                                        );
                                    }
                                }
                            }
                            managed_events::ErrorCompletion::CancelRequested => {
                                runtime.finish_cancelled_acp_prompt(
                                    &worker_name,
                                    &event_binding,
                                    &worker_driver,
                                    event_task_id.as_deref(),
                                    true,
                                );
                            }
                            managed_events::ErrorCompletion::Ignore => {}
                        }
                    }
                }
            });
        let _worker = match worker {
            Ok(worker) => worker,
            Err(e) => {
                let claim = self.publish_prompt_error_locked(&name, &binding, "adapter_error");
                drop(_control);
                match claim {
                    managed_events::ErrorCompletion::Published => {
                        if driver.stop_and_confirm().is_ok() {
                            self.confirm_stopped(&run.id);
                            if let Some(task_id) = task_id.as_deref() {
                                self.release_task_writer_after_provider_stop(
                                    task_id,
                                    &binding.session,
                                    &binding.run_id,
                                    generation,
                                );
                            }
                        }
                    }
                    managed_events::ErrorCompletion::CancelRequested => {
                        self.finish_cancelled_acp_prompt(
                            &name,
                            &binding,
                            &driver,
                            task_id.as_deref(),
                            true,
                        );
                    }
                    managed_events::ErrorCompletion::Ignore => {}
                }
                return Err(err(
                    "adapter_error",
                    format!("could not schedule ACP prompt: {e}"),
                ));
            }
        };
        match admitted_rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(true) => drop(_control),
            Ok(false) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let claim = self.publish_prompt_error_locked(&name, &binding, "adapter_error");
                drop(_control);
                if claim == managed_events::ErrorCompletion::Published
                    && driver.stop_and_confirm().is_ok()
                {
                    self.confirm_stopped(&run.id);
                    if let Some(task_id) = task_id.as_deref() {
                        self.release_task_writer_after_provider_stop(
                            task_id,
                            &binding.session,
                            &binding.run_id,
                            generation,
                        );
                    }
                } else if claim == managed_events::ErrorCompletion::CancelRequested {
                    self.finish_cancelled_acp_prompt(
                        &name,
                        &binding,
                        &driver,
                        task_id.as_deref(),
                        true,
                    );
                }
                return Err(err("adapter_error", "ACP prompt could not be dispatched"));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let claim = self.publish_prompt_error_locked(&name, &binding, "adapter_error");
                drop(_control);
                if claim == managed_events::ErrorCompletion::Published
                    && driver.stop_and_confirm().is_ok()
                {
                    self.confirm_stopped(&run.id);
                    if let Some(task_id) = task_id.as_deref() {
                        self.release_task_writer_after_provider_stop(
                            task_id,
                            &binding.session,
                            &binding.run_id,
                            generation,
                        );
                    }
                } else if claim == managed_events::ErrorCompletion::CancelRequested {
                    self.finish_cancelled_acp_prompt(
                        &name,
                        &binding,
                        &driver,
                        task_id.as_deref(),
                        true,
                    );
                }
                return Err(err("adapter_timeout", "ACP prompt dispatch timed out"));
            }
        }
        Ok(json!({"sent":true,"submission":{"session":session,"generation":generation}}))
    }

    pub(crate) fn cancel_acp_turn(
        &self,
        name: &str,
        expected: Option<&str>,
        expected_run: Option<&str>,
        generation: Option<u64>,
    ) -> CallResult {
        let (run, session) = {
            let agents = self.agents.locked();
            let a = agents
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            if expected.is_some_and(|s| s != a.session) {
                return Err(err("agent_replaced", "agent session changed"));
            }
            if expected_run.is_some_and(|run| run != a.run.id) {
                return Err(err("turn_replaced", "the worker run is no longer current"));
            }
            (a.run.id.clone(), a.session.clone())
        };
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&run)
            .filter(|m| m.session == session)
            .map(|m| m.control.clone())
            .ok_or_else(|| err("unsupported_driver", "agent is not an ACP run"))?;
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let (cancel, provider_session, active_generation, binding, driver, task_id) = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let m = registry
                .by_run
                .get_mut(&run)
                .filter(|m| m.session == session)
                .ok_or_else(|| err("unsupported_driver", "agent is not an ACP run"))?;
            if generation.is_some_and(|expected| expected != m.generation) {
                return Err(err("stale_submission", "ACP submission generation changed"));
            }
            if m.status != Status::Working && m.status != Status::Blocked {
                return Err(err("conflict", "ACP run has no active prompt"));
            }
            m.status = Status::CancelRequested;
            m.updated_ms = crate::agents::now_ms();
            (
                m.cancel.clone(),
                m.provider_session.clone(),
                m.generation,
                Binding {
                    run_id: run.clone(),
                    connection_id: m.connection_id.clone(),
                    session: m.session.clone(),
                    provider_session: m.provider_session.clone(),
                    generation: m.generation,
                },
                m.driver.clone(),
                m.pane_task
                    .as_ref()
                    .and_then(|permit| permit.task_id.clone()),
            )
        };
        if let Err(error) = cancel.cancel(&provider_session) {
            drop(_control);
            self.finish_cancelled_acp_prompt(name, &binding, &driver, task_id.as_deref(), true);
            return Err(driver_error(error));
        }
        Ok(json!({"requested":true,"run_id":run,"session":session,"generation":active_generation}))
    }

    pub(crate) fn close_acp(self: &Arc<Self>, p: &Value, expected: Option<&str>) -> CallResult {
        let name = p["agent"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "agent is required"))?;
        let (run, session) = {
            let agents = self.agents.locked();
            let a = agents
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            if expected.is_some_and(|s| s != a.session) {
                return Err(err("agent_replaced", "agent session changed"));
            }
            (a.run.id.clone(), a.session.clone())
        };
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&run)
            .filter(|m| m.session == session)
            .map(|m| m.control.clone())
            .ok_or_else(|| err("unsupported_driver", "agent is not an ACP run"))?;
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let (driver, provider, stop_debt) = {
            let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let m = registry
                .by_run
                .get(&run)
                .filter(|m| m.session == session)
                .ok_or_else(|| err("unsupported_driver", "agent is not an ACP run"))?;
            if !m.status.terminal() && !matches!(m.status, Status::Idle | Status::StopUnconfirmed) {
                return Err(err("busy", "cannot close an active ACP prompt"));
            }
            (
                m.driver.clone(),
                m.provider_session.clone(),
                m.status == Status::StopUnconfirmed,
            )
        };
        if !stop_debt && driver.process_is_running().map_err(driver_error)? {
            match driver.close(&provider) {
                Ok(()) | Err(Error::Unsupported(_)) => {}
                Err(_) if !driver.process_is_running().unwrap_or(true) => {}
                Err(error) => return Err(driver_error(error)),
            }
        }
        driver.stop_and_confirm().map_err(driver_error)?;
        self.confirm_stopped(&run);
        {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            registry.by_run.remove(&run);
        }
        self.agent_session_ended(&session);
        Ok(json!({"closed":true,"run_id":run,"session":session}))
    }

    pub(crate) fn takeover_acp(self: &Arc<Self>, p: &Value) -> CallResult {
        let args: TakeoverAcp = params(p.clone())?;
        let run_id = args.run_id.as_str();
        if !crate::agents::runs::valid_id(run_id) {
            return Err(err("invalid_params", "run_id must be a Core run id"));
        }
        if args
            .agent
            .as_deref()
            .is_some_and(|name| !crate::agent::valid_name(name))
        {
            return Err(err("invalid_params", "agent name is invalid"));
        }
        let live = {
            let agents = self.agents.locked();
            agents.values().find(|a| a.run.id == run_id).map(|agent| {
                (
                    agent.name.clone(),
                    agent.session.clone(),
                    agent.kind.clone(),
                )
            })
        };
        let info = self.run_call("run.get", &json!({"run_id":run_id}))?;
        let name = info["agent"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved agent name is missing"))?
            .to_owned();
        let session = info["session"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved session is missing"))?
            .to_owned();
        let kind = info["kind"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved kind is missing"))?
            .to_owned();
        if args.agent.as_deref().is_some_and(|n| n != name)
            || live
                .as_ref()
                .is_some_and(|(n, s, k)| n != &name || s != &session || k != &kind)
        {
            return Err(err(
                "agent_replaced",
                "the saved run no longer matches its live ACP occupancy",
            ));
        }
        let saved_generation = match &info["submission_generation"] {
            Value::Null => 0,
            value => value
                .as_u64()
                .ok_or_else(|| err("invalid_state", "saved submission generation is invalid"))?,
        };
        let cwd = info["home"]["path"]
            .as_str()
            .ok_or_else(|| {
                err(
                    "unsupported_capability",
                    "run has no verified working directory",
                )
            })?
            .to_owned();
        let identity = crate::agents::runs::Identity {
            id: run_id.to_owned(),
            root: info["root_run_id"]
                .as_str()
                .ok_or_else(|| err("invalid_state", "saved root run id is missing"))?
                .to_owned(),
            parent: info["parent_run_id"].as_str().map(str::to_owned),
        };
        if !identity.valid() {
            return Err(err("invalid_state", "saved run lineage is invalid"));
        }
        let provider_session = info["provider_session"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .ok_or_else(|| {
                err(
                    "unsupported_capability",
                    "run has no saved provider session",
                )
            })?
            .to_owned();
        if !safe_provider_session(&provider_session) {
            return Err(err(
                "unsupported_capability",
                "saved provider session is not a safe literal operand",
            ));
        }
        let profile = self
            .acp_profile(&kind)
            .ok_or_else(|| err("unsupported_driver", "kind has no ACP profile"))?;
        profile
            .validate()
            .map_err(|e| err("invalid_profile", e.to_string()))?;
        let takeover = profile
            .takeover
            .as_ref()
            .ok_or_else(|| err("unsupported_capability", "profile has no takeover command"))?;
        let mut argv = takeover
            .iter()
            .map(|part| part.replace("{session}", &provider_session))
            .collect::<Vec<_>>();
        validate_resolved_argv(&argv)?;
        argv[0] = self.resolve_program(&argv[0], super::super::launch::Origin::Resume)?;
        self.preflight_takeover(run_id, &provider_session)?;
        if live.is_some()
            && self
                .acp
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .by_run
                .get(run_id)
                .filter(|managed| managed.session == session)
                .is_some_and(|managed| managed.pane_task.is_some())
        {
            return Err(err(
                "unsupported_capability",
                "grant-managed live ACP takeover is unavailable; stop it first, then use owner recovery",
            ));
        }
        {
            let agents = self.agents.locked();
            if agents.get(&name).is_some_and(|a| a.run.id != run_id) {
                return Err(err(
                    "conflict",
                    "the saved agent name is occupied by another run",
                ));
            }
        }
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(run_id)
            .filter(|m| {
                m.session == session
                    && m.provider_session == provider_session
                    && m.generation == saved_generation
            })
            .map(|m| m.control.clone());
        let live_driver = managed_takeover::claim_live_source(
            self,
            run_id,
            &session,
            &provider_session,
            saved_generation,
        )?;
        if live.is_some() != live_driver.is_some() {
            return Err(err("conflict", "ACP source occupancy changed"));
        }
        if live_driver.is_none() {
            self.claim_takeover(run_id, &provider_session)?;
            return managed_takeover::start_takeover_pty(
                self,
                &name,
                &session,
                &kind,
                &cwd,
                argv,
                (&identity, &provider_session),
            );
        }
        // Publish TakingOver before waiting on any provider-control mutex. Revocation can then
        // interrupt a stalled session/close without waiting behind this lock.
        let _control = control
            .as_ref()
            .map(|c| c.lock().unwrap_or_else(|p| p.into_inner()));
        let (driver, provider, connection_id) =
            live_driver.ok_or_else(|| err("conflict", "ACP source changed"))?;
        // A rejected, timed out or unsupported close is not a stop proof. Still kill and confirm
        // the whole process group, then use that stronger proof to decide whether takeover may run.
        let _close_result = driver.close(&provider);
        if let Err(stopped) = driver.stop_and_confirm() {
            self.mark_error(run_id, saved_generation);
            return Err(driver_error(stopped));
        }
        let retired = managed_takeover::retire_stopped_source(
            self,
            &name,
            &session,
            run_id,
            &connection_id,
            saved_generation,
        );
        if !retired {
            return Err(err(
                "agent_replaced",
                "ACP takeover was revoked or its exact source changed while stopping; use cold recovery",
            ));
        }
        self.confirm_stopped(run_id);
        // Remove only the temporary ACP occupancy. `agent_session_ended` would finalize run/git
        // evidence before the same run is attached to its PTY continuation.
        self.x_forget(&name, &session);
        self.claim_takeover(run_id, &provider)?;
        managed_takeover::start_takeover_pty(
            self,
            &name,
            &session,
            &kind,
            &cwd,
            argv,
            (&identity, &provider),
        )
    }

    /// Claims one stopped ACP run. A native resume requires `session/resume`; load is deliberately
    /// refused here because this slice has no full, deduplicated provider replay log.
    pub(crate) fn resume_acp(self: &Arc<Self>, p: &Value) -> CallResult {
        let args: ResumeAcp = params(p.clone())?;
        if !crate::agents::runs::valid_id(&args.run_id) {
            return Err(err("invalid_params", "run_id must be a Core run id"));
        }
        if args
            .agent
            .as_deref()
            .is_some_and(|name| !crate::agent::valid_name(name))
        {
            return Err(err("invalid_params", "agent name is invalid"));
        }
        // Read and validate every local launch dependency before consuming the durable, one-use
        // resume claim. A temporary name collision or a locally unavailable adapter can then be
        // fixed and retried without losing the saved provider session.
        let previous = self.run_call("run.get", &json!({"run_id":args.run_id}))?;
        let prior_run = previous["run_id"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved run id is missing"))?;
        let prior_root = previous["root_run_id"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved root run id is missing"))?;
        let old_name = previous["agent"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved agent name is missing"))?;
        let name = args.agent.as_deref().unwrap_or(old_name);
        if !crate::agent::valid_name(name) {
            return Err(err("invalid_params", "agent name is invalid"));
        }
        let kind = previous["kind"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved kind is missing"))?;
        let cwd_text = previous["home"]["path"]
            .as_str()
            .ok_or_else(|| err("invalid_state", "saved working directory is missing"))?;
        let cwd = Path::new(cwd_text);
        if !cwd.is_absolute()
            || !cwd.is_dir()
            || std::fs::canonicalize(cwd).ok().as_deref() != Some(cwd)
        {
            return Err(err("conflict", "the original working directory changed"));
        }
        let provider_session = previous["provider_session"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .ok_or_else(|| {
                err(
                    "invalid_state",
                    "saved provider session is missing or invalid",
                )
            })?;
        if !safe_provider_session(provider_session) {
            return Err(err(
                "unsupported_capability",
                "saved provider session is not a safe literal operand",
            ));
        }
        let profile = self
            .ext
            .inner
            .locked()
            .manifest
            .active
            .manifest
            .kinds
            .get(kind)
            .and_then(|kind| kind.profile.as_ref())
            .and_then(|meta| meta.acp.clone())
            .ok_or_else(|| {
                err(
                    "unsupported_driver",
                    format!("kind {kind} has no ACP profile"),
                )
            })?;
        let saved_profile = previous["profile_sha256"].as_str().unwrap_or_default();
        let active_profile = self.x_inner(|i| i.manifest.active.sha256.clone());
        if saved_profile.is_empty() || saved_profile != active_profile {
            return Err(err(
                "conflict",
                "the trusted ACP profile changed since the saved run",
            ));
        }
        profile
            .validate()
            .map_err(|e| err("invalid_profile", e.to_string()))?;
        {
            let agents = self.agents.locked();
            if agents.contains_key(name) {
                return Err(err("conflict", format!("agent {name} already exists")));
            }
        }
        let run_id = crate::private::random_hex(16)
            .map_err(|_| err("internal", "cannot reserve a resumed run identity"))?;
        let run = Identity {
            id: run_id.clone(),
            parent: Some(prior_run.to_owned()),
            root: prior_root.to_owned(),
        };
        if !run.valid() {
            return Err(err("invalid_state", "saved run lineage is invalid"));
        }
        let session = format!(
            "acp-{}",
            crate::private::random_hex(16)
                .map_err(|_| err("internal", "cannot reserve an ACP session identity"))?
        );
        let connection_id = crate::private::random_hex(16)
            .map_err(|_| err("internal", "cannot reserve an ACP connection identity"))?;
        let token = crate::agents::random_token()
            .map_err(|_| err("internal", "cannot reserve a pane-less agent token"))?;
        let mut launch = profile.clone();
        launch.command[0] =
            self.resolve_program(&launch.command[0], super::super::launch::Origin::Resume)?;
        // Recheck the occupancy immediately before claiming. The durable claim also revalidates
        // the run's stopped/settled state; no adapter process has been started at this point.
        if self.agents.locked().contains_key(name) {
            return Err(err("conflict", format!("agent {name} already exists")));
        }
        let claimed = self.claim_resume(&args.run_id)?;
        if claimed["run_id"] != previous["run_id"]
            || claimed["provider_session"] != previous["provider_session"]
            || claimed["agent"] != previous["agent"]
            || claimed["kind"] != previous["kind"]
            || claimed["home"]["path"] != previous["home"]["path"]
            || claimed["root_run_id"] != previous["root_run_id"]
            || claimed["parent_run_id"] != previous["parent_run_id"]
            || claimed["submission_generation"] != previous["submission_generation"]
        {
            return Err(err(
                "conflict",
                "saved ACP resume state changed during preflight",
            ));
        }
        let initial_git = self.prepare_run_git(&json!({"cwd":cwd_text}));
        let mut env = HashMap::new();
        if let Some(path) =
            crate::agent_path::child_path_for(&self.setting_str("agents.command_path"), true)
        {
            env.insert("PATH".into(), path);
        }
        if let Some(home) = std::env::var_os("HOME") {
            env.insert("HOME".into(), home.to_string_lossy().into_owned());
        }
        env.insert("SEYAL_RUN".into(), run_id.clone());
        env.insert("SEYAL_AGENT_NAME".into(), name.into());
        env.insert("SEYAL_AGENT_KIND".into(), kind.into());
        env.insert("SEYAL_AGENT_TOKEN".into(), token.clone());
        env.insert("SEYAL_AGENT_PROTOCOL".into(), "1".into());
        let driver = Arc::new(
            Driver::spawn(&launch, cwd_text, &env, &self.redactions()).map_err(driver_error)?,
        );
        let caps = match driver.initialize() {
            Ok(c) => c,
            Err(e) => {
                if driver.stop_and_confirm().is_ok() {
                    self.confirm_stopped(prior_run);
                }
                return Err(driver_error(e));
            }
        };
        if !caps.resume {
            let _ = driver.stop_and_confirm();
            return Err(if caps.load_session {
                err(
                    "unsupported_capability",
                    "session/load requires a retained deduplicated replay log",
                )
            } else {
                err(
                    "unsupported_capability",
                    "adapter did not advertise session/resume",
                )
            });
        }
        if let Err(error) = driver.resume(provider_session, cwd_text) {
            if driver.stop_and_confirm().is_ok() {
                self.confirm_stopped(prior_run);
            }
            return Err(driver_error(error));
        }
        let now = Instant::now();
        let record = Agent {
            run: run.clone(),
            name: name.into(),
            kind: kind.into(),
            pane: None,
            session: session.clone(),
            discovered_pgid: None,
            parent: None,
            role: None,
            lifetime: Lifetime::default(),
            report: None,
            approval_guard: None,
            submission_generation: 0,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            turn_record: TurnRecord::default(),
            conversation: Default::default(),
            provider_session: Some(provider_session.into()),
            observed_provider_session: None,
            transcript: None,
            created: now,
            state_since: now,
            observed_work_ended: None,
            last_state: State::Idle,
            last_display_state: State::Idle,
            last_wait: None,
            wait_since: now,
        };
        let managed = Managed {
            name: name.into(),
            run: run.clone(),
            session: session.clone(),
            connection_id: connection_id.clone(),
            pane_task: None,
            provider_session: provider_session.into(),
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver: driver.clone(),
            generation: 0,
            status: Status::Idle,
            stop_reason: None,
            reply: String::new(),
            reply_truncated: false,
            reply_message_id: None,
            seen_reply_message_ids: HashSet::new(),
            events: VecDeque::new(),
            updated_ms: crate::agents::now_ms(),
        };
        let mut agents = self.agents.locked();
        if agents.contains_key(name) {
            drop(agents);
            let _ = driver.stop_and_confirm();
            return Err(err("conflict", "agent name became occupied during resume"));
        }
        let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        if registry.by_run.contains_key(&run.id) {
            drop(registry);
            drop(agents);
            let _ = driver.stop_and_confirm();
            return Err(err("conflict", "resumed run id collision"));
        }
        self.register_run(&record, "acp");
        self.install_run_git(&run.id, initial_git);
        agents.insert(name.into(), record);
        registry.by_run.insert(run.id.clone(), managed);
        drop(registry);
        drop(agents);
        self.x_per(name, &session, |per| per.token = token);
        self.note_owned("agent", name, Some(session.clone()));
        self.bind_acp_home(&run.id, cwd);
        self.emit("agent.resumed", json!({"agent":name,"kind":kind,"driver":"acp","session":session,"run_id":run.id,"parent_run_id":run.parent,"root_run_id":run.root,"resumed_from":prior_run,"replay":"none"}));
        Ok(
            json!({"agent":name,"kind":kind,"driver":"acp","session":session,"run_id":run.id,"parent_run_id":run.parent,"root_run_id":run.root,"pane":null,"state":"idle","resumed_from":prior_run,"replay":"none"}),
        )
    }

    pub(crate) fn shutdown_acp(&self) {
        let (drivers, starting) = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let drivers = registry
                .by_run
                .values_mut()
                .map(|m| {
                    if matches!(m.status, Status::Working | Status::Blocked) {
                        m.status = Status::CancelRequested;
                    }
                    m.updated_ms = crate::agents::now_ms();
                    (
                        m.run.id.clone(),
                        m.session.clone(),
                        m.driver.clone(),
                        m.control.clone(),
                    )
                })
                .collect::<Vec<_>>();
            let starting = registry
                .starting
                .iter_mut()
                .map(|(run_id, pending)| {
                    pending.revoked = true;
                    (
                        run_id.clone(),
                        pending.name.clone(),
                        pending.session.clone(),
                        pending.connection_id.clone(),
                        pending.driver.clone(),
                        pending.control.clone(),
                    )
                })
                .collect::<Vec<_>>();
            (drivers, starting)
        };
        for (run, session, driver, control) in drivers {
            let _control = control.lock().unwrap_or_else(|p| p.into_inner());
            if driver.stop_and_confirm().is_ok() {
                self.confirm_stopped(&run);
                self.acp
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .by_run
                    .remove(&run);
                self.agent_session_ended(&session);
            }
        }
        for (run, name, session, connection, driver, control) in starting {
            let _control = control.lock().unwrap_or_else(|p| p.into_inner());
            if driver.stop_and_confirm().is_ok() {
                let removed = {
                    let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                    if registry.starting.get(&run).is_some_and(|pending| {
                        pending.name == name
                            && pending.session == session
                            && pending.connection_id == connection
                    }) {
                        registry.starting.remove(&run);
                        true
                    } else {
                        false
                    }
                };
                if removed {
                    self.agent_session_ended(&session);
                }
            }
        }
    }
    pub(crate) fn has_live_acp(&self) -> bool {
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        !registry.by_run.is_empty() || !registry.starting.is_empty()
    }

    fn confirm_stopped(&self, run_id: &str) {
        self.confirm_acp_stopped(run_id);
        self.flush_run(run_id);
    }
}

fn driver_error(error: Error) -> crate::proto::ErrorBody {
    let (code, detail) = match &error {
        Error::Unsupported(detail) => ("unsupported_capability", detail.as_str()),
        Error::PromptFailed => ("adapter_error", "ACP prompt failed"),
        Error::Exited => (
            "adapter_error",
            "ACP adapter exited before completing the operation",
        ),
        Error::TimedOut => ("adapter_timeout", "ACP adapter exceeded an I/O deadline"),
        Error::Io(detail) | Error::Protocol(detail) => ("adapter_error", detail.as_str()),
        Error::Permission(PermissionError::RunEnded) => {
            ("adapter_error", "permission request run ended")
        }
        Error::Permission(PermissionError::CoreUnavailable) => {
            ("adapter_error", "Core permission request unavailable")
        }
    };
    let (redacted, _) = crate::agents::manifest::redact(detail);
    let detail = crate::agents::sanitize(&redacted, 160, false);
    if detail.is_empty() {
        err(code, "ACP adapter operation failed")
    } else {
        err(code, format!("ACP adapter operation failed: {detail}"))
    }
}

fn safe_value(value: &Value, depth: usize) -> Value {
    if depth > 4 {
        return Value::Null;
    }
    match value {
        Value::String(text) => {
            let (redacted, _) = crate::agents::manifest::redact(text);
            json!(crate::agents::sanitize(&redacted, 512, false))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .take(8)
                .map(|v| safe_value(v, depth + 1))
                .collect(),
        ),
        Value::Object(items) => {
            let mut safe = serde_json::Map::new();
            for (key, value) in items.iter().take(16) {
                let key = crate::agents::sanitize(key, 64, false);
                safe.insert(key, safe_value(value, depth + 1));
            }
            Value::Object(safe)
        }
        _ => value.clone(),
    }
}
fn bounded_event(event: Value) -> Value {
    if serde_json::to_vec(&event).map_or(true, |bytes| bytes.len() > 8 * 1024) {
        json!({"type":event["type"],"truncated":true,"source":"acp"})
    } else {
        event
    }
}

#[cfg(test)]
#[path = "managed_tests.rs"]
mod tests;
