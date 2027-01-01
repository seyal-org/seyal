//! The card a failed task shows in a run's Summary: the reason Core recorded and what the
//! person can do next. Pure data and geometry; the window's actions live in `app/failed_task.rs`.

use super::{RunTask, plain};
use crate::app::{kit, scene::Rect};
use serde_json::Value;

/// Statuses Core calls a task that ended without a result and was not stopped on purpose.
const FAILED: &[&str] = &["failed", "orphaned", "undelivered", "deadline"];
const PAD: f32 = 12.0;
const HEAD: f32 = 20.0;
const LINE: f32 = 16.0;
const LINK: f32 = 22.0;
/// At most this many waiting tasks get their own "Start ... without it" link.
pub(in crate::app) const MAX_HELD: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct Held {
    pub task: String,
    pub run_id: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct FailedTask {
    pub task: String,
    pub run_id: String,
    pub title: String,
    /// The reason Core recorded; empty when it recorded none.
    pub why: String,
    /// Why Try Again is dimmed, when it is.
    pub retry_blocked: Option<String>,
    /// The task text, for the hand-over form.
    pub ask: String,
    pub holds: Vec<Held>,
    /// The agents a task that still waits is waiting for; empty for a failed task.
    pub waits_for: Vec<String>,
    /// A task that waits (its card offers Start Now) rather than one that failed.
    pub waiting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Choice {
    Retry,
    Give,
    /// Start a task that still waits, ahead of what it waits for.
    Now,
    Start(usize),
}

pub(in crate::app) fn is_failed(task: &RunTask) -> bool {
    FAILED.contains(&task.status.as_str())
}

/// The failed task the card is about: the newest one not already dealt with.
pub(in crate::app) fn pick<'a>(tasks: &'a [RunTask], handled: &[String]) -> Option<&'a RunTask> {
    tasks
        .iter()
        .find(|task| is_failed(task) && !handled.contains(&task.id))
}

/// A task that still waits for others, when nothing failed.
pub(in crate::app) fn pick_waiting(tasks: &[RunTask]) -> Option<&RunTask> {
    tasks.iter().find(|task| task.status == "waiting")
}

/// Reads one `agent.delegation` row.
pub(in crate::app) fn parse(task: &str, row: &Value) -> Option<FailedTask> {
    let run_id = row["run_id"].as_str()?;
    let waiting = row["status"] == "waiting";
    let holds = row["holds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|held| held["status"] == "waiting" || held["status"] == "dependency_failed")
        .filter_map(|held| {
            Some(Held {
                task: plain(held["task"].as_str()?, 48),
                run_id: held["run_id"].as_str()?.to_owned(),
                title: plain(held["title"].as_str().unwrap_or("Task"), 40),
            })
        })
        .take(MAX_HELD)
        .collect();
    let retry_blocked = (row["retry"]["possible"] != true).then(|| {
        plain(
            row["retry"]["why"]
                .as_str()
                .unwrap_or("This task cannot be tried again"),
            120,
        )
    });
    Some(FailedTask {
        task: task.to_owned(),
        run_id: run_id.to_owned(),
        title: plain(
            row["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("Task"),
            60,
        ),
        why: plain(row["why"].as_str().unwrap_or(""), 200),
        retry_blocked,
        ask: row["retry"]["text"].as_str().unwrap_or("").to_owned(),
        holds,
        waits_for: row["waits_for"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| Some(plain(name.as_str()?, 32)))
            .take(3)
            .collect(),
        waiting,
    })
}

impl FailedTask {
    pub(in crate::app) fn headline(&self) -> String {
        if self.waiting {
            format!("Next: {}", self.title)
        } else {
            format!("{} failed", self.title)
        }
    }

    /// The reason lines, then (marked true) why Try Again is dimmed.
    pub(in crate::app) fn notes(&self, width: f32) -> Vec<(String, bool)> {
        let inner = (width - 2.0 * PAD).max(40.0);
        let waits = format!(
            "Starts by itself when {} is done.",
            self.waits_for.join(", ")
        );
        let reason = if self.waiting {
            &waits
        } else if self.why.is_empty() {
            "No reason was recorded"
        } else {
            &self.why
        };
        let mut lines: Vec<_> = kit::wrap_lines(reason, inner, crate::app::tokens::INFO_MIN, 3)
            .into_iter()
            .map(|line| (line, false))
            .collect();
        if let Some(blocked) = self.retry_blocked.as_ref().filter(|_| !self.waiting) {
            lines.extend(
                kit::wrap_lines(blocked, inner, crate::app::tokens::INFO_MIN, 2)
                    .into_iter()
                    .map(|line| (line, true)),
            );
        }
        lines
    }

    pub(in crate::app) fn height(&self, width: f32) -> f32 {
        PAD + HEAD
            + self.notes(width).len() as f32 * LINE
            + 6.0
            + kit::BUTTON_HEIGHT_SMALL
            + self.holds.len() as f32 * LINK
            + PAD
    }

    /// The rectangles of the choices inside `card`.
    pub(in crate::app) fn choices(&self, card: Rect) -> Vec<(Choice, Rect)> {
        let top = card[1] + PAD + HEAD + self.notes(card[2]).len() as f32 * LINE + 6.0;
        if self.waiting {
            return vec![(
                Choice::Now,
                [
                    card[0] + PAD,
                    top,
                    kit::button_width("Start Now", None, true),
                    kit::BUTTON_HEIGHT_SMALL,
                ],
            )];
        }
        let retry = kit::button_width("Try Again", None, true);
        let give = kit::button_width("Give to Another Agent\u{2026}", None, true);
        let mut out = vec![
            (
                Choice::Retry,
                [card[0] + PAD, top, retry, kit::BUTTON_HEIGHT_SMALL],
            ),
            (
                Choice::Give,
                [
                    card[0] + PAD + retry + 8.0,
                    top,
                    give.min((card[2] - 2.0 * PAD - retry - 8.0).max(0.0)),
                    kit::BUTTON_HEIGHT_SMALL,
                ],
            ),
        ];
        for index in 0..self.holds.len() {
            out.push((
                Choice::Start(index),
                [
                    card[0] + PAD,
                    top + kit::BUTTON_HEIGHT_SMALL + index as f32 * LINK,
                    card[2] - 2.0 * PAD,
                    LINK,
                ],
            ));
        }
        out
    }

    /// Whether `choice` can be used now.
    pub(in crate::app) fn enabled(&self, choice: Choice) -> bool {
        match choice {
            Choice::Retry => !self.waiting && self.retry_blocked.is_none(),
            Choice::Give => !self.ask.is_empty(),
            Choice::Now => self.waiting,
            Choice::Start(index) => index < self.holds.len(),
        }
    }

    pub(in crate::app) fn hit(&self, card: Rect, point: [f32; 2]) -> Option<Choice> {
        self.choices(card)
            .into_iter()
            .find(|(_, rect)| crate::app::scene::contains(*rect, point))
            .map(|(choice, _)| choice)
            .filter(|choice| self.enabled(*choice))
    }

    pub(in crate::app) fn start_label(&self, index: usize) -> String {
        let title = self.holds.get(index).map_or("", |held| held.title.as_str());
        format!("Start {title} without it")
    }
}

#[cfg(test)]
#[path = "failed_task_tests.rs"]
mod tests;
