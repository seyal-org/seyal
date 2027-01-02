//! While you were away (D11.1): after a time without input or focus in the window, one card
//! lists what needs you, failed, finished and still runs. Built from the Activity data the window
//! already holds; nothing new is stored and nothing is asked of Core except the one setting.
//!
//! The card is window chrome over the terminal. Esc or the first key typed closes it, and it
//! leaves the line being typed alone: it moves to the other half of the workspace, or stays out
//! while neither half is clear of the cursor row.

use super::*;
use crate::app::{
    appearance::Status,
    chrome,
    kit::{ButtonKind, ButtonState},
    panels::{AgentNode, BgItem, Place},
    tokens,
};
use std::time::{Duration, SystemTime};

/// Node ids of the card as a screen reader reads it: its rows, then Close.
pub(super) const A11Y_AWAY: u64 = 0x7a00_0000;
const A11Y_AWAY_CLOSE: u64 = A11Y_AWAY + 0x100;

const WIDTH: f32 = 460.0;
const HEAD: f32 = 64.0;
const ROW: f32 = 56.0;
const FOOT: f32 = 52.0;
const MARGIN: f32 = 16.0;
/// Below this the terminal matters more than the card.
const MIN_AREA: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Needs,
    Failed,
    Done,
    Working,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Needs => "Needs you",
            Kind::Failed => "Failed",
            Kind::Done => "Done",
            Kind::Working => "Working",
        }
    }

    fn button(self) -> Option<&'static str> {
        match self {
            Kind::Needs => Some("Answer"),
            Kind::Failed => Some("Show"),
            Kind::Done => Some("Review"),
            Kind::Working => None,
        }
    }

    fn status(self) -> Status {
        match self {
            Kind::Needs => Status::AwaitingInput,
            Kind::Failed => Status::Failed,
            Kind::Done => Status::Succeeded,
            Kind::Working => Status::Working,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub kind: Kind,
    pub title: String,
    pub sub: String,
    /// Where the row's button takes the person.
    pub place: Option<Place>,
}

/// When the person last did anything in the window, and the card that is open.
#[derive(Default)]
pub(super) struct State {
    /// Wall-clock time: the monotonic clock stops while the Mac sleeps, and sleep is time away.
    last: Option<SystemTime>,
    card: Option<Card>,
    /// The last frame left the card out because the line being typed is in the way.
    cleared: std::cell::Cell<bool>,
    /// The last frame drew the card: only then does Esc belong to it.
    shown: std::cell::Cell<bool>,
    /// Where the cursor row ended in the last frame, for clicks.
    cursor: std::cell::Cell<Option<f32>>,
}

struct Card {
    away: Duration,
    rows: Vec<Row>,
}

/// What the person did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Input {
    /// A key: typing never opens the card.
    Key,
    /// The pointer, or the window gaining focus.
    Pointer,
}

impl State {
    /// Notes an input at `now`. Returns how long the person was away when the gap is at least
    /// `threshold` and the input may open the card (a key may not). A clock that went back
    /// counts as no gap.
    pub(super) fn touch(
        &mut self,
        now: SystemTime,
        input: Input,
        threshold: Duration,
    ) -> Option<Duration> {
        let gap = self
            .last
            .map(|last| now.duration_since(last).unwrap_or(Duration::ZERO));
        self.last = Some(now);
        gap.filter(|gap| input == Input::Pointer && !threshold.is_zero() && *gap >= threshold)
    }
}

fn needs_you(agent: &AgentNode) -> bool {
    if agent.has_projection {
        agent
            .projection
            .as_ref()
            .is_some_and(|mark| mark.status.needs_you())
    } else {
        agent.dot.needs_you()
    }
}

fn failed(agent: &AgentNode) -> bool {
    match agent.projection.as_ref().filter(|_| agent.has_projection) {
        Some(mark) => mark.status == Status::Failed,
        None => matches!(agent.dot, agent_ui::Dot::Failed),
    }
}

