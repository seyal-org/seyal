//! The signal preview, the read-only key list and the popups of the settings sheet.

use serde_json::Value;

use super::draw::{CTL_H, HitKind, Out, mix, parse_hex, readable, status_shape};
use super::measure::{tw, wrap};
use super::model::{Ctl, Preview};
use super::{Popup, SettingsSheet, Target};
use crate::app::appearance::{PaneSignals, Status, palette_sample};
use crate::app::gpu::{UiRect, UiShadow, UiShape};
use crate::app::tokens;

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
        let edge = c.pane_edge(Some(*status), signals);
        let header = c.pane_header;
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
    for (i, line) in wrap(blurb, 12.5, rect[2] - 32.0, 2).iter().enumerate() {
        out.text(
            [
                rect[0] + 16.0,
                rect[1] + 112.0 + i as f32 * 16.0,
                rect[2] - 32.0,
                16.0,
            ],
            line,
            c.muted,
            12.5,
            false,
        );
    }
}

/// The small tinted tile of a navigator entry: its colour pair and an original glyph.
pub(super) fn section_tile(out: &mut Out, rect: UiRect, id: &str) {
    let (a, b) = match id {
        "general" => ([0x97, 0xa2, 0xb6, 255], [0x6b, 0x77, 0x8c, 255]),
        "interface" => ([0x36, 0x62, 0xe3, 255], [0x24, 0x47, 0xb8, 255]),
        "themes" => ([0x88, 0x3a, 0xe1, 255], [0xca, 0x3a, 0x31, 255]),
        "terminal" => ([0x4c, 0xa1, 0x54, 255], [0x1f, 0x5a, 0x2c, 255]),
        "workspaces" => ([0x43, 0x92, 0x88, 255], [0x2a, 0x6a, 0x62, 255]),
        "shortcuts" => ([0xb4, 0xbc, 0xcb, 255], [0x87, 0x93, 0xa8, 255]),
        "agents" => ([0x88, 0x3a, 0xe1, 255], [0x36, 0x62, 0xe3, 255]),
        "notifications" => ([0xcc, 0x7c, 0x2e, 255], [0xca, 0x3a, 0x31, 255]),
        "privacy" => ([0x36, 0x62, 0xe3, 255], [0x43, 0x92, 0x88, 255]),
        _ => ([0x97, 0xa2, 0xb6, 255], [0x5d, 0x6a, 0x80, 255]),
    };
    let [x, y, w, _] = rect;
    // The design system's tile: a two-stop gradient of the colour pair with a top gloss.
    out.styled(UiShape {
        rect,
        fill: a,
        fill_end: Some(b),
        highlight: [255, 255, 255, 64],
        radii: [7.0; 4],
        shadows: [
            UiShadow {
                color: [0, 0, 0, 38],
                offset: [0.0, 1.0],
                blur: 1.0,
                spread: 0.0,
            },
            UiShadow::default(),
        ],
        ..UiShape::default()
    });
    let ink = [255, 255, 255, 255];
    let u = w / 24.0;
    // Straight bars snap to whole device pixels so none is split across a pixel row.
    let bar = |out: &mut Out, bx: f32, by: f32, bw: f32, bh: f32| {
        out.styled(UiShape {
            rect: [x + bx * u, y + by * u, bw * u, bh * u],
            fill: ink,
            radii: [bh * u * 0.5; 4],
            snap: true,
            ..UiShape::default()
        });
    };
    match id {
        "general" => {
            for (i, knob) in [14.0, 8.0, 15.0].into_iter().enumerate() {
                bar(out, 5.0, 6.0 + i as f32 * 5.0, 14.0, 1.6);
                out.shape(
                    [
                        x + (knob - 1.5) * u,
                        y + (5.2 + i as f32 * 5.0) * u,
                        3.4 * u,
                        3.4 * u,
                    ],
                    ink,
                    [0; 4],
                    1.7 * u,
                    0.0,
                );
            }
        }
        "interface" => {
            out.shape(
                [x + 5.0 * u, y + 6.0 * u, 14.0 * u, 12.0 * u],
                [0; 4],
                ink,
                2.5 * u,
                0.0,
            );
            bar(out, 9.0, 7.0, 1.6, 10.0);
        }
        "themes" => {
            out.shape(
                [x + 5.0 * u, y + 7.0 * u, 9.0 * u, 9.0 * u],
                ink,
                [0; 4],
                4.5 * u,
                0.0,
            );
            out.shape(
                [x + 10.0 * u, y + 8.0 * u, 9.0 * u, 9.0 * u],
                [0; 4],
                ink,
                4.5 * u,
                0.0,
            );
        }
        "terminal" => {
            out.text_aligned(rect, ">_", ink, 11.0 * u, true, 1);
        }
        "workspaces" => {
            for (gx, gy) in [(5.0, 5.0), (13.0, 5.0), (5.0, 13.0), (13.0, 13.0)] {
                out.shape(
                    [x + gx * u, y + gy * u, 6.0 * u, 6.0 * u],
                    ink,
                    [0; 4],
                    1.8 * u,
                    0.0,
                );
            }
        }
        "shortcuts" => {
            out.shape(
                [x + 4.0 * u, y + 6.0 * u, 16.0 * u, 12.0 * u],
                [0; 4],
                ink,
                3.0 * u,
                0.0,
            );
            bar(out, 8.0, 14.0, 8.0, 1.6);
            out.shape(
                [x + 8.0 * u, y + 9.0 * u, 2.0 * u, 2.0 * u],
                ink,
                [0; 4],
                u,
                0.0,
            );
            out.shape(
                [x + 12.0 * u, y + 9.0 * u, 2.0 * u, 2.0 * u],
                ink,
                [0; 4],
                u,
                0.0,
            );
        }
        "agents" => {
            out.shape(
                [x + 7.0 * u, y + 7.0 * u, 10.0 * u, 10.0 * u],
                [0; 4],
                ink,
                5.0 * u,
                0.0,
            );
            out.shape(
                [x + 10.5 * u, y + 10.5 * u, 3.0 * u, 3.0 * u],
                ink,
                [0; 4],
                1.5 * u,
                0.0,
            );
            out.shape(
                [x + 16.0 * u, y + 4.0 * u, 3.5 * u, 3.5 * u],
                ink,
                [0; 4],
                1.8 * u,
                0.0,
            );
        }
        "notifications" => {
            out.shape(
                [x + 7.0 * u, y + 5.0 * u, 10.0 * u, 11.0 * u],
                ink,
                [0; 4],
                5.0 * u,
                0.0,
            );
            bar(out, 5.5, 14.0, 13.0, 2.4);
            out.shape(
                [x + 10.5 * u, y + 17.0 * u, 3.0 * u, 2.4 * u],
                ink,
                [0; 4],
                1.2 * u,
                0.0,
            );
        }
        "privacy" => {
            out.shape(
                [x + 6.0 * u, y + 10.0 * u, 12.0 * u, 9.0 * u],
                ink,
                [0; 4],
                2.5 * u,
                0.0,
            );
            out.shape(
                [x + 8.5 * u, y + 4.5 * u, 7.0 * u, 9.0 * u],
                [0; 4],
                ink,
                3.5 * u,
                0.0,
            );
        }
        _ => {
            bar(out, 5.0, 6.0, 14.0, 2.0);
            bar(out, 5.0, 11.0, 9.0, 2.0);
            bar(out, 5.0, 16.0, 12.0, 2.0);
        }
    }
}

