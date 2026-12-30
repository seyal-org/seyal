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

use super::{task::is_terminal, team::Task};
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

/// What a task that waits on another (`after`) does about it now.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Dependency {
    Met,
    Waiting,
    /// Why it can never be met.
    Failed(String),
}

impl Dependency {
    /// An ordinary task must reach `done` (its verification is over by then). A handover or
    /// delegation never does: its report is its end, unless a cancel was asked for. One that
    /// ended any other way fails, whatever is reported later.
    pub(super) fn of(t: Option<&Task>) -> Dependency {
        let Some(t) = t else {
            return Dependency::Failed("is gone".into());
        };
        let status = t.status.as_str();
        let ended = || Dependency::Failed(format!("ended {status}"));
        let reported = borrowed(t.kind) && t.result.is_some();
        let cancelled = t.ext.as_ref().is_some_and(|e| e.cancel.is_some());
        match status {
            "done" => Dependency::Met,
            s if is_terminal(s) => ended(),
            _ if reported && cancelled => Dependency::Failed("ended cancelled".into()),
            _ if reported => Dependency::Met,
            // An ordinary task that had reported still becomes `done` at its own next look.
            "closed" | "parent_closed" if t.result.is_none() => ended(),
            _ => Dependency::Waiting,
        }
    }
}

impl Runtime {
    /// The status an await and a task row show for `id`.
    pub(super) fn shown_status(self: &Arc<Self>, id: &str) -> Option<String> {
        let (kind, status, delivery, session, child, has_result) = self.x_team(|i| {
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

#[cfg(test)]
mod tests {
    use super::super::task::TaskExt;
    use super::*;

    fn task(kind: &'static str, status: &str, result: bool, cancel: bool) -> Task {
        Task {
            parent: "p".into(),
            child: "c".into(),
            parent_session: String::new(),
            child_session: String::new(),
            depth: 1,
            status: status.into(),
            result: result.then(|| ("r".into(), 0)),
            created_ms: 0,
            summary: String::new(),
            delivery: String::new(),
            kind,
            ext: Some(Box::new(TaskExt {
                cancel: cancel.then(|| json!({})),
                ..Default::default()
            })),
        }
    }

    #[test]
    fn what_a_dependent_does_for_every_status() {
        let of = |k, s, r, c| Dependency::of(Some(&task(k, s, r, c)));
        let failed = |d| matches!(d, Dependency::Failed(_));
        for kind in ["task", "handover", "delegate"] {
            for reported in [false, true] {
                assert_eq!(of(kind, "done", reported, false), Dependency::Met);
                for s in [
                    "undelivered",
                    "orphaned",
                    "cancelled",
                    "deadline",
                    "dependency_failed",
                ] {
                    assert!(failed(of(kind, s, reported, false)), "{kind} {s}");
                }
            }
            for s in [
                "reserving",
                "waiting",
                "queued",
                "running",
                "blocked",
                "needs_attention",
                "cancel_requested",
                "result_ready",
                "closed",
                "parent_closed",
            ] {
                let closed = matches!(s, "closed" | "parent_closed");
                let silent = of(kind, s, false, false);
                if closed {
                    assert!(failed(silent), "{kind} {s}");
                } else {
                    assert_eq!(silent, Dependency::Waiting, "{kind} {s}");
                }
                let expect = if borrowed(kind) {
                    Dependency::Met
                } else {
                    Dependency::Waiting
                };
                assert_eq!(of(kind, s, true, false), expect, "{kind} {s}");
                if borrowed(kind) {
                    assert!(failed(of(kind, s, true, true)), "{kind} {s} cancelled");
                }
            }
        }
        assert!(failed(Dependency::of(None)));
    }
}
