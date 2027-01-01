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
    /// What the line is about, so two lines about the same moment read once.
    pub key: &'static str,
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
            key: "",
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
    let reported = source == "reported";
    let line = |text: &str, detail: Option<String>| Some(TimelineLine::new(event, text, detail));
    let done = |text: &str| {
        Some(TimelineLine {
            key: "done",
            ..TimelineLine::new(event, text, None)
        })
    };
    let keyed = |key: &'static str, text: &str, detail: Option<String>| {
        Some(TimelineLine {
            key,
            ..TimelineLine::new(event, text, detail)
        })
    };
    let said = |state: &str, by_agent: bool| match state {
        "working" => keyed("working", "Started working", None),
        "idle" => keyed("idle", "Is ready for the next request", None),
        "blocked" => keyed("blocked", "Is waiting for you", None),
        "done" if by_agent => done("Said it was done"),
        "done" => done("Finished"),
        "failed" if by_agent => keyed("failed", "Said it failed", None),
        "failed" => keyed("failed", "Failed", None),
        _ => None,
    };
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
            let state = data["state"].as_str()?;
            let mut out = said(state, reported)?;
            if state == "blocked" {
                out.detail = data["wait"]
                    .as_str()
                    .filter(|wait| !wait.is_empty())
                    .map(|wait| plain(wait, 96));
            }
            Some(out)
        }
        // A report states the same thing as the state line beside it; the raw event is under Details.
        "report" => data["state"].as_str().and_then(|state| said(state, true)),
        "turn_ended" => match data["state"].as_str() {
            Some("failed") => keyed("failed", "Stopped with an error", None),
            _ => done("Finished a request"),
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
                .map(|path| plain(leaf(path), 48))?;
            line(&format!("Worked in {place}"), None)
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
                    line(&format!("Worked in {}", plain(leaf(one), 48)), None)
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
            let kind = data["kind"]
                .as_str()
                .map(words)
                .filter(|kind| !matches!(kind.as_str(), "unknown" | "task"));
            keyed("task", &format!("Task {word}"), kind)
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
        "closed" => {
            let reason = data["reason"].as_str().unwrap_or("");
            line(
                if reason.contains("close") {
                    "Finished. Its pane was closed."
                } else if reason.contains("exit") {
                    "Finished. Its program exited."
                } else {
                    "Finished."
                },
                None,
            )
        }
        "orphaned" => line("Ended when Seyal restarted", None),
        "scanned" => None,
        other => line(&kind_words(&words(other)), None),
    }
}

/// The events of a page as sentences. A state, its report and the turn's end that all tell the
/// same moment read once: the lines of one kind within five seconds of each other merge, the
/// one that says most (what the agent itself said) is kept. `prev` is the page before's last line.
pub(in crate::app) fn tell(
    items: &[Value],
    who: &Who<'_>,
    prev: Option<&TimelineLine>,
) -> Vec<TimelineLine> {
    let mut out: Vec<TimelineLine> = Vec::new();
    for line in items.iter().filter_map(|event| timeline_line(event, who)) {
        let earlier = out.last().or(prev);
        let same_moment = earlier.is_some_and(|earlier| {
            !line.key.is_empty()
                && earlier.key == line.key
                && (line.key != "task" || earlier.text == line.text)
                && match (earlier.at_ms, line.at_ms) {
                    (Some(a), Some(b)) => b.abs_diff(a) < 5_000,
                    _ => false,
                }
        });
        if same_moment {
            // Keep the wording of the agent's own statement over Seyal's.
            if let Some(last) = out.last_mut()
                && line.text.starts_with("Said")
            {
                *last = line;
            }
            continue;
        }
        out.push(line);
    }
    out
}

/// One event as it was recorded, for the Details: sequence, kind, who stated it and its text.
pub(in crate::app) fn raw_line(event: &Value) -> Option<String> {
    let kind = event["kind"].as_str()?;
    let text = event["data"]["text"]
        .as_str()
        .or_else(|| event["data"]["message"].as_str())
        .map(|text| format!(" \u{b7} {}", plain(text, 112)))
        .unwrap_or_default();
    Some(format!(
        "#{} \u{b7} {} \u{b7} {}{}",
        event["seq"].as_u64().unwrap_or(0),
        plain(kind, 48),
        plain(event["source"].as_str().unwrap_or("unverified"), 24),
        text
    ))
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
