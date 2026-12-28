//! Where tasks are kept between runs: `runs/tasks.jsonl` in the state directory (one writer, one
//! whole line per record, bounded) and the restore at start.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    task::{MAX_TASK_FILE, TaskExt, bounded, is_terminal},
    team::Task,
};
use crate::{runs_io, runtime::Runtime};

fn record_holds_writer(record: &Value) -> bool {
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

#[derive(Debug, Clone, Copy)]
pub(super) enum TaskStoreOperation {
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
}

#[derive(Debug)]
pub(super) struct TaskStoreError {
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
    fn task_record(&self, id: &str) -> Option<Value> {
        self.x_team(|i| {
            let t = i.tasks.get(id)?;
            let e = t.ext.as_ref()?;
            Some(json!({"id": id, "parent": t.parent, "parent_session": t.parent_session,
                "child": t.child, "child_session": t.child_session, "status": t.status,
                "depth": t.depth, "created_ms": t.created_ms, "summary": bounded(&t.summary),
                "result": t.result.as_ref().map(|(r, at)| json!({"text": bounded(r), "at_ms": at})),
                "source": e.source, "thread": e.thread, "after": e.after, "verified": e.verified,
                "cwd": e.cwd, "folder": e.folder,
                "directory_identity": e.directory_identity.map(|(dev, ino)| json!([dev, ino])),
                "folder_identity": e.folder_identity.map(|(dev, ino)| json!([dev, ino])),
                "access_read": e.access_read,
                "writer_held": super::task_table::writer_held(id, t),
                "admission_pending": e.admission_pending,
                "cancel": e.cancel,
                "root": e.root, "kind": t.kind, "run_id": e.run_id,
                "request_id": e.request_id, "request_fingerprint": e.request_fingerprint,
                "request_scope": e.request_scope, "requested_target": e.requested_target,
                "submission": e.submission,
                "delivery": t.delivery, "verify_requested": e.verify_required || e.verify.is_some(),
                "inferred": e.inferred.as_ref().map(|x| json!({"text": bounded(&x.text), "source": x.source, "at_ms": x.at_ms}))}))
        })
    }

    fn tasks_file(&self) -> Option<std::path::PathBuf> {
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
        if !self.task_store_required {
            if let Some(record) = self.task_record(id) {
                self.run_task_receipt(&record);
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
        runs_io::exclusive(|| -> Result<(), TaskStoreError> {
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
            let record = self.task_record(id);
            let Some(record) = record else {
                return Ok(());
            };
            let line = format!("{record}\n");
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
            self.run_task_receipt(&record);
            Ok(())
        })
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
        let records = Self::read_task_records(file);
        let ended =
            |r: &Value| r["status"].as_str().is_some_and(is_terminal) && !record_holds_writer(r);
        let mut keep: Vec<(bool, String)> = records
            .iter()
            .map(|r| (ended(r), format!("{r}\n")))
            .collect();
        let mut total: u64 = keep.iter().map(|(_, l)| l.len() as u64).sum();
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
        let body: String = keep.into_iter().map(|(_, l)| l).collect();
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
        let mut revived = vec![];
        self.x_team(|i| {
            for r in &records {
                let Some(id) = r["id"].as_str() else { continue };
                if i.tasks.contains_key(id) {
                    continue;
                }
                let n: u64 = id[1..].parse().unwrap_or(0);
                i.next_task = i.next_task.max(n);
                let was = r["status"].as_str().unwrap_or("orphaned");
                let status = if is_terminal(was) { was } else { "orphaned" };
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
                        parent_session: String::new(),
                        child_session: r["child_session"].as_str().unwrap_or("").into(),
                        depth: r["depth"].as_u64().unwrap_or(1) as usize,
                        status: status.into(),
                        result: r["result"]["text"].as_str().map(|t| (t.to_string(), r["result"]["at_ms"].as_u64().unwrap_or(0))),
                        created_ms: r["created_ms"].as_u64().unwrap_or(0),
                        summary: r["summary"].as_str().unwrap_or("").into(),
                        delivery: "restored".into(),
                        kind: super::task_shape::Shape::from_label(r["kind"].as_str().unwrap_or("task")),
                        ext: Some(Box::new(ext)),
                    },
                );
            }
        });
        for id in revived {
            self.persist_task(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_keeps_every_unfinished_record_and_the_newest_finished_within_a_bound() {
        let dir = std::env::temp_dir().join(format!("tasks-compact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tasks.jsonl");
        let big = "x".repeat(8000);
        let mut body = String::new();
        for n in 1..=300u32 {
            let status = if n == 3 || n == 7 { "running" } else { "done" };
            body.push_str(&format!(
                "{}\n",
                json!({"id": format!("t{n}"), "status": status, "result": {"text": big, "at_ms": 1}})
            ));
        }
        // An older record of the same task is superseded, not kept.
        body.push_str(&format!(
            "{}\n",
            json!({"id": "t3", "status": "running", "summary": "newer"})
        ));
        body.push_str(&format!(
            "{}\n",
            json!({"id":"t301", "status":"cancelled", "delivery":"delivered", "writer_held":true, "cancel":{"confirmed":false}, "result":{"text":big,"at_ms":1}})
        ));
        body.push_str(&format!(
            "{}\n",
            json!({"id":"t302", "status":"cancelled", "delivery":"delivered", "result":{"text":big,"at_ms":1}})
        ));
        std::fs::write(&file, body).unwrap();
        Runtime::compact_tasks(&file).unwrap();
        let kept = Runtime::read_task_records(&file);
        let ids: Vec<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
        assert!(
            ids.contains(&"t3") && ids.contains(&"t7"),
            "unfinished records are never dropped: {ids:?}"
        );
        assert!(ids.contains(&"t300"), "the newest finished is kept");
        assert!(
            ids.contains(&"t301"),
            "an unresolved terminal writer is kept"
        );
        assert!(
            ids.contains(&"t302"),
            "legacy terminal writer state is unknown and kept"
        );
        assert!(!ids.contains(&"t1"), "the oldest finished went");
        assert!(std::fs::metadata(&file).unwrap().len() <= MAX_TASK_FILE / 2 + 16 * 1024);
        assert_eq!(kept.iter().filter(|r| r["id"] == "t3").count(), 1);
        let _ = crate::test_support::remove_own(&dir);
    }

    fn put_task(rt: &Arc<Runtime>, id: &str, status: &str) {
        rt.x_team(|i| {
            i.tasks.insert(
                id.into(),
                Task {
                    parent: "boss".into(),
                    child: "w".into(),
                    parent_session: String::new(),
                    child_session: String::new(),
                    depth: 1,
                    status: status.into(),
                    result: None,
                    created_ms: 1,
                    summary: id.into(),
                    delivery: "queued".into(),
                    kind: "task",
                    ext: Some(Box::default()),
                },
            );
        });
    }

    #[test]
    fn a_runtime_that_lost_the_directory_in_a_handoff_never_writes_tasks_and_a_retake_catches_up() {
        let dir = crate::test_support::unique_dir("tasks-lost");
        let state = dir.join("state.json");
        let rt = Runtime::try_with_state(Some(state)).unwrap();
        let file = dir.join("runs").join("tasks.jsonl");
        put_task(&rt, "t1", "running");
        rt.persist_task("t1");
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
        // A handoff starts, a successor takes the directory and writes its own record.
        rt.release_state_lock();
        let claim = crate::statelock::acquire(&dir).unwrap();
        std::fs::write(&file, "{\"id\":\"t9\",\"status\":\"running\"}\n").unwrap();
        let theirs = std::fs::read_to_string(&file).unwrap();
        rt.retake_state_lock();
        assert!(!rt.owns_state_dir(), "the lost directory is not ours");
        put_task(&rt, "t2", "running");
        rt.persist_task("t1");
        rt.persist_task("t2");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            theirs,
            "the successor's file is untouched"
        );
        // Free again: the retake writes what changed meanwhile.
        drop(claim);
        rt.retake_state_lock();
        assert!(rt.owns_state_dir());
        let ids: Vec<String> = Runtime::read_task_records(&file)
            .iter()
            .filter_map(|r| r["id"].as_str().map(String::from))
            .collect();
        assert!(
            ids.contains(&"t1".into()) && ids.contains(&"t2".into()),
            "{ids:?}"
        );
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn restart_preserves_unconfirmed_writer_hold_and_cancel_receipt() {
        let dir = crate::test_support::unique_dir("tasks-writer-restore");
        let state = dir.join("state.json");
        let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
        put_task(&rt, "t1", "cancelled");
        rt.x_team(|i| {
            let task = i.tasks.get_mut("t1").unwrap();
            task.delivery = "delivered".into();
            task.child_session = "historical-session".into();
            let ext = task.ext.as_mut().unwrap();
            ext.writer_held = Some(true);
            ext.cancel = Some(json!({"confirmed":false,"submission":4}));
            ext.run_id = Some("0123456789abcdef0123456789abcdef".into());
            ext.submission = Some(4);
            ext.directory_identity = Some((12, 34));
            ext.folder_identity = Some((12, 56));
        });
        rt.persist_task("t1");
        drop(rt);

        let restored = Runtime::try_with_state(Some(state.clone())).unwrap();
        restored.restore_tasks();
        restored.x_team(|i| {
            let task = &i.tasks["t1"];
            let ext = task.ext.as_ref().unwrap();
            assert!(super::super::task_table::writer_held("t1", task));
            assert_eq!(ext.cancel.as_ref().unwrap()["confirmed"], false);
            assert_eq!(
                ext.run_id.as_deref(),
                Some("0123456789abcdef0123456789abcdef")
            );
            assert_eq!(ext.submission, Some(4));
            assert_eq!(task.child_session, "historical-session");
            assert_eq!(ext.directory_identity, Some((12, 34)));
            assert_eq!(ext.folder_identity, Some((12, 56)));
            assert!(ext.finished, "restore may finish notification work only");
        });
        drop(restored);

        let stopped = Runtime::try_with_state(Some(state.clone())).unwrap();
        stopped.restore_tasks();
        stopped.x_team(|i| i.agent_cancelled("historical-session", "t1", true));
        stopped.persist_task("t1");
        drop(stopped);

        let settled = Runtime::try_with_state(Some(state)).unwrap();
        settled.restore_tasks();
        settled.x_team(|i| {
            let task = &i.tasks["t1"];
            assert!(!super::super::task_table::writer_held("t1", task));
            let receipt = &task.ext.as_ref().unwrap().cancel;
            assert_eq!(receipt.as_ref().unwrap()["confirmed"], true);
            assert_eq!(receipt.as_ref().unwrap()["session"], "historical-session");
        });
        drop(settled);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn explicitly_unclaimed_with_state_keeps_task_receipts_in_memory_only() {
        let dir = crate::test_support::unique_dir("tasks-unclaimed-state");
        let state = dir.join("state.json");
        let rt = Runtime::with_state(Some(state));
        put_task(&rt, "t1", "queued");
        assert!(!rt.task_store_required);
        rt.persist_task_checked("t1").unwrap();
        rt.run_task_receipt(&rt.task_record("t1").unwrap());
        assert!(!dir.join("runs/tasks.jsonl").exists());
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }
}
