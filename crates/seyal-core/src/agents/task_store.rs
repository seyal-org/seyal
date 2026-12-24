//! Where tasks are kept between runs: `runs/tasks.jsonl` in the state directory (one writer, one
//! whole line per record, bounded) and the restore at start.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    Task,
    task::{MAX_TASK_FILE, TaskExt, bounded, is_terminal},
};
use crate::runtime::Runtime;

/// One writer of `runs/tasks.jsonl` at a time, across runtimes in one process.
static TASKS_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Runtime {
    /// Runs `f` while no task record is being written. A handoff takes this before it gives up
    /// the state-directory claim (lock order: `TASKS_IO`, then the claim, as in `persist_task`),
    /// so a write that passed its ownership check finishes before ownership ends. Nothing that
    /// holds `TASKS_IO` calls back into a handoff, so this cannot deadlock.
    pub(crate) fn with_tasks_io<R>(f: impl FnOnce() -> R) -> R {
        let _io = TASKS_IO.lock().unwrap_or_else(|e| e.into_inner());
        f()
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
        // Only the runtime that owns the state directory writes to it.
        if !self.owns_state_dir() {
            return;
        }
        let Some(file) = self.tasks_file() else {
            return;
        };
        let Some(line) = self.x_inner(|i| {
            i.tasks.get(id).and_then(|t| {
                t.ext.as_ref().map(|e| {
                    json!({"id": id, "parent": t.parent, "child": t.child, "status": t.status,
                        "depth": t.depth, "created_ms": t.created_ms, "summary": bounded(&t.summary),
                        "result": t.result.as_ref().map(|(r, at)| json!({"text": bounded(r), "at_ms": at})),
                        "source": e.source, "thread": e.thread, "after": e.after, "verified": e.verified,
                        "cwd": e.cwd, "root": e.root, "kind": t.kind})
                })
            })
        }) else {
            return;
        };
        let line = format!("{line}\n");
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let Some(dir) = file.parent() else { return };
        let _io = TASKS_IO.lock().unwrap_or_else(|e| e.into_inner());
        // Ownership can change while this waits for the writer (a handoff took the directory).
        if !self.owns_state_dir() {
            return;
        }
        if std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .is_err()
        {
            return;
        }
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_TASK_FILE) {
            let _ = Self::compact_tasks(&file);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&file)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// Writes every task's current record (after the directory is ours again).
    pub(crate) fn persist_all_tasks(&self) {
        let ids: Vec<String> = self.x_inner(|i| {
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
        let ended = |r: &Value| r["status"].as_str().is_some_and(is_terminal);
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
    /// it, a pane token does not (its pane belongs to the run that ended).
    pub(crate) fn restore_tasks(self: &Arc<Self>) {
        let Some(file) = self.tasks_file() else {
            return;
        };
        let records = Self::read_task_records(&file);
        let mut revived = vec![];
        self.x_inner(|i| {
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
                    root: r["root"].as_str().unwrap_or("").into(),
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
                        child_session: String::new(),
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
        std::fs::write(&file, body).unwrap();
        Runtime::compact_tasks(&file).unwrap();
        let kept = Runtime::read_task_records(&file);
        let ids: Vec<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
        assert!(
            ids.contains(&"t3") && ids.contains(&"t7"),
            "unfinished records are never dropped: {ids:?}"
        );
        assert!(ids.contains(&"t300"), "the newest finished is kept");
        assert!(!ids.contains(&"t1"), "the oldest finished went");
        assert!(std::fs::metadata(&file).unwrap().len() <= MAX_TASK_FILE / 2 + 16 * 1024);
        assert_eq!(kept.iter().filter(|r| r["id"] == "t3").count(), 1);
        let _ = crate::test_support::remove_own(&dir);
    }

    fn put_task(rt: &Arc<Runtime>, id: &str, status: &str) {
        rt.x_inner(|i| {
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
}