fn working(agent: &AgentNode) -> bool {
    matches!(
        agent.dot,
        agent_ui::Dot::Working | agent_ui::Dot::Background
    )
}

fn names(items: &[&str]) -> String {
    let shown: Vec<&str> = items.iter().copied().take(3).collect();
    let more = items.len().saturating_sub(shown.len());
    let text = shown.join(", ");
    if more > 0 {
        format!("{text} and {more} more")
    } else {
        text
    }
}

fn minutes(secs: u64) -> String {
    if secs < 90 {
        "under a minute".into()
    } else if secs < 3600 * 2 {
        format!("{} min", secs / 60)
    } else {
        format!("{} hours", secs / 3600)
    }
}

/// The rows for what happened in the `away` span. What needs you counts whenever it began;
/// failed and finished count when they happened inside the span; running counts what still runs.
pub(super) fn rows(away: Duration, agents: &[AgentNode], jobs: &[BgItem], now_ms: u64) -> Vec<Row> {
    let since = away.as_secs();
    // How long the state has lasted: on the wall clock when Core sent its start (the seconds it
    // counts stop while the Mac sleeps), else the seconds.
    let age = |agent: &AgentNode| {
        agent
            .state_since_ms
            .map(|at| now_ms.saturating_sub(at) / 1000)
            .or(agent.state_secs)
    };
    let recent = |agent: &&AgentNode| age(agent).is_none_or(|secs| secs <= since);
    let mut out = Vec::new();
    let needs: Vec<&AgentNode> = agents.iter().filter(|a| needs_you(a)).collect();
    if let Some(first) = needs.first() {
        out.push(if needs.len() == 1 {
            Row {
                kind: Kind::Needs,
                title: first
                    .message
                    .clone()
                    .map(|m| format!("{} asked: {m}", first.title))
                    .unwrap_or_else(|| format!("{} needs you", first.title)),
                sub: age(first).map_or_else(
                    || "Waiting for you".into(),
                    |s| format!("Waiting for {}", minutes(s)),
                ),
                place: first.place.clone(),
            }
        } else {
            let list: Vec<&str> = needs.iter().map(|a| a.title.as_str()).collect();
            Row {
                kind: Kind::Needs,
                title: format!("{} agents need you", needs.len()),
                sub: names(&list),
                place: first.place.clone(),
            }
        });
    }
    let bad: Vec<&AgentNode> = agents.iter().filter(|a| failed(a)).filter(recent).collect();
    if let Some(first) = bad.first() {
        let list: Vec<&str> = bad.iter().map(|a| a.title.as_str()).collect();
        out.push(Row {
            kind: Kind::Failed,
            title: if bad.len() == 1 {
                format!("{} stopped with an error", first.title)
            } else {
                format!("{} agents stopped with an error", bad.len())
            },
            sub: if bad.len() == 1 {
                first.message.clone().unwrap_or_default()
            } else {
                names(&list)
            },
            place: first.place.clone(),
        });
    }
    let done: Vec<&AgentNode> = agents
        .iter()
        .filter(|a| a.unseen && !failed(a) && !needs_you(a))
        .filter(recent)
        .collect();
    if let Some(first) = done.first() {
        let list: Vec<&str> = done.iter().map(|a| a.title.as_str()).collect();
        out.push(Row {
            kind: Kind::Done,
            title: if done.len() == 1 {
                format!("{} finished", first.title)
            } else {
                format!("{} agents finished", done.len())
            },
            sub: names(&list),
            place: first.place.clone(),
        });
    }
    let mut running: Vec<&str> = jobs.iter().map(|j| j.label.as_str()).collect();
    running.extend(
        agents
            .iter()
            .filter(|a| working(a))
            .map(|a| a.title.as_str()),
    );
    if !running.is_empty() {
        out.push(Row {
            kind: Kind::Working,
            title: if running.len() == 1 {
                "1 thing still running".into()
            } else {
                format!("{} things still running", running.len())
            },
            sub: names(&running),
            place: jobs.first().and_then(|j| j.place.clone()).or_else(|| {
                agents
                    .iter()
                    .find(|a| working(a))
                    .and_then(|a| a.place.clone())
            }),
        });
    }
    out
}