/// The picture on a tile of a choice: a palette, a sidebar depth, a header, a corner.
pub(super) fn draw_option_preview(out: &mut Out, key: &str, value: &Value, tile: UiRect) {
    let c = out.c;
    let [x, y, w, h] = tile;
    let name = value.as_str().unwrap_or("");
    if let Some([canvas, sidebar, surface, text, accent]) = palette_sample(name) {
        out.shape(tile, canvas, mix(canvas, text, 0.18), 14.0, 0.0);
        out.shape(
            [x + 1.0, y + 1.0, 30.0, h - 2.0],
            sidebar,
            [0; 4],
            13.0,
            0.0,
        );
        for i in 0..3 {
            let a = if i == 0 { 0.55 } else { 0.22 };
            out.shape(
                [x + 8.0, y + 12.0 + i as f32 * 11.0, 16.0, 5.0],
                mix(sidebar, text, a),
                [0; 4],
                2.5,
                0.0,
            );
        }
        out.shape(
            [x + 38.0, y + 10.0, w - 48.0, h - 20.0],
            surface,
            mix(surface, text, 0.12),
            6.0,
            0.0,
        );
        out.shape([x + 44.0, y + 17.0, 30.0, 4.0], accent, [0; 4], 2.0, 0.0);
        out.shape(
            [x + 44.0, y + 26.0, w - 60.0, 3.0],
            mix(surface, text, 0.35),
            [0; 4],
            1.5,
            0.0,
        );
        out.shape(
            [x + 44.0, y + 33.0, w - 70.0, 3.0],
            mix(surface, text, 0.2),
            [0; 4],
            1.5,
            0.0,
        );
        return;
    }
    out.shape(
        tile,
        mix(c.surface, c.text, 0.06),
        mix(c.surface, c.text, 0.14),
        14.0,
        0.0,
    );
    let ink = mix(c.surface, c.text, 0.45);
    let soft = mix(c.surface, c.text, 0.22);
    match key {
        "ui.sidebar_mode" => {
            out.shape([x + 8.0, y + 8.0, 34.0, h - 16.0], soft, [0; 4], 6.0, 0.0);
            let depth = match name {
                "workspaces" => 1,
                "tabs" => 2,
                _ => 3,
            };
            for i in 0..depth {
                let indent = i as f32 * 4.0;
                out.shape(
                    [
                        x + 12.0 + indent,
                        y + 14.0 + i as f32 * 12.0,
                        26.0 - indent,
                        5.0,
                    ],
                    ink,
                    [0; 4],
                    2.5,
                    0.0,
                );
            }
            out.shape(
                [x + 48.0, y + 8.0, w - 56.0, h - 16.0],
                c.surface,
                soft,
                6.0,
                0.0,
            );
        }
        "ui.pane_header" => {
            let lines = match name {
                "minimal" => 1,
                "compact" => 2,
                _ => 3,
            };
            out.shape(
                [x + 8.0, y + 8.0, w - 16.0, 16.0 + lines as f32 * 9.0],
                soft,
                [0; 4],
                6.0,
                0.0,
            );
            for i in 0..lines {
                out.shape(
                    [
                        x + 14.0,
                        y + 14.0 + i as f32 * 9.0,
                        40.0 - i as f32 * 8.0,
                        4.0,
                    ],
                    ink,
                    [0; 4],
                    2.0,
                    0.0,
                );
            }
            out.shape(
                [
                    x + 8.0,
                    y + 36.0 + lines as f32 * 9.0,
                    w - 16.0,
                    h - 44.0 - lines as f32 * 9.0,
                ],
                c.surface,
                soft,
                5.0,
                0.0,
            );
        }
        "notify.position" => {
            out.shape(
                [x + 8.0, y + 8.0, w - 16.0, h - 16.0],
                c.surface,
                soft,
                6.0,
                0.0,
            );
            let right = name.ends_with("right");
            let bottom = name.starts_with("bottom");
            let t = [
                if right { x + w - 46.0 } else { x + 14.0 },
                if bottom { y + h - 28.0 } else { y + 14.0 },
                32.0,
                14.0,
            ];
            out.shape(t, c.accent, [0; 4], 4.0, 0.0);
        }
        _ => {}
    }
}

