//! Select the transport before creating a worktree or contacting a provider. Both drivers
//! publish one Core agent, one session binding and one submission generation per prompt.
use super::acp;
use crate::sync::LockExt;
use crate::{
    agent::State,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Driver {
    Pty,
    Acp,
}

impl Driver {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Pty => "pty",
            Self::Acp => "acp",
        }
    }
}

impl Runtime {
    pub(super) fn acp_profile(&self, kind: &str) -> Option<acp::Profile> {
        self.x_inner(|i| {
            i.manifest
                .active
                .manifest
                .kinds
                .get(kind)
                .and_then(|k| k.profile.as_ref())
                .and_then(|m| m.acp.clone())
        })
    }

    pub(super) fn choose_driver(
        &self,
        params: &Value,
        requested: &Value,
        pane_permit: Option<&acp::managed::PaneTaskGrant>,
    ) -> Result<(Driver, Option<String>), ErrorBody> {
        let requested = match requested {
            Value::Null => return Ok((Driver::Pty, None)),
            Value::String(s) if s == "pty" => return Ok((Driver::Pty, None)),
            Value::String(s) if matches!(s.as_str(), "auto" | "acp") => s.as_str(),
            _ => return Err(err("invalid_params", "driver must be pty, acp or auto")),
        };
        let fallback = |reason: &str| {
            if requested == "auto" {
                Ok((
                    Driver::Pty,
                    Some(format!("auto selected pty before launch because {reason}")),
                ))
            } else {
                Err(err("unsupported_driver", reason))
            }
        };
        let kind = params["kind"].as_str().unwrap_or_default();
        let Some(profile) = self.acp_profile(kind) else {
            return fallback("the kind has no ACP command");
        };
        if !params["argv"].is_null() || !params["resume"].is_null() {
            return fallback("explicit argv or a PTY resume handle requires the PTY driver");
        }
        if !params["placement"].is_null()
            || params["tab"] == true
            || params["focus"] == true
            || !params["anchor"].is_null()
            || !params["dir"].is_null()
        {
            return fallback("the requested placement requires a pane");
        }
        if [
            "model",
            "effort",
            "permission",
            "mode",
            "workspace",
            "from",
            "host",
            "worktree",
        ]
        .iter()
        .any(|key| !params[*key].is_null())
        {
            return fallback("this structured profile does not accept launch overrides");
        }
        if Self::grant_token().is_some()
            && !pane_permit.is_some_and(|permit| {
                self.validate_pane_acp_task_permit(permit, params, permit.task_id.is_some())
            })
        {
            return fallback("this grant cannot launch a structured driver");
        }
        if !params["cwd"]
            .as_str()
            .is_some_and(|s| Path::new(s).is_absolute() && Path::new(s).is_dir())
        {
            return fallback(
                "an ACP session needs an explicit absolute cwd; prepare any checkout first",
            );
        }
        profile
            .validate()
            .map_err(|e| err("invalid_profile", e.to_string()))?;
        if self
            .resolve_program(&profile.command[0], super::launch::Origin::Kind)
            .is_err()
        {
            return fallback("the ACP executable is unavailable");
        }
        Ok((Driver::Acp, None))
    }

    pub(super) fn launch_structured(self: &Arc<Self>, p: Value) -> CallResult {
        self.launch_structured_task(p, None)
    }

