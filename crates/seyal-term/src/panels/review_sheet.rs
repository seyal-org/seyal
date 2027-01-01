//! The small sheet Send opens: what goes, to which agent, an optional message, and Cancel or
//! Send. Its state, where its parts sit, what a point in it means and how it is drawn. The keys
//! and calls are in `panel_ctl/send_sheet.rs`.

use super::*;
use crate::app::form::Choice;
use crate::app::gpu::{UiShape, UiText};
use crate::app::text_edit::{Draw, EditLayout, TextEdit};
use crate::app::{kit, tokens};
use std::cell::Cell;

/// Agents and message lines shown at once when there is room.
const MOST_AGENTS: usize = 5;
const OPTION: f32 = 28.0;
const MESSAGE_LINES: usize = 3;
/// The card without its agent rows, message lines and error line.
const FIXED: f32 = 12.0 + 20.0 + 26.0 + 32.0 + 26.0 + 12.0 + 10.0 + 28.0 + 12.0;
pub(in crate::app) const CHOOSE: &str = "Choose an agent";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Focus {
    #[default]
    To,
    Message,
    Cancel,
    Send,
}

#[derive(Debug)]
pub(in crate::app) struct SendSheet {
    pub ids: Vec<u64>,
    pub choices: Vec<Choice>,
    /// Which of them work in this checkout.
    pub here: Vec<bool>,
    /// Never chosen for the person unless it is unmistakable.
    pub picked: Option<usize>,
    /// A preselection from file evidence, cleared if that evidence changes before sending.
    pub evidence_selection: Option<(String, String)>,
    pub automatic_context: Option<String>,
    /// The agents are listed; the row the keys are on.
    pub listing: Option<usize>,
    pub message: TextEdit,
    pub focus: Focus,
    /// The checkout whose comments it sends.
    pub repo: String,
    /// The send it made, while unanswered.
    pub ticket: Option<u64>,
    pub busy: bool,
    /// A send failed: what was sent is being read again before another.
    pub stale: bool,
    /// The person was told it is not on screen.
    pub told_hidden: bool,
    pub error: Option<String>,
    pub window: Cell<usize>,
    /// Set while the wheel has scrolled the message away from its caret.
    pub browsing: Cell<Option<(usize, usize)>>,
}

impl SendSheet {
    pub(in crate::app) fn new(
        ids: Vec<u64>,
        rows: Vec<(bool, Choice)>,
        picked: Option<usize>,
    ) -> Self {
        let (here, choices): (Vec<bool>, Vec<Choice>) = rows.into_iter().unzip();
        let none = choices.iter().all(|c| c.disabled);
        let error = none.then(|| {
            if choices.is_empty() {
                "No agents are running"
            } else {
                "No agent can take a prompt now"
            }
            .to_owned()
        });
        Self {
            ids,
            choices,
            here,
            picked,
            evidence_selection: None,
            automatic_context: None,
            listing: None,
            message: TextEdit::new("", true, super::review::MAX_COMMENT_BYTES),
            focus: if picked.is_some() {
                Focus::Message
            } else {
                Focus::To
            },
            repo: String::new(),
            ticket: None,
            busy: false,
            stale: false,
            told_hidden: false,
            error,
            window: Cell::new(0),
            browsing: Cell::new(None),
        }
    }

    /// Whether Send can be pressed.
    pub(in crate::app) fn ready(&self) -> bool {
        !self.busy && !self.stale && !self.ids.is_empty() && self.picked.is_some()
    }

    pub(in crate::app) fn title(&self) -> String {
        let n = self.ids.len();
        format!("Send {n} comment{}", if n == 1 { "" } else { "s" })
    }

    /// The chosen agent's name, or what to do.
    pub(in crate::app) fn to(&self) -> String {
        self.picked
            .and_then(|i| self.choices.get(i))
            .map_or_else(|| CHOOSE.to_owned(), |c| c.label.clone())
    }

    pub(in crate::app) fn shown(&self, preedit: &str) -> (String, usize) {
        crate::app::field_editor::composed_text(
            self.message.text(),
            self.message.caret(),
            self.message.selection(),
            if self.focus == Focus::Message {
                preedit
            } else {
                ""
            },
        )
    }

    pub(in crate::app) fn layout(
        &self,
        width: f32,
        lines: usize,
        preedit: &str,
    ) -> (EditLayout, usize) {
        let (text, caret) = self.shown(preedit);
        let mut layout = EditLayout::new(
            &text,
            Some(width),
            super::composer::LINE,
            super::composer::FACE,
        );
        layout.page_rows = lines;
        let line = layout.line_of(caret, self.message.upstream());
        let still = preedit.is_empty() && self.browsing.get() == Some(self.place_of_caret());
        let first = if still {
            self.window
                .get()
                .min(layout.line_count().saturating_sub(lines))
        } else {
            self.browsing.set(None);
            layout.first_visible(self.window.get(), line, lines)
        };
        self.window.set(first);
        (layout, first)
    }

