//! Drawing of the card for a registry-derived question (see `confirm_generic.rs`): a lead line,
//! one row per parameter, a warning box, and the field for typed confirmation.

use super::{CLEAR, Colors, UiText, button, paint_text, shape, text};
use crate::app::confirm::{Confirm, Layout, MAX_NOTE_LINES, MAX_ROWS};
use crate::app::gpu::{UiColor, UiRect, UiScene};
use crate::app::kit::ButtonKind;

/// The danger ink, its text colour and the note box tint, from the finish's danger token.
fn danger(colors: &Colors) -> (UiColor, UiColor, UiColor) {
    let red = colors.chrome.danger;
    (red, [255; 4], super::blend(colors.surface, red, 0.12))
}

pub(super) fn draw(scene: &mut UiScene, card: &Confirm, layout: &Layout, colors: &Colors) {
    let Some(rich) = &card.rich else {
        return;
    };
    let (red, _, red_tint) = danger(colors);
    let panel = layout.panel;
    super::dialog_surface(scene, panel, colors);
    let x = panel[0] + 20.0;
    let inner = (panel[2] - 40.0).max(0.0);
    let mut y = panel[1] + 18.0;
    // The marker: a ring with a mark, red when a word must be typed, else amber-free blue.
    let mark = if rich.typed.is_some() {
        red
    } else {
        colors.chrome.accent
    };
    shape(scene, [x, y + 2.0, 20.0, 20.0], CLEAR, mark, 10.0, 0.0);
    text(scene, [x + 7.0, y + 2.0, 12.0, 20.0], "!", mark, 13.0, true);
    text(
        scene,
        [x + 32.0, y, inner - 32.0, 24.0],
        &card.title,
        colors.primary,
        16.0,
        true,
    );
    y += 34.0;
    text(
        scene,
        [x + 32.0, y, inner - 32.0, 22.0],
        &rich.lead,
        colors.primary,
        13.0,
        false,
    );
    y += 30.0;
    if let Some(review) = &rich.review {
        let body = layout.review_body;
        shape(scene, body, colors.inset, colors.border, 8.0, 0.0);
        let lines = review.lines((body[2] - 24.0).max(0.0));
        let visible = layout.review_visible_lines.max(1);
        let max = lines.len().saturating_sub(visible);
        let start = review.scroll.min(max);
        for (row, (heading, line)) in lines.iter().skip(start).take(visible).enumerate() {
            paint_text(
                scene,
                UiText {
                    rect: [
                        body[0] + 12.0,
                        body[1] + row as f32 * 19.0,
                        body[2] - 24.0,
                        19.0,
                    ],
                    text: line.clone(),
                    color: if *heading {
                        colors.chrome.accent
                    } else {
                        colors.primary
                    },
                    size: if *heading { 12.0 } else { 13.0 },
                    weight: *heading,
                    clip: Some(body),
                    ..Default::default()
                },
            );
        }
        if lines.len() > visible {
            let track = [body[0] + body[2] - 5.0, body[1] + 4.0, 2.0, body[3] - 8.0];
            shape(scene, track, colors.border, CLEAR, 1.0, 0.0);
            let thumb_h = (track[3] * visible as f32 / lines.len() as f32).max(12.0);
            let thumb_y = track[1] + (track[3] - thumb_h) * start as f32 / max.max(1) as f32;
            shape(
                scene,
                [track[0], thumb_y, track[2], thumb_h],
                colors.chrome.accent,
                CLEAR,
                1.0,
                0.0,
            );
        }
    } else {
        if rich.list_only() {
            let per_column = rich.row_lines();
            let column_w = ((inner - 32.0) / 2.0).max(0.0);
            for (i, (label, _)) in rich.rows.iter().enumerate() {
                let (col, line) = (i / per_column, i % per_column);
                paint_text(
                    scene,
                    UiText {
                        rect: [
                            x + 32.0 + col as f32 * column_w,
                            y + line as f32 * 26.0,
                            column_w - 8.0,
                            22.0,
                        ],
                        text: label.clone(),
                        color: colors.primary,
                        size: 13.0,
                        ellipsize_middle: true,
                        ..Default::default()
                    },
                );
            }
            y += per_column as f32 * 26.0;
        }
        for (label, value) in rich
            .rows
            .iter()
            .take(MAX_ROWS)
            .filter(|_| !rich.list_only())
        {
            text(
                scene,
                [x + 32.0, y, 150.0, 22.0],
                label,
                colors.muted,
                13.0,
                false,
            );
            // The end of a path or name is what tells it apart: cut the middle, not the end.
            paint_text(
                scene,
                UiText {
                    rect: [x + 32.0 + 154.0, y, (inner - 32.0 - 154.0).max(0.0), 22.0],
                    text: value.clone(),
                    color: colors.primary,
                    size: 13.0,
                    ellipsize_middle: true,
                    ..Default::default()
                },
            );
            y += 26.0;
        }
        if !rich.list_only() && rich.rows.len() > MAX_ROWS {
            text(
                scene,
                [x + 32.0, y, inner - 32.0, 22.0],
                format!("and {} more", rich.rows.len() - MAX_ROWS),
                colors.muted,
                13.0,
                false,
            );
            y += 26.0;
        }
        if let Some(note) = &rich.note {
            let lines: Vec<&str> = note.lines().take(MAX_NOTE_LINES).collect();
            let h = lines.len() as f32 * 20.0 + 20.0;
            let boxed: UiRect = [x + 32.0, y + 4.0, inner - 32.0, h];
            shape(scene, boxed, red_tint, red, 8.0, 0.0);
            for (i, line) in lines.iter().enumerate() {
                let first = i == 0;
                let mono = line.starts_with(' ') || line.starts_with("??");
                text(
                    scene,
                    [
                        boxed[0] + 14.0 + if mono { 8.0 } else { 0.0 },
                        boxed[1] + 10.0 + i as f32 * 20.0,
                        boxed[2] - 28.0,
                        20.0,
                    ],
                    *line,
                    if first { colors.primary } else { colors.muted },
                    if mono { 12.0 } else { 13.0 },
                    first,
                );
            }
        }
    }
    if let Some(typed) = rich.typed.as_ref() {
        let input = layout.input;
        text(
            scene,
            [x + 32.0, input[1] - 28.0, inner - 32.0, 22.0],
            &typed.prompt,
            colors.primary,
            13.0,
            true,
        );
        shape(scene, input, colors.inset, colors.chrome.accent, 8.0, 0.0);
        // The renderer draws the caret at the true end of what was typed.
        paint_text(
            scene,
            UiText {
                rect: [input[0] + 12.0, input[1], input[2] - 24.0, input[3]],
                text: typed.input.clone(),
                color: colors.primary,
                size: 14.0,
                caret: true,
                ..Default::default()
            },
        );
        text(
            scene,
            [x + 32.0, input[1] + input[3] + 4.0, inner - 32.0, 20.0],
            if typed.matches() {
                "The button is on."
            } else {
                "The button turns on when the word matches."
            },
            colors.muted,
            12.0,
            false,
        );
    }
    let enabled = card.accept_enabled();
    button(
        scene,
        layout.cancel,
        card.cancel_label(),
        ButtonKind::Secondary,
        card.focus == 0,
        false,
        colors,
    );
    if enabled {
        button(
            scene,
            layout.accept,
            card.label.as_str(),
            ButtonKind::Destructive,
            card.focus == 1,
            false,
            colors,
        );
    } else {
        // Not available yet: a dashed outline, so it never reads as a button that works.
        dashed(scene, layout.accept, colors.muted);
        text(
            scene,
            [
                layout.accept[0] + 12.0,
                layout.accept[1],
                layout.accept[2] - 12.0,
                layout.accept[3],
            ],
            card.label.as_str(),
            colors.muted,
            12.5,
            true,
        );
    }
}

/// A dashed rectangle outline (no fill), drawn as short segments.
fn dashed(scene: &mut UiScene, rect: UiRect, color: UiColor) {
    let [x, y, w, h] = rect;
    let (dash, gap, t) = (6.0_f32, 4.0_f32, 1.5_f32);
    let mut at = 0.0;
    while at < w {
        let len = dash.min(w - at);
        shape(scene, [x + at, y, len, t], color, CLEAR, 0.0, 0.0);
        shape(scene, [x + at, y + h - t, len, t], color, CLEAR, 0.0, 0.0);
        at += dash + gap;
    }
    at = 0.0;
    while at < h {
        let len = dash.min(h - at);
        shape(scene, [x, y + at, t, len], color, CLEAR, 0.0, 0.0);
        shape(scene, [x + w - t, y + at, t, len], color, CLEAR, 0.0, 0.0);
        at += dash + gap;
    }
}
