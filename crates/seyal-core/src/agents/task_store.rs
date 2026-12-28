//! Where tasks are kept between runs: `runs/tasks.jsonl` in the state directory (one writer, one
//! whole line per record, bounded) and the restore at start.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    task::{MAX_TASK_FILE, TaskExt, bounded, is_terminal},
    task_model::{MAX_REQUEST_RECEIPTS, RequestReceipt},
    task_scope::{task_legacy_request_key, task_request_key},
    team::Task,
};
use crate::{runs_io, runtime::Runtime};

fn record_holds_writer(record: &Value) -> bool {
    if !record["close_pending"].is_null() || record["writer_stop_pending"].is_object() {
        return true;
    }
    let release_matches = record["writer_release"]["confirmed"] == true
        && record["writer_release"]["session"] == record["child_session"]
        && record["writer_release"]["run_id"] == record["run_id"]
        && record["writer_release"]["submission"] == record["submission"];
    if release_matches {
        return false;
    }
    if matches!(
        record["status"].as_str(),
        Some("done" | "dependency_failed")
    ) && record["admission_pending"] != true
        && record["delivery"] != "uncertain"
        && record["launch_claimed"] != true
    {
        return false;
    }
    record["writer_held"].as_bool().unwrap_or_else(|| {
        record["access_read"] != true
            && record["delivery"] != "not_sent"
            && !matches!(
                record["status"].as_str(),
                Some("done" | "dependency_failed")
            )
            && record["cancel"]["confirmed"] != true
            && !record["cancel"]["order"].as_array().is_some_and(|order| {
                order.iter().any(|item| {
                    item["agent"] == record["child"]
                        && item["confirmed"] == true
                        && item["tasks"]
                            .as_array()
                            .is_some_and(|tasks| tasks.iter().any(|task| task == &record["id"]))
                })
            })
    })
}

fn close_items(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_else(|| {
        value
            .as_object()
            .map(|_| vec![value.clone()])
            .unwrap_or_default()
    })
}

fn has_close(value: &Value, role: &str, session: &str) -> bool {
    close_items(value)
        .iter()
        .any(|item| item["role"] == role && item["session"] == session)
}

fn remove_close(value: &Value, role: &str, session: &str) -> Option<Value> {
    let items = close_items(value)
        .into_iter()
        .filter(|item| item["role"] != role || item["session"] != session)
        .collect::<Vec<_>>();
    match items.len() {
        0 => None,
        1 => items.into_iter().next(),
        _ => Some(Value::Array(items)),
    }
}

fn append_close(value: &Value, item: Value) -> Value {
    let mut items = close_items(value);
    if !items.contains(&item) {
        items.push(item);
    }
    match items.len() {
        1 => items.pop().unwrap_or(Value::Null),
        _ => Value::Array(items),
    }
}

fn mark_close_confirmed(value: &Value, session: &str, run_id: &str, submission: u64) -> Value {
    let mut items = close_items(value);
    for item in &mut items {
        if item["role"] == "child"
            && item["session"] == session
            && item["run_id"] == run_id
            && item["submission"] == submission
        {
            item["confirmed_stop"] = json!(true);
        }
    }
    match items.len() {
        0 => Value::Null,
        1 => items.into_iter().next().unwrap_or(Value::Null),
        _ => Value::Array(items),
    }
}

