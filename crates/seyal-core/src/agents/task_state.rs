//! Shared task status and bounded untrusted-text projections.

use super::super::{manifest::redact, sanitize};
use crate::runtime::Runtime;
use serde_json::json;

#[path = "task_state/states.rs"]
mod states;
pub(crate) use states::{add_state_fields, add_task_state_fields};

/// Statuses after which a task never changes again.
const TERMINAL: &[&str] = &[
    "done",
    "failed",
    "undelivered",
    "orphaned",
    "cancelled",
    "deadline",
    "dependency_failed",
    "suspended",
];

/// Whether a raw task status is the one Core words as Failed.
pub(crate) fn is_failed_status(status: &str) -> bool {
    states::state(status).is_some_and(|state| state.id == "failed")
}

pub(crate) fn is_terminal(status: &str) -> bool {
    TERMINAL.contains(&status)
}

/// Longest result text kept on a task and returned by an await.
const RESULT_MAX: usize = 16 * 1024;

pub(crate) fn bounded(text: &str) -> String {
    sanitize(&redact(text).0, RESULT_MAX, true)
}

impl Runtime {
    /// The cancel of a task whose agent was asked to stop has been seen through (or has not been
    /// within the wait): `confirmed` says which. Never writes over an ended task.
    pub(super) fn set_cancel(&self, id: &str, confirmed: bool) {
        self.x_team(|i| {
            if let Some(t) = i.tasks.get_mut(id)
                && t.status == "cancel_requested"
                && !t
                    .ext
                    .as_ref()
                    .is_some_and(|ext| ext.close_pending.is_some())
            {
                t.status = "cancelled".into();
                if let Some(e) = t.ext.as_mut() {
                    let mut c = e.cancel.clone().unwrap_or_else(|| json!({}));
                    c["confirmed"] = json!(confirmed);
                    e.cancel = Some(c);
                }
            }
        });
        self.persist_task(id);
    }
}
