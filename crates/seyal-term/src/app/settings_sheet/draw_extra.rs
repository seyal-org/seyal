//! The signal preview, the read-only key list and the popups of the settings sheet.

use serde_json::Value;

use super::draw::{CTL_H, HitKind, Out, mix, parse_hex, status_shape, tw, wrap};
use super::{Popup, SettingsSheet, Target};
use crate::app::appearance::{PaneSignals, Status};
use crate::app::gpu::UiRect;

pub(super) fn draw_signal_preview(out: &mut Out, rect: UiRect, value: &Value) {
    let c = out.c;
    let signals = match value.as_str() {
        Some("classic") => PaneSignals::Classic,
        Some("full") => PaneSignals::Full,
        _ => PaneSignals::Quiet,
    };
    let name = match signals {
        PaneSignals::Classic => "Classic",
        PaneSignals::Quiet => "Quiet",
        PaneSignals::Full => "Full",
    };
    out.shape(rect, c.canvas, c.border, 10.0, 0.0);
    out.text(
        [rect[0] + 16.0, rect[1] + 8.0, 300.0, 26.0],
        &format!("Live preview · {name}"),
        c.text,
        13.5,
        true,
    );
    out.text_aligned(
        [rect[0] + rect[2] - 216.0, rect[1] + 8.0, 200.0, 26.0],
        "Updates as you choose",
        c.muted,
        12.5,
        false,
        2,
    );
    let blurb = match signals {
        PaneSignals::Classic => "Classic: the state shows only in the pane header.",
        PaneSignals::Quiet => {
            "Quiet: a state-coloured edge and header tint for panes that need you or failed, and a still line while an agent works."
        }
        PaneSignals::Full => {
            "Full: Quiet, plus a ring around panes that need you or failed, a pulse and a moving light while the window is focused."
        }
    };
    let cards: [(&str, &str, Status, &str); 3] = [
        ("builder", "Working", Status::Working, "editing panels.rs"),
        (
            "builder",
            "Needs you",
            Status::AwaitingInput,
            "Allow cargo test?",
        ),
        ("tests", "Failed", Status::Failed, "2 failed"),
    ];
    let cw = ((rect[2] - 32.0 - 24.0) / 3.0).min(230.0);
    for (i, (pane, word, status, body)) in cards.iter().enumerate() {
        let x = rect[0] + 16.0 + i as f32 * (cw + 12.0);
        let y = rect[1] + 38.0;
        let card = [x, y, cw, 64.0];
        let edge = c.pane_edge(Some(*status), false, signals);
        let header = c.pane_header_fill(Some(*status), signals);
        if signals == PaneSignals::Full && (status.needs_you() || *status == Status::Failed) {
            out.shape(
                [x - 3.0, y - 3.0, cw + 6.0, 70.0],
                [0; 4],
                mix(edge, c.canvas, 0.45),
                6.0,
                0.0,
            );
        }
        out.shape(card, c.surface, edge, 4.0, 0.0);
        out.shape([x + 1.0, y + 1.0, cw - 2.0, 26.0], header, [0; 4], 3.0, 0.0);
        if *status == Status::Working && signals != PaneSignals::Classic {
            out.shape(
                [x + 1.0, y + 1.0, cw - 2.0, 2.0],
                c.status_color(Status::Working),
                [0; 4],
                0.0,
                0.0,
            );
        }
        let mark = [x + 8.0, y + 6.0, 16.0, 16.0];
        status_shape(
            out,
            mark,
            match status {
                Status::Working => "ui.status_working",
                Status::Failed => "ui.status_failed",
                _ => "ui.status_waiting",
            },
            c.status_color(*status),
        );
        out.text(
            [x + 30.0, y + 1.0, cw - 36.0, 26.0],
            &format!("{pane}  {word}"),
            c.text,
            12.5,
            true,
        );
        out.text(
            [x + 10.0, y + 32.0, cw - 20.0, 24.0],
            body,
            c.muted,
            12.0,
            false,
        );
    }
    out.text(
        [rect[0] + 16.0, rect[1] + 112.0, rect[2] - 32.0, 32.0],
        blurb,
        c.muted,
        12.5,
        false,
    );
}

pub(super) fn draw_keyboard(out: &mut Out, bindings: &[Value], rect: UiRect) {
    let c = out.c;
    let [x, y, w, h] = rect;
    let mut yy = y + 4.0;
    out.text(
        [x, yy, w, 20.0],
        "Current bindings (read-only)",
        c.muted,
        12.0,
        true,
    );
    yy += 26.0;
    let rows = ((h - 100.0) / 24.0).max(1.0) as usize;
    for b in bindings.iter().take(rows) {
        let chord = b["chord"].as_str().unwrap_or("");
        let action = b["action"].as_str().unwrap_or("");
        out.text([x, yy, 200.0, 22.0], chord, c.text, 13.0, true);
        out.text(
            [x + 210.0, yy, w - 210.0, 22.0],
            action,
            c.muted,
            13.0,
            false,
        );
        yy += 24.0;
    }
    if bindings.len() > rows {
        out.text(
            [x, yy, w, 22.0],
            &format!("and {} more", bindings.len() - rows),
            c.muted,
            12.5,
            false,
        );
        yy += 24.0;
    }
    out.text(
        [x, yy + 8.0, w, 22.0],
        "To change a binding, edit [keys] in your config file (see docs/term-keys.md).",
        c.muted,
        12.5,
        false,
    );
}

