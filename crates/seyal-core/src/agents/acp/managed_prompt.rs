//! Admission and dispatch of a prompt to an owned ACP run.

use super::super::PromptWrite;
use super::*;

use crate::agents::runs::edits::ReviewRecipient;
use std::sync::atomic::{AtomicBool, Ordering};

fn begin_managed_prompt(run: &mut Managed, generation: u64) {
    run.generation = generation;
    run.status = Status::Working;
    run.reply.clear();
    run.reply_truncated = false;
    run.reply_message_id = None;
    run.seen_reply_message_ids.clear();
    run.stop_reason = None;
    run.updated_ms = crate::agents::now_ms();
}

fn begin_agent_prompt(agent: &mut Agent, generation: u64) {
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

impl Runtime {
    pub(crate) fn prompt_acp(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        grant: Option<&str>,
        task_id: Option<&str>,
        recipient: Option<&ReviewRecipient>,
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
            if recipient.is_none() {
                begin_managed_prompt(m, generation);
            }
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
        if recipient.is_none() {
            let mut agents = self.agents.locked();
            let agent = agents
                .get_mut(&a.agent)
                .filter(|agent| agent.run == run && agent.session == session)
                .ok_or_else(|| err("agent_replaced", "ACP run changed before prompt"))?;
            begin_agent_prompt(agent, generation);
            drop(agents);
            self.record_acp_prompt(&run.id, generation, &a.text);
        }
        let recipient = recipient.cloned();
        let waiting = Arc::new(AtomicBool::new(true));
        let dispatch_waiting = waiting.clone();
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
                let rejected = std::cell::Cell::new(None);
                let result = worker_driver.prompt_with_admission_guarded(
                    &event_binding,
                    &a.text,
                    || {
                        if let Some(tx) = admitted_tx.take() {
                            let _ = tx.send(Ok(true));
                        }
                    },
                    |enqueue| {
                        let mut dispatch = || {
                            let pending = if let Some(recipient) = recipient.as_ref() {
                                match runtime.dispatch_acp_review(
                                    &worker_name,
                                    &event_binding,
                                    recipient,
                                    &a.text,
                                    &dispatch_waiting,
                                    enqueue,
                                ) {
                                    Ok(result) => result,
                                    Err(error) => {
                                        rejected.set(Some(error));
                                        return Err(Error::Permission(PermissionError::RunEnded));
                                    }
                                }
                            } else {
                                enqueue()
                            };
                            pending.and_then(PromptWrite::finish)
                        };
                        if let Some(permit) = event_pane_task.as_ref() {
                            runtime
                                .with_grant_effect(&permit.token_id, dispatch)
                                .ok_or(Error::Permission(PermissionError::RunEnded))?
                        } else {
                            dispatch()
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
                if let Some(error) = rejected.into_inner() {
                    if let Some(tx) = admitted_tx.take() {
                        let _ = tx.send(Err(error));
                    }
                    return;
                }
                if let Some(tx) = admitted_tx.take() {
                    let _ = tx.send(Ok(false));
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
        let admitted = admitted_rx.recv_timeout(std::time::Duration::from_secs(30));
        waiting.store(false, Ordering::Release);
        match admitted {
            Ok(Ok(true)) => drop(_control),
            Ok(Err(error)) => return Err(error),
            Ok(Ok(false)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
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

    /// For automatic Review sends, check at the transport write. A declined write
    /// does not start a turn or clear the reply from the previous one.
    fn dispatch_acp_review(
        &self,
        name: &str,
        binding: &Binding,
        recipient: &ReviewRecipient,
        text: &str,
        waiting: &AtomicBool,
        enqueue: &mut dyn FnMut() -> Result<PromptWrite, Error>,
    ) -> Result<Result<PromptWrite, Error>, crate::proto::ErrorBody> {
        recipient.check_change(self)?;
        recipient.check_live(self)?;
        let mut agents = self.agents.locked();
        recipient.check_occupants(&agents)?;
        let agent = agents
            .get_mut(name)
            .filter(|agent| {
                recipient.run == binding.run_id
                    && agent.run.id == binding.run_id
                    && agent.session == binding.session
            })
            .ok_or_else(ReviewRecipient::changed)?;
        let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        let run = registry
            .by_run
            .get_mut(&binding.run_id)
            .filter(|run| {
                run.session == binding.session
                    && run.connection_id == binding.connection_id
                    && run.provider_session == binding.provider_session
                    && run.status.can_prompt()
                    && run.generation < binding.generation
            })
            .ok_or_else(ReviewRecipient::changed)?;
        let book = self.runs.locked();
        recipient.check_evidence(&book)?;
        if !waiting.load(Ordering::Acquire) {
            return Err(ReviewRecipient::changed());
        }
        let result = enqueue();
        begin_managed_prompt(run, binding.generation);
        begin_agent_prompt(agent, binding.generation);
        drop(book);
        drop(registry);
        drop(agents);
        self.record_acp_prompt(&binding.run_id, binding.generation, text);
        Ok(result)
    }
}
