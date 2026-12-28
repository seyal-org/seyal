//! Core callbacks for permission admission and correlated ACP events.

use super::*;
use crate::agent::State;
use crate::agents::acp::PermissionRequest;

impl Runtime {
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
                    if m.status == Status::CancelRequested {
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
                update,
            } => {
                if got != *binding {
                    return Err(PermissionError::RunEnded);
                }
                let kind = update["sessionUpdate"].as_str().unwrap_or("unknown");
                let safe = if kind == "agent_message_chunk" {
                    let chunk = update["content"]["text"].as_str().unwrap_or("");
                    Some(managed_reply::safe_chunk(chunk))
                } else {
                    None
                };
                let mut safe_update = safe_value(&update, 0);
                if kind == "agent_message_chunk" {
                    let content = safe_update["content"].as_object_mut();
                    if let Some(content) = content {
                        // Chunks can split a secret across event boundaries. Keep the event
                        // shape but expose text only through the assembled, scrubbed reply.
                        content.insert("text".into(), json!(""));
                    }
                }
                let label =
                    bounded_event(json!({"type":kind,"payload":safe_update,"source":"acp"}));
                let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let m = registry
                    .by_run
                    .get_mut(&binding.run_id)
                    .filter(|m| {
                        m.connection_id == binding.connection_id
                            && m.generation == binding.generation
                            && m.session == binding.session
                    })
                    .ok_or(PermissionError::RunEnded)?;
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
            return write(selected);
        }
        if let Some(permit) = pane_task {
            if permit.token_id.is_empty() || !self.grant_alive(&permit.token_id) {
                *selected = None;
                return write(selected);
            }
            write(selected)
        } else {
            write(selected)
        }
    }
}
