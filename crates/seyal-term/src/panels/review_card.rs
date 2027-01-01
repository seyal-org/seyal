//! Drawing and hit-testing a comment's card and the box a comment is written in, one row at a
//! time, the same in the side panel and the wide view.

use super::composer::{Composer, Control, PLACEHOLDER, Parts, parts};
use super::rows::Row;
use super::*;
use crate::app::gpu::{UiShape, UiText};
use crate::app::text_edit::Draw;
use crate::app::{kit, tokens};

/// What a press on a card or the box means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum CardHit {
    Edit(u64),
    Resolve(u64),
    Delete(u64),
    Comment(u64),
    /// The box's text, its buttons, and the rest of it.
    Text,
    Cancel,
    Add,
    Box,
}

/// Where a comment's buttons sit on its first row.
pub(in crate::app) fn buttons(
    row: Rect,
    inset: f32,
    resolved: bool,
    armed: bool,
) -> [(Rect, &'static str); 3] {
    let labels = [
        "Edit",
        if resolved { "Reopen" } else { "Resolve" },
        if armed { "Delete?" } else { "Delete" },
    ];
    let mut right = row[0] + row[2] - 8.0 - 6.0;
    let mut out = [([0.0; 4], ""); 3];
    let _ = inset;
    for i in (0..3).rev() {
        let w = kit::text_width(labels[i], 11.0) + 14.0;
        right -= w;
        out[i] = ([right, row[1] + 9.0, w, 18.0], labels[i]);
        right -= 2.0;
    }
    out
}

/// The box's parts for the lines it shows in a row.
pub(in crate::app) fn box_parts(
    row: Rect,
    inset: f32,
    composer: &Composer,
    preedit: &str,
) -> Parts {
    let width = parts(row, inset, 0, false).text[2];
    let lines = composer.layout(width, preedit).0.page_rows;
    parts(row, inset, lines, composer.error.is_some())
}

pub(in crate::app) fn hit(
    state: &PanelsState,
    row: &Row,
    rect: Rect,
    inset: f32,
    point: Point,
) -> Option<CardHit> {
    match row {
        Row::Head(id) => {
            let c = state.review.comments.iter().find(|c| c.id == *id)?;
            let armed = state.review.view.armed == Some(*id);
            let found = buttons(rect, inset, c.resolved.is_some(), armed)
                .iter()
                .position(|(r, _)| contains(*r, point));
            Some(match found {
                Some(0) => CardHit::Edit(*id),
                Some(1) => CardHit::Resolve(*id),
                Some(_) => CardHit::Delete(*id),
                None => CardHit::Comment(*id),
            })
        }
        Row::Body(id, _) | Row::Foot(id) => Some(CardHit::Comment(*id)),
        Row::Compose => {
            let composer = state.review.composer.as_ref()?;
            let parts = box_parts(rect, inset, composer, &state.review.preedit);
            Some(if contains(parts.add, point) {
                CardHit::Add
            } else if contains(parts.cancel, point) {
                CardHit::Cancel
            } else if contains(parts.area, point) {
                CardHit::Text
            } else {
                CardHit::Box
            })
        }
        _ => None,
    }
}

/// What a frame's cards are drawn with.
pub(in crate::app) struct Look<'a> {
    pub state: &'a PanelsState,
    pub inset: f32,
    pub pointer: Point,
    /// The comment whose card the pointer is on.
    pub hovered: Option<u64>,
    pub colors: ChromeColors,
}

fn say(scene: &mut UiScene, rect: Rect, words: &str, size: f32, color: UiColor, medium: bool) {
    if rect[2] > 0.0 && !words.is_empty() {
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

fn fill(scene: &mut UiScene, rect: Rect, color: UiColor, radii: [f32; 4]) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.shape(UiShape {
            rect,
            fill: color,
            border_width: Some(0.0),
            radii,
            ..UiShape::default()
        });
    }
}

/// One slice of a card: its fill, and the border along the edges this row has.
fn slice(scene: &mut UiScene, look: &Look, rect: Rect, top: bool, bottom: bool, lit: bool) {
    let colors = look.colors;
    let radius = |on: bool| if on { 8.0 } else { 0.0 };
    let radii = [radius(top), radius(top), radius(bottom), radius(bottom)];
    let edge = if lit {
        colors.accent
    } else {
        tokens::line(colors.dark)
    };
    let inner = [
        rect[0] + 1.0,
        rect[1] + f32::from(u8::from(top)),
        rect[2] - 2.0,
        rect[3] - f32::from(u8::from(top)) - f32::from(u8::from(bottom)),
    ];
    fill(scene, rect, edge, radii);
    fill(scene, inner, tokens::popover_fill(colors.dark), radii);
}

fn lines_of(c: &Comment) -> String {
    let side = if c.new_side { "" } else { " (removed)" };
    if c.end_line > c.line {
        format!("Lines {}\u{2013}{}{side}", c.line, c.end_line)
    } else {
        format!("Line {}{side}", c.line)
    }
}

