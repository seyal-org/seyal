//! Text for completed task receipts crosses a live update in memory. The journal still owns
//! the task identities, status, permissions, and recovery of unfinished tasks.

use serde::{Deserialize, Serialize};

use super::{
    Runtime,
    task::{bounded, is_terminal},
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TaskLiveText {
    id: String,
    created_ms: u64,
    child_session: String,
    status: String,
    summary: String,
    result: Option<(String, u64)>,
}

pub(super) fn snapshot(rt: &Runtime) -> Vec<TaskLiveText> {
    let Some(file) = rt.tasks_file() else {
        return Vec::new();
    };
    let records = Runtime::read_task_records(&file);
    rt.x_team(|team| {
        records
            .iter()
            .filter_map(|row| {
                let id = row["id"].as_str()?;
                let task = team.tasks.get(id)?;
                if !is_terminal(&task.status)
                    || row["status"] != task.status
                    || row["created_ms"] != task.created_ms
                    || row["child_session"] != task.child_session
                {
                    return None;
                }
                let summary = if row["summary"].as_str().is_none_or(str::is_empty) {
                    bounded(&task.summary)
                } else {
                    String::new()
                };
                let result = task
                    .result
                    .as_ref()
                    .filter(|(_, at)| {
                        row["result"]["at_ms"] == *at && row["result"]["text"].is_null()
                    })
                    .map(|(text, at)| (bounded(text), *at));
                if summary.is_empty() && result.is_none() {
                    return None;
                }
                Some(TaskLiveText {
                    id: id.to_owned(),
                    created_ms: task.created_ms,
                    child_session: task.child_session.clone(),
                    status: task.status.clone(),
                    summary,
                    result,
                })
            })
            .collect()
    })
}

pub(super) fn restore(rt: &Runtime, receipts: Vec<TaskLiveText>) {
    rt.x_team(|team| {
        for receipt in receipts {
            let Some(task) = team.tasks.get_mut(&receipt.id) else {
                continue;
            };
            if task.created_ms != receipt.created_ms
                || task.child_session != receipt.child_session
                || task.status != receipt.status
                || !is_terminal(&task.status)
            {
                continue;
            }
            if task.summary.is_empty() {
                task.summary = bounded(&receipt.summary);
            }
            if task.result.is_none() {
                task.result = receipt.result.map(|(text, at)| (bounded(&text), at));
            }
        }
    });
}
