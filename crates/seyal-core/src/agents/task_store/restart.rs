//! Recognize the on-disk recovery transition written by releases before the cause field.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

use serde_json::{Value, json};

use super::is_terminal;

pub(crate) const RESTART_CAUSE: &str = "restart";
pub(super) const RESTART_NOTE: &str =
    "Seyal restarted while this task was in flight; its agent session is gone";

pub(super) fn was_in_flight(status: &str) -> bool {
    !is_terminal(status) && !matches!(status, "" | "closed" | "parent_closed")
}

#[derive(Default)]
pub(super) struct TaskRecords {
    pub rows: Vec<Value>,
    pub legacy_restarts: HashSet<String>,
}

impl TaskRecords {
    pub(super) fn read(file: &Path) -> Self {
        // Recovery has historically read the journal through a link while leaving writes
        // fenced. A live handoff requires a journal the successor can safely own.
        crate::private::read_bounded_following(file, super::MAX_TASK_FILE * 16)
            .and_then(Self::parse_bytes)
            .unwrap_or_default()
    }

    pub(super) fn read_checked(file: &Path) -> std::io::Result<Self> {
        crate::private::read_bounded(file, super::MAX_TASK_FILE * 16).and_then(Self::parse_bytes)
    }

    fn parse_bytes(bytes: Vec<u8>) -> std::io::Result<Self> {
        let text = std::str::from_utf8(&bytes).map_err(std::io::Error::other)?;
        Ok(Self::parse(text))
    }

    fn parse(text: &str) -> Self {
        let mut latest: BTreeMap<u64, (Value, bool)> = BTreeMap::new();
        for line in text.lines() {
            let Ok(mut row) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let Some(number) = row["id"]
                .as_str()
                .and_then(|id| id.strip_prefix('t'))
                .and_then(|id| id.parse().ok())
            else {
                continue;
            };
            let previous = latest.get(&number).map(|(row, _)| row);
            let proven = previous.is_some_and(|previous| proves_legacy_restart(previous, &row));
            let inferred = row["terminal_cause"].is_null() && proven;
            if inferred {
                row["terminal_cause"] = json!(RESTART_CAUSE);
            }
            if proven
                && row["terminal_cause"] == RESTART_CAUSE
                && row["restart_parent_session"].is_null()
                && let Some(parent) = previous
                    .and_then(|row| {
                        row["restart_parent_session"]
                            .as_str()
                            .or_else(|| row["parent_session"].as_str())
                    })
                    .filter(|parent| !parent.is_empty())
            {
                row["restart_parent_session"] = json!(parent);
            }
            if let Some(previous) = previous {
                super::retained_text::preserve(previous, &mut row);
            }
            latest.insert(number, (row, inferred));
        }
        let mut records = Self::default();
        for (row, inferred) in latest.into_values() {
            if inferred && let Some(id) = row["id"].as_str() {
                records.legacy_restarts.insert(id.to_owned());
            }
            records.rows.push(row);
        }
        records
    }
}

fn proves_legacy_restart(previous: &Value, restored: &Value) -> bool {
    // A terminal task rewritten during an unrelated save also has restored delivery. The
    // journal must show this task was still in flight before the recovery write, or an earlier
    // write must already carry the cause. A close intent/receipt is separate evidence.
    restored["status"] == "orphaned"
        && restored["delivery"] == "restored"
        && restored["parent_session"] == ""
        && restored["close_pending"].is_null()
        && restored["close_receipt"].is_null()
        && previous["close_pending"].is_null()
        && previous["close_receipt"].is_null()
        && (previous["terminal_cause"] == RESTART_CAUSE
            || previous["status"].as_str().is_some_and(was_in_flight))
        && [
            "id",
            "kind",
            "parent",
            "child",
            "child_session",
            "run_id",
            "submission",
            "created_ms",
        ]
        .into_iter()
        .all(|key| previous[key] == restored[key])
}