/// Draws `row` when it is part of a card or the box. False for a diff row.
pub(in crate::app) fn draw(scene: &mut UiScene, look: &Look, row: &Row, rect: Rect) -> bool {
    let state = look.state;
    let colors = look.colors;
    if *row == Row::Compose {
        if let Some(composer) = state.review.composer.as_ref() {
            draw_box(scene, look, composer, rect);
        }
        return true;
    }
    let Some(id) = row.comment() else {
        return false;
    };
    let Some(c) = state.review.comments.iter().find(|c| c.id == id) else {
        return true;
    };
    let chosen = state.review.view.comment == Some(id);
    let x = rect[0] + look.inset;
    let w = rect[2] - look.inset - 8.0;
    match row {
        Row::Head(_) => {
            slice(
                scene,
                look,
                [x, rect[1] + 6.0, w, rect[3] - 6.0],
                true,
                false,
                chosen,
            );
            let show = chosen || look.hovered == Some(id);
            let armed = state.review.view.armed == Some(id);
            let parts = buttons(rect, look.inset, c.resolved.is_some(), armed);
            let end = if show {
                parts[0].0[0] - 4.0
            } else {
                x + w - 8.0
            };
            let words = lines_of(c);
            let used = kit::text_width_w(&words, 11.0, kit::Weight::Medium).min(end - x - 10.0);
            let line = [x + 10.0, rect[1] + 9.0, used, 18.0];
            say(
                scene,
                line,
                &words,
                11.0,
                tokens::text_secondary(colors.dark),
                true,
            );
            let mut at = x + 10.0 + used + 8.0;
            for (word, tone) in c.chips() {
                let width = super::super::right::chip_width(&word);
                if at + width > end {
                    break;
                }
                super::super::right::chip(scene, at + width, rect[1] + 18.0, &word, tone, colors);
                at += width + 4.0;
            }
            if show {
                for (i, (r, label)) in parts.into_iter().enumerate() {
                    let kind = if i == 2 && armed {
                        kit::ButtonKind::Destructive
                    } else {
                        kit::ButtonKind::Plain
                    };
                    kit::pill_button(
                        scene,
                        r,
                        label,
                        kind,
                        kit::ButtonState {
                            hot: contains(r, look.pointer),
                            ..kit::ButtonState::default()
                        },
                        None,
                        colors,
                    );
                }
            }
        }
        Row::Body(_, words) => {
            slice(scene, look, [x, rect[1], w, rect[3]], false, false, chosen);
            let color = if c.resolved.is_some() {
                tokens::text_tertiary(colors.dark)
            } else {
                colors.text
            };
            say(
                scene,
                [x + 10.0, rect[1], w - 16.0, rect[3]],
                words,
                12.5,
                color,
                false,
            );
        }
        _ => slice(scene, look, [x, rect[1], w, 8.0], false, true, chosen),
    }
    true
}

fn draw_box(scene: &mut UiScene, look: &Look, composer: &Composer, rect: Rect) {
    let colors = look.colors;
    let parts = box_parts(rect, look.inset, composer, &look.state.review.preedit);
    let focused = composer.focused;
    scene.shape(UiShape {
        rect: parts.card,
        fill: tokens::popover_fill(colors.dark),
        border: tokens::line(colors.dark),
        border_width: Some(1.0),
        radii: [10.0; 4],
        shadows: tokens::elevation(tokens::Elevation::Card, colors.dark),
        ..UiShape::default()
    });
    say(
        scene,
        parts.title,
        &composer.title(),
        12.0,
        tokens::text_secondary(colors.dark),
        true,
    );
    let in_text = focused && composer.control == Control::Text;
    scene.shape(UiShape {
        rect: parts.area,
        fill: tokens::field(colors.dark),
        border: if composer.error.is_some() {
            colors.danger
        } else if in_text {
            colors.accent
        } else {
            tokens::line(colors.dark)
        },
        border_width: Some(1.0),
        radii: [8.0; 4],
        ..UiShape::default()
    });
    let (layout, first) = composer.layout(parts.text[2], &look.state.review.preedit);
    let preedit = focused && !look.state.review.preedit.is_empty();
    if composer.editor.text().is_empty() && !preedit {
        say(
            scene,
            [parts.text[0] + 1.0, parts.text[1], parts.text[2], 18.0],
            PLACEHOLDER,
            12.5,
            tokens::text_tertiary(colors.dark),
            false,
        );
    }
    let caret = composer.shown(&look.state.review.preedit).1;
    layout.draw(
        scene,
        &Draw {
            rect: parts.text,
            clip: parts.text,
            first,
            rows: layout.page_rows,
            scroll_x: 0.0,
            selection: composer.editor.selection().filter(|_| in_text && !preedit),
            caret: in_text.then(|| (caret, composer.editor.upstream())),
            color: colors.text,
            wash: tokens::line_select(colors.accent, colors.dark),
            compact_selection: false,
        },
    );
    if let Some(error) = &composer.error {
        say(scene, parts.error, error, 11.5, colors.danger, false);
    }
    for (r, label, kind, control) in [
        (
            parts.cancel,
            "Cancel",
            kit::ButtonKind::Secondary,
            Control::Cancel,
        ),
        (
            parts.add,
            composer.submit_label(),
            kit::ButtonKind::Primary,
            Control::Add,
        ),
    ] {
        kit::pill_button(
            scene,
            r,
            label,
            kind,
            kit::ButtonState {
                hot: contains(r, look.pointer),
                ..kit::ButtonState::default()
            },
            None,
            colors,
        );
        if focused && composer.control == control {
            kit::row_focus_ring(scene, r, colors);
        }
    }
}
