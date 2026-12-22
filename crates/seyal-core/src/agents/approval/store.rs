//! The decision log on disk: `runs/approvals.json` in the state directory. One document of at
//! most `MAX_RECORDS` records (each holds only the redacted tail of the prompt that was shown),
//! written whole through a private temp file and an atomic rename (mode 0600), only by the runtime
//! that owns the state directory, and read back at start before anything is recorded.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    MAX_RECORDS, SHOWN_LINES, now_ms,
    policy::{Choice, Decider},
};
use crate::agents::manifest::Rule as ScreenRule;
use crate::runtime::Runtime;

/// One writer of the file at a time, across runtimes in one process.
static APPROVALS_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Larger files are not read back (a bound, not a format).
const MAX_FILE: u64 = 1 << 20;

impl Runtime {
    fn approvals_file(&self) -> Option<std::path::PathBuf> {
        self.st
            .dir
            .as_ref()
            .map(|d| d.join("runs").join("approvals.json"))
    }

    /// Writes the log. Never from a runtime that does not own the directory (a handed-off or lost
    /// one: the file is its successor's).
    pub(super) fn persist_approvals(&self) {
        if !self.owns_state_dir() {
            return;
        }
        let Some(file) = self.approvals_file() else {
            return;
        };
        let _io = APPROVALS_IO.lock().unwrap_or_else(|e| e.into_inner());
        // Taken under the file lock so a slower writer cannot overwrite a newer log.
        let doc = self.x_inner(|i| {
            json!({"version": 1, "next_record": i.approvals.next_record,
                "records": i.approvals.records})
        });
        let Some(dir) = file.parent() else { return };
        {
            use std::os::unix::fs::DirBuilderExt;
            if std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .is_err()
            {
                return;
            }
        }
        let _ = crate::private::write_durable(&file, doc.to_string().as_bytes());
    }

    /// After the directory is ours again: what was recorded meanwhile was not written.
    pub(crate) fn persist_all_approvals(&self) {
        self.persist_approvals();
    }

    /// Reads the earlier log at start, before the first record: ids continue after the old ones.
    pub(crate) fn restore_approvals(self: &Arc<Self>) {
        let Some(file) = self.approvals_file() else {
            return;
        };
        if std::fs::metadata(&file).map_or(true, |m| m.len() > MAX_FILE) {
            return;
        }
        let Ok(doc) = std::fs::read_to_string(&file)
            .map_err(|_| ())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|_| ()))
        else {
            return;
        };
        let records: Vec<Value> = doc["records"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|r| r.is_object() && r["id"].is_string())
                    .rev()
                    .take(MAX_RECORDS)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let next = doc["next_record"].as_u64().unwrap_or(0).max(
            records
                .iter()
                .filter_map(|r| r["id"].as_str()?.strip_prefix("decision")?.parse().ok())
                .max()
                .unwrap_or(0),
        );
        self.x_inner(|i| {
            if i.approvals.records.is_empty() {
                i.approvals.records = records.into_iter().rev().collect();
                i.approvals.next_record = i.approvals.next_record.max(next);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_lines(
        &self,
        name: &str,
        session: &str,
        digest: &str,
        rule: &ScreenRule,
        choice: Option<Choice>,
        decider: Value,
        request: Option<&str>,
        outcome: &str,
        lines: &[String],
    ) {
        self.push_record(json!({"agent": name, "session": session, "digest": digest,
            "rule": rule.id, "choice": choice.map(Choice::name), "decider": decider,
            "request": request, "outcome": outcome, "prompt": tail_lines(lines)}));
    }

    /// Adds a record. Outcomes that are not a decision (`prompt_changed`, `prompt_gone`, ...) merge
    /// into an identical previous one (a `count`), and when the log is full they go first, so a
    /// child redrawing its prompt cannot push out what was actually sent.
    pub(super) fn push_record(&self, mut rec: Value) {
        let at = now_ms();
        let merged = self.x_inner(|i| {
            let a = &mut i.approvals;
            let decision = rec["outcome"] == "sent";
            if !decision
                && let Some(last) = a.records.back_mut()
                && ["agent", "session", "digest", "outcome", "decider"]
                    .iter()
                    .all(|k| last[*k] == rec[*k])
            {
                let n = last["count"].as_u64().unwrap_or(1) + 1;
                last["count"] = json!(n);
                last["at_ms"] = json!(at);
                return Some(last.clone());
            }
            a.next_record += 1;
            rec["id"] = json!(format!("decision{}", a.next_record));
            rec["at_ms"] = json!(at);
            if a.records.len() >= MAX_RECORDS {
                let victim = a.records.iter().position(|r| r["outcome"] != "sent");
                a.records.remove(victim.unwrap_or(0));
            }
            a.records.push_back(rec.clone());
            None
        });
        self.emit("agent.approval", merged.unwrap_or(rec));
        self.persist_approvals();
    }
}

/// The last few lines of a shown prompt: what a person needs to see which prompt it was.
pub(super) fn tail_lines(lines: &[String]) -> Value {
    json!(lines[lines.len().saturating_sub(SHOWN_LINES)..])
}

pub(super) fn decider_json(d: &Decider) -> Value {
    match d {
        Decider::Rule(id) => json!({"type": "rule", "rule": id}),
        Decider::Grant(id) => json!({"type": "grant", "grant": id}),
    }
}
