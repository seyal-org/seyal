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

/// Larger files are not read back (a bound, not a format).
const MAX_FILE: u64 = 1 << 20;
/// Record numbers a file may claim to have reached.
const MAX_NEXT: u64 = 1 << 40;
const OUTCOMES: [&str; 18] = [
    "answer_unused",
    "prompt_settled",
    "sent",
    "prompt_changed",
    "prompt_gone",
    "prompt_churn",
    "request_ended",
    "stale_prompt",
    "no_keys",
    "send_failed",
    "person_typing",
    "grant_gone",
    "rule_gone",
    "grant_revoked",
    "grant_created",
    "no_route",
    "already_decided",
    "answered_directly",
];

fn short(v: &Value, max: usize) -> Value {
    match v.as_str() {
        Some(s) if s.chars().count() <= max && !s.chars().any(char::is_control) => json!(s),
        _ => Value::Null,
    }
}

/// A record as this module writes it, or nothing: known fields only, bounded.
fn clean_record(r: &Value) -> Option<Value> {
    let id = r["id"].as_str().filter(|i| {
        i.strip_prefix("decision").is_some_and(|n| {
            !n.is_empty() && n.len() <= 13 && n.bytes().all(|b| b.is_ascii_digit())
        })
    })?;
    let outcome = r["outcome"].as_str().filter(|o| OUTCOMES.contains(o))?;
    let choice = match r["choice"].as_str() {
        Some(c @ ("approve" | "deny")) => json!(c),
        _ => Value::Null,
    };
    let d = &r["decider"];
    let decider = match d["type"].as_str() {
        Some(t @ ("rule" | "grant" | "person" | "none")) => {
            let mut o = json!({"type": t});
            for (k, max) in [("by", 128), ("rule", 64), ("grant", 64)] {
                let v = short(&d[k], max);
                if !v.is_null() {
                    o[k] = v;
                }
            }
            o
        }
        _ => return None,
    };
    let prompt: Vec<Value> = r["prompt"]
        .as_array()
        .map(|a| {
            a.iter()
                .take(6)
                .filter_map(Value::as_str)
                .map(|l| json!(l.chars().take(300).collect::<String>()))
                .collect()
        })
        .unwrap_or_default();
    let mut out = json!({"id": id, "agent": short(&r["agent"], 128),
        "session": short(&r["session"], 128), "digest": short(&r["digest"], 64),
        "rule": short(&r["rule"], 64), "choice": choice, "decider": decider,
        "request": short(&r["request"], 32), "outcome": outcome, "prompt": prompt,
        "at_ms": r["at_ms"].as_u64().unwrap_or(0)});
    if let Some(n) = r["count"].as_u64() {
        out["count"] = json!(n.min(1 << 32));
    }
    Some(out)
}

impl Runtime {
    fn approvals_file(&self) -> Option<std::path::PathBuf> {
        self.st
            .dir
            .as_ref()
            .map(|d| d.join("runs").join("approvals.json"))
    }

    /// Writes the log. Never from a runtime that does not own the directory (a handed-off or lost
    /// one: the file is its successor's). The ownership check and the write happen inside the lock
    /// the handoff takes before it gives the claim up, so a write that passed the check finishes
    /// before ownership ends and none starts after.
    pub(super) fn persist_approvals(&self) {
        let Some(file) = self.approvals_file() else {
            return;
        };
        crate::runs_io::exclusive(|| {
            if !self.owns_state_dir() {
                return;
            }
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
        });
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
        // The file is the user's own record, but it is read as untrusted: only known fields
        // survive, every string and list is bounded, and nothing in it acts on anything.
        let records: Vec<Value> = doc["records"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(clean_record)
                    .rev()
                    .take(MAX_RECORDS)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let next = records
            .iter()
            .filter_map(|r| {
                r["id"]
                    .as_str()?
                    .strip_prefix("decision")?
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0)
            .max(doc["next_record"].as_u64().unwrap_or(0).min(MAX_NEXT));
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
        let decision = merged.unwrap_or(rec);
        self.run_approval(&decision);
        self.emit("agent.approval", decision);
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
