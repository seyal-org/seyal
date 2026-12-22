//! The input gate: while a child's prompt is open, input that could type the answer is refused to
//! a caller without `approve` (called from `Runtime::gate`, reads state only).

use crate::sync::LockExt;

use serde_json::Value;

use super::Phase;
use crate::{
    agent::State,
    runtime::{Runtime, err},
};

/// `input`-scope actions that do not put a program-readable answer into a session, so the gate
/// lets them through: selection and copy mode only move Core's own view, a wheel scrolls, the
/// recorder only watches, `agent.interrupt` only stops (the safe direction), mail, results,
/// `pane.report` and `pane.subagent` (an agent hook's own claims) carry data to or from Core and type nothing, and the rest do not name a session. Every other `input` action is gated; a test lists the registry against this.
pub(crate) const INPUT_NOT_GATED: &[&str] = &[
    "session.select",
    "session.select_drag",
    "session.select_end",
    "session.wheel",
    "copymode.enter",
    "copymode.move",
    "copymode.select",
    "copymode.swap_ends",
    "copymode.search",
    "copymode.yank",
    "copymode.cancel",
    "tape.record_start",
    "tape.record_pause",
    "tape.record_stop",
    "agent.interrupt",
    "agent.cancel",
    "agent.queue_reply",
    "agent.mail_send",
    "agent.mail_ack",
    "agent.delegation_result",
    "agent.result",
    "pane.report",
    "pane.subagent",
    "session.scroll",
    "session.prompt_jump",
    "session.theme",
];
impl Runtime {
    /// Input that could answer a child's prompt (keys, text, paste) is refused to a caller without
    /// `approve` while that child's prompt is open or still showing: a pane token with `input` could
    /// otherwise type the yes itself. Called from the gate; reads state only.
    pub(crate) fn route_input_gate(
        &self,
        caller: &crate::access::Caller,
        method: &str,
        p: &Value,
    ) -> Option<crate::proto::ErrorBody> {
        if caller.has("approve") || !self.gates_input(method) {
            return None;
        }
        let session = match (
            p["session"].as_str(),
            p["agent"].as_str(),
            p["pane"].as_str(),
        ) {
            (Some(s), ..) => s.to_string(),
            (None, Some(a), _) => self.agents.locked().get(a)?.session.clone(),
            (None, None, Some(pane)) => self.pane_session(pane)?,
            // Names no session: a broadcast reaches every visible pane, so any open prompt counts.
            _ if method == "pane.broadcast_text" => {
                let open = self.x_inner(|i| {
                    i.approvals
                        .routes
                        .iter()
                        .filter(|(_, r)| r.phase != Phase::Closed)
                        .map(|(s, _)| s.clone())
                        .collect::<Vec<_>>()
                });
                open.into_iter().find(|s| self.route_open(s))?
            }
            _ => return None,
        };
        self.route_open(&session).then(|| {
            err(
                "denied",
                format!(
                    "{method}: that agent is waiting on an approval prompt; only a person decides it (ask them to answer the request, see blocked_request in agent.get)"
                ),
            )
        })
    }

    /// Whether this action can type an answer into a session: any `input`-scope action that is not
    /// listed in `INPUT_NOT_GATED`, so a new input action is gated until someone says it is not.
    pub(crate) fn gates_input(&self, method: &str) -> bool {
        self.action_scope(method).as_deref() == Some("input") && !INPUT_NOT_GATED.contains(&method)
    }

    /// Whether a prompt of this session is open for a person: a route that is not over, or a child
    /// that reads as blocked before its route exists.
    fn route_open(&self, session: &str) -> bool {
        let routed = self.x_inner(|i| {
            i.approvals
                .routes
                .get(session)
                .is_some_and(|r| r.phase != Phase::Closed)
        });
        routed
            || (self
                .agents
                .locked()
                .values()
                .any(|a| a.session == session && a.last_display_state == State::Blocked)
                && !self.pane_tree.locked().ancestors_of(session).is_empty())
    }
}
