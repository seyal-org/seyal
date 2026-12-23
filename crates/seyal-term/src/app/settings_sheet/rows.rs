//! Rows of the settings cards: how tall each is, where its pieces sit, and how each kind of
//! control draws. One computation drives both the height a row takes and where it draws, so the
//! two cannot disagree.

use serde_json::json;

use super::draw::{HitKind, Out, mix, parse_hex, readable, status_shape};
use super::measure::{tw, wrap};
use super::model::{Ctl, Row, Setting};
use super::{SettingsSheet, Target};
use crate::app::gpu::{UiRect, UiShape};
use crate::app::tokens;

pub(super) const CTL_H: f32 = 26.0;
pub(super) const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 11.0;
pub(super) const MIN_ROW: f32 = 44.0;
/// Room beside a row's control for its copy button, and (once changed) its reset button. Both
/// show only while the row is hovered or one of them has focus.
pub(super) const COPY_W: f32 = 24.0;
pub(super) const RESET_W: f32 = 44.0;
pub(super) const TITLE_PT: f32 = 13.0;
pub(super) const HELP_PT: f32 = 11.0;
const TITLE_LINE: f32 = 17.0;
const HELP_LINE: f32 = 14.0;
const CAPTION_LINE: f32 = 13.0;
const SEGMENT_PAD: f32 = 16.0;
const TILE_W: f32 = 118.0;
const TILE_GAP: f32 = 16.0;
const TILE_H: f32 = 84.0;
const CHIP_H: f32 = 26.0;
const SLIDER_W: f32 = 96.0;
const VALUE_W: f32 = 80.0;
/// The one control column of a row: the controls beside a row's text are right-aligned in it, so
/// every such row has the same text column (the card width less this column and the gap).
pub(super) const CTL_COL: f32 = 176.0;
/// The narrowest a row's text column may get before its control moves under the text.
const MIN_TEXT_W: f32 = 140.0;
/// Gap between a row's text column and its control.
const TEXT_GAP: f32 = 12.0;
/// The width of a config-file-only row's copy button.
const COPY_TOML_W: f32 = 92.0;
/// A description beside its control wraps to this many lines; stacked full width, to two.
const HELP_LINES_BESIDE: usize = 4;
const HELP_LINES_STACKED: usize = 2;
/// Lines of a switch's status note; a held change names its request, so it is not cut short.
const STATUS_LINES: usize = 4;

/// The window themes: a tile of each is marked while its appearance is the one in force.
pub(super) fn is_theme_key(key: &str) -> bool {
    matches!(key, "ui.light_palette" | "ui.dark_palette")
}

/// Height of a line of tiles with their labels; a theme tile has a second caption line.
fn tile_pitch(key: &str) -> f32 {
    TILE_H + if is_theme_key(key) { 50.0 } else { 34.0 }
}

/// Where one row puts its pieces, relative to the row's top left corner.
pub(super) struct RowLayout {
    pub text_w: f32,
    pub title: Vec<String>,
    pub help_y: f32,
    pub help: Vec<String>,
    /// What Core says about the switch (held for approval, running work), under the help.
    pub status: Vec<String>,
    pub status_y: f32,
    pub caption: Vec<String>,
    pub caption_y: f32,
    /// Control rectangles, one per member.
    pub controls: Vec<UiRect>,
    /// Where the reset and copy buttons sit (left edge of the reset button, top of both).
    pub slots_x: f32,
    pub slots_y: f32,
    /// The help had to be cut to one line.
    pub help_cut: bool,
    /// The control sits beside the text (else under it).
    #[cfg_attr(not(test), allow(dead_code, reason = "the layout tests read it"))]
    pub inline: bool,
    pub height: f32,
}

fn members<'a>(sheet: &'a SettingsSheet, row: &Row) -> Vec<&'a Setting> {
    row.members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect()
}

