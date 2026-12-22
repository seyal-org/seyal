//! The input gate: while a child's prompt is open, input that could type the answer is refused to
//! a caller without `approve` (called from `Runtime::gate`, reads state only).

use crate::sync::LockExt;

use serde_json::Value;

use super::Phase;
use crate::{
    agent::State,
    runtime::{Runtime, err},
};

/// `input`-scope actions the gate lets through, each traced to what it does and why that cannot
/// type an answer into a prompt. Anything that reaches the pty with keys, text, mouse or wheel
/// events (`session.wheel` and `session.mouse` included) is gated. Every other `input` action is
/// gated too; a test lists the registry against this table.
pub(crate) const INPUT_NOT_GATED: &[(&str, &str)] = &[
    (
        "session.select",
        "selection only (engine state, no pty write)",
    ),
    (
        "session.select_drag",
        "selection and viewport only (no pty write)",
    ),
    (
        "session.select_end",
        "selection and clipboard copy (no pty write)",
    ),
    (
        "session.scroll",
        "viewport only (engine state, no pty write)",
    ),
    (
        "session.prompt_jump",
        "viewport only (moves to a prompt mark)",
    ),
    (
        "session.theme",
        "palette and cursor shape (engine state; no keys or text)",
    ),
    (
        "copymode.enter",
        "Core-side copy mode (nothing reaches the program)",
    ),
    ("copymode.move", "Core-side copy mode"),
    ("copymode.select", "Core-side copy mode"),
    ("copymode.swap_ends", "Core-side copy mode"),
    ("copymode.search", "Core-side copy mode"),
    (
        "copymode.yank",
        "Core-side copy mode (copies, types nothing)",
    ),
    ("copymode.cancel", "Core-side copy mode"),
    ("tape.record_start", "the recorder only watches input"),
    ("tape.record_pause", "the recorder only watches input"),
    ("tape.record_stop", "the recorder only watches input"),
    (
        "agent.interrupt",
        "stops the agent (the safe direction); types no answer",
    ),
    (
        "agent.cancel",
        "cancels a task, interrupting the agent (the safe direction)",
    ),
    (
        "agent.queue_reply",
        "queued text is typed only when the agent reads as idle and the screen is the one its evidence read, never into a blocked prompt",
    ),
    ("agent.mail_send", "mail is data held by Core"),
    ("agent.mail_ack", "mail is data held by Core"),
    ("agent.delegation_result", "a result is data held by Core"),
    ("agent.result", "a result is data held by Core"),
    (
        "pane.report",
        "an agent's own state report (data); types nothing",
    ),
    (
        "pane.subagent",
        "an agent hook's own claim about its subagents; types nothing",
    ),
];

fn not_gated(method: &str) -> bool {
    INPUT_NOT_GATED.iter().any(|(m, _)| *m == method)
}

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
        self.action_scope(method).as_deref() == Some("input") && !not_gated(method)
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
