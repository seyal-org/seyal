//! The requests a person answers for a routed prompt.

use std::sync::Arc;

use serde_json::json;

use super::ScreenRule;
use crate::{runtime::Runtime, sync::LockExt};

impl Runtime {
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
        let pane = self.agents.locked().get(name).and_then(|a| a.pane.clone());
        let review = json!({
            "kind": "agent_prompt", "churning": true,
            "agent": name, "agent_kind": kind, "session": session, "digest": digest,
            "rule": rule.id, "rule_digest": rule.digest(),
            "can_approve": false, "can_deny": false, "prompt": lines,
            "effect": "Nothing is typed. This prompt keeps changing, so an answer cannot be bound to what you saw: answer it in the agent's own pane.",
        });
        let made = self.request_create_reviewed(
            json!({"kind": "approve",
                "title": format!("{name} is asking for permission (the prompt keeps changing: answer in its pane)"),
                "detail": lines.join("\n"), "agent": name, "pane": pane}),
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
        let pane = self.agents.locked().get(name).and_then(|a| a.pane.clone());
        let review = json!({
            "kind": "agent_prompt",
            "agent": name, "agent_kind": kind, "session": session, "digest": digest,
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
}
