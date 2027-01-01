//! Task state at the run archive's read boundaries. Raw receipt snapshots remain intact.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{Book, record::Event};
use crate::{
    agents::{
        task::{add_task_state_fields, is_terminal},
        task_store::RESTART_CAUSE,
    },
    runtime::Runtime,
    sync::LockExt,
};

pub(super) fn project_task_receipt(receipt: &mut Value) {
    let Some(fields) = receipt.as_object_mut() else {
        return;
    };
    let restarted = fields
        .remove("terminal_cause")
        .is_some_and(|v| v == RESTART_CAUSE);
    let previous = fields.remove("status_before_uncertain");
    let unreported = fields
        .remove("handover_unreported")
        .is_some_and(|v| v == true);
    let status = if restarted {
        "orphaned"
    } else if unreported {
        crate::agents::task_borrowed::HANDOVER_UNREPORTED
    } else {
        receipt["status"].as_str().unwrap_or("")
    }
    .to_owned();
    add_task_state_fields(
        receipt,
        &status,
        restarted,
        previous.as_ref().and_then(Value::as_str),
    );
}

pub(super) fn project_task_event(mut event: Event) -> Event {
    if event.kind == "task" {
        project_task_receipt(&mut event.data);
    }
    event
}

pub(crate) struct InterruptedTask {
    pub run_id: Option<String>,
    pub generation: Option<u64>,
    pub parent_session: Option<String>,
}

impl Runtime {
    pub(crate) fn stage_interrupted_run_tasks(&self, tasks: BTreeMap<String, InterruptedTask>) {
        self.runs.locked().interrupted_tasks.extend(tasks);
    }

    pub(crate) fn protected_restart_tasks(&self) -> BTreeSet<String> {
        let book = self.runs.locked();
        book.interrupted_tasks
            .keys()
            .chain(book.restart_writes.values().flatten())
            .cloned()
            .collect()
    }

    /// Bring the archive's current receipts up to date while its restored book has no readers.
    /// Historical timeline events keep the evidence available when each event was written.
    pub(super) fn reconcile_run_task_restarts(&self, book: &mut Book) {
        let recovered = std::mem::take(&mut self.runs.locked().interrupted_tasks);
        for row in book.rows.values_mut() {
            for (task, receipt) in &mut row.tasks {
                let Some(proof) = recovered.get(task) else {
                    continue;
                };
                let Some(raw) = receipt["status"].as_str() else {
                    continue;
                };
                let same_identity = if let Some(run) = receipt["run_id"].as_str() {
                    proof.run_id.as_deref() == Some(run)
                } else {
                    receipt["run_id"].is_null()
                        && proof.parent_session.as_deref() == Some(row.session.as_str())
                };
                if !can_show_restart(raw)
                    || !same_identity
                    || receipt["submission_generation"]
                        .as_u64()
                        .is_some_and(|v| Some(v) != proof.generation)
                    || receipt["terminal_cause"] == RESTART_CAUSE
                {
                    continue;
                }
                receipt["terminal_cause"] = serde_json::json!(RESTART_CAUSE);
                row.dirty = true;
                book.restart_writes
                    .entry(row.run_id.clone())
                    .or_default()
                    .insert(task.clone());
            }
        }
        if book.unreadable != 0 || book.capacity_reached {
            book.interrupted_tasks = recovered;
        }
    }

    pub(super) fn project_current_run_tasks(&self, view: &mut Value) {
        let Some(rows) = view["tasks"].as_object_mut() else {
            return;
        };
        // Teamwork restores earlier tasks before the run archive is opened. Match the
        // retained receipt to the same task's run before adding the newer evidence.
        let updates = self.x_team(|team| {
            rows.iter()
                .filter_map(|(id, receipt)| {
                    let raw = receipt["status"].as_str()?;
                    if !can_show_restart(raw) {
                        return None;
                    }
                    let task = team.tasks.get(id)?;
                    let ext = task.ext.as_deref()?;
                    if receipt["run_id"].as_str()? != ext.run_id.as_deref()?
                        || receipt["submission_generation"]
                            .as_u64()
                            .is_some_and(|generation| ext.submission != Some(generation))
                    {
                        return None;
                    }
                    let unreported =
                        crate::agents::task_borrowed::settled_handover_reply(task).is_some();
                    Some((
                        id.clone(),
                        task.status.clone(),
                        ext.clone(),
                        task.child.clone(),
                        task.child_session.clone(),
                        unreported,
                    ))
                })
                .collect::<Vec<_>>()
        });
        for (id, status, ext, child, session, unreported) in updates {
            let Some(receipt) = rows.get_mut(&id) else {
                continue;
            };
            let live = self.task_projection_agent(&status, &ext, &child, &session);
            let basis = Self::task_state_basis(&status, &ext, unreported, live.as_ref());
            add_task_state_fields(
                receipt,
                basis,
                ext.orphaned_at_restart,
                ext.status_before_uncertain.as_deref(),
            );
        }
    }
}

fn can_show_restart(raw: &str) -> bool {
    raw == "orphaned" || (!is_terminal(raw) && !matches!(raw, "closed" | "parent_closed"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn run_actions_project_task_states_from_current_and_legacy_receipts() {
        use crate::{runtime::Runtime, sync::LockExt};

        let rt = Runtime::new();
        let started = rt
            .call(
                "agent.start",
                json!({"name":"receipt-reader","kind":"generic","argv":["/bin/sh","-c","read line"]}),
            )
            .unwrap();
        let run_id = started["run_id"].as_str().unwrap();
        {
            let mut book = rt.runs.locked();
            let record = book.rows.get_mut(run_id).unwrap();
            // A retained v1.0.0 receipt contains no display fields.
            record.tasks.insert(
                "t1".into(),
                json!({"id":"t1","status":"dependency_failed","run_id":run_id}),
            );
        }
        rt.run_task_receipt(&json!({
            "id":"t2","status":"uncertain","delivery":"uncertain",
            "status_before_uncertain":"running","run_id":run_id
        }));
        let view = rt.call("run.get", json!({"run_id":run_id})).unwrap();
        let tasks = &view["tasks"];
        assert_eq!(tasks["t1"]["status"], "dependency_failed");
        assert_eq!(tasks["t1"]["state_word"], "On hold");
        assert_eq!(tasks["t2"]["status"], "uncertain");
        assert_eq!(tasks["t2"]["state_word"], "Working");
        assert_eq!(tasks["t2"]["state_priority"], 3);
        assert!(tasks["t2"].get("status_before_uncertain").is_none());

        let timeline = rt.call("run.timeline", json!({"run_id":run_id})).unwrap();
        let item = timeline["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "task")
            .unwrap();
        assert_eq!(item["data"]["status"], "uncertain");
        assert_eq!(item["data"]["state_word"], "Working");
    }
}
