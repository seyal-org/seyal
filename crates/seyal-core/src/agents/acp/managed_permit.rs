//! Private, exact pane-token authority carried by one managed ACP child.

use super::{Runtime, StartAcp};
use crate::sync::LockExt;
use std::path::Path;

/// The one accepted credential shape for this internal capability. Callers separately prove
/// that the request originated from this pane and that its parent occupancy is current.
pub(crate) fn pane_token_matches(
    token: &crate::security::token::Grant,
    token_id: &str,
    session: &str,
    pane: &str,
) -> bool {
    let exact_one = |actual: Option<&[String]>, expected: &str| {
        actual.is_some_and(|items| items.len() == 1 && items[0] == expected)
    };
    token.id == token_id
        && token.kind == "agent"
        && token.subject == format!("{}{}", crate::security::token::PANE_SUBJECT_PREFIX, session)
        && token.origin == Some(crate::security::token::Origin::Pane(session.into()))
        && exact_one(token.sessions.as_deref(), session)
        && exact_one(token.panes.as_deref(), pane)
        && token.scopes.len() == 3
        && ["read", "input", crate::access::SPAWN_SCOPE]
            .iter()
            .all(|scope| token.scopes.iter().any(|actual| actual == scope))
        && token.actions.is_none()
        && token.profile.is_none()
        && token.authenticatable(crate::security::token::now())
}

/// Never serialized; task/run/session binding is retained only while this child is live.
#[derive(Clone)]
pub(crate) struct PaneTaskGrant {
    pub(crate) token_id: String,
    pub(crate) pane: String,
    pub(crate) session: String,
    pub(crate) parent: String,
    pub(crate) parent_run: String,
    pub(crate) kind: String,
    pub(crate) cwd: String,
    pub(crate) child_name: Option<String>,
    pub(crate) task_id: Option<String>,
}

impl Runtime {
    pub(super) fn pane_task_grant_active(
        &self,
        permit: &PaneTaskGrant,
        start: &StartAcp,
        cwd: &Path,
    ) -> bool {
        if permit.task_id.as_deref().is_none_or(str::is_empty)
            || permit.parent != start.parent.as_deref().unwrap_or("")
            || permit.kind != start.kind
            || permit.cwd != cwd.to_string_lossy()
            || permit
                .child_name
                .as_deref()
                .is_some_and(|name| name != start.name)
            || !self.grant_alive(&permit.token_id)
        {
            return false;
        }
        let agents = self.agents.locked();
        let Some(parent) = agents.get(&permit.parent) else {
            return false;
        };
        if parent.session != permit.session
            || parent.run.id != permit.parent_run
            || parent.pane.as_deref() != Some(permit.pane.as_str())
        {
            return false;
        }
        let tokens = self.tokens();
        tokens
            .items
            .iter()
            .any(|token| pane_token_matches(token, &permit.token_id, &permit.session, &permit.pane))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::token::{Grant, Origin};

    fn grant() -> Grant {
        Grant {
            id: "pane-grant".into(),
            label: "pane p1".into(),
            kind: "agent".into(),
            subject: format!("{}s1", crate::security::token::PANE_SUBJECT_PREFIX),
            scopes: vec!["read".into(), "input".into(), "spawn".into()],
            sessions: Some(vec!["s1".into()]),
            panes: Some(vec!["p1".into()]),
            hosts: None,
            expires: crate::security::token::now() + 60,
            revoked: false,
            hash: "not-a-real-secret-hash".into(),
            profile: None,
            actions: None,
            single_use: false,
            used: false,
            policy_revision: None,
            origin: Some(Origin::Pane("s1".into())),
            person_opened_pane: false,
            protected: false,
            kube_contexts: None,
            families: None,
        }
    }

    #[test]
    fn pane_permit_accepts_only_the_exact_runtime_owned_token_shape() {
        assert!(pane_token_matches(&grant(), "pane-grant", "s1", "p1"));

        let mut changed = grant();
        changed.actions = Some(vec!["agent.task".into()]);
        assert!(!pane_token_matches(&changed, "pane-grant", "s1", "p1"));

        let mut changed = grant();
        changed.scopes.push("task".into());
        assert!(!pane_token_matches(&changed, "pane-grant", "s1", "p1"));

        let mut changed = grant();
        changed.origin = Some(Origin::User);
        assert!(!pane_token_matches(&changed, "pane-grant", "s1", "p1"));
        assert!(!pane_token_matches(&grant(), "other", "s1", "p1"));
        assert!(!pane_token_matches(&grant(), "pane-grant", "s2", "p1"));
        assert!(!pane_token_matches(&grant(), "pane-grant", "s1", "p2"));
    }
}
