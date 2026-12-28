//! Task projections shared by task list and await paths.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{now_ms, task::bounded, task::is_terminal};
use crate::{agents::task_receipt, runtime::Runtime};

impl Runtime {
    /// One task as an await and a task list show it.
    pub(super) fn task_view(self: &Arc<Self>, id: &str) -> Option<Value> {
        let t = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.parent.clone(),
                    t.child.clone(),
                    t.child_session.clone(),
                    t.status.clone(),
                    t.delivery.clone(),
                    t.result.clone(),
                    t.created_ms,
                    t.summary.clone(),
                    t.depth,
                    t.ext.clone().unwrap_or_default(),
                )
            })
        })?;
        let (parent, child, child_session, status, delivery, result, created, summary, depth, ext) =
            t;
        let summary = self.scrub_text(&summary);
        let shown = self.shown_status(id).unwrap_or_else(|| status.clone());
        let live = !child_session.is_empty();
        let provisional = result.is_some() && shown != "done";
        let result = result
            .filter(|_| !provisional)
            .map(|(text, at)| (bounded(&self.scrub_text(&text)), at));
        let inferred = ext.inferred.as_ref().map(|reply| {
            (
                bounded(&self.scrub_text(&reply.text)),
                reply.source,
                reply.at_ms,
            )
        });
        let now = if (is_terminal(&status) && status != "done") || !live {
            None
        } else {
            self.x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(v, _)| {
                    json!({"state": v["lifecycle_state"], "source": v["lifecycle_source"], "activity": v["activity"]})
                })
        };
        let changes = ext.cwd.as_deref().and_then(|d| {
            let path = self.authorize_repo(std::path::Path::new(d)).ok()?;
            if let Some(expected) = &ext.verify_source
                && self
                    .verification_source(
                        d,
                        std::time::Instant::now() + std::time::Duration::from_secs(30),
                    )?
                    .stamp
                    != *expected
            {
                return None;
            }
            super::git_out(&path, &["status", "--porcelain"])
                .ok()
                .map(|s| json!({"files": s.lines().count()}))
        });
        let blocked = (status == "blocked").then(|| {
            let prompt = self
                .x_state_in_session(&child, Some(&child_session))
                .ok()
                .map(|(v, _)| v["blocked_prompt"].clone());
            json!({"prompt": prompt,
                "note": "the person decides; an orchestrator cannot answer a child's prompt"})
        });
        let mut row = json!({
            "task": id, "status": shown, "from": parent, "to": child, "run": child,
            "run_id": ext.run_id,
            "summary": summary, "depth": depth, "delivery": delivery,
            "timed_out": delivery == "timed_out" || status == "deadline",
            "delivered": task_receipt::delivered_report(&delivery, ext.delivery_note.as_deref(), ext.ready_evidence.as_deref()),
            "result": result.map(|(text, at)| json!({"text": text, "source": if ext.source.is_empty() { "result" } else { ext.source.as_str() }, "inferred": !matches!(ext.source.as_str(), "" | "result" | "acp"), "untrusted": true, "at_ms": at,
                "task": id, "submission": ext.submission.map(|g| json!({"run_id": ext.run_id, "session": child_session, "generation": g}))})),
            "result_pending_settlement": provisional,
            "ignored_reports": ext.ignored_reports,
            "needs_attention": ext.attention.as_ref().map(|a| json!({"kind": a.kind, "reason": a.reason, "since_ms": a.since_ms,
                "note": "the person decides; an orchestrator cannot answer a child's question or lift its limit"})),
            "inferred": inferred.map(|(text, source, at_ms)| json!({"text": text, "inferred": true, "source": source, "untrusted": true, "at_ms": at_ms,
                "note": if source == "unavailable" { "reply text was unavailable; unbound transcript and screen text were not used" } else { "built from a provider reply joined to this exact settled turn; the agent did not report it" }})),
            "verify": ext.verified, "verified": ext.verified.as_ref().map(|v| v["passed"] == true),
            "now": now, "changes": changes, "blocked": blocked,
            "placement": ext.placement, "driver_note": ext.driver_note, "cancel": ext.cancel, "close": ext.close_note,
            "why": ext.close_note.as_ref().and_then(|n| n["why"].as_str().map(String::from)),
            "age_ms": now_ms().saturating_sub(created),
        });
        self.borrowed_row(id, &mut row);
        Some(row)
    }
}