/// The line under a row's text: the config file name, shown only when names are turned on.
fn row_caption(sheet: &SettingsSheet, row: &Row) -> String {
    if !sheet.show_names {
        return String::new();
    }
    members(sheet, row)
        .iter()
        .map(|s| s.file_name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The width and height a control takes, and whether it goes under the text (a wide control).
fn control_size(
    sheet: &SettingsSheet,
    s: &Setting,
    in_group: bool,
    width: f32,
) -> (f32, f32, bool) {
    if s.file_only {
        return (CTL_COL, CTL_H, false);
    }
    match s.ctl {
        Ctl::Toggle => (38.0, 22.0, false),
        Ctl::Segmented => {
            let w = s
                .options
                .iter()
                .map(|(_, l)| tw(l, 12.0) + SEGMENT_PAD)
                .sum::<f32>()
                + 4.0;
            (w, CTL_H, w > CTL_COL)
        }
        Ctl::Tiles => {
            let per = (((width + TILE_GAP) / (TILE_W + TILE_GAP)) as usize).max(1);
            let lines = s.options.len().div_ceil(per).max(1);
            (width, lines as f32 * tile_pitch(&s.key) - 8.0, true)
        }
        Ctl::Select => (
            (s.options
                .iter()
                .map(|(_, l)| tw(l, 12.0))
                .fold(tw(&s.display_value(), 12.0), f32::max)
                + 44.0)
                .clamp(120.0, CTL_COL),
            CTL_H,
            false,
        ),
        Ctl::Font => (
            (tw(&sheet.font_label_for(&s.key), 12.0) + 48.0).clamp(140.0, CTL_COL),
            CTL_H,
            false,
        ),
        Ctl::Slider => (SLIDER_W + VALUE_W, CTL_H, false),
        Ctl::Swatch if s.key == "ui.workspace_colors" => (4.0 * 36.0, 32.0, false),
        Ctl::Swatch if in_group => (28.0 + 8.0 + tw(&s.label, 13.0) + 14.0, 32.0, false),
        Ctl::Swatch | Ctl::ColorWell => (CTL_COL, CTL_H, false),
        Ctl::Chips => {
            let lines = chip_lines(&s.list(), width).len().max(1);
            (width, lines as f32 * (CHIP_H + 8.0), true)
        }
        Ctl::Record => (150.0, CTL_H, false),
        // A file picker needs a name and a button side by side: wider than the column, so under the text.
        Ctl::File => (250.0, CTL_H, false),
        Ctl::Text | Ctl::ReadOnly => (CTL_COL, CTL_H, false),
    }
}

/// Chips (plus the Add chip) wrapped into lines of at most `width`.
pub(super) fn chip_lines(items: &[String], width: f32) -> Vec<Vec<(usize, f32)>> {
    let mut lines: Vec<Vec<(usize, f32)>> = Vec::new();
    let mut x = 0.0;
    for i in 0..=items.len() {
        let w = if i < items.len() {
            tw(&items[i], 13.0) + 40.0
        } else {
            78.0
        };
        match lines.last_mut() {
            Some(line) if x == 0.0 || x + w <= width => line.push((i, w)),
            _ => {
                lines.push(vec![(i, w)]);
                x = 0.0;
            }
        }
        x += w + 8.0;
    }
    lines
}

pub(super) fn row_layout(
    sheet: &SettingsSheet,
    row: &Row,
    width: f32,
    _config_saves: bool,
) -> RowLayout {
    let ms = members(sheet, row);
    let inner = width - 2.0 * PAD_X;
    let sizes: Vec<(f32, f32, bool)> = ms
        .iter()
        .map(|s| control_size(sheet, s, ms.len() > 1, inner))
        .collect();
    let stacked = sizes.iter().any(|s| s.2) || ms.len() > 1 && sizes.len() > 3;
    let cw: f32 = sizes.iter().map(|s| s.0 + 10.0).sum();
    let has_copy = !ms[0].file_only;
    let changed = ms.iter().any(|s| s.changed && s.ctl != Ctl::ReadOnly);
    let slots = if has_copy { COPY_W } else { 0.0 } + if changed { RESET_W } else { 0.0 };
    // Beside the text, every row has the same text column: the card width less the control
    // column. Reset and copy show over its right end while the row is hovered.
    let beside_w = inner - CTL_COL - TEXT_GAP;
    // Beside the control only while the text keeps a readable column and its description fits
    // there; else the control goes under the text, where the description has the full width.
    let lay_text = |inline: bool| {
        let text_w = if inline { beside_w } else { inner - slots };
        let title = wrap(&row.title, TITLE_PT, text_w, 2);
        let lines = if inline {
            HELP_LINES_BESIDE
        } else {
            HELP_LINES_STACKED
        };
        let help = wrap(&row.help, HELP_PT, text_w, lines);
        (text_w, title, help)
    };
    let cut = |help: &[String]| help.last().is_some_and(|l| l.ends_with('…'));
    let mut inline = !stacked && beside_w >= MIN_TEXT_W && cw - 10.0 <= CTL_COL;
    let (mut text_w, mut title, mut help) = lay_text(inline);
    if inline && cut(&help) {
        inline = false;
        (text_w, title, help) = lay_text(false);
    }
    let help_cut = cut(&help);
    let caption = wrap(&row_caption(sheet, row), 10.5, text_w, 1)
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>();
    let help_y = PAD_Y + title.len() as f32 * TITLE_LINE;
    let status = ms
        .first()
        .and_then(|s| sheet.pack_note(&s.key))
        .map(|note| wrap(note, HELP_PT, text_w, STATUS_LINES))
        .unwrap_or_default();
    let status_y = help_y + help.len() as f32 * HELP_LINE + 1.0;
    let caption_y = status_y + status.len() as f32 * HELP_LINE;
    let text_h = caption_y + caption.len() as f32 * CAPTION_LINE + PAD_Y;
    let mut controls = Vec::new();
    let (height, slots_x, slots_y) = if inline {
        let first = width - PAD_X - cw + 10.0;
        let mut cx = first;
        let body = text_h.max(MIN_ROW);
        for (w, h, _) in &sizes {
            controls.push([cx, (body - h) * 0.5, *w, *h]);
            cx += w + 10.0;
        }
        (body, first - 6.0 - slots, (body - 22.0) * 0.5)
    } else {
        let (mut x, mut y) = (PAD_X, text_h);
        for (w, h, _) in &sizes {
            let w = w.min(inner);
            if x > PAD_X && x + w > PAD_X + inner {
                x = PAD_X;
                y += h + 8.0;
            }
            controls.push([x, y, w, *h]);
            x += w + 10.0;
        }
        (
            controls.iter().map(|c| c[1] + c[3]).fold(text_h, f32::max) + PAD_Y,
            width - PAD_X - slots,
            PAD_Y,
        )
    };
    let mut height = height;
    let s = ms[0];
    if !s.consequence.is_empty() && s.ctl == Ctl::Toggle && !s.is_on() {
        height += 14.0 + consequence_lines(&s.consequence, width).len() as f32 * 18.0 + 22.0;
    }
    RowLayout {
        text_w,
        title,
        help_y,
        help,
        status,
        status_y,
        caption,
        caption_y,
        controls,
        slots_x,
        slots_y,
        help_cut,
        inline,
        height,
    }
}

/// What turning a consent setting on means, as the lines of the box under its row.
pub(super) fn consequence_lines(consequence: &str, width: f32) -> Vec<String> {
    wrap(
        &format!("If you turn it on: {consequence}"),
        13.0,
        width - 2.0 * PAD_X - 28.0,
        // What a consent means is never cut short.
        usize::MAX,
    )
}

pub(super) fn draw_toggle(
    out: &mut Out,
    rect: UiRect,
    on: bool,
    key: &str,
    target: Target,
    label: &str,
    active: bool,
) {
    let c = out.c;
    // The thumb slides between its two places while the change is fresh.
    let at = match out.anim("toggle", key) {
        Some((from, t)) => from + ((if on { 1.0 } else { 0.0 }) - from) * t,
        None => {
            if on {
                1.0
            } else {
                0.0
            }
        }
    };
    // The kit's switch, the thumb at `at` of its travel.
    for shape in crate::app::kit::switch_shapes(rect, at, c) {
        out.styled(shape);
    }
    out.hit(rect, target, label, HitKind::Switch, "", Some(on), active);
}

pub(super) fn draw_control(
    out: &mut Out,
    sheet: &SettingsSheet,
    s: &Setting,
    r: UiRect,
    in_group: bool,
    active: bool,
) {
    let c = out.c;
    let pill = mix(c.surface, c.text, 0.07);
    if s.file_only {
        // A long value (a word list) shows its start, cut to the box with an ellipsis.
        let shown = s.display(&s.value);
        let room = r[2] - COPY_TOML_W - 10.0;
        let shown = wrap(&shown, 12.5, room, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text_aligned(
            [r[0], r[1], room, r[3]],
            &shown,
            readable(c.muted, c.surface, c.text),
            12.5,
            false,
            2,
        );
        grey_button(
            out,
            [r[0] + r[2] - COPY_TOML_W, r[1], COPY_TOML_W, r[3]],
            "Copy TOML",
            Target::CopyToml(s.key.clone()),
            &format!("Copy {} as a line for the config file", s.label),
            active,
        );
        return;
    }
    match s.ctl {
        Ctl::Toggle => {
            let on = s.is_on();
            draw_toggle(
                out,
                [r[0], r[1], 38.0, 22.0],
                on,
                &s.key,
                Target::Toggle(s.key.clone()),
                &s.label,
                active,
            );
        }
        Ctl::Segmented => {
            // The segmented tray: padding 2, radius 9, item radius 7.
            out.shape(r, tokens::tray(c.dark), [0; 4], 9.0, 0.0);
            let widths: Vec<f32> = s
                .options
                .iter()
                .map(|(_, l)| tw(l, 12.0) + SEGMENT_PAD)
                .collect();
            let start = |i: usize| r[0] + 2.0 + widths[..i].iter().sum::<f32>();
            let now = s.options.iter().position(|(v, _)| *v == s.value);
            if let Some(now) = now {
                // The pill slides from where it was.
                let at = match out.anim("segment", &s.key) {
                    Some((from, t)) => from + (now as f32 - from) * t,
                    None => now as f32,
                };
                let lo = at.floor() as usize;
                let frac = at - lo as f32;
                let x0 = start(lo.min(widths.len() - 1));
                let (x1, w1) = if lo + 1 < widths.len() {
                    (start(lo + 1), widths[lo + 1])
                } else {
                    (x0, widths[lo])
                };
                let x = x0 + (x1 - x0) * frac;
                let w = widths[lo] + (w1 - widths[lo]) * frac;
                out.raised([x, r[1] + 2.0, w, r[3] - 4.0], 7.0);
            }
            for (i, (v, label)) in s.options.iter().enumerate() {
                let seg = [start(i), r[1] + 2.0, widths[i], r[3] - 4.0];
                let on = *v == s.value;
                if !on && out.hovered(seg) && active {
                    out.shape(seg, tokens::hover(c.dark), [0; 4], 7.0, 0.0);
                }
                out.text_aligned(seg, label, if on { c.text } else { c.muted }, 12.0, on, 1);
                out.hit(
                    seg,
                    Target::Option(s.key.clone(), i),
                    label,
                    HitKind::Radio,
                    "",
                    Some(on),
                    active,
                );
            }
        }
        Ctl::Tiles => draw_tiles(out, s, r, active),
        Ctl::Select | Ctl::Font => {
            let value = if s.ctl == Ctl::Font {
                sheet.font_label_for(&s.key)
            } else {
                s.display_value()
            };
            let shown = wrap(&value, 12.0, r[2] - 34.0, 1)
                .into_iter()
                .next()
                .unwrap_or_default();
            out.shape(r, pill, [0; 4], 7.0, 0.0);
            out.text(
                [r[0] + 10.0, r[1], r[2] - 32.0, r[3]],
                &shown,
                c.text,
                12.0,
                false,
            );
            out.chevron(
                [r[0] + r[2] - 14.0, r[1] + r[3] * 0.5 + 1.5],
                -2,
                3.0,
                1.4,
                c.muted,
            );
            out.hit(
                r,
                Target::Select(s.key.clone()),
                &s.label,
                HitKind::Combo,
                &value,
                None,
                active,
            );
        }
        Ctl::Slider => draw_slider(out, sheet, s, r, active),
        Ctl::Swatch if s.key == "ui.workspace_colors" => {
            for (i, hex) in super::draw::colors_of(&s.value, 4).iter().enumerate() {
                let chip = [r[0] + i as f32 * 36.0 + 4.0, r[1] + 2.0, 28.0, 28.0];
                out.shape(
                    chip,
                    parse_hex(hex).unwrap_or(c.muted),
                    mix(c.surface, c.text, 0.15),
                    14.0,
                    0.0,
                );
                out.hit(
                    chip,
                    Target::Swatch(s.key.clone(), i),
                    &format!("Workspace colour {}, {hex}", i + 1),
                    HitKind::Button,
                    hex,
                    None,
                    active,
                );
            }
        }
        Ctl::Swatch if in_group => {
            let hex = s.value.as_str().unwrap_or("");
            let color = parse_hex(hex).unwrap_or(c.muted);
            let chip = [r[0], r[1] + 2.0, 28.0, 28.0];
            status_shape(out, chip, &s.key, color);
            out.text(
                [r[0] + 36.0, r[1], r[2] - 36.0, r[3]],
                &s.label,
                c.text,
                13.0,
                false,
            );
            out.hit(
                [r[0], r[1], r[2], r[3]],
                Target::Swatch(s.key.clone(), 0),
                &format!("{} colour, {hex}", s.label),
                HitKind::Button,
                hex,
                None,
                active,
            );
        }
        Ctl::Swatch | Ctl::ColorWell => {
            let hex = s.value.as_str().unwrap_or("");
            let word = if hex.is_empty() {
                "Palette default"
            } else {
                hex
            };
            let well = [r[0] + r[2] - 40.0, r[1] + 1.0, 40.0, 28.0];
            match parse_hex(hex) {
                Some(color) => out.shape(well, color, mix(c.surface, c.text, 0.2), 8.0, 0.0),
                None => {
                    out.shape(well, c.accent, mix(c.surface, c.text, 0.2), 8.0, 0.0);
                }
            }
            out.text_aligned(
                [r[0], r[1], r[2] - 50.0, r[3]],
                word,
                readable(c.muted, c.surface, c.text),
                12.5,
                false,
                2,
            );
            out.hit(
                r,
                Target::Swatch(s.key.clone(), 0),
                &format!("{}, {word}", s.label),
                HitKind::Button,
                hex,
                None,
                active,
            );
        }
        Ctl::Chips => draw_chips(out, s, r, active),
        Ctl::Record => {
            let recording = sheet.recording_key(&s.key);
            let chord = s.value.as_str().unwrap_or("");
            let label = if recording {
                "Press keys…".to_owned()
            } else if chord.is_empty() {
                "Record Shortcut".to_owned()
            } else {
                pretty_chord(chord)
            };
            record_button(
                out,
                r,
                &label,
                recording,
                Target::Record(s.key.clone()),
                &s.label,
                active,
            );
        }
        Ctl::File => {
            let path = s.value.as_str().unwrap_or("");
            let name = if path.is_empty() {
                "None chosen".to_owned()
            } else {
                path.rsplit('/').next().unwrap_or(path).to_owned()
            };
            out.text_aligned(
                [r[0], r[1], r[2] - 150.0, r[3]],
                &name,
                readable(c.muted, c.surface, c.text),
                12.5,
                false,
                2,
            );
            grey_button(
                out,
                [r[0] + r[2] - 140.0, r[1], 140.0, r[3]],
                "Choose file…",
                Target::ChooseFile(s.key.clone()),
                &format!("{}: choose a file", s.label),
                active,
            );
        }
        Ctl::ReadOnly => {
            let shown = match s.value.as_str() {
                Some("") | None => "Not recorded yet".to_owned(),
                Some(text) => text.to_owned(),
            };
            out.text_aligned(r, &shown, c.muted, 13.0, false, 2);
        }
        Ctl::Text => {
            let editing = sheet
                .editing
                .as_ref()
                .filter(|(k, _)| *k == s.key)
                .map(|(_, t)| t.as_str());
            out.shape(
                r,
                pill,
                if editing.is_some() { c.accent } else { [0; 4] },
                8.0,
                0.0,
            );
            let shown = editing.map_or_else(|| s.display(&s.value), str::to_owned);
            out.text(
                [r[0] + 12.0, r[1], r[2] - 24.0, r[3]],
                &shown,
                if editing.is_some() { c.text } else { c.muted },
                13.0,
                false,
            );
            out.hit(
                r,
                Target::Text(s.key.clone()),
                &s.label,
                HitKind::TextInput,
                &shown,
                None,
                active,
            );
        }
    }
}

/// `ctrl+shift+b` as a person writes it.
pub(super) fn pretty_chord(chord: &str) -> String {
    crate::app::kit::format_chord(chord, crate::app::kit::MAC)
}

pub(super) fn grey_button(
    out: &mut Out,
    rect: UiRect,
    label: &str,
    target: Target,
    name: &str,
    active: bool,
) {
    let c = out.c;
    out.raised(rect, rect[3] * 0.5);
    if out.hovered(rect) && active {
        out.shape(rect, tokens::hover(c.dark), [0; 4], rect[3] * 0.5, 0.0);
    }
    out.text_aligned(rect, label, c.text, 12.0, false, 1);
    out.hit(rect, target, name, HitKind::Button, "", None, active);
}

pub(super) fn record_button(
    out: &mut Out,
    rect: UiRect,
    label: &str,
    recording: bool,
    target: Target,
    name: &str,
    active: bool,
) {
    let c = out.c;
    if recording {
        out.shape(
            rect,
            mix(c.surface, c.accent, 0.16),
            c.accent,
            rect[3] * 0.5,
            0.0,
        );
    } else {
        out.raised(rect, rect[3] * 0.5);
        if out.hovered(rect) && active {
            out.shape(rect, tokens::hover(c.dark), [0; 4], rect[3] * 0.5, 0.0);
        }
    }
    out.text_aligned(rect, label, c.text, 12.0, recording, 1);
    out.hit(rect, target, name, HitKind::Button, label, None, active);
}

fn draw_slider(out: &mut Out, sheet: &SettingsSheet, s: &Setting, r: UiRect, active: bool) {
    let c = out.c;
    let (lo, hi) = s.range.unwrap_or((0, 100));
    let now = s.value.as_i64().unwrap_or(lo);
    let shown_value = match &sheet.drag {
        Some((k, v)) if *k == s.key => *v,
        _ => now,
    };
    let span = (hi - lo).max(1) as f32;
    let at = match out.anim("slider", &s.key) {
        Some((from, t)) if sheet.drag.is_none() => from + (shown_value as f32 - from) * t,
        _ => shown_value as f32,
    };
    let frac = ((at - lo as f32) / span).clamp(0.0, 1.0);
    let value_w = VALUE_W;
    let track = [r[0], r[1], r[2] - value_w, r[3]];
    let (x0, x1) = (track[0] + 8.0, track[0] + track[2] - 8.0);
    let y = track[1] + (track[3] - 4.0) * 0.5;
    out.shape(
        [x0, y, x1 - x0, 4.0],
        mix(c.surface, c.text, 0.14),
        [0; 4],
        2.0,
        0.0,
    );
    let tx = x0 + (x1 - x0) * frac;
    out.shape([x0, y, (tx - x0).max(0.0), 4.0], c.accent, [0; 4], 2.0, 0.0);
    out.styled(UiShape {
        rect: [tx - 8.0, y + 2.0 - 8.0, 16.0, 16.0],
        fill: [255, 255, 255, 255],
        border: mix(c.surface, c.text, 0.2),
        radii: [8.0; 4],
        shadows: tokens::elevation(tokens::Elevation::Raised, c.dark),
        ..UiShape::default()
    });
    out.text_aligned(
        [r[0] + r[2] - value_w, r[1], value_w, r[3]],
        &s.display(&json!(shown_value)),
        readable(c.muted, c.surface, c.text),
        12.0,
        false,
        2,
    );
    out.hit(
        track,
        Target::Slider(s.key.clone()),
        &s.label,
        HitKind::Slider,
        &s.display(&json!(shown_value)),
        None,
        active,
    );
}

fn draw_chips(out: &mut Out, s: &Setting, r: UiRect, active: bool) {
    let c = out.c;
    let items = s.list();
    for (li, line) in chip_lines(&items, r[2]).iter().enumerate() {
        let mut x = r[0];
        let y = r[1] + li as f32 * (CHIP_H + 8.0);
        for (i, w) in line {
            let chip = [x, y, *w, CHIP_H];
            if *i < items.len() {
                out.shape(chip, mix(c.surface, c.text, 0.08), [0; 4], 14.0, 0.0);
                out.text(
                    [chip[0] + 12.0, chip[1], chip[2] - 36.0, CHIP_H],
                    &items[*i],
                    c.text,
                    13.0,
                    false,
                );
                let x_button = [chip[0] + chip[2] - 26.0, chip[1] + 2.0, 24.0, 24.0];
                out.text_aligned(x_button, "×", c.muted, 15.0, false, 1);
                out.hit(
                    x_button,
                    Target::ChipRemove(s.key.clone(), *i),
                    &format!("Remove {}", items[*i]),
                    HitKind::Button,
                    "",
                    None,
                    active,
                );
            } else {
                out.shape(chip, [0; 4], mix(c.surface, c.text, 0.25), 14.0, 0.0);
                out.text_aligned(chip, "+ Add", c.text, 13.0, false, 1);
                out.hit(
                    chip,
                    Target::ChipAdd(s.key.clone()),
                    &format!("Add to {}", s.label),
                    HitKind::Button,
                    "",
                    None,
                    active,
                );
            }
            x += w + 8.0;
        }
    }
}

fn draw_tiles(out: &mut Out, s: &Setting, r: UiRect, active: bool) {
    let c = out.c;
    let per = (((r[2] + TILE_GAP) / (TILE_W + TILE_GAP)) as usize).max(1);
    for (i, (v, label)) in s.options.iter().enumerate() {
        let x = r[0] + (i % per) as f32 * (TILE_W + TILE_GAP);
        let y = r[1] + (i / per) as f32 * tile_pitch(&s.key);
        let tile = [x, y, TILE_W, TILE_H];
        let on = *v == s.value;
        // The ring grows in around the chosen tile while the change is fresh.
        let ring = match out.anim("tile", &format!("{}:{i}", s.key)) {
            Some((from, t)) => from + ((if on { 1.0 } else { 0.0 }) - from) * t,
            None => {
                if on {
                    1.0
                } else {
                    0.0
                }
            }
        };
        if ring > 0.0 {
            let grow = 3.0 + 2.0 * ring;
            out.shape(
                [x - grow, y - grow, TILE_W + 2.0 * grow, TILE_H + 2.0 * grow],
                [0; 4],
                fade(c.accent, ring),
                17.0,
                0.0,
            );
            out.shape(
                [x - 2.5, y - 2.5, TILE_W + 5.0, TILE_H + 5.0],
                [0; 4],
                c.surface,
                15.0,
                0.0,
            );
        }
        super::draw_extra::draw_option_preview(out, &s.key, v, tile);
        out.text_aligned(
            [x - 6.0, y + TILE_H + 6.0, TILE_W + 12.0, 20.0],
            label,
            if on { c.text } else { c.muted },
            12.5,
            on,
            1,
        );
        // The theme of the appearance in force says so: the window follows the system between
        // the light and the dark one.
        if on && is_theme_key(&s.key) && (s.key == "ui.dark_palette") == c.dark {
            out.text_aligned(
                [x - 6.0, y + TILE_H + 24.0, TILE_W + 12.0, 16.0],
                "In use now",
                c.accent,
                11.0,
                true,
                1,
            );
            out.notes.push(format!("{label} is the theme in use now"));
        }
        out.hit(
            [x, y, TILE_W, TILE_H + 28.0],
            Target::Option(s.key.clone(), i),
            label,
            HitKind::Radio,
            "",
            Some(on),
            active,
        );
    }
}

pub(super) fn fade(color: [u8; 4], a: f32) -> [u8; 4] {
    [
        color[0],
        color[1],
        color[2],
        (f32::from(color[3]) * a.clamp(0.0, 1.0)) as u8,
    ]
}

/// The box under a consent switch that says what turning it on means.
pub(super) fn consent_box(out: &mut Out, text: &str, rect: UiRect) {
    let c = out.c;
    let lines = consequence_lines(text, rect[2] + 2.0 * PAD_X);
    out.shape(
        rect,
        mix(c.surface, c.accent, 0.1),
        mix(c.surface, c.accent, 0.45),
        10.0,
        0.0,
    );
    for (i, line) in lines.iter().enumerate() {
        out.text(
            [
                rect[0] + 14.0,
                rect[1] + 11.0 + i as f32 * 18.0,
                rect[2] - 28.0,
                18.0,
            ],
            line,
            c.text,
            13.0,
            false,
        );
    }
}
