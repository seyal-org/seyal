//! A run's record told in sentences. Core keeps typed events (`started`, `state`, `prompt`, ...)
//! with the source that stated each one; the timeline and the Summary say them in plain words
//! and only what the event proves. Nothing here is guessed: an event kind this window does not
//! know is named as it is, and the words of a request or an answer appear only when Core kept
//! them (saving run text is off by default).
//!
//! Event text is untrusted input: it is made printable and bounded before it is kept.

use super::activity_groups::kind_words;
use crate::app::panels::plain;
use serde_json::Value;

/// One line of the timeline: when, what happened and, when useful, a muted second part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct TimelineLine {
    pub at_ms: Option<u64>,
    pub text: String,
    pub detail: Option<String>,
}

impl From<&str> for TimelineLine {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..Self::default()
        }
    }
}

impl From<String> for TimelineLine {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

impl TimelineLine {
    /// The line as a screen reader says it: the time, the sentence and its second part.
    pub(in crate::app) fn spoken(&self) -> String {
        let clock = self
            .at_ms
            .map(|at| super::local_time::local(at).clock())
            .map(|clock| format!("{clock}. "))
            .unwrap_or_default();
        match &self.detail {
            Some(detail) => format!("{clock}{}. {detail}", self.text),
            None => format!("{clock}{}", self.text),
        }
    }

    fn new(event: &Value, text: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            at_ms: event["at_ms"].as_u64(),
            text: text.into(),
            detail: detail.filter(|detail| !detail.is_empty()),
        }
    }
}

/// What the sentences need to know about the run around an event.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Who<'a> {
    pub agent: &'a str,
    /// The agent that gave the run its task, when the run list knows it.
    pub parent: Option<&'a str>,
    /// Whether the run is known to send no reports: Core calls it observed and no report has
    /// been seen. It then shows only what Seyal itself saw: its start, its finish and the files
    /// it touched. A run whose source is unknown (older service data) shows every event.
    pub silent: bool,
}

fn words(value: &str) -> String {
    plain(&value.replace(['_', '-'], " "), 48)
}

fn quote(text: &str) -> String {
    format!("\u{201c}{}\u{201d}", plain(text.trim(), 112))
}