fn span_text(away: Duration) -> String {
    let mins = away.as_secs() / 60;
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} minute{}", if m == 1 { "" } else { "s" }),
        (h, 0) => format!("{h} hour{}", if h == 1 { "" } else { "s" }),
        (h, m) => format!("{h} hour{} {m} minutes", if h == 1 { "" } else { "s" }),
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Laid {
    pub card: scene::Rect,
    pub rows: Vec<scene::Rect>,
    pub close: scene::Rect,
}

/// Where the card sits in `area`: in the top half, or the bottom half when `avoid` (the cursor
/// row, top and bottom) would be under it there. None when neither half is clear.
pub(super) fn lay_out(area: scene::Rect, rows: usize, avoid: Option<(f32, f32)>) -> Option<Laid> {
    let [x, y, w, h] = area;
    if w < MIN_AREA || h < MIN_AREA {
        return None;
    }
    let width = WIDTH.min(w - 2.0 * MARGIN);
    let height = HEAD + rows as f32 * ROW + FOOT;
    if height > h - 2.0 * MARGIN {
        return None;
    }
    let left = x + (w - width) / 2.0;
    let clear = |top: f32| avoid.is_none_or(|(a, b)| b <= top || a >= top + height);
    let top = [y + MARGIN, y + h - MARGIN - height]
        .into_iter()
        .find(|t| clear(*t))?;
    let card = [left, top, width, height];
    let row_rects = (0..rows)
        .map(|i| [left, top + HEAD + i as f32 * ROW, width, ROW])
        .collect();
    let close_w = kit::button_width("Close", Some("esc"), false);
    Some(Laid {
        card,
        rows: row_rects,
        close: [
            left + width - 20.0 - close_w,
            top + height - FOOT + 10.0,
            close_w,
            kit::BUTTON_HEIGHT,
        ],
    })
}

fn button_rect(row: scene::Rect, label: &str) -> scene::Rect {
    let w = kit::button_width(label, None, false);
    [
        row[0] + row[2] - 20.0 - w,
        row[1] + (row[3] - kit::BUTTON_HEIGHT) / 2.0,
        w,
        kit::BUTTON_HEIGHT,
    ]
}

impl App {
    /// The setting: minutes without input before the card may appear; 0 is off.
    fn away_threshold(&self) -> Duration {
        let minutes = self.call("settings.get", json!({"key": "ui.away_minutes"}))["value"]
            .as_u64()
            .unwrap_or(30);
        Duration::from_secs(minutes * 60)
    }

    /// Every input comes through here first. Returns true when the event is used up (Esc while
    /// the card is open).
    pub(super) fn away_event(&mut self, e: &WindowEvent) -> bool {
        self.away_event_at(e, SystemTime::now())
    }

