//! The small parts of the Agents list drawn apart from its agent rows: the counts in the heading
//! and the row that folds a request's finished agents.

use super::*;
use crate::app::kit::{self, MarkSize, Weight};

/// What the heading says after the number of agents: how many ask something of the person and
/// how many failed. Nothing for zero.
pub(in crate::app) fn heading_counts(state: &PanelsState) -> (usize, usize) {
    let mut asking = 0;
    let mut failed = 0;
    for agent in &state.activity.agents {
        match PanelsState::agent_status(agent) {
            Some(status) if status.needs_you() => asking += 1,
            Some(Status::Failed) => failed += 1,
            _ => {}
        }
    }
    (asking, failed)
}

/// The words of the counts, for a screen reader.
pub(super) fn heading_words(state: &PanelsState) -> String {
    let (asking, failed) = heading_counts(state);
    let mut words = format!("{} agents", state.agent_total());
    if asking > 0 {
        words.push_str(&format!(", {asking} need you"));
    }
    if failed > 0 {
        words.push_str(&format!(", {failed} failed"));
    }
    words
}

/// Draws the counts at `[x, y, right, height]` (`right` is the edge they must stay left of).
pub(super) fn draw_heading_counts(
    scene: &mut UiScene,
    [x, y, right, h]: Rect,
    state: &PanelsState,
    colors: ChromeColors,
) {
    let (asking, failed) = heading_counts(state);
    let t2 = crate::app::tokens::text_secondary(colors.dark);
    let mut at = x;
    for (status, count) in [(Status::AwaitingInput, asking), (Status::Failed, failed)] {
        if count == 0 {
            continue;
        }
        let number = count.to_string();
        let width = kit::text_width_w(&number, 12.0, Weight::Regular);
        if at + 10.0 + 6.0 + width > right {
            return;
        }
        kit::state_mark(
            scene,
            [at + 5.0, y + h * 0.5],
            status,
            MarkSize::Tab,
            colors,
        );
        label(
            scene,
            [at + 16.0, y + 8.0, width + 4.0, 18.0],
            &number,
            12.0,
            t2,
            false,
        );
        at += 16.0 + width + 12.0;
    }
}

/// "5 done": the finished agents of a request, one row that opens.
pub(super) fn draw_fold_row(
    scene: &mut UiScene,
    rect: Rect,
    lead: usize,
    open: bool,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    use crate::app::tokens;
    let [x, y, w, h] = rect;
    let held = state.focus == Some(PanelFocus::Sidebar)
        && state.keyboard_focus
        && state
            .agent_keyboard
            .as_ref()
            .is_some_and(|selected| selected.is_fold_of(&state.activity.agents[lead]));
    if contains(rect, pointer) || held {
        shape(
            scene,
            rect,
            colors.metrics.radius,
            tokens::row_hover(colors.dark),
            NONE,
        );
    }
    icon(
        scene,
        [x + 16.0, y + h * 0.5],
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        tokens::text_tertiary(colors.dark),
    );
    let done = state.folded_agents(lead).len();
    let right = kit::trailing_tab_mark(
        scene,
        [x + 8.0, y, w - 16.0, h],
        Some(Status::Completed),
        colors,
    );
    let text_x = x + 34.0;
    kit::state_row(
        scene,
        [text_x, y + (h - 19.0) * 0.5, (right - 26.0).max(0.0), 19.0],
        &if open {
            format!("Fold {done} done")
        } else {
            format!("{done} done")
        },
        None,
        colors.metrics.name_size().min(17.0),
        false,
        colors,
    );
}
