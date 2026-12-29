//! The requests a person answers for a routed prompt.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Phase, Route, ScreenRule};
use crate::{runtime::Runtime, sync::LockExt};

impl Runtime {
    /// Withdraws a request this tick opened but could not attach to a route (the route moved on
    /// while it was being made). If a person answered it in that gap, nothing is typed, so the
    /// answer is recorded as unused and the request says so, instead of reading as handled.
    pub(super) fn drop_request(
        &self,
        id: &str,
        name: &str,
        session: &str,
        digest: &str,
        rule: &ScreenRule,
    ) {
        let answered = {
            let mut rq = self.requests.locked();
            match rq.items.get_mut(id) {
                Some(r) if r.status == crate::requests::Status::Answered => {
                    r.reason = Some("the prompt changed before this answer could be used; nothing was typed, so it is asked again".into());
                    true
                }
                _ => false,
            }
        };
        if answered {
            self.push_record(json!({"agent": name, "session": session, "digest": digest,
                "rule": rule.id, "choice": null, "decider": {"type": "none"}, "request": id,
                "outcome": "answer_unused", "prompt": []}));
        } else {
            self.withdraw_request(id, "prompt_changed");
        }
    }

    /// The one request of a prompt that keeps changing: it names the agent and says to answer in
    /// its own pane. It offers no keys, so nothing a person answers to it is typed.
    pub(super) fn open_churn_request(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        kind: &str,
        digest: &str,
        rule: &ScreenRule,
        lines: &[String],
    ) -> Result<String, crate::proto::ErrorBody> {
        let pane = self
            .agents
            .locked()
            .get(name)
            .filter(|a| a.session == session)
            .and_then(|a| a.pane.clone());
        let review = json!({
            "kind": "agent_prompt", "version": 1, "churning": true,
            "agent": name, "agent_kind": kind, "session": session, "digest": digest,
            "pane": pane,
            "rule": rule.id, "rule_digest": rule.digest(),
            "can_approve": false, "can_deny": false, "prompt": lines,
            "effect": "Nothing is typed. This prompt keeps changing, so an answer cannot be bound to what you saw (the prompt shown is from when it started changing): answer it in the agent's own pane.",
        });
        let made = self.request_create_reviewed(
            json!({"kind": "approve",
                "title": format!("{name} is asking for permission (the prompt keeps changing: answer in its pane)"),
                "detail": format!("The prompt keeps changing, so what is shown here may be out of date; the agent's own pane shows what it asks now. When it started changing it read:\n{}", lines.join("\n")),
                "agent": name, "pane": pane}),
            review,
        )?;
        Ok(made["id"].as_str().unwrap_or_default().to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_request(
        self: &Arc<Self>,
        name: &str,
        session: &str,
        kind: &str,
        digest: &str,
        rule: &ScreenRule,
        lines: &[String],
        ancestors: &[(String, Option<String>)],
    ) -> Result<String, crate::proto::ErrorBody> {
        let detail = lines.join("\n");
        let pane = self
            .agents
            .locked()
            .get(name)
            .filter(|a| a.session == session)
            .and_then(|a| a.pane.clone());
        let review = json!({
            "kind": "agent_prompt", "version": 1, "churning": false,
            "agent": name, "agent_kind": kind, "session": session, "digest": digest,
            "pane": pane,
            "rule": rule.id, "rule_digest": rule.digest(),
            "can_approve": !rule.approve_keys.is_empty(), "can_deny": !rule.deny_keys.is_empty(),
            "below": ancestors.iter().filter_map(|a| a.1.clone()).collect::<Vec<_>>(),
            "prompt": lines,
            "effect": "Types the manifest's approve or deny keys into that agent's terminal, once, only while this exact prompt is still showing.",
        });
        let made = self.request_create_reviewed(
            json!({"kind": "approve", "title": format!("{name} is asking for permission"),
                "detail": detail, "agent": name, "pane": pane}),
            review,
        )?;
        Ok(made["id"].as_str().unwrap_or_default().to_string())
    }

    /// The request a person answers for this blocked agent, so an orchestrator that cannot call
    /// `agent.approvals` can still tell its user which one to answer.
    pub(crate) fn add_blocked_request(&self, view: &mut Value) {
        if view["lifecycle_state"] != "blocked" {
            return;
        }
        let Some(session) = view["session"].as_str() else {
            return;
        };
        let id = self.x_inner(|i| {
            i.approvals
                .routes
                .get(session)
                .filter(|r| r.phase == Phase::Open)
                .and_then(|r| r.request.clone())
        });
        if let Some(id) = id {
            view["blocked_request"] = json!(id);
        }
    }

    /// Digest of the full shown prompt, for `agent.blocked` and `agent.answer {digest}`.
    pub(crate) fn prompt_digest_of(&self, rule: &ScreenRule, text: &str) -> String {
        self.shown_prompt(text, rule).1
    }
}

/// The request a replaced route leaves behind that must be withdrawn: an open one, and the
/// informational one of a churning prompt (its route is closed, its request is not).
pub(super) fn stale_request(old: Option<Route>) -> Option<String> {
    old.filter(|o| o.phase == Phase::Open || o.churned.is_some())
        .and_then(|o| o.request)
}
