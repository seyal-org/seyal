//! Bind adapter requests to user decisions in the existing Core request queue.
use super::{PermissionDecision, PermissionError, PermissionRequest, managed::Status};
use crate::{
    requests::{MAX_ID, MAX_ITEMS, MAX_TITLE, one_line},
    runtime::Runtime,
    sync::LockExt,
};
use serde_json::{Value, json};
use std::sync::Arc;

const ACP_PERMISSION_TTL_MS: u64 = 60_000;

impl Runtime {
    /// Routes one exact ACP permission request to the existing Core request queue. The provider
    /// option ids are the pick ids, so a person’s answer can only return an option ACP offered.
    /// The caller has no grant/policy shortcut here; qualification must add one explicitly.
    pub(crate) fn request_acp_permission(
        self: &Arc<Self>,
        request: &PermissionRequest,
    ) -> Result<Option<PermissionDecision>, PermissionError> {
        if request.options.is_empty() || request.options.len() > MAX_ITEMS {
            return Err(PermissionError::CoreUnavailable);
        }
        let agent = self
            .acp
            .locked()
            .by_run
            .get(&request.binding.run_id)
            .filter(|m| {
                m.session == request.binding.session
                    && m.connection_id == request.binding.connection_id
                    && m.generation == request.binding.generation
                    && m.status == Status::Blocked
            })
            .map(|m| m.name.clone())
            .ok_or(PermissionError::RunEnded)?;
        let mut options = Vec::with_capacity(request.options.len());
        for option in &request.options {
            if option.option_id.is_empty()
                || option.option_id.len() > MAX_ID
                || option.option_id.chars().any(char::is_control)
                || one_line(&option.option_id, MAX_ID) != option.option_id
                || self.scrub_text(&option.option_id) != option.option_id
            {
                return Err(PermissionError::CoreUnavailable);
            }
            let label = if option.kind.is_empty() {
                option.name.clone()
            } else {
                format!("{} ({})", option.name, option.kind)
            };
            options.push(json!({"id":option.option_id,"label":self.scrub_text(&label)}));
        }
        let title = request
            .tool_call
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| format!("ACP permission: {}", one_line(s, MAX_TITLE / 2)))
            .unwrap_or_else(|| "ACP permission request".into());
        let detail = request
            .tool_call
            .get("kind")
            .and_then(Value::as_str)
            .map(|kind| {
                format!(
                    "The ACP agent requests permission for tool kind: {}",
                    one_line(kind, MAX_TITLE)
                )
            })
            .unwrap_or_else(|| {
                "Review the agent’s tool request and choose one of its advertised options.".into()
            });
        let review = self.redact_value(&json!({
            "kind":"acp_permission",
            "run_id":request.binding.run_id,
            "connection_id":request.binding.connection_id,
            "session":request.binding.session,
            "generation":request.binding.generation,
            "request_id":request.request_id,
            "tool_kind":request.tool_call.get("kind"),
            "tool_title":request.tool_call.get("title"),
            "options":request.options.iter().map(|option| json!({"option_id":option.option_id,"name":option.name,"kind":option.kind})).collect::<Vec<_>>(),
            "effect":"The chosen option id is returned to this exact ACP request. ACP mediates agent permission but does not sandbox the process."
        }));
        let created = self
            .request_create_reviewed(
                json!({
                    "kind":"pick",
                    "title":self.scrub_text(&title),
                    "detail":self.scrub_text(&detail),
                    "agent":agent,
                    "options":options,
                    "timeout_ms":ACP_PERMISSION_TTL_MS
                }),
                review,
            )
            .map_err(|_| PermissionError::CoreUnavailable)?;
        let id = created["id"]
            .as_str()
            .ok_or(PermissionError::CoreUnavailable)?;
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(ACP_PERMISSION_TTL_MS);
        let check = || {
            let registry = self.acp.locked();
            registry
                .by_run
                .get(&request.binding.run_id)
                .filter(|run| {
                    run.connection_id == request.binding.connection_id
                        && run.session == request.binding.session
                        && run.generation == request.binding.generation
                })
                .map(|run| run.status)
        };
        let waited = loop {
            match check() {
                Some(Status::Blocked) if !self.life.stopping() => {}
                Some(Status::CancelRequested) => {
                    self.withdraw_request(id, "acp_turn_cancelled");
                    return Ok(None);
                }
                _ => {
                    self.withdraw_request(id, "acp_run_ended");
                    return Err(PermissionError::RunEnded);
                }
            }
            let waiting = self
                .request_call("request.wait", json!({"id":id,"timeout_ms":250}))
                .map_err(|_| PermissionError::CoreUnavailable)?;
            if waiting["status"] != "pending" || std::time::Instant::now() >= deadline {
                break waiting;
            }
        };
        if !matches!(check(), Some(Status::Blocked)) || self.life.stopping() {
            self.withdraw_request(id, "acp_run_ended");
            return Ok(None);
        }
        if waited["status"] != "answered" {
            if waited["status"] == "pending" {
                self.withdraw_request(id, "acp_permission_expired");
            }
            return Ok(None);
        }
        let Some(option_id) = waited["answer"].as_str().map(str::to_owned) else {
            return Ok(None);
        };
        let decision = request.decision(Some(option_id));
        if request.accepted_option(&decision).is_none() {
            return Ok(None);
        }
        self.run_approval(&json!({"session":request.binding.session,"agent":agent,
            "request":id,"rule":"acp_permission","choice":waited["answer"],"decider":waited["resolved_by"],
            "outcome":"answered","at_ms":crate::platform::now_ms()}));
        Ok(Some(decision))
    }
}