/// Widest a tooltip grows before its text wraps.
const TOOLTIP_MAX: f32 = 360.0;

/// `x` moved so a box `w` wide stays 8 pt inside `panel`; pinned to the left margin when the panel
/// is narrower than the box (a plain clamp would panic there).
#[allow(clippy::manual_clamp)] // clamp panics when the panel is narrower than the box
fn inside(x: f32, panel: UiRect, w: f32) -> f32 {
    let lo = panel[0] + 8.0;
    x.min(panel[0] + panel[2] - w - 8.0).max(lo)
}

/// A short tooltip beside `rect`, kept inside `panel`.
pub(super) fn tooltip(out: &mut Out, rect: UiRect, text: &str, panel: UiRect) {
    let c = out.c;
    // Wrapped to fit the panel, so a long description never makes the box wider than the room.
    let room = (panel[2] - 16.0).clamp(40.0, TOOLTIP_MAX);
    let lines: Vec<String> = text
        .lines()
        .flat_map(|l| wrap(l, 12.0, room - 20.0, 12))
        .collect();
    let w = (lines.iter().map(|l| tw(l, 12.0)).fold(0.0, f32::max) + 20.0).min(room);
    let h = lines.len() as f32 * 17.0 + 14.0;
    let x = inside(rect[0] + rect[2] - w, panel, w);
    let y = (rect[1] + rect[3] + 6.0).min(panel[1] + panel[3] - h - 8.0);
    out.shape([x, y, w, h], c.text, [0; 4], 9.0, 10.0);
    for (i, l) in lines.iter().enumerate() {
        out.text(
            [x + 10.0, y + 7.0 + i as f32 * 17.0, w - 20.0, 17.0],
            l,
            c.surface,
            12.0,
            false,
        );
    }
}