fn leaf(path: &str) -> &str {
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

fn retained_text(data: &Value) -> Option<&str> {
    (data["text_retained"] == true)
        .then(|| data["text"].as_str())
        .flatten()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The events an agent without reports is shown: what Seyal saw itself.
fn always_seen(kind: &str) -> bool {
    matches!(
        kind,
        "started" | "managed" | "closed" | "orphaned" | "turn_ended" | "path_receipt"
    )
}

/// The sentence for one Core event, or none when it says nothing a person needs.
pub(in crate::app) fn timeline_line(event: &Value, who: &Who<'_>) -> Option<TimelineLine> {
    let kind = event["kind"].as_str()?;
    if who.silent && !always_seen(kind) {
        return None;
    }
    let data = &event["data"];
    let source = event["source"].as_str().unwrap_or("");
    let said_by = match source {
        "reported" => Some("Reported by the agent".to_owned()),
        "observed" => Some("Seen by Seyal".to_owned()),
        _ => None,
    };
    let line = |text: &str, detail: Option<String>| Some(TimelineLine::new(event, text, detail));
    match kind {
        "started" => match source {
            "observed" => line("Seyal saw it at work in a terminal", None),
            "reported" => line("It reported to Seyal for the first time", None),
            _ => line(
                "Started",
                data["kind"]
                    .as_str()
                    .map(kind_words)
                    .filter(|k| !k.is_empty()),
            ),
        },
        "managed" => {
            data["parent_run_id"].as_str()?;
            let giver = who.parent.map_or("Another agent".to_owned(), plain_name);
            line(
                &format!("{giver} gave this task to {}", plain_name(who.agent)),
                None,
            )
        }
        "state" => {
            let wait = data["wait"].as_str().filter(|wait| !wait.is_empty());
            match data["state"].as_str()? {
                "working" => line("Started working", said_by),
                "idle" => line("Finished a turn and is ready for the next request", said_by),
                "blocked" => line(
                    "Is waiting for you",
                    wait.map(|wait| plain(wait, 96)).or(said_by),
                ),
                "done" => line("Finished", said_by),
                "failed" => line("Failed", said_by),
                _ => None,
            }
        }
        "report" => match data["state"].as_str() {
            Some(state) => line(&format!("Reported: {}", words(state)), None),
            None => line("Sent a report", None),
        },
        "turn_ended" => match data["state"].as_str() {
            Some("failed") => line("Stopped with an error", said_by),
            _ => line("Finished a request", said_by),
        },
        "prompt" => match retained_text(data) {
            Some(text) => line(&format!("Was asked: {}", quote(text)), None),
            None => line(
                "Was given a request",
                Some("Its words were not saved".into()),
            ),
        },
        "reply" => match retained_text(data) {
            Some(text) => line(&format!("Answered: {}", quote(text)), None),
            None => line("Answered", Some("Its words were not saved".into())),
        },
        "worktree" => {
            let place = data["home"]["path"]
                .as_str()
                .map(|path| plain(leaf(path), 48));
            line("Changed its working folder", place)
        }
        "git_unavailable" => line(
            "Seyal could not read the Git changes",
            data["reason"].as_str().map(|reason| plain(reason, 96)),
        ),
        "path_receipt" => {
            let paths: Vec<&str> = data["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["path"].as_str())
                .chain(data["path"].as_str())
                .collect();
            let tool = data["tool"]["tool_name"]
                .as_str()
                .map(|tool| plain(tool, 32));
            match (paths.as_slice(), data["source"].as_str()) {
                ([], _) => None,
                ([one], Some("descendant_process_cwd")) => {
                    line(&format!("A process ran in {}", plain(leaf(one), 48)), None)
                }
                ([one], _) => line(&format!("Touched {}", plain(leaf(one), 48)), tool),
                (many, _) => line(
                    &format!("Touched {} files", many.len()),
                    Some(
                        many.iter()
                            .take(3)
                            .map(|path| plain(leaf(path), 32))
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                ),
            }
        }
        "task" => {
            let word = data["state_word"]
                .as_str()
                .or_else(|| data["status"].as_str())
                .map_or_else(|| "updated".to_owned(), |word| words(word).to_lowercase());
            line(
                &format!("Task {word}"),
                data["kind"]
                    .as_str()
                    .map(words)
                    .filter(|kind| kind != "unknown"),
            )
        }
        "approval" => {
            let verdict = data["outcome"]
                .as_str()
                .or_else(|| data["choice"].as_str())
                .map(words)
                .filter(|verdict| !verdict.is_empty());
            line(
                &match verdict {
                    Some(verdict) => format!("An approval was decided: {verdict}"),
                    None => "An approval was decided".to_owned(),
                },
                data["decider"]
                    .as_str()
                    .map(|d| format!("Decided by {}", words(d))),
            )
        }
        "subagent" => line(
            "Started a helper agent",
            data["agent"]
                .as_str()
                .or_else(|| data["name"].as_str())
                .map(|n| plain(n, 48)),
        ),
        "renamed" => line(
            &format!(
                "Renamed from {} to {}",
                plain_name(data["from"].as_str().unwrap_or("?")),
                plain_name(data["to"].as_str().unwrap_or("?"))
            ),
            None,
        ),
        "pin" => line(
            if data["pinned"] == false {
                "Unpinned"
            } else {
                "Pinned"
            },
            None,
        ),
        "closed" => line(
            "Finished",
            data["reason"]
                .as_str()
                .map(words)
                .filter(|reason| !reason.is_empty()),
        ),
        "orphaned" => line("Ended when Seyal restarted", None),
        "scanned" => None,
        other => line(&kind_words(&words(other)), said_by),
    }
}

fn plain_name(name: &str) -> String {
    plain(name, 32)
}

/// Whether any event of a page was stated by the agent itself.
pub(in crate::app) fn has_reports(items: &[Value]) -> bool {
    items.iter().any(|event| event["source"] == "reported")
}

/// The prompt and reply texts of the events Core kept, by turn.
pub(in crate::app) fn retained_reply_excerpts(items: &[Value]) -> Vec<(u64, String)> {
    items
        .iter()
        .filter(|event| event["kind"] == "reply")
        .filter_map(|event| {
            let generation = event["data"]["generation"].as_u64()?;
            let text = retained_text(&event["data"])?;
            Some((generation, text.to_owned()))
        })
        .take(64)
        .collect()
}

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
