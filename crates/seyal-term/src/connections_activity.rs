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
/// How many records the section lists, and how many per host a search lists.
pub(super) const COUNT: usize = 5;
/// How many of the newest records are read when the popover opens, so a host's own records are
/// there to find even when other hosts were busier since.
pub(super) const PAGE: usize = 200;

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
        .take(PAGE)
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

/// One record as the Activity page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line {
    /// `You`, the grant's label, or `Seyal`.
    pub who: String,
    pub agent: bool,
    pub host: String,
    pub what: String,
    /// The command itself, not words about it.
    pub command: bool,
    pub outcome: String,
    pub kind: Outcome,
    pub time_ms: u64,
}

fn leaf(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn folder(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((folder, _)) => folder,
        None => path,
    }
}

/// The listen port in the ssh flag words of a `forward.open` record.
fn forward_port(command: &str) -> Option<u16> {
    let spec = command.split_whitespace().nth(1)?;
    let mut parts = spec.split(':');
    let first = parts.next()?;
    first.parse().ok().or_else(|| parts.next()?.parse().ok())
}

/// What a record says was done: words for what Seyal does itself, else the command.
fn what_words(action: &str, command: &str) -> (String, bool) {
    let words = match action {
        "host.copy_to" => command.strip_prefix("upload ").and_then(|c| {
            let (from, to) = c.split_once(" -> ")?;
            // A target that names the file says its folder; a folder says itself.
            let into = if leaf(to) == leaf(from) {
                folder(to)
            } else {
                to
            };
            Some(format!("Uploaded {} to {into}", leaf(from)))
        }),
        "host.copy_from" => command.strip_prefix("download ").and_then(|c| {
            let (from, _) = c.split_once(" -> ")?;
            Some(format!("Downloaded {}", leaf(from)))
        }),
        "forward.open" => forward_port(command).map(|p| format!("Turned on forward {p}")),
        "forward.close" => Some("Turned off a forward".to_owned()),
        "remote.open_session"
        | "remote.open_typed"
        | "remote.reopen_session"
        | "remote.session" => Some("Opened a pane".to_owned()),
        "host.check" => Some("Tested the connection".to_owned()),
        "host.install_key" => Some("Installed a key".to_owned()),
        "host.ports" => Some("Listed the ports".to_owned()),
        _ => None,
    };
    match words {
        Some(words) => (words, false),
        None if command.is_empty() => (action.to_owned(), false),
        None => (command.to_owned(), true),
    }
}

/// The page's rows of an `activity.remote_list` answer. `labels` names grants by their id. Only
/// the fields named here are read: output and pane input are never shown.
pub(super) fn page_lines(value: &Value, labels: &[(String, String)]) -> Vec<Line> {
    let records = parse(value, 0);
    let entries = value["entries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    records
        .into_iter()
        .filter_map(|record| {
            let entry = entries
                .iter()
                .find(|e| e["seq"].as_u64() == Some(record.seq))?;
            let caller = &entry["caller"];
            let grant = || {
                let id = caller["grant"].as_str().unwrap_or("");
                labels
                    .iter()
                    .find(|(token, _)| token == id)
                    .map_or_else(|| plain(id, 48), |(_, label)| label.clone())
            };
            let (who, agent) = match caller["kind"].as_str() {
                Some("person") => ("You".to_owned(), false),
                Some("agent") => (grant(), true),
                Some("remote_grant") => ("Another machine".to_owned(), true),
                Some("system") => ("Seyal".to_owned(), false),
                _ => ("Unknown".to_owned(), false),
            };
            let outcome = match record.outcome {
                Outcome::Done => "Done".to_owned(),
                Outcome::Uncertain => "Uncertain".to_owned(),
                Outcome::Failed => match entry["outcome"]["status"].as_i64() {
                    Some(status) => format!("Failed, exit {status}"),
                    None => "Failed".to_owned(),
                },
            };
            let (what, command) = what_words(&record.action, &record.command);
            Some(Line {
                who,
                agent,
                host: record.host,
                what,
                command,
                outcome,
                kind: record.outcome,
                time_ms: entry["time_ms"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// The activity rows, before sections or a search sort them: the newest [`COUNT`] when nothing
/// is typed. A search looks through the newest [`COUNT`] of each host, so typing a host's name
/// lists what ran there under it.
pub(super) fn rows(app: &App) -> Vec<Item> {
    let records = &app.conn.activity.records;
    let shown: Vec<&Record> = if app.query.trim().is_empty() {
        records.iter().take(COUNT).collect()
    } else {
        let mut per_host: Vec<(&str, usize)> = Vec::new();
        records
            .iter()
            .filter(|record| {
                let at = match per_host.iter().position(|(host, _)| *host == record.host) {
                    Some(at) => at,
                    None => {
                        per_host.push((&record.host, 0));
                        per_host.len() - 1
                    }
                };
                per_host[at].1 += 1;
                per_host[at].1 <= COUNT
            })
            .collect()
    };
    shown
        .into_iter()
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
        if !self.awaiting("activity.remote_list") {
            self.ask_quietly("activity.remote_list", json!({"limit": PAGE}));
        }
    }
}

#[cfg(test)]
#[path = "connections_activity_tests.rs"]
mod tests;