fn num(sheet: &SettingsSheet, key: &str, fallback: f32) -> f32 {
    sheet
        .model
        .get(key)
        .and_then(|s| s.value.as_f64())
        .map_or(fallback, |v| v as f32)
}

fn text_of<'a>(sheet: &'a SettingsSheet, key: &str) -> &'a str {
    sheet
        .model
        .get(key)
        .and_then(|s| s.value.as_str())
        .unwrap_or("")
}

fn flag(sheet: &SettingsSheet, key: &str) -> bool {
    sheet.model.get(key).is_some_and(|s| s.is_on())
}

/// The window in miniature: sidebar, panes and a header, from the current interface settings.
/// It sits under the page title so every change shows without scrolling.
pub(super) fn draw_interface_preview(out: &mut Out, sheet: &SettingsSheet, rect: UiRect) {
    let c = out.c;
    out.shape(rect, c.surface, [0; 4], 16.0, 8.0);
    out.text(
        [rect[0] + 16.0, rect[1] + 8.0, 200.0, 18.0],
        "Live preview",
        c.muted,
        10.5,
        true,
    );
    let area = [
        rect[0] + 12.0,
        rect[1] + 28.0,
        rect[2] - 24.0,
        rect[3] - 40.0,
    ];
    let inset = (num(sheet, "ui.window_inset", 5.0) * 0.8).min(10.0);
    let win = [area[0], area[1], area[2], area[3]];
    out.shape(win, c.canvas, mix(c.canvas, c.text, 0.1), 10.0, 0.0);
    // Sidebar: width and depth follow the settings.
    let sidebar = text_of(sheet, "ui.sidebar");
    let width_cells = num(sheet, "ui.sidebar_width", 32.0);
    let sb_w = match sidebar {
        "hidden" => 0.0,
        "collapsed" => 22.0,
        _ => (width_cells * 1.7).clamp(30.0, 110.0),
    };
    let pad = num(sheet, "ui.sidebar_padding", 7.0) * 0.6;
    let spacing = (num(sheet, "ui.sidebar_spacing", 7.0) * 0.5).max(1.0);
    if sb_w > 0.0 {
        out.shape(
            [win[0] + 1.0, win[1] + 1.0, sb_w, win[3] - 2.0],
            c.sidebar,
            [0; 4],
            9.0,
            0.0,
        );
        let rows = match text_of(sheet, "ui.sidebar_mode") {
            "workspaces" => 3,
            "tabs" => 5,
            _ => 7,
        };
        let mut y = win[1] + 8.0;
        for i in 0..rows {
            if y + 6.0 > win[1] + win[3] - 6.0 {
                break;
            }
            let indent = if i % 3 == 0 { 0.0 } else { 6.0 };
            out.shape(
                [
                    win[0] + 4.0 + pad + indent,
                    y,
                    (sb_w - 8.0 - 2.0 * pad - indent).max(6.0),
                    5.0,
                ],
                mix(c.sidebar, c.text, if i == 0 { 0.5 } else { 0.22 }),
                [0; 4],
                2.5,
                0.0,
            );
            y += 5.0 + spacing;
        }
    }
    // Two panes with the chosen radius, gap, padding and border.
    let radius = num(sheet, "ui.pane_radius", 0.0) * 0.8;
    let gap = (num(sheet, "ui.pane_gap", 2.0) * 0.8).max(1.0);
    let border = num(sheet, "ui.border_width", 1.0).clamp(0.0, 4.0);
    let px = win[0] + sb_w + 6.0 + inset;
    let py = win[1] + 6.0 + inset;
    let pw = win[2] - sb_w - 12.0 - 2.0 * inset;
    let ph = win[3] - 12.0 - 2.0 * inset;
    let each = (pw - gap) * 0.5;
    let header = flag(sheet, "ui.show_pane_header");
    let detail = text_of(sheet, "ui.pane_header");
    let lines = match detail {
        "minimal" => 1.0,
        "compact" => 2.0,
        _ => 3.0,
    };
    let inner_pad = num(sheet, "ui.pane_padding", 10.0) * 0.45;
    for k in 0..2 {
        let r = [px + k as f32 * (each + gap), py, each, ph];
        let edge = if k == 0 {
            c.text
        } else {
            mix(c.surface, c.text, 0.2)
        };
        out.shape(
            r,
            c.surface,
            if border > 0.0 { edge } else { [0; 4] },
            radius,
            0.0,
        );
        let mut y = r[1] + 4.0;
        if header {
            let hh = 6.0 + lines * 6.5;
            out.shape(
                [r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, hh],
                c.pane_header,
                [0; 4],
                radius.min(6.0),
                0.0,
            );
            for i in 0..(lines as usize) {
                out.shape(
                    [
                        r[0] + 6.0,
                        r[1] + 5.0 + i as f32 * 6.5,
                        26.0 - i as f32 * 5.0,
                        3.0,
                    ],
                    mix(c.pane_header, c.text, 0.45),
                    [0; 4],
                    1.5,
                    0.0,
                );
            }
            y = r[1] + hh + 4.0;
        }
        for i in 0..4 {
            let cw = (r[2] - 2.0 * (4.0 + inner_pad) - i as f32 * 9.0).max(8.0);
            if y + 3.0 > r[1] + r[3] - 3.0 {
                break;
            }
            out.shape(
                [r[0] + 4.0 + inner_pad, y, cw, 3.0],
                mix(c.surface, c.text, 0.3),
                [0; 4],
                1.5,
                0.0,
            );
            y += 8.0;
        }
    }
}