fn apply_writer_release(record: &mut Value, release: &WriterRelease) -> bool {
    match release {
        WriterRelease::CancelledLaunch => {
            if record["status"] != "cancelled" || record["launch_claimed"] != true {
                return false;
            }
            record["delivery"] = json!("not_sent");
            record["admission_pending"] = json!(false);
            record["writer_held"] = json!(false);
            record["cancel"]["confirmed"] = json!(true);
            record["cancel"]["why"] = json!("launch cleanup was confirmed");
            true
        }
        WriterRelease::ConfirmedProviderStop {
            session,
            run_id,
            submission,
        } => {
            if record["child_session"] != *session
                || record["run_id"] != *run_id
                || record["admission_pending"] == true
                || record["launch_claimed"] == true
            {
                return false;
            }
            if record["submission"].is_null() {
                let pending = json!({
                    "confirmed":true,"session":session,"run_id":run_id,"submission":submission
                });
                if record["writer_stop_pending"].is_object()
                    && record["writer_stop_pending"] != pending
                {
                    return false;
                }
                record["writer_stop_pending"] = pending;
                return true;
            }
            if record["submission"] != *submission {
                return false;
            }
            let receipt =
                json!({"confirmed":true,"session":session,"run_id":run_id,"submission":submission});
            record["writer_held"] = json!(false);
            record["writer_release"] = receipt;
            record["writer_stop_pending"] = Value::Null;
            record["close_receipt"] =
                mark_close_confirmed(&record["close_receipt"], session, run_id, *submission);
            true
        }
        WriterRelease::ObservedProviderStop {
            session,
            run_id,
            submission,
        } => {
            if record["child_session"] != *session
                || record["run_id"] != *run_id
                || (!record["submission"].is_null() && record["submission"] != *submission)
                || record["admission_pending"] == true
                || record["launch_claimed"] == true
            {
                return false;
            }
            let pending = json!({
                "confirmed":true,"session":session,"run_id":run_id,"submission":submission
            });
            if record["writer_stop_pending"].is_object() && record["writer_stop_pending"] != pending
            {
                return false;
            }
            record["writer_stop_pending"] = pending;
            true
        }
        WriterRelease::AgentClosed { role, session } => {
            if !matches!(role.as_str(), "child" | "parent") {
                return false;
            }
            let child = role == "child";
            let closed_session = if child {
                &record["child_session"]
            } else {
                &record["parent_session"]
            };
            if closed_session != session {
                return false;
            }
            if !has_close(&record["close_pending"], role, session) {
                return close_items(&record["close_receipt"]).iter().any(|receipt| {
                    receipt["session"] == *session
                        && receipt["role"] == *role
                        && receipt["run_id"] == record["run_id"]
                        && receipt["submission"] == record["submission"]
                });
            }
            if record["status"] == "suspended"
                || !is_terminal(record["status"].as_str().unwrap_or(""))
            {
                record["status"] = json!("orphaned");
            }
            let no_effect = matches!(record["delivery"].as_str(), Some("queued" | "waiting"));
            let confirmed_stop = child
                && record["writer_release"]["confirmed"] == true
                && record["writer_release"]["session"] == *session
                && record["writer_release"]["run_id"] == record["run_id"]
                && record["writer_release"]["submission"] == record["submission"];
            if no_effect {
                record["delivery"] = json!(if child { "agent_gone" } else { "refused" });
            }
            if no_effect || confirmed_stop {
                record["writer_held"] = json!(false);
            }
            record["close_pending"] =
                remove_close(&record["close_pending"], role, session).unwrap_or(Value::Null);
            record["close_receipt"] = append_close(
                &record["close_receipt"],
                json!({"role":role,"session":session,"run_id":record["run_id"],"submission":record["submission"],"no_effect":no_effect,"confirmed_stop":confirmed_stop}),
            );
            true
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum TaskStoreOperation {
    NotOwner,
    OwnershipChanged,
    CreateDirectory,
    Compact,
    Open,
    Inspect,
    Read,
    RepairTail,
    Append,
    SyncRecord,
    SyncDirectory,
    OversizedRecord,
    OversizedStore,
    EraseTaskBodies,
}

enum WriterRelease {
    CancelledLaunch,
    ConfirmedProviderStop {
        session: String,
        run_id: String,
        submission: u64,
    },
    ObservedProviderStop {
        session: String,
        run_id: String,
        submission: u64,
    },
    AgentClosed {
        role: String,
        session: String,
    },
}

#[derive(Debug)]
pub(crate) struct TaskStoreError {
    pub operation: TaskStoreOperation,
    pub detail: Option<String>,
}

impl TaskStoreError {
    fn new(operation: TaskStoreOperation, detail: impl Into<Option<String>>) -> Self {
        Self {
            operation,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for TaskStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.operation)?;
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
        }
        Ok(())
    }
}

impl Runtime {
    fn task_sequence_record(high_water: u64) -> Value {
        json!({"kind":"task_sequence", "high_water":high_water})
    }

    fn task_id_number(id: &str) -> Result<u64, TaskStoreError> {
        let digits = id.strip_prefix('t').ok_or_else(|| {
            TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("malformed task identity".into()),
            )
        })?;
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("malformed task identity".into()),
            ));
        }
        digits
            .parse::<u64>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or_else(|| {
                TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some("task identity overflow".into()),
                )
            })
    }

    /// The append-only journal's ID watermark survives body eviction and privacy erasure.
    /// Legacy bodies and replay tombstones also contribute to the watermark.
    fn task_high_water(file: &std::path::Path) -> Result<u64, TaskStoreError> {
        let bytes = match crate::private::read_bounded(file, MAX_TASK_FILE.saturating_mul(16)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some(error.to_string()),
                ));
            }
        };
        let text = String::from_utf8(bytes).map_err(|_| {
            TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("task journal is not valid UTF-8".into()),
            )
        })?;
        let mut high_water = 0u64;
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let row: Value = serde_json::from_str(line).map_err(|error| {
                TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some(format!(
                        "task journal line {} is malformed: {error}",
                        index + 1
                    )),
                )
            })?;
            if row["kind"] == "task_sequence" {
                let marker = row["high_water"].as_u64().ok_or_else(|| {
                    TaskStoreError::new(
                        TaskStoreOperation::Read,
                        Some(format!(
                            "task journal line {} has an invalid sequence watermark",
                            index + 1
                        )),
                    )
                })?;
                if marker == u64::MAX {
                    return Err(TaskStoreError::new(
                        TaskStoreOperation::Read,
                        Some("task identity sequence is exhausted".into()),
                    ));
                }
                high_water = high_water.max(marker);
            }
            if let Some(id) = row["id"].as_str() {
                high_water = high_water.max(Self::task_id_number(id).map_err(|mut error| {
                    error.detail = Some(format!(
                        "task journal line {}: {}",
                        index + 1,
                        error.detail.unwrap_or_default()
                    ));
                    error
                })?);
            }
            if row["kind"] == "request_tombstone"
                && let Some(id) = row["task_id"].as_str()
            {
                high_water = high_water.max(Self::task_id_number(id).map_err(|mut error| {
                    error.detail = Some(format!(
                        "task journal line {}: {}",
                        index + 1,
                        error.detail.unwrap_or_default()
                    ));
                    error
                })?);
            }
        }
        Ok(high_water)
    }

    pub(crate) fn erase_task_bodies_preserving_requests(&self) -> Result<(), TaskStoreError> {
        if !self.task_store_required {
            return Err(TaskStoreError::new(TaskStoreOperation::NotOwner, None));
        }
        if !self.owns_state_dir() {
            return Err(TaskStoreError::new(TaskStoreOperation::NotOwner, None));
        }
        let Some(file) = self.tasks_file() else {
            return Ok(());
        };
        let (pending_closes, pending_stops) = self.x_team(|team| {
            let (mut closes, mut stops) = (Vec::new(), Vec::new());
            for (id, task) in &team.tasks {
                if let Some(ext) = task.ext.as_ref() {
                    if ext.close_pending.is_some() {
                        closes.push(id.clone());
                    }
                    if ext.writer_stop_pending.is_some() {
                        stops.push(id.clone());
                    }
                }
            }
            (closes, stops)
        });
        for id in pending_closes {
            let _ = self.finalize_pending_task_close(&id);
        }
        if self.pack_state("teamwork") == crate::packs::PackState::On {
            for id in pending_stops {
                let _ = self.reconcile_pending_provider_stop(&id);
            }
        }
        runs_io::exclusive(|| {
            if !self.owns_state_dir() {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::OwnershipChanged,
                    None,
                ));
            }
            let file_high_water = Self::task_high_water(&file)?;
            let staged = self.x_team(|team| {
                if team.task_erase_in_progress {
                    return Err(TaskStoreError::new(
                        TaskStoreOperation::EraseTaskBodies,
                        Some("another task erasure is already in progress".into()),
                    ));
                }
                if team.tasks.iter().any(|(id, task)| {
                    !is_terminal(&task.status)
                        || task.status == "suspended"
                        || task.ext.as_ref().is_some_and(|ext| {
                            ext.admission_pending || super::task_table::writer_held(id, task)
                        })
                }) {
                    return Err(TaskStoreError::new(
                        TaskStoreOperation::EraseTaskBodies,
                        Some(
                            "active or unresolved Teamwork tasks must settle before erasure".into(),
                        ),
                    ));
                }
                let mut receipts = team.request_receipts.clone();
                for row in Self::request_tombstones(&file)?.into_values() {
                    if let Some((key, receipt)) = Self::receipt_from_record(&row) {
                        receipts.entry(key).or_insert(receipt);
                    }
                }
                for receipt in receipts.values_mut() {
                    receipt.erased = true;
                }
                if receipts.len() > MAX_REQUEST_RECEIPTS {
                    return Err(TaskStoreError::new(
                        TaskStoreOperation::OversizedStore,
                        Some("task request receipt capacity exceeded".into()),
                    ));
                }
                team.task_erase_in_progress = true;
                Ok((receipts, team.next_task.max(file_high_water)))
            })?;
            let (receipts, high_water) = staged;
            let mut body = format!("{}\n", Self::task_sequence_record(high_water));
            body.push_str(
                &receipts
                    .iter()
                    .map(|(key, receipt)| {
                        format!(
                            "{}\n",
                            json!({
                                "kind":"request_tombstone",
                                "key":key,
                                "fingerprint":receipt.fingerprint,
                                "task_id":receipt.task_id,
                                "outcome":receipt.outcome,
                                "erased":true
                            })
                        )
                    })
                    .collect::<String>(),
            );
            let (write_result, keep_fence) =
                match crate::private::write_durable(&file, body.as_bytes()) {
                    Ok(()) => {
                        let verify = (|| {
                            let bytes = crate::private::read_bounded(&file, MAX_TASK_FILE)
                                .map_err(|e| {
                                    TaskStoreError::new(
                                        TaskStoreOperation::EraseTaskBodies,
                                        Some(e.to_string()),
                                    )
                                })?;
                            let rows = String::from_utf8_lossy(&bytes)
                                .lines()
                                .map(serde_json::from_str::<Value>)
                                .collect::<Result<Vec<_>, _>>()
                                .map_err(|e| {
                                    TaskStoreError::new(
                                        TaskStoreOperation::EraseTaskBodies,
                                        Some(e.to_string()),
                                    )
                                })?;
                            let recovered = rows
                                .iter()
                                .filter_map(Self::receipt_from_record)
                                .collect::<std::collections::BTreeMap<_, _>>();
                            if recovered.len() != receipts.len()
                                || recovered.values().any(|receipt| !receipt.erased)
                                || Self::task_high_water(&file)? != high_water
                            {
                                return Err(TaskStoreError::new(
                                    TaskStoreOperation::EraseTaskBodies,
                                    Some("durable tombstone verification failed".into()),
                                ));
                            }
                            Ok(())
                        })();
                        (verify, true)
                    }
                    Err(error) => {
                        let keep_fence = crate::private::written_not_durable(&error);
                        (
                            Err(TaskStoreError::new(
                                TaskStoreOperation::EraseTaskBodies,
                                Some(error.to_string()),
                            )),
                            keep_fence,
                        )
                    }
                };
            if let Err(error) = write_result {
                if !keep_fence {
                    self.x_team(|team| team.task_erase_in_progress = false);
                }
                return Err(error);
            }
            self.x_team(|team| {
                team.request_receipts = receipts;
                team.tasks.clear();
                team.task_erase_in_progress = false;
            });
            Ok(())
        })
    }

    fn task_request_tombstone(record: &Value) -> Option<Value> {
        let request_id = record["request_id"].as_str()?;
        let scope = record["request_scope"].as_str()?;
        let fingerprint = record["request_fingerprint"].as_str()?;
        let task_id = record["id"].as_str()?;
        if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut tombstone = json!({
            "kind":"request_tombstone",
            "key":task_request_key(scope, request_id),
            "fingerprint":fingerprint,
            "task_id":task_id,
            "outcome":"reserved"
        });
        if !scope.starts_with("v2:") {
            tombstone["legacy_key"] = json!(task_legacy_request_key(request_id));
        }
        Some(tombstone)
    }

    fn insert_tombstone(
        receipts: &mut std::collections::BTreeMap<String, Value>,
        row: Value,
    ) -> Result<(), TaskStoreError> {
        let Some(key) = row["key"].as_str() else {
            return Err(TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("request receipt has no key".into()),
            ));
        };
        if let Some(previous) = receipts.get(key)
            && (previous["fingerprint"] != row["fingerprint"]
                || previous["task_id"] != row["task_id"])
        {
            return Err(TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("request receipt key has conflicting durable identities".into()),
            ));
        }
        receipts.insert(key.to_owned(), row.clone());
        if let Some(legacy_key) = row["legacy_key"].as_str().map(str::to_owned) {
            if legacy_key.len() != 64 || !legacy_key.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some("legacy request receipt key is malformed".into()),
                ));
            }
            let mut alias = row;
            alias["key"] = json!(&legacy_key);
            let Some(alias_object) = alias.as_object_mut() else {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some("legacy request receipt is not an object".into()),
                ));
            };
            alias_object.remove("legacy_key");
            alias["legacy"] = json!(true);
            if let Some(previous) = receipts.get(&legacy_key)
                && (previous["fingerprint"] != alias["fingerprint"]
                    || previous["task_id"] != alias["task_id"])
            {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some("legacy request receipt key has conflicting durable identities".into()),
                ));
            }
            receipts.insert(legacy_key, alias);
        }
        if receipts.len() > MAX_REQUEST_RECEIPTS {
            return Err(TaskStoreError::new(
                TaskStoreOperation::OversizedStore,
                Some("task request receipt capacity exceeded".into()),
            ));
        }
        Ok(())
    }

    fn request_tombstones(
        file: &std::path::Path,
    ) -> Result<std::collections::BTreeMap<String, Value>, TaskStoreError> {
        let bytes = match crate::private::read_bounded(file, MAX_TASK_FILE.saturating_mul(16)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Default::default());
            }
            Err(error) => {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some(format!("could not read bounded task journal: {error}")),
                ));
            }
        };
        let text = String::from_utf8(bytes).map_err(|_| {
            TaskStoreError::new(
                TaskStoreOperation::Read,
                Some("task journal is not valid UTF-8".into()),
            )
        })?;
        let mut receipts = std::collections::BTreeMap::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let row = serde_json::from_str::<Value>(line).map_err(|error| {
                TaskStoreError::new(
                    TaskStoreOperation::Read,
                    Some(format!(
                        "task journal line {} is malformed: {error}",
                        index + 1
                    )),
                )
            })?;
            if row["kind"] == "request_tombstone" {
                if row["key"].as_str().is_none_or(|key| {
                    key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit())
                }) || row["fingerprint"]
                    .as_str()
                    .is_none_or(|fp| fp.len() != 64 || !fp.bytes().all(|b| b.is_ascii_hexdigit()))
                    || row["task_id"]
                        .as_str()
                        .is_none_or(|id| id.len() < 2 || !id.starts_with('t'))
                    || row["outcome"].as_str().is_none()
                {
                    return Err(TaskStoreError::new(
                        TaskStoreOperation::Read,
                        Some(format!(
                            "task journal line {} has an invalid request receipt",
                            index + 1
                        )),
                    ));
                }
                Self::insert_tombstone(&mut receipts, row)?;
            } else if row["request_id"].is_string() {
                let tombstone = Self::task_request_tombstone(&row).ok_or_else(|| {
                    TaskStoreError::new(
                        TaskStoreOperation::Read,
                        Some(format!(
                            "task journal line {} has incomplete replay metadata",
                            index + 1
                        )),
                    )
                })?;
                Self::insert_tombstone(&mut receipts, tombstone)?;
            }
        }
        Ok(receipts)
    }

    fn receipt_from_record(row: &Value) -> Option<(String, RequestReceipt)> {
        Some((
            row["key"].as_str()?.to_owned(),
            RequestReceipt {
                fingerprint: row["fingerprint"].as_str()?.to_owned(),
                task_id: row["task_id"].as_str()?.to_owned(),
                outcome: row["outcome"].as_str().unwrap_or("reserved").to_owned(),
                erased: row["erased"] == true,
            },
        ))
    }

    fn mark_request_reserved(&self, record: &Value) {
        if record["admission_pending"] != true {
            return;
        }
        let Some(tombstone) = Self::task_request_tombstone(record) else {
            return;
        };
        let Some((key, _)) = Self::receipt_from_record(&tombstone) else {
            return;
        };
        let Some(id) = record["id"].as_str() else {
            return;
        };
        self.x_team(|team| {
            if let Some(receipt) = team.request_receipts.get_mut(&key)
                && receipt.task_id == id
            {
                receipt.outcome = "reserved".into();
            }
        });
    }

    fn task_record(&self, id: &str) -> Option<Value> {
        self.x_team(|i| {
            let t = i.tasks.get(id)?;
            let e = t.ext.as_ref()?;
            let mut record = json!({"id": id, "parent": t.parent, "parent_session": t.parent_session,
                "child": t.child, "child_session": t.child_session, "status": t.status,
                "depth": t.depth, "created_ms": t.created_ms, "summary": bounded(&t.summary),
                "result": t.result.as_ref().map(|(r, at)| json!({"text": bounded(r), "at_ms": at})),
                "source": e.source, "thread": e.thread, "after": e.after, "verified": e.verified,
                "cwd": e.cwd, "folder": e.folder,
                "directory_identity": e.directory_identity.map(|(dev, ino)| json!([dev, ino])),
                "folder_identity": e.folder_identity.map(|(dev, ino)| json!([dev, ino])),
                "access_read": e.access_read,
                // Explicit release is serialized while launch_claimed still fences competing
                // admissions in memory; only the caller may clear that volatile fence on sync.
                "writer_held": super::task_table::writer_held(id, t),
                "launch_claimed": e.launch_claimed,
                "writer_release": e.writer_release,
                "close_pending": e.close_pending,
                "close_receipt": e.close_receipt,
                "admission_pending": e.admission_pending,
                "cancel": e.cancel,
                "root": e.root, "kind": t.kind, "run_id": e.run_id,
                "request_id": e.request_id, "request_fingerprint": e.request_fingerprint,
                "request_scope": e.request_scope, "requested_target": e.requested_target,
                "submission": e.submission,
                "delivery": t.delivery, "verify_requested": e.verify_required || e.verify.is_some(),
                "inferred": e.inferred.as_ref().map(|x| json!({"text": bounded(&x.text), "source": x.source, "at_ms": x.at_ms}))});
            record["writer_stop_pending"] = e.writer_stop_pending.clone().unwrap_or(Value::Null);
            Some(record)
        })
    }

    pub(super) fn tasks_file(&self) -> Option<std::path::PathBuf> {
        self.st
            .dir
            .as_ref()
            .map(|d| d.join("runs").join("tasks.jsonl"))
    }

    /// Appends the task's record. One writer at a time (a lock around the append and the
    /// compaction), and one `write_all` of a whole line, so records never interleave.
    pub(super) fn persist_task(&self, id: &str) {
        let _ = self.persist_task_checked(id);
    }

    /// Persist a task snapshot with a durable append. Admissions use the checked form before
    /// effects; a configured but unavailable state directory must not look like durability.
    pub(super) fn persist_task_checked(&self, id: &str) -> Result<(), TaskStoreError> {
        self.persist_task_projection_checked(id, None)
    }

    /// Persists a proven no-child launch cleanup while its volatile launch claim still fences
    /// competing writers. The release is committed in memory only after this projection syncs.
    pub(super) fn persist_cancelled_launch_release(&self, id: &str) -> Result<(), TaskStoreError> {
        self.persist_task_projection_checked(id, Some(WriterRelease::CancelledLaunch))
    }

    pub(crate) fn release_task_writer_after_provider_stop(
        &self,
        id: &str,
        session: &str,
        run_id: &str,
        submission: u64,
    ) -> bool {
        let evidence = if self.pack_state("teamwork") == crate::packs::PackState::On {
            WriterRelease::ConfirmedProviderStop {
                session: session.into(),
                run_id: run_id.into(),
                submission,
            }
        } else {
            WriterRelease::ObservedProviderStop {
                session: session.into(),
                run_id: run_id.into(),
                submission,
            }
        };
        self.persist_task_projection_checked(id, Some(evidence))
            .is_ok()
    }

    pub(crate) fn reconcile_pending_provider_stop(&self, id: &str) -> bool {
        if self.pack_state("teamwork") != crate::packs::PackState::On {
            return false;
        }
        let evidence = self.x_team(|team| {
            let task = team.tasks.get(id)?;
            let ext = task.ext.as_ref()?;
            let evidence = ext.writer_stop_pending.as_ref()?;
            if evidence["confirmed"] != true {
                return None;
            }
            let session = evidence["session"].as_str()?;
            let run_id = evidence["run_id"].as_str()?;
            let submission = evidence["submission"].as_u64()?;
            (task.child_session == session
                && ext.run_id.as_deref() == Some(run_id)
                && ext.submission == Some(submission))
            .then(|| (session.to_owned(), run_id.to_owned(), submission))
        });
        evidence.is_some_and(|(session, run_id, submission)| {
            self.release_task_writer_after_provider_stop(id, &session, &run_id, submission)
        })
    }

    pub(crate) fn confirm_closed_agent_tasks_stopped(&self, session: &str) -> Vec<String> {
        let tasks = self.x_team(|team| {
            team.tasks
                .iter()
                .filter_map(|(id, task)| {
                    let ext = task.ext.as_ref()?;
                    let closed_as_child = task.child_session == session
                        && (ext
                            .close_pending
                            .as_ref()
                            .is_some_and(|pending| has_close(pending, "child", session))
                            || ext.close_receipt.as_ref().is_some_and(|receipt| {
                                close_items(receipt).iter().any(|item| {
                                    item["role"] == "child" && item["session"] == session
                                })
                            }));
                    if !closed_as_child {
                        return None;
                    }
                    let run_id = ext.run_id.clone()?;
                    let submission = ext.submission.or_else(|| {
                        ext.writer_stop_pending
                            .as_ref()
                            .filter(|evidence| {
                                evidence["session"] == session && evidence["run_id"] == run_id
                            })
                            .and_then(|evidence| evidence["submission"].as_u64())
                    })?;
                    Some((id.clone(), run_id, submission))
                })
                .collect::<Vec<_>>()
        });
        tasks
            .into_iter()
            .filter_map(|(id, run_id, submission)| {
                (!self.release_task_writer_after_provider_stop(&id, session, &run_id, submission))
                    .then_some(id)
            })
            .collect()
    }

    pub(crate) fn finalize_agent_closed_task(&self, id: &str, session: &str) -> bool {
        let outcome = self.x_team(|team| {
            let task = team.tasks.get(id)?;
            let ext = task.ext.as_ref()?;
            let matches_role = |role: &str| {
                (role == "child" && task.child_session == session)
                    || (role == "parent" && task.parent_session == session)
            };
            if let Some(pending) = ext.close_pending.as_ref()
                && let Some(role) = ["child", "parent"]
                    .into_iter()
                    .find(|role| matches_role(role) && has_close(pending, role, session))
            {
                return Some((role.to_owned(), false));
            }
            let role = ["child", "parent"].into_iter().find(|role| {
                matches_role(role)
                    && ext.close_receipt.as_ref().is_some_and(|receipts| {
                        close_items(receipts).iter().any(|receipt| {
                            receipt["session"] == session
                                && receipt["role"] == *role
                                && receipt["run_id"].as_str() == ext.run_id.as_deref()
                                && receipt["submission"].as_u64() == ext.submission
                        })
                    })
            })?;
            Some((role.to_owned(), true))
        });
        let Some((role, already_durable)) = outcome else {
            return false;
        };
        if already_durable {
            return true;
        }
        self.persist_task_projection_checked(
            id,
            Some(WriterRelease::AgentClosed {
                role,
                session: session.to_owned(),
            }),
        )
        .is_ok()
    }

    pub(crate) fn finalize_pending_task_close(&self, id: &str) -> bool {
        let staged = self.x_team(|team| {
            let task = team.tasks.get(id)?;
            let ext = task.ext.as_ref()?;
            let intents = close_items(ext.close_pending.as_ref()?);
            let mut sessions = Vec::new();
            let mut malformed = false;
            for intent in intents {
                let role = intent["role"].as_str();
                let session = intent["session"].as_str();
                let valid = matches!((role, session), (Some("child"), Some(s)) if task.child_session == s)
                    || matches!((role, session), (Some("parent"), Some(s)) if task.parent_session == s);
                if valid {
                    if let Some(session) = session && !sessions.iter().any(|seen| seen == session) {
                        sessions.push(session.to_owned());
                    }
                } else {
                    malformed = true;
                }
            }
            Some((sessions, malformed))
        });
        let Some((sessions, malformed)) = staged else {
            return true;
        };
        // Each task can stage at most its child and parent close. Try both independently so one
        // failed append cannot hide or block the other exact receipt.
        let mut all_written = true;
        for session in sessions {
            if !self.finalize_agent_closed_task(id, &session) {
                all_written = false;
            }
        }
        let remains = self.x_team(|team| {
            team.tasks
                .get(id)
                .and_then(|task| task.ext.as_ref())
                .is_some_and(|ext| ext.close_pending.is_some())
        });
        !remains || (malformed && all_written)
    }

    fn persist_task_projection_checked(
        &self,
        id: &str,
        writer_release: Option<WriterRelease>,
    ) -> Result<(), TaskStoreError> {
        self.publish_team_wait();
        if !self.task_store_required {
            if let Some(record) = self.task_record(id) {
                self.run_task_receipt(&record);
                self.mark_request_reserved(&record);
            }
            if let Some(release) = writer_release.as_ref() {
                self.commit_writer_release_in_memory(id, release);
            }
            return Ok(());
        }
        // Only the runtime that owns the state directory writes to it.
        if !self.owns_state_dir() {
            return Err(TaskStoreError::new(TaskStoreOperation::NotOwner, None));
        }
        let Some(file) = self.tasks_file() else {
            if let Some(record) = self.task_record(id) {
                self.run_task_receipt(&record);
                self.mark_request_reserved(&record);
            }
            if let Some(release) = writer_release.as_ref() {
                self.commit_writer_release_in_memory(id, release);
            }
            return Ok(());
        };
        if self.x_team(|i| !i.tasks.get(id).is_some_and(|t| t.ext.is_some())) {
            return Ok(());
        }
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let Some(dir) = file.parent() else {
            return Err(TaskStoreError::new(
                TaskStoreOperation::CreateDirectory,
                Some("task store has no parent directory".into()),
            ));
        };
        let result = runs_io::exclusive(|| -> Result<(), TaskStoreError> {
            // Ownership can change while this waits for the writer (a handoff took the directory).
            if !self.owns_state_dir() {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::OwnershipChanged,
                    None,
                ));
            }
            if std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .is_err()
            {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::CreateDirectory,
                    Some(dir.display().to_string()),
                ));
            }
            if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_TASK_FILE) {
                Self::compact_tasks(&file).map_err(|e| {
                    TaskStoreError::new(TaskStoreOperation::Compact, Some(e.to_string()))
                })?;
            }
            // Snapshot under the writer lock so concurrent status updates cannot append stale
            // records out of order.
            let Some(mut record) = self.task_record(id) else {
                return Ok(());
            };
            if let Some(release) = writer_release.as_ref()
                && !apply_writer_release(&mut record, release)
            {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::Inspect,
                    Some("writer release identity changed".into()),
                ));
            }
            if let Some(object) = record.as_object_mut() {
                object.remove("launch_claimed");
            }
            let high_water = self.x_team(|team| team.next_task);
            let mut line = format!("{record}\n{}\n", Self::task_sequence_record(high_water));
            if record["admission_pending"] == true
                && let Some(tombstone) = Self::task_request_tombstone(&record)
            {
                line.push_str(&format!("{tombstone}\n"));
            }
            if line.len() as u64 > MAX_TASK_FILE / 4 {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::OversizedRecord,
                    None,
                ));
            }
            let created = !file.exists();
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&file)
                .map_err(|e| TaskStoreError::new(TaskStoreOperation::Open, Some(e.to_string())))?;
            // A failed prior append may leave a partial last line. It is safe to discard only
            // that suffix; no effect can follow a failed admission append.
            let len = f
                .metadata()
                .map_err(|e| TaskStoreError::new(TaskStoreOperation::Inspect, Some(e.to_string())))?
                .len();
            if len > MAX_TASK_FILE {
                return Err(TaskStoreError::new(
                    TaskStoreOperation::OversizedStore,
                    None,
                ));
            }
            if len > 0 {
                let bytes = std::fs::read(&file).map_err(|e| {
                    TaskStoreError::new(TaskStoreOperation::Read, Some(e.to_string()))
                })?;
                if bytes.last() != Some(&b'\n') {
                    let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
                    f.set_len(end as u64).map_err(|e| {
                        TaskStoreError::new(TaskStoreOperation::RepairTail, Some(e.to_string()))
                    })?;
                }
            }
            f.write_all(line.as_bytes()).map_err(|e| {
                TaskStoreError::new(TaskStoreOperation::Append, Some(e.to_string()))
            })?;
            f.sync_all().map_err(|e| {
                TaskStoreError::new(TaskStoreOperation::SyncRecord, Some(e.to_string()))
            })?;
            if created {
                std::fs::File::open(dir)
                    .and_then(|d| d.sync_all())
                    .map_err(|e| {
                        TaskStoreError::new(TaskStoreOperation::SyncDirectory, Some(e.to_string()))
                    })?;
            }
            if let Some(release) = writer_release.as_ref() {
                self.commit_writer_release_in_memory(id, release);
            }
            self.run_task_receipt(&record);
            Ok(())
        });
        if result.is_ok()
            && let Some(record) = self.task_record(id)
        {
            self.mark_request_reserved(&record);
        }
        result
    }

    fn commit_writer_release_in_memory(&self, id: &str, release: &WriterRelease) {
        self.x_team(|team| {
            if let Some(task) = team
                .tasks
                .get_mut(id)
                && let Some(ext) = task.ext.as_mut()
            {
                match release {
                    WriterRelease::CancelledLaunch if task.status == "cancelled" && ext.launch_claimed => {
                        task.delivery = "not_sent".into();
                        ext.admission_pending = false;
                        ext.writer_held = Some(false);
                        ext.launch_claimed = false;
                        if let Some(cancel) = ext.cancel.as_mut() {
                            cancel["confirmed"] = json!(true);
                            cancel["why"] = json!("launch cleanup was confirmed");
                        }
                    }
                    WriterRelease::ConfirmedProviderStop { session, run_id, submission }
                        if task.child_session == *session && ext.run_id.as_deref() == Some(run_id.as_str())
                            && (ext.submission.is_none() || ext.submission == Some(*submission)) =>
                    {
                        let receipt = json!({"confirmed":true,"session":session,"run_id":run_id,"submission":submission});
                        if ext.submission == Some(*submission) {
                            ext.writer_held = Some(false);
                            ext.writer_release = Some(receipt);
                            ext.writer_stop_pending = None;
                            if let Some(close) = ext.close_receipt.as_ref() {
                                ext.close_receipt = Some(mark_close_confirmed(close, session, run_id, *submission));
                            }
                        } else if ext
                            .writer_stop_pending
                            .as_ref()
                            .is_none_or(|pending| pending == &receipt)
                        {
                            ext.writer_stop_pending = Some(receipt);
                        }
                    }
                    WriterRelease::ObservedProviderStop { session, run_id, submission }
                        if task.child_session == *session && ext.run_id.as_deref() == Some(run_id.as_str())
                            && (ext.submission.is_none() || ext.submission == Some(*submission)) =>
                    {
                        let receipt = json!({"confirmed":true,"session":session,"run_id":run_id,"submission":submission});
                        if ext.writer_stop_pending.as_ref().is_none_or(|pending| pending == &receipt) {
                            ext.writer_stop_pending = Some(receipt);
                        }
                    }
                    WriterRelease::AgentClosed { role, session }
                        if ext.close_pending.as_ref().is_some_and(|pending| has_close(pending, role, session)) =>
                    {
                        let child = role == "child";
                        if task.status == "suspended" || !is_terminal(&task.status) {
                            task.status = "orphaned".into();
                        }
                        let no_effect = matches!(task.delivery.as_str(), "queued" | "waiting");
                        let exact_stop = |receipt: &Value| {
                            receipt["confirmed"] == true
                                && receipt["session"] == *session
                                && receipt["run_id"].as_str() == ext.run_id.as_deref()
                                && receipt["submission"].as_u64() == ext.submission
                        };
                        let confirmed_stop =
                            child && ext.writer_release.as_ref().is_some_and(exact_stop);
                        if no_effect {
                            task.delivery = if child { "agent_gone" } else { "refused" }.into();
                        }
                        if no_effect || confirmed_stop {
                            ext.writer_held = Some(false);
                        }
                        ext.finished = true;
                        ext.close_pending = ext.close_pending.as_ref().and_then(|pending| remove_close(pending, role, session));
                        let receipt = json!({"role":role,"session":session,"run_id":ext.run_id,"submission":ext.submission,"no_effect":no_effect,"confirmed_stop":confirmed_stop});
                        ext.close_receipt = Some(append_close(ext.close_receipt.as_ref().unwrap_or(&Value::Null), receipt));
                    }
                    _ => {}
                }
            }
        });
    }

    /// Writes every task's current record (after the directory is ours again).
    pub(crate) fn persist_all_tasks(&self) {
        let ids: Vec<String> = self.x_team(|i| {
            i.tasks
                .iter()
                .filter(|(_, t)| t.ext.is_some())
                .map(|(k, _)| k.clone())
                .collect()
        });
        for id in ids {
            self.persist_task(&id);
        }
    }

    fn read_task_records(file: &std::path::Path) -> Vec<Value> {
        let Ok(text) = std::fs::read_to_string(file) else {
            return vec![];
        };
        let mut latest: std::collections::BTreeMap<u64, Value> = Default::default();
        for l in text.lines() {
            if let Ok(v) = serde_json::from_str::<Value>(l)
                && let Some(n) = v["id"]
                    .as_str()
                    .and_then(|s| s.strip_prefix('t'))
                    .and_then(|s| s.parse().ok())
            {
                latest.insert(n, v);
            }
        }
        latest.into_values().collect()
    }

    /// Keeps the newest record of each task: every record that has not ended, and the newest
    /// ended ones while the file stays under half of what triggers a compaction.
    fn compact_tasks(file: &std::path::Path) -> std::io::Result<()> {
        let high_water = Self::task_high_water(file)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        let records = Self::read_task_records(file);
        let tombstones = Self::request_tombstones(file)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        if tombstones.len() > MAX_REQUEST_RECEIPTS {
            return Err(std::io::Error::other(
                "task request receipt capacity exceeded",
            ));
        }
        let ended =
            |r: &Value| r["status"].as_str().is_some_and(is_terminal) && !record_holds_writer(r);
        let mut keep: Vec<(bool, String)> = records
            .iter()
            .map(|r| (ended(r), format!("{r}\n")))
            .collect();
        let tombstone_body = tombstones
            .into_values()
            .map(|row| format!("{row}\n"))
            .collect::<String>();
        let mut total: u64 =
            keep.iter().map(|(_, l)| l.len() as u64).sum::<u64>() + tombstone_body.len() as u64;
        let mut kept_ended = keep.iter().filter(|(e, _)| *e).count();
        let mut idx = 0;
        while idx < keep.len() && (kept_ended > 128 || total > MAX_TASK_FILE / 2) {
            if keep[idx].0 {
                total -= keep[idx].1.len() as u64;
                keep.remove(idx);
                kept_ended -= 1;
            } else {
                idx += 1;
            }
        }
        let mut body = format!("{}\n", Self::task_sequence_record(high_water));
        body.push_str(&keep.into_iter().map(|(_, l)| l).collect::<String>());
        body.push_str(&tombstone_body);
        crate::private::write_durable(file, body.as_bytes())
    }

    /// Reads earlier tasks at start, before any task id is handed out. What ended stays as it
    /// was; what was in flight cannot be resumed (the agent's session is gone) and reads
    /// `orphaned`. A restored task has no owning session: the person's client and embedders read
    /// it, a pane token does not (its pane belongs to the run that ended). The saved child
    /// session is retained only as correlation evidence, never as live-session authority.
    pub(crate) fn restore_tasks(self: &Arc<Self>) {
        let Some(file) = self.tasks_file() else {
            return;
        };
        let records = Self::read_task_records(&file);
        let high_water = match Self::task_high_water(&file) {
            Ok(value) => value,
            Err(_) => {
                self.x_team(|team| team.task_sequence_untrusted = true);
                0
            }
        };
        let tombstone_rows = match Self::request_tombstones(&file) {
            Ok(rows) => rows.into_values().collect::<Vec<_>>(),
            Err(_) => {
                self.x_team(|team| team.request_store_untrusted = true);
                Vec::new()
            }
        };
        let tombstones = tombstone_rows
            .iter()
            .filter_map(Self::receipt_from_record)
            .collect::<Vec<_>>();
        let mut revived = vec![];
        self.x_team(|i| {
            i.next_task = i.next_task.max(high_water);
            for (key, receipt) in &tombstones {
                i.request_receipts
                    .entry(key.clone())
                    .or_insert_with(|| receipt.clone());
            }
            for r in &records {
                let Some(id) = r["id"].as_str() else { continue };
                if Self::task_id_number(id).is_err() {
                    i.task_sequence_untrusted = true;
                    continue;
                }
                if i.tasks.contains_key(id) {
                    continue;
                }
                let n = match Self::task_id_number(id) {
                    Ok(number) => number,
                    Err(_) => continue,
                };
                i.next_task = i.next_task.max(n);
                let close_pending = !close_items(&r["close_pending"]).is_empty();
                let was = r["status"].as_str().unwrap_or("orphaned");
                let status = if close_pending || is_terminal(was) { was } else { "orphaned" };
                let mut ext = TaskExt {
                    after: r["after"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                    thread: r["thread"].as_str().map(String::from),
                    source: r["source"].as_str().unwrap_or("").into(),
                    cwd: r["cwd"].as_str().map(String::from),
                    folder: r["folder"].as_str().map(String::from),
                    directory_identity: r["directory_identity"].as_array().and_then(|v| Some((v.first()?.as_u64()?, v.get(1)?.as_u64()?))),
                    folder_identity: r["folder_identity"].as_array().and_then(|v| Some((v.first()?.as_u64()?, v.get(1)?.as_u64()?))),
                    access_read: r["access_read"] == true,
                    writer_held: Some(record_holds_writer(r)),
                    writer_release: r["writer_release"].as_object().map(|_| r["writer_release"].clone()),
                    writer_stop_pending: r["writer_stop_pending"].as_object().map(|_| r["writer_stop_pending"].clone()),
                    close_pending: close_pending.then(|| r["close_pending"].clone()),
                    close_receipt: (!close_items(&r["close_receipt"]).is_empty()).then(|| r["close_receipt"].clone()),
                    admission_pending: r["admission_pending"] == true,
                    cancel: r["cancel"].as_object().map(|_| r["cancel"].clone()),
                    root: r["root"].as_str().unwrap_or("").into(),
                    run_id: r["run_id"].as_str().map(String::from),
                    request_id: r["request_id"].as_str().map(String::from),
                    request_fingerprint: r["request_fingerprint"].as_str().map(String::from),
                    request_scope: r["request_scope"].as_str().map(String::from),
                    requested_target: r["requested_target"].as_str().map(String::from),
                    submission: r["submission"].as_u64(),
                    verify_required: r["verify_requested"] == true,
                    verified: r["verified"].as_object().map(|_| r["verified"].clone()),
                    finished: true,
                    ..Default::default()
                };
                if status != was {
                    ext.close_note = Some(json!({"why": "Seyal restarted while this task was in flight; its agent session is gone"}));
                    revived.push(id.to_string());
                }
                i.tasks.insert(
                    id.to_string(),
                    Task {
                        parent: r["parent"].as_str().unwrap_or("").into(),
                        child: r["child"].as_str().unwrap_or("").into(),
                        parent_session: if close_pending {
                            r["parent_session"].as_str().unwrap_or("").into()
                        } else {
                            String::new()
                        },
                        child_session: r["child_session"].as_str().unwrap_or("").into(),
                        depth: r["depth"].as_u64().unwrap_or(1) as usize,
                        status: status.into(),
                        result: r["result"]["text"].as_str().map(|t| (t.to_string(), r["result"]["at_ms"].as_u64().unwrap_or(0))),
                        created_ms: r["created_ms"].as_u64().unwrap_or(0),
                        summary: r["summary"].as_str().unwrap_or("").into(),
                        delivery: if close_pending {
                            r["delivery"].as_str().unwrap_or("uncertain").into()
                        } else {
                            "restored".into()
                        },
                        kind: super::task_shape::Shape::from_label(r["kind"].as_str().unwrap_or("task")),
                        ext: Some(Box::new(ext)),
                    },
                );
            }
        });
        let pending_closes = self.x_team(|team| {
            team.tasks
                .iter()
                .filter(|(_, task)| {
                    task.ext
                        .as_ref()
                        .is_some_and(|ext| ext.close_pending.is_some())
                })
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>()
        });
        for id in pending_closes {
            let _ = self.finalize_pending_task_close(&id);
        }
        let pending_provider_stops = self.x_team(|team| {
            team.tasks
                .iter()
                .filter(|(_, task)| {
                    task.ext
                        .as_ref()
                        .is_some_and(|ext| ext.writer_stop_pending.is_some())
                })
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>()
        });
        for id in pending_provider_stops {
            let _ = self.reconcile_pending_provider_stop(&id);
        }
        for id in revived {
            self.persist_task(&id);
        }
        self.x_team(super::task_table::sweep_overfull);
    }
}

#[cfg(test)]
#[path = "task_store/tests.rs"]
mod tests;
