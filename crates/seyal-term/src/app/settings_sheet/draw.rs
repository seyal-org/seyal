//! Layout, drawing and hit targets of the settings sheet. One pass builds all three: drawing
//! writes into the scene when there is one, and every interactive control is recorded as a [`Hit`]
//! in tab order, so the pixels, the pointer, the keyboard and the accessibility tree agree.

use serde_json::Value;

use super::draw_extra::{draw_popup, draw_signal_preview};
use super::model::{Ctl, Item, Row, Setting};
use super::{SettingsSheet, Target};
use crate::app::appearance::ChromeColors;
use crate::app::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};

pub(super) const NAV_WIDTH: f32 = 230.0;
const FOOT: f32 = 52.0;
const PAD_X: f32 = 28.0;
const SEGMENT_PAD: f32 = 26.0;
pub(super) const CTL_H: f32 = 32.0;

/// What a screen reader is told a control is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum HitKind {
    Button,
    Switch,
    Radio,
    Tab,
    Combo,
    TextInput,
    Spin,
    /// An entry of an open list.
    Option,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct Hit {
    pub rect: UiRect,
    pub target: Target,
    pub label: String,
    pub kind: HitKind,
    pub value: String,
    pub checked: Option<bool>,
    /// Help, and what turning a consent switch on means, read after the name.
    pub description: String,
    /// Shown but not available; only the accessibility tree lists it.
    pub disabled: bool,
}

