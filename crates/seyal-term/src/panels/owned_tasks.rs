//! Bounded task metadata attached to a lead agent by panel.state.

use super::{AgentNode, opt};
use crate::app::{appearance::Status, chrome, gpu::UiScene, tokens};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct OwnedTasks {
    pub count: usize,
    pub done: usize,
    rows: Vec<OwnedTask>,
}

#[derive(Clone, Debug, PartialEq)]
struct OwnedTask {
    title: String,
    worker: Option<String>,
    state: Option<Status>,
    word: String,
}

impl OwnedTasks {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        let count = usize::try_from(value["count"].as_u64()?).ok()?.min(256);
        let done = usize::try_from(value["done"].as_u64()?).ok()?.min(count);
        let rows = value["rows"]
            .as_array()?
            .iter()
            .take(count.min(12))
            .filter_map(|row| {
                Some(OwnedTask {
                    title: opt(&row["title"], 80)?,
                    worker: opt(&row["worker"], 48),
                    state: row["state_id"].as_str().and_then(Status::parse),
                    word: opt(&row["state_word"], 32)
                        .or_else(|| opt(&row["status"], 32))
                        .unwrap_or_else(|| "Unknown".into()),
                })
            })
            .collect();
        (count > 0).then_some(Self { count, done, rows })
    }

    /// The title of the task given to `worker`.
    pub(super) fn asked_of(&self, worker: &str) -> Option<&str> {
        self.rows
            .iter()
            .find(|task| task.worker.as_deref() == Some(worker))
            .map(|task| task.title.as_str())
    }

    pub(super) fn append_details(&self, details: &mut Vec<String>) {
        details.push(format!("Tasks · {} of {} done", self.done, self.count));
        details.extend(self.rows.iter().map(|task| match &task.worker {
            Some(worker) => format!("{} · {worker} · {}", task.title, task.word),
            None => format!("{} · {}", task.title, task.word),
        }));
        if self.count > self.rows.len() {
            details.push(format!("{} more tasks", self.count - self.rows.len()));
        }
    }
}

/// A request with more tasks than this shows one bar in parts and "5 of 8", not a small line for
/// each task.
pub(super) const BAR_OVER: usize = 6;

impl OwnedTasks {
    /// The parts of the bar for a large request: how much of it needs the person, failed, works
    /// and is done, as fractions of the whole. The rows Core sends are bounded, so the tasks not
    /// done are split by what the rows show.
    fn parts(&self) -> Vec<(Option<Status>, f32)> {
        let total = self.count.max(1) as f32;
        let open: Vec<&OwnedTask> = self
            .rows
            .iter()
            .filter(|task| task.state != Some(Status::Completed) && task.word != "Done")
            .collect();
        let left = self.count.saturating_sub(self.done) as f32;
        let mut parts = Vec::new();
        for group in [
            |s: Option<Status>| s.is_some_and(Status::needs_you),
            |s: Option<Status>| s == Some(Status::Failed),
            |s: Option<Status>| s == Some(Status::Working),
            |s: Option<Status>| {
                !s.is_some_and(|s| s.needs_you() || matches!(s, Status::Failed | Status::Working))
            },
        ] {
            let n = open.iter().filter(|task| group(task.state)).count();
            if n > 0 && !open.is_empty() {
                let status = open
                    .iter()
                    .find(|task| group(task.state))
                    .and_then(|t| t.state);
                parts.push((status, left * n as f32 / open.len() as f32 / total));
            }
        }
        if self.done > 0 {
            parts.push((Some(Status::Completed), self.done as f32 / total));
        }
        parts
    }
}

/// The tasks of a lead in the line under its two: a part for each task, or for a large request
/// one bar in parts with "5 of 8" after it.
pub(super) fn draw_bar(
    scene: &mut UiScene,
    agent: &AgentNode,
    [x, y, w, h]: crate::app::scene::Rect,
    colors: chrome::ChromeColors,
) {
    let Some(tasks) = &agent.owned_tasks else {
        return;
    };
    let gap = 3.0;
    let fill = |state: Option<Status>| {
        state.map_or_else(
            || tokens::line(colors.dark),
            |state| colors.status_ink(state),
        )
    };
    if tasks.count <= BAR_OVER {
        let count = tasks.rows.len();
        let each = (w - gap * count.saturating_sub(1) as f32) / count.max(1) as f32;
        if each < 3.0 {
            return;
        }
        for (i, task) in tasks.rows.iter().enumerate() {
            chrome::shape(
                scene,
                [x + i as f32 * (each + gap), y, each, h],
                h * 0.5,
                fill(task.state),
                [0; 4],
            );
        }
        return;
    }
    let words = format!("{} of {}", tasks.done, tasks.count);
    let words_w = crate::app::kit::text_width(&words, 12.0).ceil() + 4.0;
    let bar = (w - words_w - 8.0).max(0.0);
    let parts = tasks.parts();
    let gaps = gap * parts.len().saturating_sub(1) as f32;
    let mut at = x;
    for (state, fraction) in &parts {
        let width = ((bar - gaps) * fraction).max(3.0);
        chrome::shape(scene, [at, y, width, h], h * 0.5, fill(*state), [0; 4]);
        at += width + gap;
    }
    chrome::label(
        scene,
        [x + w - words_w, y - 8.0, words_w, 17.0],
        &words,
        12.0,
        tokens::text_secondary(colors.dark),
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn p10c_lead_tasks_have_bounded_segments_and_spoken_details() {
        let row = json!({"title":"Ship it","worker":"reviewer","state_id":"working","state_word":"Working"});
        let tasks = OwnedTasks::parse(&json!({"count":15,"done":1,"rows":vec![row;15]})).unwrap();
        assert_eq!(tasks.rows.len(), 12);
        let mut details = Vec::new();
        tasks.append_details(&mut details);
        assert_eq!(details[0], "Tasks · 1 of 15 done");
        assert_eq!(details[1], "Ship it · reviewer · Working");
        assert_eq!(details.last().unwrap(), "3 more tasks");
    }
}
