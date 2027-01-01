//! Core callbacks for permission admission and correlated ACP events.

use super::*;
use crate::agent::State;
use crate::agents::acp::PermissionRequest;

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

pub(super) enum TurnCompletion {
    Ignore,
    CancelRequested,
    Published,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorCompletion {
    Ignore,
    CancelRequested,
    Published,
}

impl Runtime {
    pub(super) fn publish_prompt_error(
        &self,
        name: &str,
        binding: &Binding,
        reason: &'static str,
    ) -> ErrorCompletion {
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&binding.run_id)
            .filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
            })
            .map(|managed| managed.control.clone());
        let Some(control) = control else {
            return ErrorCompletion::Ignore;
        };
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        self.publish_prompt_error_locked(name, binding, reason)
    }

    pub(super) fn publish_prompt_error_locked(
        &self,
        name: &str,
        binding: &Binding,
        reason: &'static str,
    ) -> ErrorCompletion {
        let status = if reason == "prompt_error" {
            Status::PromptFailed
        } else {
            Status::AdapterError
        };
        let reply = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let Some(managed) = registry.by_run.get_mut(&binding.run_id).filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
            }) else {
                return ErrorCompletion::Ignore;
            };
            if managed.status == Status::CancelRequested {
                return ErrorCompletion::CancelRequested;
            }
            if matches!(
                managed.status,
                Status::Stopping | Status::Revoking | Status::TakingOver | Status::StopUnconfirmed
            ) || managed.status.terminal()
            {
                return ErrorCompletion::Ignore;
            }
            managed.status = status;
            managed.stop_reason = Some(reason.into());
            managed.reply.clear();
            managed.reply_truncated = false;
            managed.reply_message_id = None;
            managed.seen_reply_message_ids.clear();
            managed.updated_ms = crate::agents::now_ms();
            managed.reply.clone()
        };
        self.record_acp_stop(&binding.run_id, binding.generation, reason, &reply);
        self.set_agent_state_if(
            name,
            binding,
            status,
            State::Failed,
            Some(crate::agent::WaitKind::Error),
        );
        ErrorCompletion::Published
    }

    /// Publish a terminal provider outcome before another prompt or close can claim the run.
    /// The control gate stays held across the registry update and run projection, but no process
    /// I/O occurs under it.
    pub(super) fn publish_acp_turn(
        &self,
        name: &str,
        binding: &Binding,
        turn: &crate::agents::acp::TurnResult,
    ) -> TurnCompletion {
        let control = {
            let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let Some(managed) = registry.by_run.get(&binding.run_id).filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
            }) else {
                return TurnCompletion::Ignore;
            };
            managed.control.clone()
        };
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let reply = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let Some(managed) = registry.by_run.get_mut(&binding.run_id).filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
            }) else {
                return TurnCompletion::Ignore;
            };
            if matches!(
                managed.status,
                Status::Stopping | Status::Revoking | Status::TakingOver | Status::StopUnconfirmed
            ) || managed.status.terminal()
            {
                return TurnCompletion::Ignore;
            }
            if managed.status == Status::CancelRequested {
                return TurnCompletion::CancelRequested;
            }
            managed.stop_reason = Some(turn.stop_reason.clone());
            managed.status = match turn.stop_reason.as_str() {
                "cancelled" => Status::Cancelled,
                "refusal" => Status::Refused,
                _ => Status::Settled,
            };
            managed.updated_ms = crate::agents::now_ms();
            managed.reply.clone()
        };
        self.record_acp_stop(
            &binding.run_id,
            binding.generation,
            &turn.stop_reason,
            &reply,
        );
        self.set_agent_state_if(
            name,
            binding,
            match turn.stop_reason.as_str() {
                "cancelled" => Status::Cancelled,
                "refusal" => Status::Refused,
                _ => Status::Settled,
            },
            if turn.stop_reason == "refusal" {
                State::Failed
            } else {
                State::Idle
            },
            None,
        );
        TurnCompletion::Published
    }

    pub(super) fn finish_cancelled_acp_prompt(
        &self,
        name: &str,
        binding: &Binding,
        driver: &Driver,
        task_id: Option<&str>,
        stop_writer: bool,
    ) -> bool {
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&binding.run_id)
            .filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
                    && managed.status == Status::CancelRequested
            })
            .map(|managed| managed.control.clone());
        let Some(control) = control else {
            return false;
        };
        {
            let _control = control.lock().unwrap_or_else(|p| p.into_inner());
            let claimed = {
                let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let Some(managed) = registry.by_run.get_mut(&binding.run_id).filter(|managed| {
                    managed.connection_id == binding.connection_id
                        && managed.session == binding.session
                        && managed.provider_session == binding.provider_session
                        && managed.generation == binding.generation
                        && managed.status == Status::CancelRequested
                }) else {
                    return true;
                };
                managed.status = Status::Stopping;
                managed.updated_ms = crate::agents::now_ms();
                true
            };
            if !claimed {
                return true;
            }
        }
        let stopped = !stop_writer || driver.stop_and_confirm().is_ok();
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let settled_status = if !stopped {
            Status::StopUnconfirmed
        } else if stop_writer {
            Status::StoppedCancelled
        } else {
            Status::Cancelled
        };
        let settled = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let Some(managed) = registry.by_run.get_mut(&binding.run_id).filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
                    && managed.status == Status::Stopping
            }) else {
                return true;
            };
            if stopped {
                managed.stop_reason = Some("cancelled".into());
                managed.reply.clear();
                managed.reply_truncated = false;
                managed.reply_message_id = None;
                managed.seen_reply_message_ids.clear();
            }
            managed.status = settled_status;
            managed.updated_ms = crate::agents::now_ms();
            true
        };
        if !stopped {
            if settled {
                self.set_agent_state_if(
                    name,
                    binding,
                    Status::StopUnconfirmed,
                    State::Unknown,
                    None,
                );
            }
            return true;
        }
        if stop_writer {
            self.confirm_stopped(&binding.run_id);
            if let Some(task_id) = task_id {
                self.release_task_writer_after_provider_stop(
                    task_id,
                    &binding.session,
                    &binding.run_id,
                    binding.generation,
                );
            }
        }
        if settled {
            self.record_acp_stop(&binding.run_id, binding.generation, "cancelled", "");
            self.set_agent_state_if(name, binding, settled_status, State::Idle, None);
        }
        true
    }

    pub(super) fn acp_event(
        self: &Arc<Self>,
        name: &str,
        binding: &Binding,
        event: Event,
    ) -> Result<Option<PermissionDecision>, PermissionError> {
        match event {
            Event::PermissionRequest(request) => {
                {
                    let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                    let m = registry
                        .by_run
                        .get_mut(&binding.run_id)
                        .filter(|m| {
                            m.connection_id == binding.connection_id
                                && m.session == binding.session
                                && m.generation == binding.generation
                        })
                        .ok_or(PermissionError::RunEnded)?;
                    if matches!(
                        m.status,
                        Status::CancelRequested
                            | Status::Stopping
                            | Status::Revoking
                            | Status::TakingOver
                            | Status::StopUnconfirmed
                    ) {
                        return Ok(None);
                    }
                    m.status = Status::Blocked;
                    m.updated_ms = crate::agents::now_ms();
                }
                if !self.set_agent_state_if(
                    name,
                    binding,
                    Status::Blocked,
                    State::Blocked,
                    Some(crate::agent::WaitKind::Approval),
                ) {
                    return Ok(None);
                }
                self.record_acp_update(
                    &binding.run_id,
                    binding.generation,
                    &json!({"type":"permission_requested"}),
                );
                let answer = self.request_acp_permission(&request);
                let transitioned = {
                    let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(m) = registry.by_run.get_mut(&binding.run_id).filter(|m| {
                        m.connection_id == binding.connection_id
                            && m.session == binding.session
                            && m.generation == binding.generation
                    }) {
                        if m.status == Status::Blocked {
                            m.status = Status::Working;
                            m.updated_ms = crate::agents::now_ms();
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if transitioned
                    && self.set_agent_state_if(name, binding, Status::Working, State::Working, None)
                {
                    self.record_acp_update(
                        &binding.run_id,
                        binding.generation,
                        &json!({"type":"permission_resolved"}),
                    );
                } else {
                    return Ok(None);
                }
                answer
            }
            Event::Update {
                binding: got,
                mut update,
            } => {
                if got != *binding {
                    return Err(PermissionError::RunEnded);
                }
                let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let m = registry
                    .by_run
                    .get_mut(&binding.run_id)
                    .filter(|m| {
                        m.connection_id == binding.connection_id
                            && m.generation == binding.generation
                            && m.session == binding.session
                            && m.provider_session == binding.provider_session
                    })
                    .ok_or(PermissionError::RunEnded)?;
                let edits = m.driver.take_edit_paths(binding.generation, &mut update);
                let working = matches!(m.status, Status::Working | Status::Blocked);
                let kind = update["sessionUpdate"].as_str().unwrap_or("unknown");
                let safe = if kind == "agent_message_chunk" {
                    let chunk = update["content"]["text"].as_str().unwrap_or("");
                    Some(managed_reply::safe_chunk(chunk))
                } else {
                    None
                };
                let mut safe_update = safe_value(&update, 0);
                if kind == "agent_message_chunk"
                    && let Some(content) = safe_update["content"].as_object_mut()
                {
                    // Chunks can split a secret across event boundaries. Keep the event
                    // shape but expose text only through the assembled, scrubbed reply.
                    content.insert("text".into(), json!(""));
                }
                let label =
                    bounded_event(json!({"type":kind,"payload":safe_update,"source":"acp"}));
                if let Some((text, overflow)) = safe {
                    if append_reply_chunk(
                        &mut m.reply,
                        &mut m.reply_message_id,
                        &mut m.seen_reply_message_ids,
                        &mut m.reply_truncated,
                        update["messageId"].as_str(),
                        &text,
                    )
                    .is_err()
                    {
                        return Err(PermissionError::RunEnded);
                    }
                    let (redacted, _) = crate::agents::manifest::redact(&m.reply);
                    if overflow || redacted.len() > REPLY_LIMIT {
                        m.reply_truncated = true;
                    }
                    m.reply = crate::agents::sanitize(&redacted, REPLY_LIMIT, true);
                }
                if m.events.len() == EVENT_LIMIT {
                    m.events.pop_front();
                }
                m.events.push_back(label.clone());
                m.updated_ms = crate::agents::now_ms();
                drop(registry);
                if working {
                    if edits.incomplete {
                        self.note_acp_edit_limit(
                            &binding.run_id,
                            &binding.session,
                            binding.generation,
                        );
                    }
                    for path in edits.paths {
                        self.record_run_file_edit(
                            &binding.run_id,
                            &binding.session,
                            binding.generation,
                            &path,
                        );
                    }
                }
                let recorded = if kind == "plan_update" {
                    json!({"type":"plan","payload":label["payload"]})
                } else {
                    label.clone()
                };
                self.record_acp_update(&binding.run_id, binding.generation, &recorded);
                self.emit("agent.acp_event",json!({"agent":name,"run_id":binding.run_id,"connection_id":binding.connection_id,"session":binding.session,"generation":binding.generation,"event":label}));
                Ok(None)
            }
            Event::UnknownUpdate { binding: got, kind } => {
                if got != *binding {
                    return Err(PermissionError::RunEnded);
                }
                let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let m = registry
                    .by_run
                    .get_mut(&binding.run_id)
                    .filter(|m| {
                        m.connection_id == binding.connection_id
                            && m.generation == binding.generation
                    })
                    .ok_or(PermissionError::RunEnded)?;
                if m.events.len() == EVENT_LIMIT {
                    m.events.pop_front();
                }
                m.events.push_back(json!({"type":"unknown_update","kind":crate::agents::sanitize(&kind,128,false),"source":"acp"}));
                m.updated_ms = crate::agents::now_ms();
                Ok(None)
            }
        }
    }

    pub(super) fn write_acp_permission(
        &self,
        binding: &Binding,
        pane_task: Option<&PaneTaskGrant>,
        request: &PermissionRequest,
        selected: &mut Option<PermissionDecision>,
        write: &mut dyn FnMut(&Option<PermissionDecision>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let control = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&binding.run_id)
            .filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.generation == binding.generation
            })
            .map(|managed| managed.control.clone())
            .ok_or(Error::Permission(PermissionError::RunEnded))?;
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(permit) = pane_task {
            if permit.token_id.is_empty() {
                *selected = None;
                return Err(Error::Permission(PermissionError::RunEnded));
            }
            let gate = self.tokens().effect_gate(&permit.token_id);
            let _gate = gate.lock().unwrap_or_else(|p| p.into_inner());
            if !self.grant_alive(&permit.token_id) {
                *selected = None;
                return Err(Error::Permission(PermissionError::RunEnded));
            }
            let current = self
                .acp
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .by_run
                .get(&binding.run_id)
                .is_some_and(|managed| {
                    managed.connection_id == binding.connection_id
                        && managed.session == binding.session
                        && managed.generation == binding.generation
                        && managed.status == Status::Working
                });
            if request.binding != *binding || !current {
                *selected = None;
            }
            write(selected)
        } else {
            let current = self
                .acp
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .by_run
                .get(&binding.run_id)
                .is_some_and(|managed| {
                    managed.connection_id == binding.connection_id
                        && managed.session == binding.session
                        && managed.generation == binding.generation
                        && managed.status == Status::Working
                });
            if request.binding != *binding || !current {
                *selected = None;
            }
            write(selected)
        }
    }

    pub(super) fn mark_error(&self, run_id: &str, generation: u64) -> bool {
        let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = registry
            .by_run
            .get_mut(run_id)
            .filter(|m| m.generation == generation)
        {
            if m.status == Status::TakingOver {
                m.status = Status::StopUnconfirmed;
                m.updated_ms = crate::agents::now_ms();
                return true;
            }
            if m.status.terminal()
                || matches!(
                    m.status,
                    Status::CancelRequested
                        | Status::Stopping
                        | Status::Revoking
                        | Status::StopUnconfirmed
                )
            {
                return false;
            }
            m.status = Status::AdapterError;
            m.updated_ms = crate::agents::now_ms();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(super) fn settle_prompt_failed(&self, binding: &Binding) -> bool {
        let name = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .by_run
            .get(&binding.run_id)
            .filter(|managed| {
                managed.connection_id == binding.connection_id
                    && managed.session == binding.session
                    && managed.provider_session == binding.provider_session
                    && managed.generation == binding.generation
            })
            .map(|managed| managed.name.clone());
        name.is_some_and(|name| {
            matches!(
                self.publish_prompt_error(&name, binding, "prompt_error"),
                ErrorCompletion::Published
            )
        })
    }
}
