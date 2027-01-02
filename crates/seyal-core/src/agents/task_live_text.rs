//! Carry the memory-only part of a task receipt over the private adoption socket.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Runtime,
    task::{bounded, is_terminal},
    task_model::Inferred,
    team::Task,
};
use crate::{proto::ErrorBody, runtime::err};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TaskLiveText {
    id: String,
    created_ms: u64,
    child_session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) parent_session: Option<String>,
    status: String,
    summary: String,
    result: Option<(String, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inferred: Option<Value>,
}

fn unavailable() -> ErrorBody {
    err(
        "handoff_failed",
        "Some task receipts cannot be carried to the new service. The current service is still running. Read any task results you need, then use a cold restart.",
    )
}

fn visible_receipt(task: &Task) -> bool {
    is_terminal(&task.status) || matches!(task.status.as_str(), "closed" | "parent_closed")
}

pub(super) fn snapshot(
    rt: &Runtime,
    offered: &HashSet<&str>,
) -> Result<Vec<TaskLiveText>, ErrorBody> {
    crate::runs_io::exclusive(|| {
        if !rt.x_team(|team| team.tasks.values().any(visible_receipt)) {
            return Ok(Vec::new());
        }
        let file = rt.tasks_file().ok_or_else(unavailable)?;
        let records = Runtime::read_task_records_for_handoff(&file).map_err(|_| unavailable())?;
        // Recovery may evict receipts if the journal alone would overfill the task table.
        if records.len() > super::orch::MAX_TASKS {
            return Err(unavailable());
        }
        let rows: HashMap<_, _> = records
            .iter()
            .filter_map(|r| Some((r["id"].as_str()?, r)))
            .collect();
        rt.x_team(|team| {
            let mut attachments = Vec::new();
            for (id, task) in team.tasks.iter().filter(|(_, task)| visible_receipt(task)) {
                let row = rows.get(id.as_str()).ok_or_else(unavailable)?;
                let ext = task.ext.as_ref().ok_or_else(unavailable)?;
                if !is_terminal(&task.status)
                    || row["status"] != task.status
                    || row["created_ms"] != task.created_ms
                    || row["child_session"] != task.child_session
                    || row["kind"] != task.kind
                    || row["run_id"].as_str() != ext.run_id.as_deref()
                    || row["submission"].as_u64() != ext.submission
                {
                    return Err(unavailable());
                }
                let at = task
                    .result
                    .as_ref()
                    .map(|(_, at)| *at)
                    .or(ext.restored_result_at_ms);
                if row["result"]["at_ms"].as_u64() != at {
                    return Err(unavailable());
                }
                let summary = bounded(&task.summary);
                let summary = if row["summary"].as_str() == Some(&summary) {
                    String::new()
                } else if row["summary"].as_str().is_none_or(str::is_empty) {
                    summary
                } else {
                    return Err(unavailable());
                };
                let result = task.result.as_ref().map(|(text, at)| (bounded(text), *at));
                let result = match (row["result"]["text"].as_str(), result) {
                    (Some(saved), Some((text, _))) if saved == text => None,
                    (None, result) => result,
                    _ => return Err(unavailable()),
                };
                let inferred =
                    task.ext.as_ref().and_then(|ext| ext.inferred.as_ref()).map(
                        |r| json!({"text":bounded(&r.text),"source":r.source,"at_ms":r.at_ms}),
                    );
                let inferred = match inferred {
                    Some(r) if row["inferred"] == r => None,
                    Some(r)
                        if row["inferred"]["text"].is_null()
                            && row["inferred"]["at_ms"] == r["at_ms"]
                            && row["inferred"]["source"] == r["source"] =>
                    {
                        Some(r)
                    }
                    None if row["inferred"]["text"].is_null() => None,
                    _ => return Err(unavailable()),
                };
                let parent_session = offered
                    .contains(task.parent_session.as_str())
                    .then(|| task.parent_session.clone());
                if let Some(parent) = &parent_session
                    && row["parent_session"].as_str() != Some(parent)
                {
                    return Err(unavailable());
                }
                let metadata_only = at.is_some() && row["result"]["text"].is_null();
                if !summary.is_empty()
                    || result.is_some()
                    || inferred.is_some()
                    || metadata_only
                    || parent_session.is_some()
                {
                    attachments.push(TaskLiveText {
                        id: id.clone(),
                        created_ms: task.created_ms,
                        child_session: task.child_session.clone(),
                        parent_session,
                        status: task.status.clone(),
                        summary,
                        result,
                        inferred,
                    });
                }
            }
            Ok(attachments)
        })
    })
}

pub(super) fn read_inferred(row: &Value) -> Option<Inferred> {
    let source = match row["source"].as_str()? {
        "acp" => "acp",
        "hook" => "hook",
        "screen" => "screen",
        "transcript" => "transcript",
        "unavailable" => "unavailable",
        _ => return None,
    };
    Some(Inferred {
        text: bounded(row["text"].as_str()?),
        source,
        at_ms: row["at_ms"].as_u64()?,
    })
}

pub(super) fn restore(
    rt: &Runtime,
    receipts: Vec<TaskLiveText>,
    accepted: &HashSet<&str>,
) -> Result<(), ErrorBody> {
    rt.x_team(|team| {
        for receipt in receipts {
            let task = team.tasks.get_mut(&receipt.id).ok_or_else(unavailable)?;
            if task.created_ms != receipt.created_ms
                || task.child_session != receipt.child_session
                || task.status != receipt.status
                || !visible_receipt(task)
            {
                return Err(unavailable());
            }
            if let Some(parent) = receipt.parent_session {
                // Replay alone does not confer reply access. This is the incumbent's live
                // parent and the successor accepted that exact PTY session.
                if !accepted.contains(parent.as_str())
                    || task
                        .ext
                        .as_ref()
                        .and_then(|ext| ext.restart_parent_session.as_ref())
                        != Some(&parent)
                {
                    return Err(unavailable());
                }
                task.parent_session = parent;
            }
            if task.summary.is_empty() {
                task.summary = bounded(&receipt.summary);
            }
            if let Some((text, at)) = receipt.result {
                let ext = task.ext.as_ref().ok_or_else(unavailable)?;
                if task.result.is_some() || ext.restored_result_at_ms != Some(at) {
                    return Err(unavailable());
                }
                task.result = Some((bounded(&text), at));
            }
            if let Some(inferred) = receipt.inferred {
                let ext = task.ext.as_mut().ok_or_else(unavailable)?;
                if ext.inferred.is_some() {
                    return Err(unavailable());
                }
                ext.inferred = Some(read_inferred(&inferred).ok_or_else(unavailable)?);
            }
        }
        Ok(())
    })
}
