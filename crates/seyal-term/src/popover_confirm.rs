//! Drawing of the card for a registry-derived question (see `confirm_generic.rs`): a lead line,
//! one row per parameter, a warning box, and the field for typed confirmation.

use super::{CLEAR, Colors, UiText, paint_text, shape, text};
use crate::app::confirm::{Confirm, Layout, MAX_NOTE_LINES, MAX_ROWS};
use crate::app::gpu::{UiColor, UiRect, UiScene};

fn danger(colors: &Colors) -> (UiColor, UiColor, UiColor) {
    if colors.surface[0] > 200 {
        ([196, 43, 58, 255], [255; 4], [252, 232, 234, 255])
    } else {
        ([236, 108, 118, 255], [38, 14, 18, 255], [64, 30, 34, 255])
    }
}

pub(super) fn draw(scene: &mut UiScene, card: &Confirm, layout: &Layout, colors: &Colors) {
    let Some(rich) = &card.rich else {
        return;
    };
    let (red, on_red, red_tint) = danger(colors);
    let panel = layout.panel;
    shape(scene, panel, colors.surface, colors.border, 15.0, 22.0);
    let x = panel[0] + 20.0;
    let inner = (panel[2] - 40.0).max(0.0);
    let mut y = panel[1] + 18.0;
    // The marker: a ring with a mark, red when a word must be typed, else amber-free blue.
    let mark = if rich.typed.is_some() {
        red
    } else {
        colors.blue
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
        shape(scene, input, colors.inset, colors.blue, 8.0, 0.0);
        let shown = if typed.input.is_empty() {
            String::new()
        } else {
            typed.input.clone()
        };
        text(
            scene,
            [input[0] + 12.0, input[1], input[2] - 24.0, input[3]],
            &shown,
            colors.primary,
            14.0,
            false,
        );
        // The caret sits after what has been typed.
        let caret_x = input[0] + 12.0 + typed.input.chars().count() as f32 * 7.2;
        shape(
            scene,
            [caret_x, input[1] + 8.0, 1.5, input[3] - 16.0],
            colors.blue,
            CLEAR,
            0.0,
            0.0,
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
    for (index, rect, label) in [
        (0, layout.cancel, "Cancel"),
        (1, layout.accept, card.label.as_str()),
    ] {
        let (fill, border, ink) = if index == 0 {
            (colors.inset, colors.border, colors.primary)
        } else if enabled {
            (red, red, on_red)
        } else {
            (CLEAR, colors.border, colors.muted)
        };
        if index == 1 && !enabled {
            // Not available yet: a dashed outline, so it never reads as a button that works.
            dashed(scene, rect, colors.muted);
        } else {
            shape(scene, rect, fill, border, 7.0, 0.0);
        }
        if card.focus == index {
            shape(
                scene,
                [rect[0] - 2.0, rect[1] - 2.0, rect[2] + 4.0, rect[3] + 4.0],
                CLEAR,
                colors.blue,
                9.0,
                0.0,
            );
        }
        text(
            scene,
            [rect[0] + 12.0, rect[1], rect[2] - 12.0, rect[3]],
            label,
            ink,
            13.0,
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