    pub(super) fn launch_structured_task(
        self: &Arc<Self>,
        p: Value,
        pane_task: Option<acp::managed::PaneTaskGrant>,
    ) -> CallResult {
        let dir = p["cwd"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "structured launches require cwd"))?;
        self.authorize_repo(Path::new(dir))?;
        let initial = self.prepare_run_git(&p);
        let start_params = json!({
            "name":p["name"], "kind":p["kind"], "cwd":p["cwd"],
            "parent":p["parent"], "role":p["role"],
            "lifetime":p["lifetime"].as_str().unwrap_or("persistent")
        });
        let mut started = if let Some(permit) = pane_task {
            self.start_acp_with_pane_task(start_params, Some(permit))?
        } else {
            self.start_acp(start_params)?
        };
        let name = started["agent"].as_str().unwrap_or_default().to_string();
        let session = started["session"].as_str().unwrap_or_default().to_string();
        let id = started["run_id"].as_str().unwrap_or_default().to_string();
        self.note_agent_home(&name, &session, &p);
        self.install_run_git(&id, initial);
        if !p["worktree_created"].is_null() {
            started["worktree"] = p["worktree_created"].clone();
        }
        if p["wait_ready"] == true {
            started["ready"] = json!({"ready":true,"reason":"acp","evidence":"session/new"});
        }
        if let Some(text) = p["prompt"].as_str() {
            // Even on an uncertain prompt outcome the caller needs the identity of the
            // already launched child. Never rerun the command on another driver.
            match self.ext_prompt(
                json!({"agent":name,"text":text}),
                Some(&session),
                true,
                None,
            ) {
                Ok(receipt) => {
                    started["prompt"] = json!("sent");
                    started["submission"] = receipt["submission"].clone();
                }
                Err(e) => {
                    started["prompt"] = json!("unconfirmed");
                    started["prompt_error"] = json!(e.code);
                }
            }
        }
        Ok(started)
    }

    /// Headless agents have no terminal to observe. Never synthesize screen evidence or
    /// trust a claimed state to clear a blocked adapter permission.
    pub(crate) fn structured_view(
        &self,
        name: &str,
        expected: Option<&str>,
        detail: bool,
    ) -> CallResult {
        self.structured_view_projection(name, expected, detail, true)
    }

    pub(crate) fn structured_view_for_list(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> CallResult {
        self.structured_view_projection(name, expected, false, false)
    }

    fn structured_view_projection(
        &self,
        name: &str,
        expected: Option<&str>,
        detail: bool,
        include_places: bool,
    ) -> CallResult {
        let (sid, mut view) = {
            let agents = self.agents.locked();
            let ag = agents
                .get(name)
                .ok_or_else(|| err("not_found", "agent is gone"))?;
            self.check_agent_session(name, &ag.session, expected)?;
            (
                ag.session.clone(),
                if include_places {
                    self.agent_view_identity(ag)
                } else {
                    self.agent_view_identity_for_list(ag)
                },
            )
        };
        let mut status = self.acp_view(name, Some(&sid))?;
        if let Some(fields) = status.as_object_mut() {
            // No raw tool payload in a listing or an unrelated caller's status read.
            if !detail || !crate::access::acts_for_person(&crate::access::current()) {
                fields.remove("events");
            } else if let Some(items) = fields.get_mut("events").and_then(Value::as_array_mut) {
                let mut bytes = 0;
                let count = items
                    .iter()
                    .rev()
                    .take_while(|e| {
                        bytes += serde_json::to_vec(e).map_or(usize::MAX, |v| v.len());
                        bytes <= 20 * 1024
                    })
                    .count();
                items.drain(..items.len().saturating_sub(count));
            }
            if !detail {
                fields.remove("reply");
            }
            if let Some(v) = view.as_object_mut() {
                v.append(fields);
            }
        }
        if let Some(text) = view["reply"]["text"].as_str() {
            let clean = super::sanitize(&self.scrub_text(text), 8192, true);
            view["reply"]["truncated"] = json!(clean.len() < text.len());
            view["reply"]["text"] = json!(clean);
            view["reply"]["untrusted"] = json!(true);
        }
        view["acp_schema"] = json!(acp::SCHEMA_VERSION);
        view["approval_pending"] = json!(view["state"] == "blocked");
        if view["state"] == "blocked" {
            view["wait"] = json!({"kind":"approval","source":"acp"});
        }
        if view["process"]["exited"] == true && view["submission_settled"] != true {
            view["state"] = json!(State::Unknown);
            view["lifecycle_state"] = json!(State::Unknown);
        }
        Ok(self.redact_value(&view))
    }

    pub(super) fn structured_prompt(
        self: &Arc<Self>,
        p: Value,
        sid: &str,
        grant: Option<&str>,
        managed_task_id: Option<&str>,
        recipient: Option<&super::runs::edits::ReviewRecipient>,
    ) -> CallResult {
        let name = p["agent"].as_str().unwrap_or_default().to_owned();
        self.x_check_holder(&name, sid, p["holder"].as_str())?;
        if !p["text"]
            .as_str()
            .is_some_and(|t| !t.is_empty() && t.len() <= 32 * 1024)
        {
            return Err(err(
                "invalid_params",
                "a prompt must contain 1 to 32768 bytes",
            ));
        }
        let wait = p["wait"] == true;
        let timeout = crate::pool::wait(p["timeout_ms"].as_u64(), 120_000);
        let mut admission = self.prompt_acp(p, Some(sid), grant, managed_task_id, recipient)?;
        if wait {
            let end = Instant::now() + timeout;
            loop {
                let v = self.structured_view(&name, Some(sid), true)?;
                if v["submission"] != admission["submission"] {
                    return Err(err("turn_replaced", "the ACP turn changed"));
                }
                let timed = Instant::now() >= end;
                if v["submission_settled"] == true
                    || v["approval_pending"] == true
                    || v["process"]["exited"] == true
                    || timed
                {
                    admission["state"] = v["state"].clone();
                    admission["settled"] = v["submission_settled"].clone();
                    admission["timed_out"] = json!(timed && v["submission_settled"] != true);
                    admission["reply"] = v["reply"].clone();
                    break;
                }
                if crate::runtime::lifecycle::cancelled() {
                    return Err(err("shutting_down", "prompt wait ended"));
                }
                std::thread::sleep(
                    end.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(40)),
                );
            }
        }
        Ok(admission)
    }
}

impl Runtime {
    pub(super) fn structured_cancel(
        &self,
        name: &str,
        p: &Value,
        expected: Option<&str>,
        run_id: Option<&str>,
        generation: Option<u64>,
    ) -> CallResult {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        self.x_check_holder(name, &sid, p["holder"].as_str())?;
        let before = self.structured_view(name, Some(&sid), false)?;
        let submission = &before["submission"];
        if generation.is_some_and(|g| Some(g) != submission["generation"].as_u64()) {
            return Err(err(
                "turn_replaced",
                "the worker has a different submission now",
            ));
        }
        if before["approval_pending"] == true
            && (expected.is_some() || !crate::access::acts_for_person(&crate::access::current()))
        {
            return Err(err("blocked", "this approval requires a person"));
        }
        let mut sent = self.cancel_acp_turn(name, Some(&sid), run_id, generation)?;
        let end = Instant::now()
            + Duration::from_millis(p["wait_ms"].as_u64().unwrap_or(1500).min(15000));
        let mut confirmed = false;
        while Instant::now() < end && !crate::runtime::lifecycle::cancelled() {
            let Ok(current) = self.structured_view(name, Some(&sid), false) else {
                break;
            };
            if &current["submission"] != submission {
                break;
            }
            if current["submission_settled"] == true {
                confirmed = current["stop_reason"] == "cancelled";
                break;
            }
            std::thread::sleep(
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(40)),
            );
        }
        sent["submission"] = submission.clone();
        sent["confirmed"] = json!(confirmed);
        sent["was_working"] = json!(before["state"] == "working");
        sent["method"] = json!("session/cancel");
        sent["source"] = json!("acp");
        Ok(sent)
    }
}