/// Live previews inside a page (terminal font, cursor, pane signals).
pub(super) fn draw_preview(out: &mut Out, sheet: &SettingsSheet, p: Preview, rect: UiRect) {
    let c = out.c;
    match p {
        Preview::Signals => {
            let value = sheet
                .model
                .get("ui.pane_signals")
                .map_or(Value::Null, |s| s.value.clone());
            draw_signal_preview(out, [rect[0], rect[1] - 10.0, rect[2], 150.0], &value);
        }
        Preview::Font => {
            let family = sheet.font_label();
            let size = num(sheet, "term.font_size", 14.0);
            let line = num(sheet, "term.line_height", 100.0) / 100.0;
            let italic = text_of(sheet, "term.font_style") == "italic";
            out.shape(rect, mix(c.surface, c.text, 0.9 * 0.08), [0; 4], 10.0, 0.0);
            let shown = size.clamp(9.0, 28.0);
            let sample = [
                "$ cargo test --workspace",
                "fn main() { println!(\"ok -> done\"); }",
            ];
            for (i, l) in sample.iter().enumerate() {
                out.text(
                    [
                        rect[0] + 14.0,
                        rect[1] + 12.0 + i as f32 * shown * 1.25 * line.max(0.8),
                        rect[2] - 28.0,
                        shown * 1.3,
                    ],
                    l,
                    c.text,
                    shown,
                    false,
                );
            }
            let note = format!(
                "{family} · {size:.0} pt · line height {:.0}%{}. The pane draws this text in that font; here it is shown in the window font.",
                line * 100.0,
                if italic { " · italic" } else { "" }
            );
            for (i, l) in wrap(&note, 11.5, rect[2] - 28.0, 3).iter().enumerate() {
                out.text(
                    [
                        rect[0] + 14.0,
                        rect[1] + rect[3] - 52.0 + i as f32 * 15.0,
                        rect[2] - 28.0,
                        15.0,
                    ],
                    l,
                    readable(c.muted, c.surface, c.text),
                    11.5,
                    false,
                );
            }
        }
        Preview::Cursor => {
            let style = text_of(sheet, "term.cursor_style");
            let blink = flag(sheet, "term.cursor_blink");
            out.shape(rect, mix(c.surface, c.text, 0.07), [0; 4], 10.0, 0.0);
            out.text(
                [rect[0] + 14.0, rect[1] + 8.0, 120.0, 22.0],
                "$ ls",
                c.text,
                14.0,
                false,
            );
            let cx = rect[0] + 14.0 + tw("$ ls ", 14.0);
            let cur = match style {
                "bar" => [cx, rect[1] + 9.0, 2.0, 20.0],
                "underline" => [cx, rect[1] + 27.0, 10.0, 2.5],
                _ => [cx, rect[1] + 9.0, 10.0, 20.0],
            };
            out.shape(cur, c.text, [0; 4], 1.0, 0.0);
            let word = format!(
                "{} cursor, {}",
                match style {
                    "bar" => "Bar",
                    "underline" => "Underline",
                    _ => "Block",
                },
                if blink { "blinking" } else { "steady" }
            );
            out.text(
                [
                    rect[0] + 14.0,
                    rect[1] + rect[3] - 26.0,
                    rect[2] - 28.0,
                    18.0,
                ],
                &word,
                readable(c.muted, c.surface, c.text),
                12.0,
                false,
            );
        }
    }
}

