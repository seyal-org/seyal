//! `agent.grant` and `agent.approvals`: a person's scoped, expiring permission for an ancestor run,
//! and the read side (rules, grants, pending prompts, the newest decisions).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{
    MAX_GRANT_SECS, MAX_GRANT_USES, MAX_GRANTS, MAX_LIST, MAX_SHOWN, Phase, now_ms,
    policy::{Choice, Grant, MAX_WORD},
    who,
};
use crate::runtime::{CallResult, Runtime, err};

fn word_list(p: &Value, key: &str) -> Result<Vec<String>, crate::proto::ErrorBody> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else {
        return Ok(vec![]);
    };
    let a = v
        .as_array()
        .filter(|a| a.len() <= MAX_LIST)
        .ok_or_else(|| {
            err(
                "invalid_params",
                format!("{key} is a list of up to {MAX_LIST}"),
            )
        })?;
    a.iter()
        .map(|x| {
            x.as_str()
                .filter(|s| {
                    !s.is_empty() && s.len() <= MAX_WORD && !s.chars().any(char::is_control)
                })
                .map(String::from)
                .ok_or_else(|| err("invalid_params", format!("{key}: words of 1..={MAX_WORD}")))
        })
        .collect()
}

impl Runtime {
    pub(super) fn x_grant(self: &Arc<Self>, p: &Value) -> CallResult {
        if let Some(id) = p["revoke"].as_str() {
            let hit = self.x_inner(|i| {
                i.approvals
                    .grants
                    .iter_mut()
                    .find(|g| g.id == id)
                    .map(|g| g.revoked = true)
                    .is_some()
            });
            if !hit {
                return Err(err("not_found", format!("no grant {id}")));
            }
            self.emit("agent.grant_revoked", json!({"grant": id, "by": who(None)}));
            self.push_record(
                json!({"agent": null, "session": null, "digest": id, "rule": null,
                "choice": null, "decider": {"type": "person", "by": who(None)}, "request": null,
                "outcome": "grant_revoked", "prompt": []}),
            );
            return Ok(json!({"grant": id, "revoked": true}));
        }
        if p["scope"].as_str().is_some_and(|s| s != "subtree") {
            return Err(err("invalid_params", "scope is subtree"));
        }
        let (holder, holder_session) = match (p["agent"].as_str(), p["session"].as_str()) {
            (Some(a), None) => (a.to_string(), self.x_session(a)?),
            (None, Some(s)) => {
                self.get(s)?;
                (self.agent_of_session(s).unwrap_or_default(), s.to_string())
            }
            _ => return Err(err("invalid_params", "name the run: agent or session")),
        };
        let rules: Vec<(String, String)> = word_list(p, "rules")?
            .into_iter()
            .map(|w| {
                w.rsplit_once(':')
                    .filter(|(i, d)| !i.is_empty() && d.len() == 16)
                    .map(|(i, d)| (i.to_string(), d.to_string()))
                    .ok_or_else(|| {
                        err(
                            "invalid_params",
                            "rules: name each prompt rule as id:digest (agent.blocked shows both)",
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
        if rules.is_empty() {
            return Err(err(
                "invalid_params",
                "rules: name the prompt rules this grant covers (agent.blocked shows a prompt's rule)",
            ));
        }
        let kinds = word_list(p, "kinds")?;
        let choice = match p["decision"].as_str() {
            None => Choice::Approve,
            Some(s) => Choice::parse(s)
                .ok_or_else(|| err("invalid_params", "decision is approve or deny"))?,
        };
        let secs = p["expires_secs"]
            .as_u64()
            .filter(|s| (1..=MAX_GRANT_SECS).contains(s))
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("expires_secs is required, 1..={MAX_GRANT_SECS}"),
                )
            })?;
        let uses = match p.get("max_uses").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|n| (1..=MAX_GRANT_USES as u64).contains(n))
                    .ok_or_else(|| {
                        err(
                            "invalid_params",
                            format!("max_uses is 1..={MAX_GRANT_USES}"),
                        )
                    })? as u32,
            ),
        };
        let now_ms = now_ms();
        let grant = self.x_inner(|i| {
            let now = Instant::now();
            i.approvals
                .grants
                .retain(|g| !g.revoked && g.expires > now && g.uses_left != Some(0));
            if i.approvals.grants.len() >= MAX_GRANTS {
                return Err(err("limit", format!("at most {MAX_GRANTS} live grants")));
            }
            i.approvals.next_grant += 1;
            let g = Grant {
                id: format!("grant{}", i.approvals.next_grant),
                holder_session,
                holder,
                kinds,
                rules,
                choice,
                expires: now + Duration::from_secs(secs),
                expires_ms: now_ms + secs * 1000,
                uses_left: uses,
                by: who(None),
                created_ms: now_ms,
                revoked: false,
            };
            i.approvals.grants.push(g.clone());
            Ok(g)
        })?;
        self.push_record(
            json!({"agent": grant.holder, "session": grant.holder_session,
            "digest": null, "rule": null, "choice": grant.choice.name(),
            "decider": {"type": "person", "by": grant.by, "grant": grant.id},
            "request": null, "outcome": "grant_created", "prompt": []}),
        );
        self.emit("agent.granted", grant_view(&grant));
        Ok(grant_view(&grant))
    }

    pub(super) fn x_approvals(self: &Arc<Self>, p: &Value) -> Value {
        let limit = p["limit"]
            .as_u64()
            .map_or(8, |n| n.clamp(1, MAX_SHOWN as u64)) as usize;
        let now = Instant::now();
        let (grants, records, pending) = self.x_inner(|i| {
            let grants: Vec<Value> = i
                .approvals
                .grants
                .iter()
                .filter(|g| !g.revoked && g.expires > now)
                .map(grant_view)
                .collect();
            let mut pending = i
                .approvals
                .routes
                .iter()
                .filter(|(_, r)| r.phase == Phase::Open)
                .map(|(s, r)| (r.first_seen_ms, s, r))
                .collect::<Vec<_>>();
            pending.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
            let pending: Vec<Value> = pending
                .into_iter()
                .take(MAX_SHOWN)
                .map(|(_, s, r)| {
                    json!({"session": s, "digest": r.digest, "rule": r.rule, "request": r.request,
                        "since_ms": r.first_seen_ms})
                })
                .collect();
            (
                grants,
                i.approvals
                    .records
                    .iter()
                    .rev()
                    .take(limit)
                    .cloned()
                    .collect::<Vec<_>>(),
                pending,
            )
        });
        let rules = match self.rules_setting() {
            Ok(r) => {
                let known = self.x_inner(|i| i.manifest.active.clone());
                json!(r.iter().map(|r| json!({"id": r.id, "kind": r.kind, "rule": r.rule,
                    "root": r.root, "digest": r.digest, "decision": r.decision,
                    "matches_a_known_rule": r.rule.as_deref().is_none_or(|id| known.knows_rule(id, r.digest.as_deref()))}))
                    .collect::<Vec<_>>())
            }
            Err(e) => json!({"error": e.to_string()}),
        };
        json!({"rules": rules, "grants": grants, "pending": pending, "decisions": records,
            "orchestrators_can_answer": false})
    }
}

pub(super) fn grant_view(g: &Grant) -> Value {
    json!({"grant": g.id, "to": g.holder, "session": g.holder_session, "scope": "subtree",
        "kinds": g.kinds, "rules": g.rules.iter().map(|(i, d)| format!("{i}:{d}")).collect::<Vec<_>>(), "decision": g.choice.name(),
        "expires_ms": g.expires_ms, "uses_left": g.uses_left, "by": g.by,
        "created_ms": g.created_ms})
}
