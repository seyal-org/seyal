//! `agent.answer` on a routed prompt: claims the route like any other answer path.

use std::{sync::Arc, time::Instant};

use serde_json::json;

use super::{Choice, Phase, Route, ScreenRule, stale_request, store::tail_lines, who};
use crate::runtime::{Runtime, err};

#[derive(Debug)]
pub(in crate::agents) struct ManualClaim {
    pub(in crate::agents) digest: String,
    pub(in crate::agents) lines: Vec<String>,
    pub(in crate::agents) request: Option<String>,
    pub(in crate::agents) serial: Option<u64>,
}

impl Runtime {
    /// An explicit `agent.answer` is a decision for the prompt the answerer saw (`digest` when they
    /// name it). It claims the route like any other path, so it cannot double an answer already
    /// given, and is recorded with the lines that were shown. A prompt that is not routed (the
    /// agent has no ancestor) is only recorded.
    pub(in crate::agents) fn route_claim_manual(
        self: &Arc<Self>,
        session: &str,
        text: &str,
        rule: &ScreenRule,
        want_digest: Option<&str>,
    ) -> Result<ManualClaim, crate::proto::ErrorBody> {
        let (lines, digest) = self.shown_prompt(text, rule);
        if want_digest.is_some_and(|d| d != digest) {
            return Err(err(
                "stale_prompt",
                "the prompt on screen is not the one you saw; call agent.blocked again",
            ));
        }
        // A child (it has spawn ancestors) always has its answer claimed, even before the tick made
        // its route: the tick then finds a claimed route for this very prompt and types nothing.
        let routed = !self.pane_tree.locked().ancestors_of(session).is_empty();
        let (out, stale) = self.x_inner(|i| {
            let routes = &mut i.approvals.routes;
            // One rule whatever the tick last saw: an answer cannot be bound to a moving prompt.
            if routes.get(session).is_some_and(|r| r.churned.is_some()) {
                return Err(err(
                    "conflict",
                    "this prompt keeps changing, so an answer cannot be bound to it: answer it in the agent's own pane",
                ));
            }
            match routes.get_mut(session) {
                Some(r) if r.digest == digest => {
                    match r.phase {
                        Phase::Open => {}
                        Phase::Claimed => {
                            return Err(err("already_decided", "this prompt was already answered"));
                        }
                        Phase::Closed if r.churned.is_some() => {
                            return Err(err(
                                "conflict",
                                "this prompt keeps changing, so an answer cannot be bound to it: answer it in the agent's own pane",
                            ));
                        }
                        Phase::Closed => {
                            return Err(err(
                                "conflict",
                                "routing of this prompt is over (its request was cancelled or ended, it had no keys to type, or it went stale): answer it in the agent's own pane",
                            ));
                        }
                    }
                    r.phase = Phase::Claimed;
                    r.sent_at = Some(Instant::now());
                    Ok(((r.lines.clone(), r.request.clone(), Some(r.serial)), None))
                }
                _ if routed => {
                    let route = Route::new(&digest, &rule.id, lines.clone(), None, Phase::Claimed, None);
                    let serial = route.serial;
                    let stale = stale_request(routes.insert(session.to_string(), route));
                    Ok(((lines.clone(), None, Some(serial)), stale))
                }
                _ => Ok(((lines.clone(), None, None), None)),
            }
        })?;
        if let Some(id) = stale {
            self.withdraw_request(&id, "prompt_changed");
        }
        Ok(ManualClaim {
            digest,
            lines: out.0,
            request: out.1,
            serial: out.2,
        })
    }

    /// Reopen a manual claim when the terminal rejected the key before admitting it.
    pub(in crate::agents) fn route_release_manual(&self, session: &str, claim: Option<u64>) {
        self.x_inner(|i| {
            if let Some(route) = i.approvals.routes.get_mut(session)
                && Some(route.serial) == claim
                && route.phase == Phase::Claimed
            {
                if route.request.is_none() && route.decision.is_none() {
                    // This claim predated routing. Let the supervisor create its first request.
                    i.approvals.routes.remove(session);
                } else {
                    route.phase = Phase::Open;
                    route.sent_at = None;
                }
            }
        });
    }

    /// After the keys of `agent.answer` went out.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn route_note_answer(
        &self,
        name: &str,
        session: &str,
        digest: &str,
        rule: &str,
        lines: &[String],
        request: Option<&str>,
        choice: &str,
        claimed_by: Option<&str>,
    ) {
        if let Some(id) = request {
            self.withdraw_request(id, "answered_directly");
        }
        self.push_record(
            json!({"agent": name, "session": session, "digest": digest, "rule": rule,
            "choice": Choice::parse(choice).map(Choice::name),
            "decider": {"type": "person", "by": who(claimed_by)},
            "request": request, "outcome": "sent", "prompt": tail_lines(lines)}),
        );
    }
}
