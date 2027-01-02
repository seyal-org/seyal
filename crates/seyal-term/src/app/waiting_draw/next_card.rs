//! The card on a waiting agent's pane: what comes next, what it waits for, and Start Now (D1.2).
//! It is the run summary's card (same model, same action), drawn on whole free rows at the bottom
//! of the pane and never over the terminal's text.

use super::super::appearance::Status;
use super::super::kit::{ButtonKind, ButtonState};
use super::super::panels::failed_task::{Choice, FailedTask};
use super::*;

const MARGIN: f32 = 8.0;

/// The card's rectangle and its Start Now button, when the pane has a free band for it.
/// `below` is the number of rows the strip of waiting messages already takes at the bottom.
pub(super) fn place(
    card: &FailedTask,
    screen: &Screen,
    content: Rect,
    ch: f32,
    below: usize,
) -> Option<Rect> {
    let width = content[2] - 2.0 * MARGIN;
    if ch <= 0.0 || width < MIN_WIDTH {
        return None;
    }
    let total = screen.rows.len();
    let h = card.height(width);
    let needed = ((h + BOTTOM) / ch).ceil() as usize;
    let band = total.checked_sub(below + needed)?..total - below;
    if total < needed + below + KEEP_ROWS || !command_place::band_free(screen, band) {
        return None;
    }
    let bottom = (content[1] + (total - below) as f32 * ch).min(content[1] + content[3]);
    Some([content[0] + MARGIN, bottom - BOTTOM - h, width, h])
}

/// Start Now, when `point` is on it.
pub(super) fn hit(card: &FailedTask, rect: Rect, point: Point) -> Option<Choice> {
    card.hit(rect, point)
}

pub(super) fn draw(
    scene: &mut UiScene,
    rect: Rect,
    card: &FailedTask,
    point: Point,
    colors: ChromeColors,
) {
    let tone = colors.status_color(Status::Waiting);
    let mut wash = tone;
    wash[3] = if colors.dark { 40 } else { 36 };
    chrome::shape(scene, rect, 10.0, wash, tone);
    chrome::label(
        scene,
        [rect[0] + 12.0, rect[1] + 10.0, rect[2] - 24.0, 20.0],
        &card.headline(),
        12.5,
        colors.text,
        true,
    );
    for (index, (line, _)) in card.notes(rect[2]).iter().enumerate() {
        chrome::label(
            scene,
            [
                rect[0] + 12.0,
                rect[1] + 30.0 + index as f32 * 16.0,
                rect[2] - 24.0,
                16.0,
            ],
            line,
            12.0,
            colors.muted,
            false,
        );
    }
    for (choice, button) in card.choices(rect) {
        if choice == Choice::Now {
            kit::pill_button(
                scene,
                button,
                "Start Now",
                ButtonKind::Secondary,
                ButtonState {
                    hot: contains(button, point),
                    ..ButtonState::default()
                },
                None,
                colors,
            );
        }
    }
}

impl App {
    /// Start Now on the card of `pane`: the same action as the run summary's button.
    pub(in crate::app) fn next_start_now(&mut self, pane: &str) {
        let Some((agent, queue)) = self.waiting_queue(pane) else {
            return;
        };
        let Some(card) = queue.next.clone() else {
            return;
        };
        let done = self.call(
            "agent.task_start_now",
            json!({"task": card.task, "run": card.run_id}),
        );
        if let Some(why) = done["error"].as_str() {
            self.failed("Couldn\u{2019}t start the task", why.to_owned());
        }
        self.waiting.stale.insert(agent);
        self.force_dirty = true;
    }
}
