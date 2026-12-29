//! The words of the Activity page and tab (CONN-006): the newest records of what Seyal and the
//! person's agents ran on other machines, as `activity.remote_list` returns them (a file read on
//! this machine, nothing remote). Core masked the command text before it stored it; nothing here
//! unmasks, runs or changes anything.

use serde_json::Value;

use super::panels::plain;

/// The most records of one answer that are read.
const PAGE: usize = 200;

/// How a recorded call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Done,
    Failed,
    Started,
    Uncertain,
}

/// One record's facts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    seq: u64,
    action: String,
    /// The saved host's label, else the destination the call named.
    host: String,
    command: String,
    outcome: Outcome,
}

/// How the call ended, from the record's `outcome`.
fn outcome_of(action: &str, outcome: &Value) -> Outcome {
    if outcome["uncertain"] == true {
        return Outcome::Uncertain;
    }
    let failed = outcome["error"].as_str().is_some()
        || outcome["status"].as_i64().is_some_and(|status| status != 0);
    if failed {
        Outcome::Failed
    } else if outcome["status"].as_i64() == Some(0) {
        Outcome::Done
    } else if action == "host.install_key" || outcome["started"] == true {
        Outcome::Started
    } else {
        Outcome::Done
    }
}

/// The records of an `activity.remote_list` answer, newest first as Core gives them.
fn parse(value: &Value) -> Vec<Record> {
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
            Some(Record {
                seq: entry["seq"].as_u64()?,
                command: plain(entry["command"].as_str().unwrap_or(""), 200),
                outcome: outcome_of(&action, &entry["outcome"]),
                action,
                host,
            })
        })
        .collect()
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
fn what_words(action: &str, command: &str, outcome: Outcome) -> (String, bool) {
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
        "host.install_key" => Some(match outcome {
            Outcome::Done => "Installed a key".to_owned(),
            _ => "Started key installation".to_owned(),
        }),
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
    let records = parse(value);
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
                Outcome::Started => "Started".to_owned(),
                Outcome::Uncertain => "Uncertain".to_owned(),
                Outcome::Failed => match entry["outcome"]["status"].as_i64() {
                    Some(status) => format!("Failed, exit {status}"),
                    None => "Failed".to_owned(),
                },
            };
            let (what, command) = what_words(&record.action, &record.command, record.outcome);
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

#[cfg(test)]
#[path = "connections_activity_tests.rs"]
mod tests;