    /// What [`SendSheet::browsing`] keeps of the caret.
    pub(in crate::app) fn place_of_caret(&self) -> (usize, usize) {
        (self.message.caret(), self.message.text().len())
    }

    /// The agent rows and message lines that fit a card at most `most` tall: the agents give
    /// way first, then the message, and title, Send and Cancel always stay.
    fn fitted(&self, most: f32) -> (usize, usize) {
        let error = if self.error.is_some() { 20.0 } else { 0.0 };
        let line = super::composer::LINE;
        let room = most - FIXED - error;
        let listed = self
            .listing
            .map_or(0, |_| self.choices.len().min(MOST_AGENTS));
        let agents = (((room - MESSAGE_LINES as f32 * line) / OPTION)
            .floor()
            .max(0.0) as usize)
            .min(listed)
            .max(listed.min(1));
        let lines =
            (((room - agents as f32 * OPTION) / line).floor().max(1.0) as usize).min(MESSAGE_LINES);
        (agents, lines)
    }

    /// The agent rows that show: `shown` of them, the keys' row among them.
    fn listed(&self, shown: usize) -> std::ops::Range<usize> {
        let Some(at) = self.listing else {
            return 0..0;
        };
        let count = self.choices.len();
        let first = (at + 1)
            .saturating_sub(shown)
            .min(count.saturating_sub(shown));
        first..(first + shown).min(count)
    }
}

pub(in crate::app) struct Parts {
    pub card: Rect,
    pub title: Rect,
    pub to_label: Rect,
    pub to: Rect,
    /// The listed agents, with each one's index.
    pub options: Vec<(Rect, usize)>,
    pub message_label: Rect,
    pub area: Rect,
    /// The message lines that show.
    pub lines: usize,
    pub text: Rect,
    pub error: Rect,
    pub cancel: Rect,
    pub send: Rect,
}

