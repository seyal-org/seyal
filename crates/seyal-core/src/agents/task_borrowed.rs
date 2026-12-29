//! How a handover or delegation reads to an orchestrator that awaits it (`agent.await`).
//!
//! The mailbox preserves a receiver's claim immediately. The await projection waits for
//! driver settlement before releasing that result, even for the legacy aliases. Replies
//! remain untrusted and bounded so sixteen of them fit one control frame.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::runtime::Runtime;

/// Longest result text an await returns for one of these tasks.
const AWAIT_RESULT_BYTES: usize = 2048;

pub(super) const HANDOVER_UNREPORTED: &str = "child_finished_without_result";

/// An inference receipt proves this handover's turn settled. This is a published outcome only:
/// the receiver may still send its own result for the same turn, and the receipt cannot take
/// ownership of that result or release a writer reservation.
pub(super) fn settled_handover_reply(task: &super::team::Task) -> Option<&super::task::Inferred> {
    if task.kind != "handover"
        || task.status != "running"
        || task.delivery != "delivered"
        || task.result.is_some()
    {
        return None;
    }
    let ext = task.ext.as_deref()?;
    if ext.close_pending.is_some() || ext.submission.is_none() {
        return None;
    }
    ext.inferred.as_ref()
}

/// Whether the task is a handover or delegation rather than a driven `agent.task`.
fn borrowed(kind: &str) -> bool {
    kind != "task"
}

impl Runtime {
    /// The status an await and a task row show for `id`.
    pub(super) fn shown_status(self: &Arc<Self>, id: &str) -> Option<String> {
        let (kind, status, delivery, session, child, close_pending) = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.kind,
                    t.status.clone(),
                    t.delivery.clone(),
                    t.child_session.clone(),
                    t.child.clone(),
                    t.ext.as_ref().is_some_and(|e| e.close_pending.is_some()),
                )
            })
        })?;
        if close_pending {
            return Some("closing".into());
        }
        if super::task::is_terminal(&status) {
            return Some(status);
        }
        if matches!(status.as_str(), "closed" | "parent_closed") {
            return Some("orphaned".into());
        }
        if borrowed(kind) {
            if delivery == "queued" || status == "queued" {
                return Some("queued".into());
            }
            match self.x_state_in_session(&child, Some(&session)) {
                Ok((v, _)) if v["lifecycle_state"] == "blocked" => return Some("blocked".into()),
                Ok((v, _)) if v["process"]["exited"] == true => return Some("orphaned".into()),
                Err(e) if !super::transient_state_error(&e) => return Some("orphaned".into()),
                _ => {}
            }
        }
        Some(match status.as_str() {
            "running" | "result_ready" => "working".to_string(),
            _ => status,
        })
    }

    /// Shapes the row of a handover or delegation for an await; leaves a driven task's alone.
    pub(super) fn borrowed_row(&self, id: &str, row: &mut Value) {
        if !self.x_team(|i| i.tasks.get(id).is_some_and(|t| borrowed(t.kind))) {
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