    pub(super) fn away_event_at(&mut self, e: &WindowEvent, now: SystemTime) -> bool {
        let input = match e {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if hints::is_modifier_key(&event.logical_key) {
                    return false;
                }
                let esc = event.logical_key == WinitKey::Named(NamedKey::Escape);
                if self.away.card.is_some() {
                    return self.away_key_closes(esc, now);
                }
                Input::Key
            }
            WindowEvent::MouseInput { .. }
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseWheel { .. } => Input::Pointer,
            WindowEvent::Focused(true) => Input::Pointer,
            _ => return false,
        };
        // The setting is read only when the gap could matter (it cannot be under a minute).
        let long_gap = self.away.last.is_some_and(|last| {
            now.duration_since(last)
                .is_ok_and(|gap| gap >= Duration::from_secs(60))
        });
        let threshold = if long_gap {
            self.away_threshold()
        } else {
            Duration::ZERO
        };
        if let Some(away) = self.away.touch(now, input, threshold) {
            self.open_away(away);
        }
        false
    }

    /// Opens the card as after `away` of absence (for a capture).
    pub(super) fn away_open_for_capture(&mut self, away: Duration) {
        self.open_away(away);
    }

    /// A key while the card is open closes it. Esc is used up only when the card was on screen.
    pub(super) fn away_key_closes(&mut self, esc: bool, now: SystemTime) -> bool {
        let seen = self.away.shown.get();
        self.close_away();
        self.away.last = Some(now);
        esc && seen
    }

    fn open_away(&mut self, away: Duration) {
        if self.away.card.is_some() {
            return;
        }
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let rows = rows(
            away,
            &self.panels.activity.agents,
            &self.panels.activity.background,
            now_ms,
        );
        // Something still running is not news: the card opens for what needs you, failed or
        // finished.
        if rows.iter().all(|row| row.kind == Kind::Working) {
            return;
        }
        self.announce(format!(
            "While you were away, {}: {}",
            span_text(away),
            rows.iter()
                .map(|r| r.title.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ));
        self.away.card = Some(Card { away, rows });
        self.force_dirty = true;
    }

    pub(super) fn close_away(&mut self) {
        self.away.shown.set(false);
        if self.away.card.take().is_some() {
            self.force_dirty = true;
        }
    }

    fn away_laid(&self, cursor_bottom: Option<f32>) -> Option<(Laid, &Card)> {
        let card = self.away.card.as_ref()?;
        if self.window_mode {
            return None;
        }
        let row = (self.cell.1 / self.scale).max(8.0);
        let avoid = cursor_bottom.map(|bottom| (bottom - row, bottom + row));
        lay_out(self.geometry().workspace, card.rows.len(), avoid).map(|laid| (laid, card))
    }

    pub(super) fn draw_away(
        &self,
        scene: &mut gpu::UiScene,
        colors: chrome::ChromeColors,
        cursor_bottom: Option<f32>,
    ) {
        self.away.cursor.set(cursor_bottom);
        let laid = self.away_laid(cursor_bottom);
        self.away
            .cleared
            .set(self.away.card.is_some() && laid.is_none());
        self.away.shown.set(laid.is_some());
        let Some((laid, card)) = laid else {
            return;
        };
        let (primary, secondary) = (colors.text, tokens::text_secondary(colors.dark));
        kit::popover_surface(scene, laid.card, kit::Radius::Dialog, colors);
        let [x, y, w, _] = laid.card;
        chrome::label(
            scene,
            [x + 20.0, y + 14.0, w - 40.0, 24.0],
            "While you were away",
            17.0,
            primary,
            true,
        );
        chrome::label(
            scene,
            [x + 20.0, y + 38.0, w - 40.0, 18.0],
            &format!("{}. Everything kept running.", span_text(card.away)),
            12.5,
            secondary,
            false,
        );
        let pointer = self.logical_pointer();
        for (row, rect) in card.rows.iter().zip(&laid.rows) {
            scene.shape(gpu::UiShape {
                rect: [rect[0], rect[1], rect[2], 0.5],
                fill: tokens::popover_ring(colors.dark),
                border_width: Some(0.0),
                ..gpu::UiShape::default()
            });
            chrome::label(
                scene,
                [rect[0] + 20.0, rect[1], 84.0, rect[3]],
                row.kind.word(),
                12.5,
                colors.status_ink(row.kind.status()),
                true,
            );
            let button = row.kind.button().filter(|_| row.place.is_some());
            let right = button.map_or(20.0, |label| 28.0 + kit::button_width(label, None, false));
            let text_w = (rect[2] - 20.0 - 104.0 - right).max(40.0);
            chrome::label(
                scene,
                [rect[0] + 104.0, rect[1] + 8.0, text_w, 20.0],
                &row.title,
                13.5,
                primary,
                true,
            );
            chrome::label(
                scene,
                [rect[0] + 104.0, rect[1] + 28.0, text_w, 18.0],
                &row.sub,
                12.0,
                secondary,
                false,
            );
            if let Some(label) = button {
                let b = button_rect(*rect, label);
                kit::pill_button(
                    scene,
                    b,
                    label,
                    if row.kind == Kind::Needs {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    ButtonState {
                        hot: scene::contains(b, pointer),
                        ..ButtonState::default()
                    },
                    None,
                    colors,
                );
            }
        }
        let last = laid.rows.last().map_or(y, |r| r[1] + r[3]);
        scene.shape(gpu::UiShape {
            rect: [x, last, w, 0.5],
            fill: tokens::popover_ring(colors.dark),
            border_width: Some(0.0),
            ..gpu::UiShape::default()
        });
        chrome::label(
            scene,
            [
                x + 20.0,
                laid.close[1],
                laid.close[0] - x - 28.0,
                laid.close[3],
            ],
            "Shown only when something happened.",
            12.5,
            secondary,
            false,
        );
        kit::pill_button(
            scene,
            laid.close,
            "Close",
            ButtonKind::Secondary,
            ButtonState {
                hot: scene::contains(laid.close, pointer),
                ..ButtonState::default()
            },
            Some("esc"),
            colors,
        );
    }

    /// The card as a screen reader reads it: one row per line, each pressing the row's button,
    /// then Close. None while the card is not on screen.
    pub(super) fn accessible_away(&self) -> Option<panels::AccessiblePanel> {
        let card = self.away.card.as_ref().filter(|_| self.away.shown.get())?;
        let mut rows: Vec<(u64, String, bool)> = card
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let press = row
                    .kind
                    .button()
                    .filter(|_| row.place.is_some())
                    .map_or(String::new(), |label| {
                        format!(" Press to {}.", label.to_lowercase())
                    });
                (
                    A11Y_AWAY + 1 + i as u64,
                    format!("{}: {}. {}.{press}", row.kind.word(), row.title, row.sub),
                    false,
                )
            })
            .collect();
        rows.push((A11Y_AWAY_CLOSE, "Close".into(), false));
        Some(panels::AccessiblePanel {
            id: A11Y_AWAY,
            label: format!("While you were away, {}", span_text(card.away)),
            rows,
        })
    }

    /// An assistive technology pressing a row of the card or Close.
    pub(super) fn away_access_click(&mut self, node: u64) -> bool {
        if self.away.card.is_none() || !self.away.shown.get() {
            return false;
        }
        if node == A11Y_AWAY_CLOSE {
            self.close_away();
            self.sync();
            return true;
        }
        let Some(index) = node.checked_sub(A11Y_AWAY + 1) else {
            return false;
        };
        let Some(row) = self
            .away
            .card
            .as_ref()
            .and_then(|card| card.rows.get(index as usize))
        else {
            return false;
        };
        let place = row.place.clone();
        self.close_away();
        if let Some(place) = place {
            self.goto_place(&place);
        }
        self.sync();
        true
    }

    /// A click on the card. A row's button goes to its place and closes the card; Close closes
    /// it; the rest of the card is used up so nothing beneath it is hit.
    pub(super) fn away_click(&mut self) -> bool {
        if self.overlay != Overlay::None || self.away.card.is_none() || self.away.cleared.get() {
            return false;
        }
        let point = self.logical_pointer();
        let cursor = self.away.cursor.get();
        let Some((laid, card)) = self.away_laid(cursor) else {
            return false;
        };
        if !scene::contains(laid.card, point) {
            return false;
        }
        let target = card
            .rows
            .iter()
            .zip(&laid.rows)
            .find_map(|(row, rect)| {
                let label = row.kind.button().filter(|_| row.place.is_some())?;
                scene::contains(button_rect(*rect, label), point)
                    .then(|| (label, row.place.clone()))
            })
            .and_then(|(label, place)| place.map(|place| (label, place)));
        let close = scene::contains(laid.close, point);
        if target.is_none() && !close {
            return true;
        }
        self.close_away();
        if let Some((label, place)) = target {
            self.goto_place(&place);
            // Review on a finished agent opens the review of its project as a tab.
            if label == "Review" {
                self.review_open_view();
            }
        }
        self.sync();
        true
    }
}

#[cfg(test)]
#[path = "away_tests.rs"]
mod tests;
