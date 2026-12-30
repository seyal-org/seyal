//! Revocation ownership for work crossing a live PTY handoff.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{MAX_LIVE, MAX_LIVE_KIND};
use crate::{
    profiles::is_opt_in,
    proto::ErrorBody,
    runtime::{Runtime, err},
    security::token::Tokens,
};

/// Whether the successor adopts the agent `name` in `session`; the agents layer answers.
pub(crate) type AdoptedAgents<'a> = &'a dyn Fn(&str, &str) -> bool;

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct HandoffWork(Vec<GrantWork>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GrantWork {
    grant: String,
    /// The exact active token row; opt-ins have a distinct persisted identity instead.
    fingerprint: Option<String>,
    work: Vec<Work>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", deny_unknown_fields, rename_all = "snake_case")]
enum Work {
    Session { session: String },
    Agent { name: String, session: String },
}

fn unsafe_transfer() -> ErrorBody {
    err(
        "handoff_failed",
        "grant-owned work could not be safely transferred",
    )
}

impl HandoffWork {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn snapshot(
        runtime: &Runtime,
        sessions: &[String],
        agents: AdoptedAgents<'_>,
    ) -> Result<Self, ErrorBody> {
        let opt_in = runtime.settings.locked().opt_in().map(str::to_owned);
        let tokens = runtime.tokens();
        let mut grants = Vec::new();
        for (grant, entries) in &tokens.owned {
            if entries.is_empty() {
                continue;
            }
            let work = entries
                .iter()
                .map(|(kind, id, session)| match (*kind, session) {
                    ("session", None) => Ok(Work::Session {
                        session: id.clone(),
                    }),
                    ("agent", Some(session)) => Ok(Work::Agent {
                        name: id.clone(),
                        session: session.clone(),
                    }),
                    _ => Err(unsafe_transfer()),
                })
                .collect::<Result<_, _>>()?;
            grants.push(GrantWork {
                fingerprint: owner_fingerprint(&tokens, opt_in.as_deref(), grant)?,
                grant: grant.clone(),
                work,
            });
        }
        grants.sort_unstable_by(|a, b| a.grant.cmp(&b.grant));
        let receipt = Self(grants);
        receipt.checked_owners(&tokens, opt_in.as_deref(), sessions, agents)?;
        Ok(receipt)
    }

    /// Independently verify the loaded grant state and every adopted binding before installing
    /// revocation ownership. The successor has no prior ownership and is not serving yet.
    pub(crate) fn restore(
        self,
        runtime: &Runtime,
        sessions: &[String],
        agents: AdoptedAgents<'_>,
    ) -> Result<(), ErrorBody> {
        let opt_in = runtime.settings.locked().opt_in().map(str::to_owned);
        let mut tokens = runtime.tokens();
        if !tokens.owned.is_empty() {
            return Err(unsafe_transfer());
        }
        tokens.owned = self.checked_owners(&tokens, opt_in.as_deref(), sessions, agents)?;
        Ok(())
    }

    fn checked_owners(
        &self,
        tokens: &Tokens,
        opt_in: Option<&str>,
        sessions: &[String],
        agents: AdoptedAgents<'_>,
    ) -> Result<HashMap<String, Vec<super::Entry>>, ErrorBody> {
        if self.is_empty() {
            return Ok(HashMap::new());
        }
        let disk = Tokens::load_tentative(tokens.file.clone())?;
        let offered: HashSet<&str> = sessions.iter().map(String::as_str).collect();
        let mut unique_work = HashSet::new();
        let mut owners = HashMap::new();
        for grant in &self.0 {
            if grant.work.is_empty()
                || owner_fingerprint(tokens, opt_in, &grant.grant)? != grant.fingerprint
                || owner_fingerprint(&disk, opt_in, &grant.grant)? != grant.fingerprint
            {
                return Err(unsafe_transfer());
            }
            let mut owned = Vec::new();
            let mut session_count = 0;
            let mut agent_count = 0;
            for entry in &grant.work {
                let (kind, id, session, agent_session) = match entry {
                    Work::Session { session } => {
                        session_count += 1;
                        ("session", session, session, None)
                    }
                    Work::Agent { name, session } if agents(name, session) => {
                        agent_count += 1;
                        ("agent", name, session, Some(session.clone()))
                    }
                    Work::Agent { .. } => return Err(unsafe_transfer()),
                };
                if !offered.contains(session.as_str()) || !unique_work.insert((kind, id)) {
                    return Err(unsafe_transfer());
                }
                owned.push((kind, id.clone(), agent_session));
            }
            if session_count > MAX_LIVE_KIND
                || agent_count > MAX_LIVE
                || owners.insert(grant.grant.clone(), owned).is_some()
            {
                return Err(unsafe_transfer());
            }
        }
        Ok(owners)
    }
}

fn owner_fingerprint(
    tokens: &Tokens,
    opt_in: Option<&str>,
    grant: &str,
) -> Result<Option<String>, ErrorBody> {
    if is_opt_in(grant) && opt_in == Some(grant) {
        return Ok(None);
    }
    tokens
        .handoff_owner_fingerprint(grant)
        .map(Some)
        .ok_or_else(unsafe_transfer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn handoff_ownership_checks_the_live_and_durable_grant_and_exact_session() {
        let dir = crate::test_support::root().join(format!(
            "handoff-grant-{}",
            crate::private::random_hex(4).unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tokens.json");
        let mut incumbent = Tokens::load(Some(file.clone()));
        let (grant, secret) = incumbent
            .issue("owner", "agent", "test", vec!["read".into()], None, 600)
            .unwrap();
        let agents = |_: &str, _: &str| false;
        let receipt = HandoffWork(vec![GrantWork {
            fingerprint: incumbent.handoff_owner_fingerprint(&grant),
            grant: grant.clone(),
            work: vec![Work::Session {
                session: "s1".into(),
            }],
        }]);
        let wire = serde_json::to_string(&receipt).unwrap();
        assert!(!wire.contains(&secret));
        assert!(!wire.contains(&incumbent.items[0].hash));
        let receipt: HandoffWork = serde_json::from_str(&wire).unwrap();
        let sessions = ["s1".into(), "s2".into()];
        let successor = Tokens::load_tentative(Some(file.clone())).unwrap();
        let owners = receipt
            .checked_owners(&successor, None, &sessions, &agents)
            .unwrap();
        assert_eq!(
            owners.get(&grant).unwrap(),
            &[("session", "s1".into(), None)]
        );
        assert!(
            receipt
                .checked_owners(&successor, None, &sessions[1..], &agents)
                .is_err()
        );

        let mut narrowed = Tokens::load_tentative(Some(file.clone())).unwrap();
        narrowed.items[0].scopes.clear();
        assert!(
            receipt
                .checked_owners(&narrowed, None, &sessions, &agents)
                .is_err()
        );

        assert!(incumbent.revoke(&grant));
        assert!(
            receipt
                .checked_owners(&successor, None, &sessions, &agents)
                .is_err()
        );
        let revoked = Tokens::load_tentative(Some(file.clone())).unwrap();
        assert!(
            receipt
                .checked_owners(&revoked, None, &sessions, &agents)
                .is_err()
        );

        std::fs::remove_file(file).unwrap();
        assert!(
            receipt
                .checked_owners(&successor, None, &sessions, &agents)
                .is_err()
        );
    }

    #[test]
    fn handoff_ownership_uses_the_current_opt_in_generation() {
        let agents = |_: &str, _: &str| false;
        let grant = "@mcp-opt-in:already-approved";
        let receipt = HandoffWork(vec![GrantWork {
            fingerprint: None,
            grant: grant.into(),
            work: vec![Work::Session {
                session: "s1".into(),
            }],
        }]);
        let tokens = Tokens::default();
        let sessions = ["s1".into()];
        assert!(
            receipt
                .checked_owners(&tokens, Some(grant), &sessions, &agents)
                .is_ok()
        );
        assert!(
            receipt
                .checked_owners(&tokens, None, &sessions, &agents)
                .is_err()
        );
        assert!(
            receipt
                .checked_owners(
                    &tokens,
                    Some("@mcp-opt-in:a-new-approval"),
                    &sessions,
                    &agents
                )
                .is_err()
        );
    }
}