pub(super) struct Built {
    pub hits: Vec<Hit>,
    /// The controls a screen reader sees: `hits`, plus the focused control while a popup covers it.
    pub tree: Vec<Hit>,
    /// Notices and warnings drawn as plain text, for the accessibility tree.
    pub notes: Vec<String>,
    /// Where each row put its pieces: (row number, piece, rect).
    #[cfg(test)]
    pub parts: Vec<(usize, &'static str, UiRect)>,
    /// The rectangle of each drawn row.
    #[cfg(test)]
    pub row_rects: Vec<UiRect>,
    /// The area rows may use.
    #[cfg(test)]
    pub rows_area: UiRect,
    /// Height of every item (heading, row, binding, note) from the first, and of the area they
    /// scroll in, for scrolling by pixels.
    pub heights: Vec<f32>,
    pub rows_h: f32,
    /// Where the content is scrolled to, in points from its top (after clamping).
    pub offset: f32,
    /// Where the rows start on the sheet; a control's offset in the content is its top minus this.
    pub rows_top: f32,
    /// The last item the arrow keys may scroll to.
    pub last_item: usize,
    pub panel: UiRect,
    /// Rows drawn from the scroll position, and how many exist.
    #[cfg(test)]
    pub visible: usize,
    #[cfg(test)]
    pub total: usize,
}

fn contains(r: UiRect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// Width in points of one character: measured in the loaded face once the window has one,
/// otherwise a generous estimate (a little wider than most sans-serif faces).
fn char_width(c: char, size: f32) -> f32 {
    crate::app::approval::glyph_px(c, size).unwrap_or(size * ESTIMATE_EM)
}

const ESTIMATE_EM: f32 = 0.6;

pub(super) fn tw(s: &str, size: f32) -> f32 {
    s.chars().map(|c| char_width(c, size)).sum()
}

/// Words wrapped to `width` points, at most `max_lines` lines (the last ends in an ellipsis when
/// text was left out). A word wider than a line is split.
pub(super) fn wrap(text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let lines = wrap_greedy(text, size, width, max_lines);
    // A last line that is a lone word or two is an orphan: narrow the box, as far as keeps the
    // same number of lines, until the lines are more even.
    let short = |lines: &[String]| {
        lines.last().is_some_and(|l| {
            l.split_whitespace().count() < 3 && tw(l, size) < width * 0.3
                || tw(l, size) < width * 0.2
        })
    };
    if lines.len() < 2
        || lines.len() > max_lines
        || lines.last().is_some_and(|l| l.ends_with('…'))
        || !short(&lines)
    {
        return lines;
    }
    let (mut lo, mut hi) = (width * 0.55, width);
    let mut best = lines;
    for _ in 0..7 {
        let mid = (lo + hi) * 0.5;
        let narrower = wrap_greedy(text, size, mid, max_lines);
        if narrower.len() == best.len() && !narrower.last().is_some_and(|l| l.ends_with('…')) {
            hi = mid;
            best = narrower;
        } else {
            lo = mid;
        }
    }
    best
}

fn wrap_greedy(text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let width = width.max(size * 4.0);
    let space = char_width(' ', size);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut used = 0.0;
    for word in text.split_whitespace() {
        let mut word = word.to_owned();
        loop {
            let w = tw(&word, size);
            let gap = if line.is_empty() { 0.0 } else { space };
            if used + gap + w <= width {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&word);
                used += gap + w;
                break;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
                continue;
            }
            // Wider than a line by itself: take what fits.
            let mut take = String::new();
            let mut taken = 0.0;
            for c in word.chars() {
                let cw = char_width(c, size);
                if taken + cw > width && !take.is_empty() {
                    break;
                }
                take.push(c);
                taken += cw;
            }
            word = word[take.len()..].to_owned();
            lines.push(take);
            if word.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && tw(last, size) + char_width('…', size) > width {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}

pub(super) fn parse_hex(s: &str) -> Option<UiColor> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8, 255])
}

/// WCAG contrast ratio of two opaque colours.
pub(super) fn contrast(a: UiColor, b: UiColor) -> f32 {
    let lum = |c: UiColor| {
        let f = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fg` moved toward `toward` just far enough to read at 4.5:1 on `bg` (small text).
pub(super) fn readable(fg: UiColor, bg: UiColor, toward: UiColor) -> UiColor {
    (0..=20)
        .map(|i| mix(fg, toward, i as f32 / 20.0))
        .find(|c| contrast(*c, bg) >= 4.5)
        .unwrap_or(toward)
}

/// Small caption text (where a setting is saved, its file name) on the sheet.
pub(super) fn caption_color(c: &ChromeColors) -> UiColor {
    readable(c.muted, c.surface, c.text)
}

/// The "Changed" badge: its fill, and its text on that fill.
pub(super) fn badge_colors(c: &ChromeColors) -> (UiColor, UiColor) {
    let fill = mix(c.surface, c.accent, 0.14);
    (fill, readable(c.accent, fill, c.text))
}

pub(super) fn mix(a: UiColor, b: UiColor, t: f32) -> UiColor {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]), 255]
}

pub(super) struct Out<'a> {
    pub(super) scene: Option<&'a mut UiScene>,
    pub(super) hits: Vec<Hit>,
    pub(super) c: ChromeColors,
    pub(super) pointer: Option<[f32; 2]>,
    pub(super) focus: Target,
    /// Targets are accepted only while no popup is open, or from the popup itself.
    pub(super) modal: bool,
    /// Where each select or colour control is, for the popup that opens under it.
    pub(super) anchors: Vec<(String, UiRect)>,
    pub(super) covered: Vec<Hit>,
    pub(super) notes: Vec<String>,
    #[cfg(test)]
    pub(super) parts: Vec<(usize, &'static str, UiRect)>,
    pub(super) row_rects: Vec<UiRect>,
    /// Top and bottom of the area rows scroll in. Drawing is cut to it on the CPU: a glyph or
    /// shape that crosses an edge is drawn only inside it, and a control that is not wholly
    /// inside is not reachable.
    pub(super) clip: Option<[f32; 2]>,
}

impl Out<'_> {
    /// Not wholly inside the scroll area (so not reachable).
    fn clipped(&self, rect: UiRect) -> bool {
        self.clip
            .is_some_and(|[t, b]| rect[1] < t - 0.5 || rect[1] + rect[3] > b + 0.5)
    }

    /// Wholly outside the scroll area (so not drawn at all).
    fn outside(&self, rect: UiRect) -> bool {
        self.clip
            .is_some_and(|[t, b]| rect[1] + rect[3] <= t || rect[1] >= b)
    }

    pub(super) fn shape(
        &mut self,
        rect: UiRect,
        fill: UiColor,
        border: UiColor,
        radius: f32,
        shadow: f32,
    ) {
        if self.outside(rect) {
            return;
        }
        let radius = radius.min(rect[2].min(rect[3]) * 0.5);
        let Some(scene) = self.scene.as_deref_mut() else {
            return;
        };
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return;
        }
        let cut_top = self.clip.is_some_and(|[t, _]| rect[1] < t);
        let cut_bottom = self.clip.is_some_and(|[_, b]| rect[1] + rect[3] > b);
        let Some([t, b]) = self.clip.filter(|_| cut_top || cut_bottom) else {
            scene.shape(UiShape {
                rect,
                fill,
                border,
                radii: [radius; 4],
                shadow,
                ..Default::default()
            });
            return;
        };
        // Cut at the area's edge. A square cut edge has no corner radius and no border line, so
        // the shape looks sliced rather than closed: the border is an outer shape in the border
        // colour with the fill inset on the sides that are still whole.
        let top = rect[1].max(t);
        let bottom = (rect[1] + rect[3]).min(b);
        let cut = [rect[0], top, rect[2], bottom - top];
        let corner = |cut_edge: bool| if cut_edge { 0.0 } else { radius };
        let radii = [
            corner(cut_top),
            corner(cut_top),
            corner(cut_bottom),
            corner(cut_bottom),
        ];
        if fill[3] == 255 && border[3] != 0 {
            scene.shape(UiShape {
                rect: cut,
                fill: border,
                border,
                radii,
                ..Default::default()
            });
            let inset = |cut_edge: bool| if cut_edge { 0.0 } else { 1.0 };
            let (up, down) = (inset(cut_top), inset(cut_bottom));
            let inner = [
                cut[0] + 1.0,
                cut[1] + up,
                (cut[2] - 2.0).max(0.0),
                (cut[3] - up - down).max(0.0),
            ];
            if inner[2] > 0.0 && inner[3] > 0.0 {
                let shrink = |r: f32| (r - 1.0).max(0.0);
                scene.shape(UiShape {
                    rect: inner,
                    fill,
                    border: fill,
                    radii: radii.map(shrink),
                    ..Default::default()
                });
            }
        } else {
            scene.shape(UiShape {
                rect: cut,
                fill,
                border,
                radii,
                ..Default::default()
            });
        }
    }

    pub(super) fn text(&mut self, rect: UiRect, s: &str, color: UiColor, size: f32, bold: bool) {
        self.text_aligned(rect, s, color, size, bold, 0);
    }

    /// `align`: 0 left, 1 centre, 2 right.
    pub(super) fn text_aligned(
        &mut self,
        rect: UiRect,
        s: &str,
        color: UiColor,
        size: f32,
        bold: bool,
        align: u8,
    ) {
        if self.outside(rect) {
            return;
        }
        let clip = self
            .clip
            .filter(|_| self.clipped(rect))
            .map(|[t, b]| [rect[0], t, rect[2], b - t]);
        if let Some(scene) = self.scene.as_deref_mut()
            && rect[2] > 0.0
            && rect[3] > 0.0
            && !s.is_empty()
        {
            scene.text(UiText {
                clip,
                rect,
                text: crate::app::text_safe::clean(s),
                color,
                size,
                weight: bold,
                align_center: align == 1,
                align_right: align == 2,
                ..Default::default()
            });
        }
    }

    pub(super) fn anchor(&self, key: &str) -> Option<UiRect> {
        self.anchors.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }

    pub(super) fn hovered(&self, rect: UiRect) -> bool {
        self.pointer.is_some_and(|p| contains(rect, p))
    }

    /// Records a control and draws its focus ring. `active` controls may be reached now.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call records a control's rectangle, target, accessible name, role, value and state"
    )]
    pub(super) fn hit(
        &mut self,
        rect: UiRect,
        target: Target,
        label: &str,
        kind: HitKind,
        value: &str,
        checked: Option<bool>,
        active: bool,
    ) {
        if self.clipped(rect) {
            return;
        }
        if let Target::Select(k) | Target::Swatch(k, _) = &target {
            self.anchors.push((k.clone(), rect));
        }
        let hit = Hit {
            rect,
            target: target.clone(),
            label: label.to_owned(),
            kind,
            value: value.to_owned(),
            checked,
            description: String::new(),
            disabled: false,
        };
        if !active {
            if self.focus == target {
                self.covered.push(hit);
            }
            return;
        }
        if self.focus == target {
            let ring = [rect[0] - 2.0, rect[1] - 2.0, rect[2] + 4.0, rect[3] + 4.0];
            let accent = self.c.accent;
            self.shape(ring, [0; 4], accent, 8.0, 0.0);
        }
        self.hits.push(hit);
    }

    /// A button that does nothing now: dimmed, out of the tab order, and named as unavailable to
    /// assistive technology.
    pub(super) fn disabled_button(&mut self, rect: UiRect, label: &str, target: Target) {
        let c = self.c;
        self.shape(
            rect,
            mix(c.canvas, c.surface, 0.5),
            mix(c.border, c.surface, 0.4),
            7.0,
            0.0,
        );
        self.text_aligned(rect, label, mix(c.muted, c.surface, 0.35), 13.0, false, 1);
        self.covered.push(Hit {
            rect,
            target,
            label: label.to_owned(),
            kind: HitKind::Button,
            value: String::new(),
            checked: None,
            description: "Unavailable: nothing has changed from its default.".to_owned(),
            disabled: true,
        });
    }

    pub(super) fn button(
        &mut self,
        rect: UiRect,
        label: &str,
        target: Target,
        primary: bool,
        active: bool,
    ) {
        let (fill, ink, border) = if primary {
            (self.c.accent, self.c.surface, self.c.accent)
        } else {
            (self.c.canvas, self.c.text, self.c.border)
        };
        let fill = if self.hovered(rect) && active {
            mix(fill, self.c.text, 0.1)
        } else {
            fill
        };
        self.shape(rect, fill, border, 7.0, 0.0);
        self.text_aligned(rect, label, ink, 13.0, primary, 1);
        self.hit(rect, target, label, HitKind::Button, "", None, active);
    }
}

pub(super) fn status_shape(out: &mut Out, rect: UiRect, key: &str, color: UiColor) {
    let [x, y, w, h] = rect;
    let ink = out.c.surface;
    match key {
        "ui.status_working" => {
            out.shape(rect, color, color, w * 0.5, 0.0);
            out.shape(
                [x + 6.0, y + 6.0, w - 12.0, h - 12.0],
                out.c.surface,
                out.c.surface,
                w,
                0.0,
            );
        }
        "ui.status_waiting" => {
            out.shape(rect, color, color, w * 0.5, 0.0);
            out.text_aligned(rect, "!", ink, 13.0, true, 1);
        }
        "ui.status_running" => {
            out.shape(rect, color, color, 6.0, 0.0);
            out.text_aligned(rect, "✓", ink, 13.0, true, 1);
        }
        "ui.status_failed" => {
            out.shape(rect, color, color, 3.0, 0.0);
            out.text_aligned(rect, "×", ink, 15.0, true, 1);
        }
        _ => {
            out.shape(rect, color, color, w * 0.5, 0.0);
            out.shape([x + 8.0, y + 8.0, w - 16.0, h - 16.0], ink, ink, w, 0.0);
        }
    }
}

fn colors_of(value: &Value, slots: usize) -> Vec<String> {
    let mut v: Vec<String> = value
        .as_str()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    v.truncate(slots);
    v
}

/// Width of the controls of one member.
fn control_width(s: &Setting, in_group: bool, fonts_label: &str) -> f32 {
    match s.ctl {
        Ctl::Toggle => 44.0,
        Ctl::Segmented => {
            s.options
                .iter()
                .map(|(_, l)| tw(l, 13.0) + SEGMENT_PAD)
                .sum::<f32>()
                + 8.0
        }
        Ctl::Select => (s
            .options
            .iter()
            .map(|(_, l)| tw(l, 13.0))
            .fold(tw(&s.display(&s.value), 13.0), f32::max)
            + 48.0)
            .clamp(130.0, 300.0),
        Ctl::Font => (tw(&format!("Aa  {fonts_label}"), 13.0) + 48.0).clamp(180.0, 260.0),
        Ctl::Stepper => 150.0,
        Ctl::Swatch if s.key == "ui.workspace_colors" => 4.0 * 36.0,
        Ctl::Swatch if in_group => 28.0 + 8.0 + tw(&s.label, 13.0) + 14.0,
        Ctl::Swatch => 36.0 + 140.0,
        Ctl::Text | Ctl::ReadOnly => 240.0,
    }
}

/// The first item to draw and how many pixels of it are scrolled off, from the sheet's position
/// (a whole item plus pixels into it), kept inside the content.
pub(super) fn scroll_position(
    heights: &[f32],
    item: usize,
    pixels: f32,
    area: f32,
) -> (usize, f32) {
    if heights.is_empty() {
        return (0, 0.0);
    }
    let item = item.min(heights.len() - 1);
    let total: f32 = heights.iter().sum();
    let offset = heights[..item].iter().sum::<f32>() + pixels.max(0.0);
    position_of(heights, offset.clamp(0.0, (total - area).max(0.0)))
}

/// The last item the arrow keys may scroll to: the first whose top is at or past the largest
/// offset, so the end of the content can be reached and no further.
pub(super) fn last_item(heights: &[f32], area: f32) -> usize {
    let max = (heights.iter().sum::<f32>() - area).max(0.0);
    let mut at = 0.0;
    for (i, h) in heights.iter().enumerate() {
        if at >= max - 0.5 {
            return i;
        }
        at += h;
    }
    heights.len().saturating_sub(1)
}

/// The item and pixels into it that lie `offset` pixels from the top of the content.
pub(super) fn position_of(heights: &[f32], offset: f32) -> (usize, f32) {
    let mut at = 0.0;
    for (i, h) in heights.iter().enumerate() {
        if offset < at + h || i + 1 == heights.len() {
            return (i, (offset - at).clamp(0.0, *h));
        }
        at += h;
    }
    (0, 0.0)
}

/// Where one row puts its pieces, relative to the row's top left corner. One computation drives
/// both the height a row takes and where it draws, so the two cannot disagree.
struct RowLayout {
    text_w: f32,
    title: Vec<String>,
    help_y: f32,
    help: Vec<String>,
    caption: Vec<String>,
    caption_y: f32,
    /// Control rectangles, one per member.
    controls: Vec<UiRect>,
    status_y: f32,
    height: f32,
}

const HELP_LINE: f32 = 17.0;
const TITLE_LINE: f32 = 20.0;
const CAPTION_LINE: f32 = 15.0;

fn row_caption(sheet: &SettingsSheet, row: &Row, config_saves: bool) -> String {
    let members: Vec<&Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let saved = saved_to(members[0], config_saves);
    if sheet.show_names {
        let names: Vec<String> = members.iter().map(|s| s.file_name()).collect();
        format!("{} · {saved}", names.join(", "))
    } else {
        saved.to_owned()
    }
}

fn row_layout(sheet: &SettingsSheet, row: &Row, width: f32, config_saves: bool) -> RowLayout {
    let members: Vec<&Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let widths: Vec<f32> = members
        .iter()
        .map(|s| control_width(s, members.len() > 1, &sheet.font_label()))
        .collect();
    let cw: f32 = widths.iter().map(|w| w + 10.0).sum();
    // Controls beside the text when the text keeps a readable column, else under it.
    // The status line ("Default", "Changed" and "Reset") sits under the controls and needs room.
    let side = cw.max(130.0);
    let inline = width - side - 32.0 >= 200.0;
    let text_w = if inline { width - side - 32.0 } else { width };
    let title = wrap(&row.title, 15.0, text_w, 2);
    let help_y = 33.0 + (title.len() as f32 - 1.0) * TITLE_LINE;
    let help = wrap(&row.help, 13.0, text_w, 8);
    let caption = wrap(
        &row_caption(sheet, row, config_saves),
        11.5,
        text_w,
        usize::MAX,
    );
    let caption_y = help_y + help.len() as f32 * HELP_LINE + 1.0;
    let text_h = caption_y + caption.len() as f32 * CAPTION_LINE + 8.0;
    let mut controls = Vec::new();
    let (status_y, body);
    if inline {
        let mut cx = width - cw + 10.0;
        for w in &widths {
            controls.push([cx, 12.0, *w, CTL_H]);
            cx += w + 10.0;
        }
        status_y = 12.0 + CTL_H + 4.0;
        body = text_h.max(status_y + 22.0 + 8.0);
    } else {
        let (mut x, mut y) = (0.0, text_h);
        for w in &widths {
            if x > 0.0 && x + w > width {
                x = 0.0;
                y += CTL_H + 8.0;
            }
            controls.push([x, y, *w, CTL_H]);
            x += w + 10.0;
        }
        status_y = y + CTL_H + 6.0;
        body = status_y + 22.0 + 8.0;
    }
    let mut height = body;
    let s = members[0];
    if !s.consequence.is_empty() && s.ctl == Ctl::Toggle && s.value == false {
        height += 14.0 + consequence_lines(&s.consequence, width).len() as f32 * 18.0 + 22.0;
    }
    if s.key == "ui.pane_signals" {
        height += 176.0;
    }
    RowLayout {
        text_w,
        title,
        help_y,
        help,
        caption,
        caption_y,
        controls,
        status_y,
        height,
    }
}

/// What turning a consent setting on means, as the lines of the box under its row.
fn consequence_lines(consequence: &str, width: f32) -> Vec<String> {
    wrap(
        &format!("If you turn it on: {consequence}"),
        13.0,
        width - 28.0,
        // What a consent means is never cut short.
        usize::MAX,
    )
}

fn saved_to(s: &Setting, config_saves: bool) -> &'static str {
    if s.portable && config_saves {
        "Saved to your config file"
    } else if s.portable {
        "This session only"
    } else {
        "Saved in Seyal's app data, not your config file"
    }
}

pub(super) struct Env<'a> {
    pub chrome: ChromeColors,
    pub size: [f32; 2],
    pub pointer: Option<[f32; 2]>,
    /// Changing a portable setting writes the config file.
    pub config_saves: bool,
    pub bindings: &'a [Value],
}

pub(super) fn build(sheet: &SettingsSheet, env: &Env, scene: Option<&mut UiScene>) -> Built {
    build_with(sheet, env, scene, false)
}

/// `full` lays every item out from the start of the content, none cut, so each control's place in
/// the content (and the tab order) can be read whatever the page is scrolled to. Not drawn.
pub(super) fn build_with(
    sheet: &SettingsSheet,
    env: &Env,
    scene: Option<&mut UiScene>,
    full: bool,
) -> Built {
    // Every secondary text on the sheet reads at 4.5:1 or better on every palette.
    let mut c = env.chrome;
    c.muted = caption_color(&c);
    let [vw, vh] = env.size;
    let w = (vw - 80.0).clamp(520.0, 1040.0).min(vw - 8.0);
    let h = (vh - 60.0).clamp(300.0, 735.0).min(vh - 8.0);
    let panel = [(vw - w) * 0.5, (vh - h) * 0.5, w, h];
    let mut out = Out {
        scene,
        hits: Vec::new(),
        c,
        pointer: env.pointer,
        focus: sheet.focus.clone(),
        modal: sheet.popup.is_some(),
        anchors: Vec::new(),
        covered: Vec::new(),
        notes: Vec::new(),
        #[cfg(test)]
        parts: Vec::new(),
        row_rects: Vec::new(),
        clip: None,
    };
    let base = !out.modal;
    // Backdrop, sheet and navigator.
    let backdrop = if c.dark {
        [7, 10, 16, 150]
    } else {
        [20, 30, 48, 90]
    };
    out.shape([0.0, 0.0, vw, vh], backdrop, [0; 4], 0.0, 0.0);
    out.shape(panel, c.surface, c.border, 14.0, 28.0);
    let nav = [panel[0], panel[1], NAV_WIDTH, h];
    out.shape(nav, c.sidebar, c.border, 14.0, 0.0);
    out.shape(
        [nav[0] + NAV_WIDTH - 20.0, nav[1] + 1.0, 20.0, h - 2.0],
        c.sidebar,
        [0; 4],
        0.0,
        0.0,
    );
    out.shape(
        [nav[0] + NAV_WIDTH - 1.0, nav[1] + 12.0, 1.0, h - 24.0],
        c.border,
        [0; 4],
        0.0,
        0.0,
    );

    // Search field.
    let search = [nav[0] + 16.0, nav[1] + 18.0, NAV_WIDTH - 32.0, 36.0];
    out.shape(
        search,
        c.canvas,
        if sheet.focus == Target::Search {
            c.accent
        } else {
            c.border
        },
        8.0,
        0.0,
    );
    let caret_text = if sheet.query.is_empty() {
        "Search settings"
    } else {
        sheet.query.as_str()
    };
    out.text(
        [search[0] + 12.0, search[1], search[2] - 24.0, search[3]],
        caret_text,
        if sheet.query.is_empty() {
            c.muted
        } else {
            c.text
        },
        13.5,
        false,
    );
    out.hit(
        search,
        Target::Search,
        "Search settings",
        HitKind::TextInput,
        &sheet.query,
        None,
        base,
    );

    // Sections.
    let sections = sheet.model.sections();
    let mut sy = search[1] + search[3] + 14.0;
    for (i, (_, label)) in sections.iter().enumerate() {
        let r = [nav[0] + 12.0, sy, NAV_WIDTH - 24.0, 34.0];
        let selected = sheet.query.is_empty() && i == sheet.section;
        if selected {
            out.shape(r, c.selection, [0; 4], 8.0, 0.0);
        } else if out.hovered(r) && base {
            out.shape(r, mix(c.sidebar, c.selection, 0.5), [0; 4], 8.0, 0.0);
        }
        out.text(
            [r[0] + 14.0, r[1], r[2] - 20.0, r[3]],
            label,
            c.text,
            13.5,
            selected,
        );
        out.hit(
            r,
            Target::Section(i),
            label,
            HitKind::Tab,
            "",
            Some(selected),
            base,
        );
        sy += 38.0;
    }

    // Content header.
    let cx0 = panel[0] + NAV_WIDTH + PAD_X;
    let cx1 = panel[0] + w - PAD_X;
    let title = if sheet.query.is_empty() {
        sections
            .get(sheet.section)
            .map_or("Settings", |s| s.1.as_str())
            .to_owned()
    } else {
        "Search results".to_owned()
    };
    out.text(
        [cx0, panel[1] + 22.0, cx1 - cx0 - 40.0, 36.0],
        &title,
        c.text,
        22.0,
        true,
    );
    let close = [cx1 - 28.0, panel[1] + 22.0, 28.0, 28.0];
    out.text_aligned(close, "×", c.muted, 20.0, false, 1);
    out.hit(
        close,
        Target::Close,
        "Close settings",
        HitKind::Button,
        "",
        None,
        base,
    );

    let mut top = panel[1] + 64.0;
    let bottom = panel[1] + h - FOOT;
    let mut items: Vec<Item> = Vec::new();
    if !sheet.query.is_empty() {
        let n = sheet.results.len();
        let line = match n {
            0 => format!("No settings match \u{201c}{}\u{201d}", sheet.query),
            1 => format!("1 setting matches \u{201c}{}\u{201d}", sheet.query),
            n => format!("{n} settings match \u{201c}{}\u{201d}", sheet.query),
        };
        out.text(
            [cx0, top - 8.0, cx1 - cx0, 22.0],
            &line,
            c.muted,
            13.0,
            false,
        );
        top += 22.0;
        items = sheet
            .model
            .result_rows(&sheet.results)
            .into_iter()
            .map(Item::Row)
            .collect();
    } else if let Some((id, _)) = sections.get(sheet.section) {
        items = sheet.model.section_items(id);
        if *id == "keyboard" {
            items.push(Item::Heading("Current bindings (read-only)".to_owned()));
            items.extend(env.bindings.iter().map(|b| {
                Item::Binding(
                    b["chord"].as_str().unwrap_or("").to_owned(),
                    b["action"].as_str().unwrap_or("").to_owned(),
                )
            }));
            items.push(Item::Note(
                "To change a binding, edit [keys] in your config file (see docs/term-keys.md)."
                    .to_owned(),
            ));
        }
    }

    // Rows from the scroll position, which is a whole item plus a number of pixels into it.
    let width = cx1 - cx0;
    let item_height = |item: &Item| match item {
        Item::Heading(_) => 34.0,
        Item::Row(row) => row_layout(sheet, row, width, env.config_saves).height,
        Item::Binding(..) => 24.0,
        Item::Note(text) => 12.0 + wrap(text, 12.5, width, 3).len() as f32 * 18.0,
    };
    let heights: Vec<f32> = items.iter().map(item_height).collect();
    let total_h: f32 = heights.iter().sum();
    // Leave room for the "more below" pill only when the rows do not all fit.
    let rows_bottom = if top + total_h <= bottom {
        bottom
    } else {
        bottom - 40.0
    };
    let rows_h = rows_bottom - top;
    let (start, frac) = if full {
        (0, 0.0)
    } else {
        scroll_position(&heights, sheet.scroll, sheet.scroll_px, rows_h)
    };
    let mut y = top - frac;
    let mut whole = 0usize;
    let offset = heights[..start].iter().sum::<f32>() + frac;
    out.clip = (!full).then_some([top, rows_bottom]);
    for (item, &h) in items.iter().zip(&heights).skip(start) {
        if !full && y >= rows_bottom - 0.5 {
            break;
        }
        match item {
            Item::Heading(prefix) => {
                out.text([cx0, y + 8.0, width, 22.0], prefix, c.muted, 12.0, true);
            }
            Item::Row(row) => {
                let layout = row_layout(sheet, row, width, env.config_saves);
                out.row_rects.push([cx0, y, width, h]);
                draw_row(&mut out, sheet, row, &layout, [cx0, y, width, h]);
            }
            Item::Binding(chord, action) => {
                out.text([cx0, y + 1.0, 200.0, 22.0], chord, c.text, 13.0, true);
                out.text(
                    [cx0 + 210.0, y + 1.0, (width - 210.0).max(60.0), 22.0],
                    action,
                    c.muted,
                    13.0,
                    false,
                );
            }
            Item::Note(text) => {
                for (i, line) in wrap(text, 12.5, width, 3).iter().enumerate() {
                    out.text(
                        [cx0, y + 8.0 + i as f32 * 18.0, width, 18.0],
                        line,
                        c.muted,
                        12.5,
                        false,
                    );
                }
            }
        }
        if y >= top - 0.5 && y + h <= rows_bottom + 0.5 {
            whole += 1;
        }
        y += h;
    }
    out.clip = None;
    if total_h - (heights[..start].iter().sum::<f32>() + frac) > rows_h + 0.5 {
        let more = items.len().saturating_sub(start + whole).max(1);
        let pill = [cx0 + (width - 150.0) * 0.5, bottom - 34.0, 150.0, 26.0];
        out.shape(pill, c.canvas, c.border, 13.0, 8.0);
        out.text_aligned(pill, &format!("{more} more below"), c.muted, 12.0, false, 1);
    }

    // Footer.
    out.shape(
        [panel[0] + NAV_WIDTH, bottom, w - NAV_WIDTH, 1.0],
        c.border,
        [0; 4],
        0.0,
        0.0,
    );
    let notice = sheet.notice.clone().unwrap_or_else(|| {
        if env.config_saves {
            "Changes apply at once. Visual settings are saved to your config file.".to_owned()
        } else {
            "Changes apply at once. This window is not saving to a config file.".to_owned()
        }
    });
    let foot_y = bottom + 1.0;
    // Stops short of the "Reset all…" button and wraps onto up to three lines, so the whole
    // sentence shows at any window width.
    let mut notice_w = cx1 - cx0 - 330.0;
    if sheet.undo.is_some() {
        let undo = [cx0 + notice_w - 70.0, foot_y + 10.0, 70.0, 32.0];
        out.button(undo, "Undo", Target::Undo, false, base);
        notice_w -= 80.0;
    }
    let lines = wrap(&notice, 12.0, notice_w, 3);
    let top_pad = (FOOT - 1.0 - lines.len() as f32 * 16.0) * 0.5;
    for (i, line) in lines.iter().enumerate() {
        out.text(
            [cx0, foot_y + top_pad + i as f32 * 16.0, notice_w, 16.0],
            line,
            c.muted,
            12.0,
            false,
        );
    }
    let toggle = [cx1 - 44.0, foot_y + 14.0, 44.0, 24.0];
    draw_toggle(
        &mut out,
        toggle,
        sheet.show_names,
        Target::Names,
        "Show setting names",
        base,
    );
    out.text_aligned(
        [toggle[0] - 150.0, foot_y, 140.0, FOOT - 1.0],
        "Show setting names",
        c.text,
        13.0,
        false,
        2,
    );
    let reset_all = [toggle[0] - 150.0 - 120.0, foot_y + 10.0, 110.0, 32.0];
    // Nothing to reset: the button is shown but not available.
    let anything = sheet
        .model
        .settings
        .iter()
        .any(|s| s.changed && !s.consent && s.ctl != Ctl::ReadOnly);
    if anything || !base {
        out.button(reset_all, "Reset all…", Target::ResetAll, false, base);
    } else {
        out.disabled_button(reset_all, "Reset all…", Target::ResetAll);
    }

    // Popups.
    if let Some(popup) = &sheet.popup {
        draw_popup(&mut out, sheet, popup, panel);
    }
    if let Some(n) = &sheet.notice {
        out.notes.push(n.clone());
    }
    let mut tree = out.hits.clone();
    tree.extend(out.covered);
    Built {
        tree,
        notes: out.notes,
        #[cfg(test)]
        parts: out.parts,
        #[cfg(test)]
        row_rects: out.row_rects,
        #[cfg(test)]
        rows_area: [cx0, top, cx1 - cx0, rows_bottom - top],
        hits: out.hits,
        panel,
        #[cfg(test)]
        visible: whole,
        #[cfg(test)]
        total: items.len(),
        rows_top: top,
        last_item: last_item(&heights, rows_h),
        offset,
        heights,
        rows_h,
    }
}

fn draw_toggle(out: &mut Out, rect: UiRect, on: bool, target: Target, label: &str, active: bool) {
    let c = out.c;
    let track = if on {
        c.accent
    } else {
        mix(c.border, c.muted, 0.35)
    };
    out.shape(rect, track, track, 12.0, 0.0);
    let knob = if on {
        rect[0] + rect[2] - 22.0
    } else {
        rect[0] + 2.0
    };
    out.shape(
        [knob, rect[1] + 2.0, 20.0, 20.0],
        c.surface,
        c.surface,
        10.0,
        0.0,
    );
    out.hit(rect, target, label, HitKind::Switch, "", Some(on), active);
}

fn draw_row(out: &mut Out, sheet: &SettingsSheet, row: &Row, layout: &RowLayout, rect: UiRect) {
    let c = out.c;
    let [x, y, w, h] = rect;
    let base = !out.modal;
    #[cfg(test)]
    let n = out.row_rects.len() - 1;
    let text_w = layout.text_w;
    out.shape([x, y + h - 1.0, w, 1.0], c.border, [0; 4], 0.0, 0.0);
    for (i, line) in layout.title.iter().enumerate() {
        out.text(
            [x, y + 10.0 + i as f32 * TITLE_LINE, text_w, 22.0],
            line,
            c.text,
            15.0,
            true,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "title",
        [
            x,
            y + 10.0,
            text_w,
            22.0 + (layout.title.len() as f32 - 1.0) * TITLE_LINE,
        ],
    ));
    for (i, line) in layout.help.iter().enumerate() {
        out.text(
            [
                x,
                y + layout.help_y + i as f32 * HELP_LINE,
                text_w,
                HELP_LINE,
            ],
            line,
            c.muted,
            13.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "help",
        [
            x,
            y + layout.help_y,
            text_w,
            layout.help.len() as f32 * HELP_LINE,
        ],
    ));
    let members: Vec<&Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let first = members[0];
    for (i, line) in layout.caption.iter().enumerate() {
        out.text(
            [
                x,
                y + layout.caption_y + i as f32 * CAPTION_LINE,
                text_w,
                CAPTION_LINE,
            ],
            line,
            caption_color(&c),
            11.5,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "caption",
        [
            x,
            y + layout.caption_y,
            text_w,
            layout.caption.len() as f32 * CAPTION_LINE,
        ],
    ));
    let described_from = out.hits.len();
    for (s, r) in members.iter().zip(&layout.controls) {
        let rect = [x + r[0], y + r[1], r[2], r[3]];
        #[cfg(test)]
        out.parts.push((n, "control", rect));
        draw_control(out, sheet, s, rect, members.len() > 1, base);
    }
    let mut description = row.help.clone();
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && first.value == false {
        description = format!("{description} If you turn it on: {}", first.consequence);
    }
    for hit in &mut out.hits[described_from..] {
        hit.description.clone_from(&description);
    }
    // Status line: Default, or Changed and Reset.
    let any_changed = members.iter().any(|s| s.changed && s.ctl != Ctl::ReadOnly);
    let sy = y + layout.status_y;
    #[cfg(test)]
    out.parts
        .push((n, "status", [x + w - 130.0, sy, 130.0, 22.0]));
    if any_changed {
        let reset = [x + w - 52.0, sy, 52.0, 22.0];
        out.text_aligned(
            reset,
            "Reset",
            readable(c.accent, c.surface, c.text),
            12.5,
            true,
            2,
        );
        let rk = first.key.clone();
        out.hit(
            [reset[0] - 6.0, reset[1], reset[2] + 6.0, reset[3]],
            Target::Reset(rk),
            &format!("Reset {}", row.title),
            HitKind::Button,
            "",
            None,
            base,
        );
        let badge = [x + w - 52.0 - 8.0 - 66.0, sy, 66.0, 22.0];
        out.shape(
            badge,
            badge_colors(&c).0,
            mix(c.surface, c.accent, 0.5),
            6.0,
            0.0,
        );
        out.text_aligned(badge, "Changed", badge_colors(&c).1, 12.0, true, 1);
    } else if members.iter().any(|s| s.ctl != Ctl::ReadOnly) {
        out.text_aligned(
            [x + w - 120.0, sy, 120.0, 22.0],
            "Default",
            caption_color(&c),
            12.5,
            false,
            2,
        );
    }
    let mut below = y + h;
    // The consequence of turning a consent setting on.
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && first.value == false {
        let lines = consequence_lines(&first.consequence, w);
        let bh = 22.0 + lines.len() as f32 * 18.0;
        below -= bh + 14.0;
        let r = [x, below, w, bh];
        out.shape(
            r,
            mix(c.surface, c.accent, 0.1),
            mix(c.surface, c.accent, 0.45),
            9.0,
            0.0,
        );
        for (i, line) in lines.iter().enumerate() {
            out.text(
                [x + 14.0, below + 11.0 + i as f32 * 18.0, w - 28.0, 18.0],
                line,
                c.text,
                13.0,
                false,
            );
        }
    }
    if first.key == "ui.pane_signals" {
        draw_signal_preview(out, [x, y + h - 176.0 + 12.0, w, 150.0], &first.value);
    }
}

fn draw_control(
    out: &mut Out,
    sheet: &SettingsSheet,
    s: &Setting,
    r: UiRect,
    in_group: bool,
    active: bool,
) {
    let c = out.c;
    match s.ctl {
        Ctl::Toggle => {
            let on = s.value == true;
            draw_toggle(
                out,
                [r[0], r[1] + 4.0, 44.0, 24.0],
                on,
                Target::Toggle(s.key.clone()),
                &s.label,
                active,
            );
        }
        Ctl::Segmented => {
            out.shape(r, c.canvas, c.border, 9.0, 0.0);
            let mut x = r[0] + 4.0;
            for (i, (v, label)) in s.options.iter().enumerate() {
                let ow = tw(label, 13.0) + SEGMENT_PAD;
                let seg = [x, r[1] + 3.0, ow, r[3] - 6.0];
                let on = *v == s.value;
                if on {
                    out.shape(seg, c.surface, c.accent, 7.0, 0.0);
                } else if out.hovered(seg) && active {
                    out.shape(seg, mix(c.canvas, c.selection, 0.5), [0; 4], 7.0, 0.0);
                }
                out.text_aligned(seg, label, if on { c.text } else { c.muted }, 13.0, on, 1);
                out.hit(
                    seg,
                    Target::Option(s.key.clone(), i),
                    label,
                    HitKind::Radio,
                    "",
                    Some(on),
                    active,
                );
                x += ow;
            }
        }
        Ctl::Select | Ctl::Font => {
            let shown = if s.ctl == Ctl::Font {
                sheet.font_label()
            } else {
                s.display_value()
            };
            out.shape(r, c.canvas, c.border, 8.0, 0.0);
            let inner = if s.ctl == Ctl::Font { "Aa  " } else { "" };
            out.text(
                [r[0] + 12.0, r[1], r[2] - 36.0, r[3]],
                &format!("{inner}{shown}"),
                c.text,
                13.0,
                false,
            );
            out.text_aligned(
                [r[0] + r[2] - 28.0, r[1], 20.0, r[3]],
                "⌄",
                c.muted,
                13.0,
                false,
                1,
            );
            out.hit(
                r,
                Target::Select(s.key.clone()),
                &s.label,
                HitKind::Combo,
                &shown,
                None,
                active,
            );
        }
        Ctl::Stepper => {
            out.shape(r, c.canvas, c.border, 8.0, 0.0);
            let minus = [r[0], r[1], 34.0, r[3]];
            let plus = [r[0] + r[2] - 34.0, r[1], 34.0, r[3]];
            out.text_aligned(minus, "–", c.text, 16.0, false, 1);
            out.text_aligned(plus, "+", c.text, 16.0, false, 1);
            out.shape(
                [minus[0] + 34.0, r[1], 1.0, r[3]],
                c.border,
                [0; 4],
                0.0,
                0.0,
            );
            out.shape([plus[0], r[1], 1.0, r[3]], c.border, [0; 4], 0.0, 0.0);
            let value = s.display(&s.value);
            out.text_aligned(
                [r[0] + 34.0, r[1], r[2] - 68.0, r[3]],
                &value,
                c.text,
                13.0,
                false,
                1,
            );
            out.hit(
                minus,
                Target::Step(s.key.clone(), -1),
                &format!("Decrease {}", s.label),
                HitKind::Spin,
                &value,
                None,
                active,
            );
            out.hit(
                plus,
                Target::Step(s.key.clone(), 1),
                &format!("Increase {}", s.label),
                HitKind::Spin,
                &value,
                None,
                active,
            );
        }
        Ctl::Swatch if s.key == "ui.workspace_colors" => {
            for (i, hex) in colors_of(&s.value, 4).iter().enumerate() {
                let chip = [r[0] + i as f32 * 36.0 + 4.0, r[1] + 2.0, 28.0, 28.0];
                out.shape(chip, parse_hex(hex).unwrap_or(c.muted), c.border, 8.0, 0.0);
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
        Ctl::Swatch => {
            let hex = s.value.as_str().unwrap_or("");
            let chip = [r[0] + r[2] - 36.0, r[1] + 2.0, 28.0, 28.0];
            match parse_hex(hex) {
                Some(color) => out.shape(chip, color, c.border, 8.0, 0.0),
                None => {
                    out.shape(chip, c.canvas, c.border, 8.0, 0.0);
                    out.text_aligned(chip, "Aa", c.muted, 11.0, false, 1);
                }
            }
            let word = if hex.is_empty() {
                "Palette default"
            } else {
                hex
            };
            out.text_aligned(
                [r[0], r[1], r[2] - 44.0, r[3]],
                word,
                c.muted,
                12.5,
                false,
                2,
            );
            out.hit(
                [r[0], r[1], r[2], r[3]],
                Target::Swatch(s.key.clone(), 0),
                &format!("{}, {word}", s.label),
                HitKind::Button,
                hex,
                None,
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
                c.canvas,
                if editing.is_some() {
                    c.accent
                } else {
                    c.border
                },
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
