//! How a handover or delegation reads to an orchestrator that awaits it (`agent.await`).
//!
//! These tasks keep the statuses they always had: the receiver mails its result back and the task
//! sits at `result_ready`. For the one who awaits it, that is `done`: the receiver reported. An
//! ended receiver without a result is `orphaned`, never `done`, and a receiver blocked on a prompt
//! returns at once, because only a person answers it. A result is the receiver's own claim:
//! labelled `claimed` and `untrusted`, and cut to [`AWAIT_RESULT_BYTES`] in the reply so sixteen
//! of them fit one control frame.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::runtime::Runtime;

/// Longest result text an await returns for one of these tasks.
const AWAIT_RESULT_BYTES: usize = 2048;

/// Whether the task is a handover or delegation rather than a driven `agent.task`.
fn borrowed(kind: &str) -> bool {
    kind != "task"
}

/// The status of a handover or delegation as an orchestrator needs it.
fn outcome(
    status: &str,
    delivery: &str,
    has_result: bool,
    child_state: Option<&str>,
) -> &'static str {
    match (status, has_result, child_state) {
        (_, true, _) | ("result_ready", ..) => "done",
        ("undelivered", ..) => "undelivered",
        ("closed" | "parent_closed", ..) => "orphaned",
        (_, _, Some("done" | "failed")) | (_, _, None) => "orphaned",
        (_, _, Some("blocked")) => "blocked",
        ("queued", ..) => "queued",
        _ if delivery == "queued" => "queued",
        _ => "working",
    }
}

impl Runtime {
    /// The status an await and a task row show for `id`.
    pub(super) fn shown_status(self: &Arc<Self>, id: &str) -> Option<String> {
        let (kind, status, delivery, session, child, has_result) = self.x_inner(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.kind,
                    t.status.clone(),
                    t.delivery.clone(),
                    t.child_session.clone(),
                    t.child.clone(),
                    t.result.is_some(),
                )
            })
        })?;
        if borrowed(kind) {
            // Only a task that may still be waiting on its receiver needs the receiver's state.
            let state = (!has_result && status != "result_ready")
                .then(|| {
                    self.x_state_in_session(
                        &child,
                        Some(session.as_str()).filter(|s| !s.is_empty()),
                    )
                    .ok()
                    .and_then(|(v, _)| v["lifecycle_state"].as_str().map(String::from))
                })
                .flatten();
            let seen = if has_result || status == "result_ready" {
                None
            } else {
                state.as_deref()
            };
            return Some(outcome(&status, &delivery, has_result, seen).to_string());
        }
        Some(match status.as_str() {
            "running" | "result_ready" => "working".to_string(),
            "closed" | "parent_closed" => "orphaned".to_string(),
            s => s.to_string(),
        })
    }

    /// Shapes the row of a handover or delegation for an await; leaves a driven task's alone.
    pub(super) fn borrowed_row(&self, id: &str, row: &mut Value) {
        if !self.x_inner(|i| i.tasks.get(id).is_some_and(|t| borrowed(t.kind))) {
            return;
        }
        if let Some(text) = row["result"]["text"].as_str().map(String::from) {
            let cut = super::sanitize(&text, AWAIT_RESULT_BYTES, true);
            row["result"]["truncated"] = json!(text.len() > AWAIT_RESULT_BYTES);
            row["result"]["text"] = json!(cut);
            row["result"]["source"] = json!("claimed");
            row["result"]["inferred"] = json!(false);
        }
        if row["status"] == "blocked"
            && let Some(child) = row["to"].as_str()
        {
            row["next"] = json!(format!(
                "a person answers it: agent.blocked {{agent:{child}}}, then agent.answer"
            ));
        }
    }
}