/// The sheet's parts for a card `width` wide whose bottom is `bottom` (the side panel, above its
/// footer) or whose top is `top` (the wide view, under its button), kept between the heights of
/// `within`.
pub(in crate::app) fn parts(
    sheet: &SendSheet,
    x: f32,
    width: f32,
    at: At,
    within: (f32, f32),
) -> Parts {
    let (least_y, most_y) = within;
    let (agents, lines) = sheet.fitted(most_y - least_y);
    let error_h = if sheet.error.is_some() { 20.0 } else { 0.0 };
    let h = FIXED + error_h + agents as f32 * OPTION + lines as f32 * super::composer::LINE;
    let y = match at {
        At::Above(bottom) => bottom - h,
        At::Below(top) => top,
    };
    let y = y.min(most_y - h).max(least_y);
    let inner = width - 24.0;
    let mut row = y + 12.0;
    let title = [x + 12.0, row, inner, 18.0];
    row += 20.0 + 6.0;
    let to_label = [x + 12.0, row, inner, 16.0];
    row += 20.0;
    let to = [x + 12.0, row, inner, 28.0];
    row += 32.0;
    let options = sheet
        .listed(agents)
        .map(|i| {
            let r = [x + 12.0, row, inner, OPTION];
            row += OPTION;
            (r, i)
        })
        .collect();
    row += 6.0;
    let message_label = [x + 12.0, row, inner, 16.0];
    row += 20.0;
    let box_h = lines as f32 * super::composer::LINE + 12.0;
    let area = [x + 12.0, row, inner, box_h];
    row += box_h;
    let error = [x + 12.0, row + 2.0, inner, error_h];
    row += error_h + 10.0;
    let send_w = kit::button_width("Send", None, true);
    let cancel_w = kit::button_width("Cancel", None, true);
    let send = [x + width - 12.0 - send_w, row, send_w, 28.0];
    Parts {
        card: [x, y, width, h],
        title,
        to_label,
        to,
        options,
        message_label,
        area,
        lines,
        text: [area[0] + 8.0, area[1] + 6.0, area[2] - 16.0, box_h - 12.0],
        error,
        cancel: [send[0] - 8.0 - cancel_w, row, cancel_w, 28.0],
        send,
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum At {
    Above(f32),
    Below(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SheetHit {
    To,
    Agent(usize),
    Message,
    Cancel,
    Send,
    Card,
}

pub(in crate::app) fn hit(parts: &Parts, point: Point) -> Option<SheetHit> {
    if !contains(parts.card, point) {
        return None;
    }
    if let Some((_, i)) = parts.options.iter().find(|(r, _)| contains(*r, point)) {
        return Some(SheetHit::Agent(*i));
    }
    Some(if contains(parts.to, point) {
        SheetHit::To
    } else if contains(parts.area, point) {
        SheetHit::Message
    } else if contains(parts.cancel, point) {
        SheetHit::Cancel
    } else if contains(parts.send, point) {
        SheetHit::Send
    } else {
        SheetHit::Card
    })
}

fn say(scene: &mut UiScene, rect: Rect, words: &str, size: f32, color: UiColor, medium: bool) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !words.is_empty() {
        scene.text(UiText {
            rect,
            text: words.to_owned(),
            color,
            size,
            medium,
            ..UiText::default()
        });
    }
}

fn boxed(scene: &mut UiScene, rect: Rect, lit: bool, colors: ChromeColors) {
    scene.shape(UiShape {
        rect,
        fill: tokens::field(colors.dark),
        border: if lit {
            colors.accent
        } else {
            tokens::line(colors.dark)
        },
        border_width: Some(1.0),
        radii: [8.0; 4],
        ..UiShape::default()
    });
}

pub(in crate::app) fn draw(
    scene: &mut UiScene,
    sheet: &SendSheet,
    parts: &Parts,
    preedit: &str,
    pointer: Point,
    colors: ChromeColors,
) {
    let secondary = tokens::text_secondary(colors.dark);
    scene.shape(UiShape {
        rect: parts.card,
        fill: tokens::popover_fill(colors.dark),
        border: tokens::popover_ring(colors.dark),
        border_width: Some(1.0),
        radii: [12.0; 4],
        shadows: tokens::elevation(tokens::Elevation::Card, colors.dark),
        ..UiShape::default()
    });
    say(scene, parts.title, &sheet.title(), 13.0, colors.text, true);
    say(scene, parts.to_label, "To", 11.5, secondary, false);
    boxed(scene, parts.to, sheet.focus == Focus::To, colors);
    say(
        scene,
        [
            parts.to[0] + 10.0,
            parts.to[1] + 5.0,
            parts.to[2] - 30.0,
            18.0,
        ],
        &match sheet.picked.and_then(|i| sheet.here.get(i)) {
            Some(true) => format!("{} \u{b7} this project", sheet.to()),
            _ => sheet.to(),
        },
        12.5,
        if sheet.picked.is_some() {
            colors.text
        } else {
            tokens::text_tertiary(colors.dark)
        },
        false,
    );
    say(
        scene,
        [
            parts.to[0] + parts.to[2] - 20.0,
            parts.to[1] + 5.0,
            14.0,
            18.0,
        ],
        "\u{25be}",
        11.0,
        secondary,
        false,
    );
    for &(r, i) in &parts.options {
        let Some(choice) = sheet.choices.get(i) else {
            continue;
        };
        if sheet.listing == Some(i) || contains(r, pointer) {
            scene.shape(UiShape {
                rect: r,
                fill: tokens::hover(colors.dark),
                border_width: Some(0.0),
                radii: [6.0; 4],
                ..UiShape::default()
            });
        }
        let ink = if choice.disabled {
            tokens::text_tertiary(colors.dark)
        } else {
            colors.text
        };
        let used = (kit::text_width(&choice.label, 12.5) + 10.0).min(r[2] * 0.5);
        say(
            scene,
            [r[0] + 10.0, r[1] + 5.0, used, 18.0],
            &choice.label,
            12.5,
            ink,
            true,
        );
        say(
            scene,
            [r[0] + 16.0 + used, r[1] + 6.0, r[2] - used - 24.0, 16.0],
            choice.detail.as_deref().unwrap_or(""),
            11.0,
            tokens::text_tertiary(colors.dark),
            false,
        );
    }
    say(
        scene,
        parts.message_label,
        "Message (optional)",
        11.5,
        secondary,
        false,
    );
    let in_text = sheet.focus == Focus::Message;
    boxed(scene, parts.area, in_text, colors);
    let (layout, first) = sheet.layout(parts.text[2], parts.lines, preedit);
    let composing = in_text && !preedit.is_empty();
    let caret = sheet.shown(preedit).1;
    layout.draw(
        scene,
        &Draw {
            rect: parts.text,
            clip: parts.text,
            first,
            rows: parts.lines,
            scroll_x: 0.0,
            selection: sheet.message.selection().filter(|_| in_text && !composing),
            caret: in_text.then(|| (caret, sheet.message.upstream())),
            color: colors.text,
            wash: tokens::line_select(colors.accent, colors.dark),
            compact_selection: false,
        },
    );
    if let Some(error) = &sheet.error {
        say(scene, parts.error, error, 11.5, colors.danger, false);
    }
    for (r, label, kind, focus) in [
        (
            parts.cancel,
            "Cancel",
            kit::ButtonKind::Secondary,
            Focus::Cancel,
        ),
        (
            parts.send,
            if sheet.busy {
                "Sending\u{2026}"
            } else {
                "Send"
            },
            kit::ButtonKind::Primary,
            Focus::Send,
        ),
    ] {
        kit::pill_button(
            scene,
            r,
            label,
            kind,
            kit::ButtonState {
                hot: contains(r, pointer),
                disabled: focus == Focus::Send && !sheet.ready(),
                ..kit::ButtonState::default()
            },
            None,
            colors,
        );
        if sheet.focus == focus {
            kit::row_focus_ring(scene, r, colors);
        }
    }
}