/// Colours offered by the picker, besides the setting's own default.
pub(super) const PRESETS: [&str; 12] = [
    "#3662e3", "#439288", "#ca3a31", "#883ae1", "#cc7c2e", "#4ca154", "#d6479a", "#2b8cc4",
    "#7a8b99", "#8a6d3b", "#1d1d1f", "#f4f4f4",
];

pub(super) fn draw_popup(out: &mut Out, sheet: &SettingsSheet, popup: &Popup, panel: UiRect) {
    let c = out.c;
    match popup {
        Popup::Select { key, highlight } => {
            let Some(s) = sheet.model.get(key) else {
                return;
            };
            let anchor = out.anchor(key).unwrap_or([
                panel[0] + panel[2] - 300.0,
                panel[1] + 100.0,
                220.0,
                CTL_H,
            ]);
            let list = sheet.select_options(s);
            let shown = list.len().min(8);
            let first = highlight
                .saturating_sub(shown.saturating_sub(1))
                .min(list.len().saturating_sub(shown));
            let width = list
                .iter()
                .map(|(_, l)| tw(l, 13.0))
                .fold(anchor[2], f32::max)
                .min(360.0)
                + 24.0;
            let box_ = [
                anchor[0] + anchor[2] - width,
                anchor[1] + anchor[3] + 4.0,
                width,
                shown as f32 * 30.0 + 8.0,
            ];
            out.shape(box_, c.surface, c.border, 8.0, 18.0);
            for (n, (_, label)) in list.iter().enumerate().skip(first).take(shown) {
                let r = [
                    box_[0] + 4.0,
                    box_[1] + 4.0 + (n - first) as f32 * 30.0,
                    width - 8.0,
                    30.0,
                ];
                let on = n == *highlight;
                if on {
                    out.shape(r, c.selection, [0; 4], 6.0, 0.0);
                }
                out.text(
                    [r[0] + 10.0, r[1], r[2] - 16.0, r[3]],
                    label,
                    c.text,
                    13.0,
                    on,
                );
                out.hit(
                    r,
                    Target::Pick(n),
                    label,
                    HitKind::Option,
                    "",
                    Some(on),
                    true,
                );
            }
        }
        Popup::Color { key, hex, .. } => {
            let Some(s) = sheet.model.get(key) else {
                return;
            };
            let anchor = out.anchor(key).unwrap_or([
                panel[0] + panel[2] - 300.0,
                panel[1] + 100.0,
                220.0,
                CTL_H,
            ]);
            let width = 304.0;
            let bx = (anchor[0] + anchor[2] - width).max(panel[0] + 8.0);
            let box_ = [bx, anchor[1] + anchor[3] + 6.0, width, 178.0];
            out.shape(box_, c.surface, c.border, 10.0, 18.0);
            out.text(
                [box_[0] + 14.0, box_[1] + 8.0, width - 28.0, 22.0],
                &s.label,
                c.text,
                13.0,
                true,
            );
            for (i, p) in PRESETS.iter().enumerate() {
                let chip = [
                    box_[0] + 14.0 + (i % 6) as f32 * 46.0,
                    box_[1] + 36.0 + (i / 6) as f32 * 40.0,
                    36.0,
                    32.0,
                ];
                out.shape(chip, parse_hex(p).unwrap_or(c.muted), c.border, 8.0, 0.0);
                out.hit(chip, Target::Chip(i), p, HitKind::Button, "", None, true);
            }
            let field = [box_[0] + 14.0, box_[1] + 122.0, 118.0, 32.0];
            let valid = parse_hex(hex).is_some();
            out.shape(
                field,
                c.canvas,
                if matches!(sheet.focus, Target::Hex) {
                    c.accent
                } else {
                    c.border
                },
                8.0,
                0.0,
            );
            let shown = if hex.is_empty() {
                "#rrggbb"
            } else {
                hex.as_str()
            };
            out.text(
                [field[0] + 10.0, field[1], field[2] - 16.0, field[3]],
                shown,
                if hex.is_empty() { c.muted } else { c.text },
                13.0,
                false,
            );
            out.hit(
                field,
                Target::Hex,
                "Hex colour",
                HitKind::TextInput,
                hex,
                None,
                true,
            );
            out.button(
                [field[0] + 126.0, field[1], 62.0, 32.0],
                "Apply",
                Target::HexApply,
                valid,
                true,
            );
            let default_label = if s.default.as_str().is_some_and(str::is_empty) {
                "Palette default"
            } else {
                "Default"
            };
            out.button(
                [box_[0] + 14.0 + 196.0, box_[1] + 122.0, 78.0, 32.0],
                default_label,
                Target::UseDefault,
                false,
                true,
            );
        }
        Popup::Consent { key, value, .. } => {
            let Some(s) = sheet.model.get(key) else {
                return;
            };
            let on = *value == true;
            let verb = if on { "Turn on" } else { "Change" };
            let what = if s.consequence.is_empty() {
                "This setting changes what Seyal records or which address it contacts. Change it only if you mean to."
            } else {
                s.consequence.as_str()
            };
            let card = centered(panel, 480.0, 210.0);
            out.shape(
                [panel[0], panel[1], panel[2], panel[3]],
                if c.dark {
                    [7, 10, 16, 120]
                } else {
                    [20, 30, 48, 70]
                },
                [0; 4],
                14.0,
                0.0,
            );
            out.shape(card, c.surface, c.border, 12.0, 30.0);
            out.text(
                [card[0] + 20.0, card[1] + 16.0, card[2] - 40.0, 26.0],
                &format!("{verb} {}?", s.label),
                c.text,
                16.0,
                true,
            );
            for (i, line) in wrap(what, 13.0, card[2] - 40.0, 5).iter().enumerate() {
                out.text(
                    [
                        card[0] + 20.0,
                        card[1] + 52.0 + i as f32 * 18.0,
                        card[2] - 40.0,
                        18.0,
                    ],
                    line,
                    c.muted,
                    13.0,
                    false,
                );
            }
            let by = card[1] + card[3] - 52.0;
            out.button(
                [card[0] + card[2] - 20.0 - 232.0, by, 110.0, 34.0],
                "Cancel",
                Target::ConsentCancel,
                false,
                true,
            );
            out.button(
                [card[0] + card[2] - 20.0 - 112.0, by, 112.0, 34.0],
                verb,
                Target::ConsentAccept,
                true,
                true,
            );
            let spoken = format!("{verb} {}? {what}", s.label);
            for hit in &mut out.hits {
                if matches!(hit.target, Target::ConsentCancel | Target::ConsentAccept) {
                    hit.description.clone_from(&spoken);
                }
            }
            out.notes.push(spoken);
        }
        Popup::ResetPreview { changes, .. } => {
            let rows = changes.len().min(8);
            let card = centered(
                panel,
                560.0,
                150.0 + rows as f32 * 22.0 + if changes.len() > rows { 22.0 } else { 0.0 },
            );
            out.shape(
                panel,
                if c.dark {
                    [7, 10, 16, 120]
                } else {
                    [20, 30, 48, 70]
                },
                [0; 4],
                14.0,
                0.0,
            );
            out.shape(card, c.surface, c.border, 12.0, 30.0);
            let title = if changes.is_empty() {
                "Nothing to reset".to_owned()
            } else {
                format!(
                    "Reset {} setting{} to default?",
                    changes.len(),
                    if changes.len() == 1 { "" } else { "s" }
                )
            };
            out.text(
                [card[0] + 20.0, card[1] + 16.0, card[2] - 40.0, 26.0],
                &title,
                c.text,
                16.0,
                true,
            );
            for (i, ch) in changes.iter().take(rows).enumerate() {
                let line = format!("{}: {}  →  {}", ch.label, ch.from, ch.to);
                out.text(
                    [
                        card[0] + 20.0,
                        card[1] + 50.0 + i as f32 * 22.0,
                        card[2] - 40.0,
                        22.0,
                    ],
                    &line,
                    c.text,
                    13.0,
                    false,
                );
            }
            let mut ny = card[1] + 50.0 + rows as f32 * 22.0;
            if changes.len() > rows {
                out.text(
                    [card[0] + 20.0, ny, card[2] - 40.0, 22.0],
                    &format!("and {} more", changes.len() - rows),
                    c.muted,
                    13.0,
                    false,
                );
                ny += 22.0;
            }
            out.text(
                [card[0] + 20.0, ny + 4.0, card[2] - 40.0, 22.0],
                "Privacy settings are not included. You can undo this right after.",
                c.muted,
                12.5,
                false,
            );
            let by = card[1] + card[3] - 52.0;
            out.button(
                [card[0] + card[2] - 20.0 - 252.0, by, 110.0, 34.0],
                "Cancel",
                Target::PreviewCancel,
                false,
                true,
            );
            out.button(
                [card[0] + card[2] - 20.0 - 132.0, by, 132.0, 34.0],
                "Reset",
                Target::PreviewApply,
                !changes.is_empty(),
                true,
            );
        }
    }
}

pub(super) fn centered(panel: UiRect, w: f32, h: f32) -> UiRect {
    [
        panel[0] + (panel[2] - w) * 0.5,
        panel[1] + (panel[3] - h) * 0.5,
        w,
        h,
    ]
}
