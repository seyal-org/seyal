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

pub(super) fn draw_segments(
    scene: &mut UiScene,
    agent: &AgentNode,
    [x, y, w, _]: crate::app::scene::Rect,
    colors: chrome::ChromeColors,
) {
    let Some(tasks) = &agent.owned_tasks else {
        return;
    };
    let count = tasks.rows.len();
    let gap = 3.0;
    let each = (w - gap * count.saturating_sub(1) as f32) / count.max(1) as f32;
    if each < 3.0 {
        return;
    }
    for (i, task) in tasks.rows.iter().enumerate() {
        let fill = task.state.map_or_else(
            || tokens::line(colors.dark),
            |state| colors.status_ink(state),
        );
        chrome::shape(
            scene,
            [x + i as f32 * (each + gap), y, each, 2.0],
            1.0,
            fill,
            [0; 4],
        );
    }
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
