//! Recent activity in the Connections popover (CONN-006): the newest records of what Seyal and
//! the person's agents ran on other machines.
//!
//! The rows are Core's local record as `activity.remote_list` returns it, asked when the popover
//! opens: a file read on this machine, nothing remote. Core masked the command text before it
//! stored it; nothing here unmasks, runs or changes anything, and the rows offer no action. Ages
//! are worked out when the answer arrives, so nothing ticks while the popover is open.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::App;
use super::connections_list::{Item, Kind, Outcome, claim};
use super::panels::plain;

/// The section's caption.
pub(super) const SECTION: &str = "Recent activity";
/// How many records the section lists.
pub(super) const COUNT: usize = 5;

/// One record, in the words the row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub seq: u64,
    pub action: String,
    /// The saved host's label, else the destination the call named.
    pub host: String,
    pub command: String,
    pub caller: String,
    pub outcome: Outcome,
    pub ended: String,
    pub age: String,
}

/// What the window keeps of the record.
#[derive(Default)]
pub(super) struct State {
    pub records: Vec<Record>,
    /// Lines of the record file Core could not read.
    pub damaged: u64,
}

/// Who made the call, from the record's `caller`.
fn caller_words(caller: &Value) -> String {
    let grant = |key: &str| caller[key].as_str().map(|g| plain(g, 48));
    match caller["kind"].as_str() {
        Some("person") => match grant("approved_for") {
            Some(g) => format!("you, for grant {g}"),
            None => "you".to_owned(),
        },
        Some("agent") => match grant("grant") {
            Some(g) => format!("agent {g}"),
            None => "agent".to_owned(),
        },
        Some("remote_grant") => "a grant on another machine".to_owned(),
        Some("system") => match grant("grant") {
            Some(g) => format!("Seyal, when grant {g} ended"),
            None => "Seyal".to_owned(),
        },
        Some(other) => plain(other, 24),
        None => "unknown caller".to_owned(),
    }
}

/// How the call ended, from the record's `outcome`.
fn outcome_words(outcome: &Value) -> (Outcome, String) {
    if outcome["uncertain"] == true {
        return (Outcome::Uncertain, "outcome uncertain".to_owned());
    }
    if let Some(code) = outcome["error"].as_str() {
        return (Outcome::Failed, format!("failed: {}", plain(code, 40)));
    }
    match outcome["status"].as_i64() {
        Some(0) => (Outcome::Done, "exit 0".to_owned()),
        Some(status) => (Outcome::Failed, format!("exit {status}")),
        None => (Outcome::Done, "done".to_owned()),
    }
}

/// How long ago `then_ms` was, seen from `now_ms`.
pub(super) fn age_words(then_ms: u64, now_ms: u64) -> String {
    let secs = now_ms.saturating_sub(then_ms) / 1000;
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=172_799 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

/// The records of an `activity.remote_list` answer, newest first as Core gives them.
pub(super) fn parse(value: &Value, now_ms: u64) -> Vec<Record> {
    value["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .take(COUNT)
        .filter_map(|entry| {
            let action = plain(entry["action"].as_str()?, 48);
            let host = ["host_label", "host", "host_id"]
                .iter()
                .filter_map(|key| entry[*key].as_str())
                .map(|s| plain(s, 64))
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown host".to_owned());
            let (outcome, ended) = outcome_words(&entry["outcome"]);
            Some(Record {
                seq: entry["seq"].as_u64()?,
                command: plain(entry["command"].as_str().unwrap_or(""), 200),
                caller: caller_words(&entry["caller"]),
                age: age_words(entry["time_ms"].as_u64().unwrap_or(now_ms), now_ms),
                action,
                host,
                outcome,
                ended,
            })
        })
        .collect()
}

impl State {
    /// Takes an `activity.remote_list` answer; a failed read shows no section.
    pub(super) fn listed(&mut self, value: &Value) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.records = parse(value, now);
        self.damaged = value["damaged"].as_u64().unwrap_or(0);
    }
}

/// The activity rows, before sections or a search sort them. A row is found by its host, so
/// typing a host's name lists what ran there under it.
pub(super) fn rows(app: &App) -> Vec<Item> {
    app.conn
        .activity
        .records
        .iter()
        .map(|record| Item {
            kind: Kind::Record(record.outcome),
            id: Some(format!("record/{}", record.seq)),
            label: if record.command.is_empty() {
                record.action.clone()
            } else {
                record.command.clone()
            },
            subtitle: [
                record.host.as_str(),
                record.action.as_str(),
                record.caller.as_str(),
                record.ended.as_str(),
                record.age.as_str(),
            ]
            .join(" \u{b7} "),
            keywords: vec![record.host.clone(), record.action.clone()],
            ..Item::default()
        })
        .collect()
}

/// The caption: the section's name, and how many damaged lines Core skipped.
pub(super) fn caption(app: &App) -> String {
    match app.conn.activity.damaged {
        0 => SECTION.to_owned(),
        1 => format!("{SECTION} \u{b7} 1 damaged record skipped"),
        n => format!("{SECTION} \u{b7} {n} damaged records skipped"),
    }
}

/// Moves the activity rows from `pool` to `out` under their caption.
pub(super) fn section(app: &App, pool: &mut Vec<Item>, out: &mut Vec<Item>) {
    claim(pool, out, &caption(app), |item| {
        matches!(item.kind, Kind::Record(_))
    });
}

impl App {
    /// Asks for the newest records when the popover opens.
    pub(super) fn ask_recent_activity(&mut self) {
        self.ask_quietly("activity.remote_list", json!({"limit": COUNT}));
    }
}

#[cfg(test)]
#[path = "connections_activity_tests.rs"]
mod tests;