/// Colours offered by the picker, besides the setting's own default.
pub(super) const PRESETS: [&str; 12] = [
    "#3662e3", "#439288", "#ca3a31", "#883ae1", "#cc7c2e", "#4ca154", "#d6479a", "#2b8cc4",
    "#7a8b99", "#8a6d3b", "#1d1d1f", "#f4f4f4",
];

pub(super) fn draw_popup(out: &mut Out, sheet: &SettingsSheet, popup: &Popup, panel: UiRect) {
    let c = out.c;
    match popup {
        Popup::Select {
            key,
            highlight,
            filter,
        } => {
            let Some(s) = sheet.model.get(key) else {
                return;
            };
            let anchor = out.anchor(key).unwrap_or([
                panel[0] + panel[2] - 340.0,
                panel[1] + 140.0,
                220.0,
                CTL_H,
            ]);
            let all = sheet.select_options(s);
            let list = super::filtered_options(sheet, s, filter);
            // A long list gets a search field: typing narrows it.
            let searchable = all.len() > 8 || matches!(s.ctl, Ctl::Font | Ctl::Chips);
            let shown = list.len().clamp(1, 8);
            let first = highlight
                .saturating_sub(shown.saturating_sub(1))
                .min(list.len().saturating_sub(shown));
            let width = list
                .iter()
                .map(|(_, l)| tw(l, 13.0))
                .fold(anchor[2], f32::max)
                .min(360.0)
                + 24.0;
            let head = if searchable { 44.0 } else { 0.0 };
            let height = shown as f32 * 30.0 + 8.0 + head;
            let below = anchor[1] + anchor[3] + 4.0;
            let top = if below + height > panel[1] + panel[3] - 8.0 {
                (anchor[1] - height - 4.0).max(panel[1] + 8.0)
            } else {
                below
            };
            let left = inside(anchor[0] + anchor[2] - width, panel, width);
            let box_ = [left, top, width, height];
            out.shape(box_, c.surface, c.border, 14.0, 22.0);
            if searchable {
                let field = [box_[0] + 8.0, box_[1] + 8.0, width - 16.0, 30.0];
                out.shape(field, mix(c.surface, c.text, 0.07), c.accent, 8.0, 0.0);
                out.text(
                    [field[0] + 10.0, field[1], field[2] - 20.0, field[3]],
                    if filter.is_empty() {
                        if sheet.fonts_loading() {
                            "Loading fonts\u{2026}"
                        } else {
                            "Search"
                        }
                    } else {
                        filter.as_str()
                    },
                    if filter.is_empty() { c.muted } else { c.text },
                    13.0,
                    false,
                );
            }
            if list.is_empty() {
                out.text(
                    [box_[0] + 14.0, box_[1] + head + 4.0, width - 28.0, 30.0],
                    if sheet.fonts_loading() {
                        "Loading fonts\u{2026}"
                    } else {
                        "Nothing matches"
                    },
                    c.muted,
                    13.0,
                    false,
                );
            }
            for (n, (_, label)) in list.iter().enumerate().skip(first).take(shown) {
                let r = [
                    box_[0] + 4.0,
                    box_[1] + head + 4.0 + (n - first) as f32 * 30.0,
                    width - 8.0,
                    30.0,
                ];
                let on = n == *highlight;
                if on {
                    out.styled(tokens::menu_lens_shape(r, 9.0, c.accent));
                }
                out.text(
                    [r[0] + 10.0, r[1], r[2] - 16.0, r[3]],
                    label,
                    if on { tokens::ON_LENS } else { c.text },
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
        Popup::Files {
            dir,
            entries,
            highlight,
            ..
        } => {
            let card = centered(panel, 460.0, 380.0);
            out.shape(
                panel,
                if c.dark {
                    [7, 10, 16, 120]
                } else {
                    [20, 30, 48, 70]
                },
                [0; 4],
                0.0,
                0.0,
            );
            out.shape(card, c.surface, mix(c.surface, c.text, 0.12), 14.0, 30.0);
            out.text(
                [card[0] + 20.0, card[1] + 14.0, card[2] - 40.0, 24.0],
                "Choose a file",
                c.text,
                16.0,
                true,
            );
            out.text(
                [card[0] + 20.0, card[1] + 40.0, card[2] - 40.0, 20.0],
                dir,
                c.muted,
                12.0,
                false,
            );
            let shown = 9usize;
            let first = highlight
                .saturating_sub(shown - 1)
                .min(entries.len().saturating_sub(shown));
            for (n, (name, is_dir)) in entries.iter().enumerate().skip(first).take(shown) {
                let r = [
                    card[0] + 12.0,
                    card[1] + 68.0 + (n - first) as f32 * 30.0,
                    card[2] - 24.0,
                    30.0,
                ];
                let on = n == *highlight;
                if on {
                    out.styled(tokens::menu_lens_shape(r, 9.0, c.accent));
                }
                let label = if *is_dir {
                    format!("{name}/")
                } else {
                    name.clone()
                };
                out.text(
                    [r[0] + 10.0, r[1], r[2] - 16.0, r[3]],
                    &label,
                    if on { tokens::ON_LENS } else { c.text },
                    13.0,
                    *is_dir,
                );
                out.hit(
                    r,
                    Target::Pick(n),
                    &label,
                    HitKind::Option,
                    "",
                    Some(on),
                    true,
                );
            }
            if entries.is_empty() {
                out.text(
                    [card[0] + 20.0, card[1] + 70.0, card[2] - 40.0, 22.0],
                    "This folder is empty.",
                    c.muted,
                    13.0,
                    false,
                );
            }
            out.text(
                [
                    card[0] + 20.0,
                    card[1] + card[3] - 30.0,
                    card[2] - 40.0,
                    20.0,
                ],
                "Arrow keys and Enter choose. Escape closes.",
                c.muted,
                12.0,
                false,
            );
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
            let on = *value == true || *value == "on";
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

#[cfg(test)]
mod tooltip_tests {
    use super::inside;

    #[test]
    fn a_box_wider_than_the_panel_is_pinned_left_instead_of_panicking() {
        // A long description shown in a narrow window: the box is wider than the panel.
        assert_eq!(inside(300.0, [0.0, 0.0, 200.0, 400.0], 312.0), 8.0);
        assert_eq!(inside(50.0, [100.0, 0.0, 600.0, 400.0], 200.0), 108.0);
        assert_eq!(inside(650.0, [100.0, 0.0, 600.0, 400.0], 200.0), 492.0);
        assert_eq!(inside(300.0, [100.0, 0.0, 600.0, 400.0], 200.0), 300.0);
    }
}
