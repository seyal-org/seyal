//! Small task response helpers shared by orchestration and handover.

use serde_json::{Value, json};

/// Whether the text reached the agent, and if not why: `{delivered, reason}`. `delivered` means
/// the text passed the same submission check as `agent.prompt` and was queued to the terminal.
pub(super) fn delivered_report(
    delivery: &str,
    note: Option<&str>,
    evidence: Option<&str>,
) -> Value {
    match delivery {
        "delivered" => json!({"delivered": true, "reason": null, "ready_evidence": evidence}),
        "refused" => json!({"delivered": false, "reason": note.unwrap_or("refused")}),
        "timed_out" | "person_draft" => {
            json!({"delivered": false, "reason": delivery, "ready_evidence": evidence})
        }
        other => json!({"delivered": false, "reason": other}),
    }
}
