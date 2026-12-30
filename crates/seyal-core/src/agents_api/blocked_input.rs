//! Raw input from a managed caller into a session whose agent waits for a person's approval.
//!
//! A caller that holds a token or any narrowed grant must not answer a child's permission dialog
//! with raw keys, text or a script: `agent.answer` (scope `approve`, bound to the prompt's
//! fingerprint) and the person at the window are the ways to answer. The embedding application
//! (the window) and an unrestricted same-user connection are not held to this: a process of the
//! same user with no token is a full caller by design.

use super::*;
use crate::access::{Caller, Trust};

pub(super) fn screen_draft_present(
    draft: crate::agents::manifest::Draft,
    input: &str,
    unsent: bool,
) -> bool {
    match draft {
        crate::agents::manifest::Draft::Present => true,
        crate::agents::manifest::Draft::Absent => unsent && !input.trim().is_empty(),
        crate::agents::manifest::Draft::Unknown => unsent,
    }
}

impl Runtime {
    /// Refuses `method` when `caller` is a managed caller and an agent in a session the call types
    /// into is blocked on approval. Holds no lock across the state sample.
    pub(crate) fn refuse_blocked_input(
        &self,
        caller: &Caller,
        method: &str,
        p: &Value,
    ) -> Result<(), crate::proto::ErrorBody> {
        if caller.trust == Trust::Embedded || caller.unlimited() {
            return Ok(());
        }
        for sid in self.raw_input_targets(method, p) {
            if self.approval_pending(&sid) {
                return Err(err(
                    "blocked",
                    "the agent in this session is waiting for a person's approval; raw input from a token is refused (answer in the Seyal window, or use agent.answer)",
                ));
            }
        }
        Ok(())
    }

    /// Bulk session-input actions that inject or submit text and so would merge with, or send, a
    /// person's unsent draft. `session.send_text`, `session.type_text` and `session.send_key` call
    /// [`Runtime::guard_session_input`] in their own handlers; these five bypassed it —
    /// `session.paste` because `scripting::intercept` short-circuits its core handler, the rest
    /// because their handlers never called it — so an automated caller could write over a draft
    /// through them (#374). Guarding them here, before dispatch, closes all five at once.
    const DRAFT_GUARDED: &'static [&'static str] = &[
        "session.paste",
        "session.insert_path",
        "session.paste_image",
        "session.run",
        "pane.broadcast_text",
    ];

    /// Applies the session-input draft guard to the bulk-input actions that did not already carry
    /// it, using the same [`Runtime::guard_session_input`] the other input actions use (identical
    /// caller skip, blocked-dialog exception and `person_draft` refusal). A person is never held.
    pub(crate) fn refuse_person_draft(
        &self,
        _caller: &Caller,
        method: &str,
        p: &Value,
    ) -> Result<(), crate::proto::ErrorBody> {
        if !Self::DRAFT_GUARDED.contains(&method) {
            return Ok(());
        }
        for sid in self.raw_input_targets(method, p) {
            self.guard_session_input(&sid)?;
        }
        Ok(())
    }

    /// The sessions an action types into; empty for any other action.
    fn raw_input_targets(&self, method: &str, p: &Value) -> Vec<String> {
        match method {
            "session.send_text"
            | "session.type_text"
            | "session.insert_path"
            | "session.paste"
            | "session.paste_image"
            | "session.send_key"
            | "session.mouse"
            | "session.wheel"
            | "session.click_cursor"
            | "session.run"
            | "buffer.paste"
            | "tape.run" => p["session"]
                .as_str()
                .map(str::to_string)
                .into_iter()
                .collect(),
            "agent.keys" | "agent.interrupt" | "agent.cancel" => p["agent"]
                .as_str()
                .and_then(|name| self.x_session(name).ok())
                .into_iter()
                .collect(),
            "pane.broadcast_text" => {
                let m = self.model.locked();
                let panes = m.selected_visible_panes().unwrap_or_default();
                panes
                    .iter()
                    .filter_map(|id| m.panes.iter().find(|x| &x.id == id))
                    .map(|x| x.session.clone())
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether the agent in `sid` is blocked and not on a plain question. A sample that could not
    /// settle (a report or the screen changed under it, or any other error) counts as blocked; one with no agent to
    /// sample does not.
    fn approval_pending(&self, sid: &str) -> bool {
        let Some(name) = self.agent_of_session(sid) else {
            return false;
        };
        match self.agent_state(&name, Some(sid)) {
            Ok(view) => {
                view.approval_guarded
                    || (view.lifecycle.0 == State::Blocked
                        && view
                            .wait
                            .as_ref()
                            .and_then(|w| w["kind"].as_str())
                            .is_none_or(|k| k != "input"))
            }
            // Any sample that cannot be taken is treated as blocked: input must not slip past a
            // dialog because the state check failed.
            Err(_) => true,
        }
    }
}
