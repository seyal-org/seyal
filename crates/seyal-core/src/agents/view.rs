//! Agent view projection and run-bound status metadata.

use super::*;

#[derive(Clone, Default)]
pub(super) struct InitialPromptReceipt {
    pub run_id: String,
    pub status: String,
    pub reason: String,
}

impl Runtime {
    /// The existing `agent.get` view (state, source, text); no ext hooks.
    /// Manifest detection can only *raise* a block (a safety signal); it never hides one.
    pub(crate) fn x_view(self: &Arc<Self>, name: &str) -> CallResult {
        self.x_view_projection(name, true)
    }

    pub(crate) fn x_view_for_list_with_current_dir(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<(Value, Option<String>), ErrorBody> {
        let (mut view, current_dir) = self.agent_json_for_list_with_current_dir(name, None)?;
        view["mail_unread"] = json!(0);
        if let Some(session) = view["session"].as_str()
            && let Some(mail) = self.packs.mail_facts(self, name, session)
        {
            view["mail"] = json!({
                "unread_count": mail.unread_count,
                "unwoken_count": mail.unwoken_count,
                "last_unwoken_reason": mail.last_unwoken_reason,
            });
            view["mail_unread"] = json!(mail.unread_count);
        }
        if view["driver"] != "acp" {
            view["approval_pending"] = json!(
                self.agents
                    .locked()
                    .get(name)
                    .is_some_and(|agent| agent.approval_guard.is_some())
            );
            self.add_reported_turn(name, &mut view);
            self.add_initial_prompt(&mut view);
            self.add_blocked_request(&mut view);
        } else {
            self.add_initial_prompt(&mut view);
        }
        Ok((view, current_dir))
    }

    fn x_view_projection(self: &Arc<Self>, name: &str, include_places: bool) -> CallResult {
        let mut view = match if include_places {
            self.agent_json(name, true, None)
        } else {
            self.agent_json_for_list(name, None)
        } {
            Ok(view) => view,
            Err(error) if error.code == "foreground_changed" => {
                let agents = self.agents.locked();
                let agent = agents
                    .get(name)
                    .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
                let mut view = if include_places {
                    self.agent_view_identity(agent)
                } else {
                    self.agent_view_identity_for_list(agent)
                };
                view["text"] = json!("");
                view["state"] = json!(State::Unknown);
                view["source"] = json!(Source::Observed);
                view["lifecycle_state"] = json!(State::Unknown);
                view["lifecycle_source"] = json!(Source::Observed);
                view["process"] = json!({"exited": false});
                view["submission_settled"] = json!(false);
                view["wait"] = agent
                    .report
                    .as_ref()
                    .and_then(|report| report.wait.as_ref())
                    .map(|wait| wait.to_json(0))
                    .unwrap_or(Value::Null);
                view
            }
            Err(error) => return Err(error),
        };
        self.add_agent_state_projection(&mut view);
        view["mail_unread"] = json!(0);
        if let Some(session) = view["session"].as_str()
            && let Some(mail) = self.packs.mail_facts(self, name, session)
        {
            view["mail"] = json!({
                "unread_count": mail.unread_count,
                "unwoken_count": mail.unwoken_count,
                "last_unwoken_reason": mail.last_unwoken_reason,
            });
            view["mail_unread"] = json!(mail.unread_count);
        }
        if view["driver"] == "acp" {
            self.add_initial_prompt(&mut view);
            return Ok(view);
        }
        view["approval_pending"] = json!(
            self.agents
                .locked()
                .get(name)
                .is_some_and(|agent| agent.approval_guard.is_some())
        );
        self.add_reported_turn(name, &mut view);
        self.add_initial_prompt(&mut view);
        self.add_blocked_request(&mut view);
        Ok(view)
    }

    pub(super) fn x_view_in_session(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> CallResult {
        self.retry_agent_sample(name, expected, |sid| {
            self.x_view_with_evidence(name, Some(sid))
                .map(|(view, _)| view)
        })
    }

    pub(super) fn x_view_with_evidence(
        self: &Arc<Self>,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(Value, StateEvidence), ErrorBody> {
        let (mut view, evidence) = self.agent_json_with_evidence(name, true, expected)?;
        self.add_reported_turn(name, &mut view);
        self.add_initial_prompt(&mut view);
        self.add_blocked_request(&mut view);
        Ok((view, evidence))
    }

    fn add_initial_prompt(&self, view: &mut Value) {
        let (Some(name), Some(session), Some(run_id)) = (
            view["agent"].as_str(),
            view["session"].as_str(),
            view["run_id"].as_str(),
        ) else {
            return;
        };
        let receipt = self
            .ext
            .inner
            .locked()
            .per
            .get(name)
            .filter(|per| per.session == session)
            .and_then(|per| per.slots.get::<InitialPromptReceipt>())
            .filter(|receipt| receipt.run_id == run_id)
            .cloned();
        if let Some(receipt) = receipt {
            view["initial_prompt"] = json!({"status": receipt.status, "reason": receipt.reason});
        }
    }

    fn add_reported_turn(&self, name: &str, view: &mut Value) {
        let turn = self
            .ext
            .inner
            .locked()
            .per
            .get(name)
            .filter(|per| view["session"].as_str() == Some(per.session.as_str()))
            .and_then(|per| per.turn.clone());
        if let Some(turn) = turn {
            view["turn"] = json!({"id": turn, "source": "reported"});
        }
    }
}
