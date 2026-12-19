//! Layout, drawing and hit targets of the settings sheet. One pass builds all three: drawing
//! writes into the scene when there is one, and every interactive control is recorded as a [`Hit`]
//! in tab order, so the pixels, the pointer, the keyboard and the accessibility tree agree.

use serde_json::Value;

use std::time::Instant;

use super::Anim;
use super::draw_extra::draw_popup;
use super::measure::{tw, wrap};
use super::model::{ConfigAction, Ctl, Item, PageData, Preview, Row, Section};
use super::rows::{
    COPY_W, MIN_ROW, PAD_X, RESET_W, RowLayout, consent_box, draw_toggle, grey_button, row_layout,
};
use super::{SettingsSheet, Target};
use crate::app::appearance::ChromeColors;
use crate::app::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};
use crate::app::tokens;

pub(super) use super::rows::CTL_H;

pub(super) const NAV_WIDTH: f32 = 170.0;
/// Below this width the navigator folds into a rail of icons.
const NARROW: f32 = 460.0;
const RAIL_WIDTH: f32 = 56.0;
/// The strip under the page: where settings are saved, and the names switch.
const FOOTER_H: f32 = 34.0;
/// The clearance between the scrolled rows and the footer hairline.
const FOOTER_GAP: f32 = 6.0;
const NAV_ROW: f32 = 30.0;
/// The floating sheet of the approved design: 680 x 600 pt, 64 pt below the top of the window.
/// A smaller window gets the sheet that fits, `SHEET_MARGIN` from every edge.
const SHEET_W: f32 = 680.0;
const SHEET_H: f32 = 600.0;
const SHEET_TOP: f32 = 64.0;
const SHEET_MARGIN: f32 = 16.0;
/// Space around the page: the title and cards sit 20 pt from the hairline and from the edge.
const PAGE_PAD_X: f32 = 20.0;
const PAGE_PAD_TOP: f32 = 18.0;
const NAV_PITCH: f32 = 32.0;
/// The navigator's top padding.
const NAV_TOP: f32 = 16.0;

/// Where the sheet stands in a window of `size`: centred, and shrunk to fit a small window.
pub(super) fn sheet_rect(size: [f32; 2]) -> UiRect {
    let w = SHEET_W.min((size[0] - 2.0 * SHEET_MARGIN).max(0.0));
    let h = SHEET_H.min((size[1] - 2.0 * SHEET_MARGIN).max(0.0));
    let y = SHEET_TOP.min(size[1] - h - SHEET_MARGIN).max(SHEET_MARGIN);
    [((size[0] - w) * 0.5).round(), y, w, h]
}

/// What a screen reader is told a control is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum HitKind {
    Button,
    Switch,
    Radio,
    Tab,
    Combo,
    TextInput,
    Slider,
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

/// The corner radius of a shape drawn with one radius on every corner.
fn radius_of(radii: [f32; 4]) -> f32 {
    radii[0]
}

fn contains(r: UiRect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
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
    /// Opacity of everything drawn (a page fading in).
    pub(super) alpha: f32,
    pub(super) now: Instant,
    pub(super) anims: &'a [Anim],
    pub(super) motion: bool,
    /// Device pixels per point: text origins sit on this grid, as the main window's do.
    pub(super) scale: f32,
    /// The text cursor of a preview is in its lit half of the blink.
    pub(super) cursor_on: bool,
    /// A tooltip for the control under the pointer: where, and what it says.
    pub(super) tip: Option<(UiRect, String)>,
    /// Draw focus rings: only while the keyboard drives the window, never after a click.
    pub(super) rings: bool,
}

impl Out<'_> {
    /// A fresh change of a control: where it came from (a number) and how far along (0 to 1,
    /// eased). None when nothing is moving, or motion is off.
    pub(super) fn anim(&self, kind: &str, key: &str) -> Option<(f32, f32)> {
        if !self.motion {
            return None;
        }
        let a = self
            .anims
            .iter()
            .rev()
            .find(|a| a.kind == kind && a.key == key)?;
        let t = self.now.saturating_duration_since(a.at).as_secs_f32() / super::ANIM_SECS;
        (t < 1.0).then(|| (a.from, 1.0 - (1.0 - t).powi(3)))
    }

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
        self.styled(UiShape {
            rect,
            fill,
            border,
            radii: [radius; 4],
            shadows: crate::app::popover::floating(shadow, fill),
            ..Default::default()
        });
    }

    /// A round-capped icon stroke from `a` to `b`, drawn as one instance. Strokes sit in the
    /// fixed chrome, so one cut by the scroll area is simply not drawn.
    pub(super) fn stroke(&mut self, a: [f32; 2], b: [f32; 2], width: f32, color: UiColor) {
        let shape = UiShape::stroke(a, b, width, self.faded(color));
        if self.outside(shape.rect) || self.clipped(shape.rect) {
            return;
        }
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.shape(shape);
        }
    }

    /// A chevron of two strokes: its tip at `tip`, opening toward `dir` (-1 left, 1 right,
    /// 2 up, -2 down), `size` points tall.
    pub(super) fn chevron(
        &mut self,
        tip: [f32; 2],
        dir: i8,
        size: f32,
        width: f32,
        color: UiColor,
    ) {
        let h = size * 0.5;
        let (p, q) = match dir {
            -1 => ([tip[0] + h, tip[1] - size], [tip[0] + h, tip[1] + size]),
            1 => ([tip[0] - h, tip[1] - size], [tip[0] - h, tip[1] + size]),
            2 => ([tip[0] - size, tip[1] + h], [tip[0] + size, tip[1] + h]),
            _ => ([tip[0] - size, tip[1] - h], [tip[0] + size, tip[1] - h]),
        };
        self.stroke(p, tip, width, color);
        self.stroke(q, tip, width, color);
    }

    /// A raised capsule (the selection lens, a segment, a button): the design system's tier-2
    /// fill, inner highlight and shadows for the current finish.
    pub(super) fn raised(&mut self, rect: UiRect, radius: f32) {
        self.styled(tokens::raised_shape(rect, radius, self.c.dark));
    }

    /// A card: the tier-1 shadow and a hairline ring in the finish's line colour.
    pub(super) fn card(&mut self, rect: UiRect, fill: UiColor, radius: f32) {
        self.styled(UiShape {
            rect,
            fill,
            border: self.c.border,
            radii: [radius; 4],
            shadows: tokens::elevation(tokens::Elevation::Card, self.c.dark),
            ..Default::default()
        });
    }

    /// Any shape, faded with the page and cut at the scroll area's edge. A cut shape keeps its
    /// fill and border but drops its shadows and highlight, which would show a seam.
    pub(super) fn styled(&mut self, mut s: UiShape) {
        let rect = s.rect;
        if self.outside(rect) {
            return;
        }
        let radius = rect[2].min(rect[3]) * 0.5;
        s.radii = s.radii.map(|r| r.min(radius));
        s.fill = self.faded(s.fill);
        s.border = self.faded(s.border);
        s.fill_end = s.fill_end.map(|c| self.faded(c));
        s.highlight = self.faded(s.highlight);
        for sh in &mut s.shadows {
            sh.color = self.faded(sh.color);
        }
        let (fill, border, radii) = (s.fill, s.border, s.radii);
        let Some(scene) = self.scene.as_deref_mut() else {
            return;
        };
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return;
        }
        let cut_top = self.clip.is_some_and(|[t, _]| rect[1] < t);
        let cut_bottom = self.clip.is_some_and(|[_, b]| rect[1] + rect[3] > b);
        let Some([t, b]) = self.clip.filter(|_| cut_top || cut_bottom) else {
            scene.shape(s);
            return;
        };
        // Cut at the area's edge. A square cut edge has no corner radius and no border line, so
        // the shape looks sliced rather than closed: the border is an outer shape in the border
        // colour with the fill inset on the sides that are still whole.
        let top = rect[1].max(t);
        let bottom = (rect[1] + rect[3]).min(b);
        let cut = [rect[0], top, rect[2], bottom - top];
        let corner = |cut_edge: bool| if cut_edge { 0.0 } else { radius_of(radii) };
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

    /// `rect` with its origin moved onto the device pixel grid (never more than half a pixel), so
    /// text starts on a whole pixel exactly where the main window's does.
    fn aligned(&self, rect: UiRect) -> UiRect {
        let grid = self.scale.max(1.0);
        let snap = |v: f32| (v * grid).round() / grid;
        [snap(rect[0]), snap(rect[1]), rect[2], rect[3]]
    }

    fn faded(&self, color: UiColor) -> UiColor {
        if self.alpha >= 1.0 {
            color
        } else {
            super::rows::fade(color, self.alpha)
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
        let rect = self.aligned(rect);
        if self.outside(rect) {
            return;
        }
        let clip = self
            .clip
            .filter(|_| self.clipped(rect))
            .map(|[t, b]| [rect[0], t, rect[2], b - t]);
        let color = self.faded(color);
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

    /// The content of a text field: what was typed, else its hint. A focused empty field shows
    /// the caret at the start with the dimmed hint after it; an unfocused one only the hint.
    pub(super) fn field_text(
        &mut self,
        rect: UiRect,
        typed: &str,
        hint: &str,
        focused: bool,
        (color, hint_color): (UiColor, UiColor),
        size: f32,
    ) {
        let rect = self.aligned(rect);
        if !typed.is_empty() {
            if !focused || self.outside(rect) {
                self.text(rect, typed, color, size, false);
                return;
            }
            // A focused field shows its caret after what was typed.
            let color = self.faded(color);
            let clip = self
                .clip
                .filter(|_| self.clipped(rect))
                .map(|[t, b]| [rect[0], t, rect[2], b - t]);
            if let Some(scene) = self.scene.as_deref_mut() {
                scene.text(UiText {
                    clip,
                    rect,
                    text: crate::app::text_safe::clean(typed),
                    color,
                    size,
                    caret: true,
                    caret_index: Some(typed.len()),
                    ..Default::default()
                });
            }
            return;
        }
        if !focused {
            self.text(rect, hint, hint_color, size, false);
            return;
        }
        if self.outside(rect) {
            return;
        }
        let (color, hint_color) = (self.faded(color), self.faded(hint_color));
        let clip = self
            .clip
            .filter(|_| self.clipped(rect))
            .map(|[t, b]| [rect[0], t, rect[2], b - t]);
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.caret_and_hint(
                UiText {
                    clip,
                    rect,
                    color,
                    size,
                    caret: true,
                    ..Default::default()
                },
                &crate::app::text_safe::clean(hint),
                hint_color,
            );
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
        if let Target::Select(k) | Target::Swatch(k, _) | Target::ChipAdd(k) = &target {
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
        if self.focus == target && self.rings {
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

pub(super) fn colors_of(value: &Value, slots: usize) -> Vec<String> {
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

pub(super) struct Env {
    pub chrome: ChromeColors,
    pub size: [f32; 2],
    pub pointer: Option<[f32; 2]>,
    /// Changing a portable setting writes the config file.
    pub config_saves: bool,
    pub now: Instant,
    /// Whether animation may run (`motion_allowed`).
    pub motion: bool,
    /// Device pixels per point of the window.
    pub scale: f32,
    /// The blink phase of the pane cursor, which the cursor preview follows.
    pub cursor_on: bool,
}

pub(super) fn build(sheet: &SettingsSheet, env: &Env, scene: Option<&mut UiScene>) -> Built {
    build_with(sheet, env, scene, false)
}

const TITLE_H: f32 = 30.0;
const CARD_R: f32 = 12.0;

/// Height of an item of a card that is not a settings row: a title, a line of help and a button.
fn plain_height(help: &str, width: f32) -> f32 {
    let lines = wrap(help, 11.0, width - 2.0 * PAD_X - 160.0, 3).len() as f32;
    (2.0 * 11.0 + 17.0 + lines * 14.0).max(MIN_ROW)
}

/// Every item of the page, with the data it needs.
fn page_items(sheet: &SettingsSheet, sections: &[Section]) -> Vec<Item> {
    if !sheet.query.is_empty() {
        let mut items = vec![Item::Card("Results".to_owned())];
        items.extend(
            sheet
                .model
                .result_rows(&sheet.results)
                .into_iter()
                .map(Item::Row),
        );
        if items.len() == 1 {
            items.clear();
        }
        return items;
    }
    sections.get(sheet.section).map_or_else(Vec::new, |sec| {
        sheet.model.section_items(
            &sec.id,
            &PageData {
                integrations: &sheet.integrations,
                bindings: &sheet.bindings,
                filter: &sheet.binding_filter,
                loading: sheet.page_loading,
                theme_override: sheet.theme_override.as_deref(),
            },
        )
    })
}

fn item_height(sheet: &SettingsSheet, item: &Item, width: f32, config_saves: bool) -> f32 {
    match item {
        Item::Card(title) if title.is_empty() => TITLE_H * 0.4,
        Item::Card(_) => TITLE_H,
        Item::Row(row) => row_layout(sheet, row, width, config_saves).height,
        Item::Action { help, .. } | Item::Link { help, .. } => plain_height(help, width),
        Item::Detected(names, _) => detected_height(names, width),
        Item::BindingFilter => 56.0,
        Item::Binding(_) => MIN_ROW,
        Item::Preview(p) => preview_height(*p),
        Item::Note(text) => 14.0 + wrap(text, 12.5, width, 3).len() as f32 * 18.0,
    }
}

/// Pills of the agents found, wrapped into lines of the card's inner width.
fn detected_lines(names: &[String], width: f32) -> Vec<Vec<(usize, f32)>> {
    let inner = width - 2.0 * PAD_X;
    let mut lines: Vec<Vec<(usize, f32)>> = Vec::new();
    let mut x = 0.0;
    for (i, name) in names.iter().enumerate() {
        let w = tw(name, 12.5) + 36.0;
        match lines.last_mut() {
            Some(line) if x + w <= inner => line.push((i, w)),
            _ => {
                lines.push(vec![(i, w)]);
                x = 0.0;
            }
        }
        x += w + 8.0;
    }
    lines
}

fn detected_height(names: &[String], width: f32) -> f32 {
    if names.is_empty() {
        return MIN_ROW - 6.0;
    }
    28.0 + detected_lines(names, width).len() as f32 * 34.0 + 6.0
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
    let panel = sheet_rect(env.size);
    let [ox, oy, vw, vh] = panel;
    let narrow = vw < NARROW;
    let nav_w = if narrow { RAIL_WIDTH } else { NAV_WIDTH };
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
        alpha: 1.0,
        now: env.now,
        anims: &sheet.anims,
        motion: env.motion,
        scale: env.scale,
        cursor_on: env.cursor_on,
        tip: None,
        rings: sheet.keyboard_focus,
    };
    let base = !out.modal;
    // The sheet floats over the dimmed window: one surface, the navigator and the page divided by
    // a hairline.
    if let Some(scene) = out.scene.as_deref_mut() {
        crate::app::kit::popover_surface(scene, panel, crate::app::kit::Radius::Dialog, c);
    }
    out.shape(
        [ox + nav_w - 1.0, oy, 1.0, vh],
        tokens::line(c.dark),
        [0; 4],
        0.0,
        0.0,
    );

    let sections = sheet.model.sections();
    let searching = !sheet.query.is_empty();

    // Search field: top of the navigator (in the page header when the navigator is a rail).
    let search = if narrow {
        [
            ox + RAIL_WIDTH + 12.0,
            oy + PAGE_PAD_TOP + 30.0,
            (vw - RAIL_WIDTH - 24.0).max(120.0),
            28.0,
        ]
    } else {
        [ox + 10.0, oy + NAV_TOP, nav_w - 20.0, 28.0]
    };
    let search_bg = crate::app::kit::surface_fill(c);
    out.shape(
        search,
        mix(search_bg, c.text, 0.07),
        if sheet.focus == Target::Search {
            c.accent
        } else {
            [0; 4]
        },
        8.0,
        0.0,
    );
    // A magnifier drawn from two shapes: a ring and a handle.
    let glass = [search[0] + 9.0, search[1] + 8.0, 10.0, 10.0];
    out.shape(glass, [0; 4], c.muted, 5.0, 0.0);
    out.stroke(
        [glass[0] + 8.0, glass[1] + 8.0],
        [glass[0] + 12.0, glass[1] + 12.0],
        1.5,
        c.muted,
    );
    out.field_text(
        [search[0] + 28.0, search[1], search[2] - 34.0, search[3]],
        &sheet.query,
        "Search",
        sheet.focus == Target::Search,
        (c.text, c.muted),
        13.0,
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

    // Sections, with a small gap between clusters and a selection that slides.
    let mut ys: Vec<f32> = Vec::new();
    let mut sy = oy + if narrow { NAV_TOP } else { NAV_TOP + 40.0 };
    for (i, sec) in sections.iter().enumerate() {
        if i > 0 && sections[i - 1].cluster != sec.cluster {
            sy += 10.0;
        }
        ys.push(sy);
        sy += NAV_PITCH;
    }
    let row_x = ox + if narrow { 8.0 } else { 10.0 };
    let row_w = nav_w - 2.0 * (row_x - ox);
    if !searching && let Some(&y_now) = ys.get(sheet.section) {
        let y = match out.anim("nav", "selection") {
            Some((from, t)) => {
                let y_from = ys.get(from as usize).copied().unwrap_or(y_now);
                y_from + (y_now - y_from) * t
            }
            None => y_now,
        };
        out.raised([row_x, y, row_w, NAV_ROW], 8.0);
    }
    for (i, sec) in sections.iter().enumerate() {
        let r = [row_x, ys[i], row_w, NAV_ROW];
        let selected = !searching && i == sheet.section;
        if !selected && out.hovered(r) && base {
            out.shape(r, tokens::hover(c.dark), [0; 4], 8.0, 0.0);
        }
        let icon = if narrow { 16.0 } else { 10.0 };
        let ink = if selected {
            c.text
        } else {
            mix(c.text, c.sidebar, 0.25)
        };
        super::draw_extra::section_icon(
            &mut out,
            [r[0] + icon * 0.5 + 2.0, r[1] + 5.0, 20.0, 20.0],
            &sec.id,
            ink,
        );
        if !narrow {
            out.text(
                [r[0] + 36.0, r[1], r[2] - 40.0, r[3]],
                &sec.label,
                if selected {
                    c.text
                } else {
                    mix(c.text, c.sidebar, 0.25)
                },
                13.0,
                selected,
            );
        }
        out.hit(
            r,
            Target::Section(i),
            &sec.label,
            HitKind::Tab,
            "",
            Some(selected),
            base,
        );
    }

    // Page header: the title at the left; back, forward and close as flat small buttons at the
    // right of the same row.
    let col_w = (vw - nav_w - 2.0 * PAGE_PAD_X).max(120.0);
    let cx0 = ox + nav_w + PAGE_PAD_X;
    let cx1 = cx0 + col_w;
    let title_y = oy + PAGE_PAD_TOP;
    let can_back = sheet.cursor > 0;
    let can_fwd = sheet.cursor + 1 < sheet.history.len();
    let close = [cx1 - 24.0, title_y + 2.0, 24.0, 24.0];
    let fwd = [close[0] - 26.0, close[1], 24.0, 24.0];
    let back = [fwd[0] - 24.0, close[1], 24.0, 24.0];
    for (r, glyph, target, label, enabled) in [
        (back, -1, Target::Back, "Back", can_back),
        (fwd, 1, Target::Forward, "Forward", can_fwd),
    ] {
        let ink = if enabled {
            c.text
        } else {
            mix(c.surface, c.text, 0.25)
        };
        if enabled && out.hovered(r) && base {
            out.shape(r, tokens::hover(c.dark), [0; 4], 7.0, 0.0);
        }
        let tip = [r[0] + r[2] * 0.5 - glyph as f32 * 2.0, r[1] + r[3] * 0.5];
        out.chevron(tip, glyph, 4.0, 1.6, ink);
        if enabled {
            out.hit(r, target, label, HitKind::Button, "", None, base);
        }
    }
    if out.hovered(close) && base {
        out.shape(close, tokens::hover(c.dark), [0; 4], 7.0, 0.0);
    }
    let mid = [close[0] + 12.0, close[1] + 12.0];
    for (a, b) in [
        ([mid[0] - 4.0, mid[1] - 4.0], [mid[0] + 4.0, mid[1] + 4.0]),
        ([mid[0] - 4.0, mid[1] + 4.0], [mid[0] + 4.0, mid[1] - 4.0]),
    ] {
        out.stroke(a, b, 1.6, c.muted);
    }
    out.hit(
        close,
        Target::Close,
        "Close settings",
        HitKind::Button,
        "",
        None,
        base,
    );
    let title = if searching {
        "Search results".to_owned()
    } else {
        sections
            .get(sheet.section)
            .map_or("Settings", |s| s.label.as_str())
            .to_owned()
    };
    out.text(
        [cx0, title_y, (back[0] - cx0 - 8.0).max(60.0), 28.0],
        &title,
        c.text,
        17.0,
        true,
    );
    let mut top = title_y + 32.0 + if narrow { 36.0 } else { 0.0 };
    if searching {
        let n = sheet.results.len();
        let subtitle = match n {
            0 => format!("No settings match \u{201c}{}\u{201d}", sheet.query),
            1 => format!("1 setting matches \u{201c}{}\u{201d}", sheet.query),
            n => format!("{n} settings match \u{201c}{}\u{201d}", sheet.query),
        };
        let line = wrap(&subtitle, 11.5, col_w, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text(
            [cx0 + 2.0, top - 4.0, col_w, 16.0],
            &line,
            c.muted,
            11.5,
            false,
        );
        top += 14.0;
    }

    let snack = sheet.notice.is_some() || sheet.undo.is_some();
    // Scrolled rows are clipped a few points above the footer hairline, so a row is never cut
    // mid-glyph against the strip.
    let bottom = oy + vh - FOOTER_H - FOOTER_GAP - if snack { 48.0 } else { 0.0 };
    let items = page_items(sheet, &sections);
    let heights: Vec<f32> = items
        .iter()
        .map(|i| item_height(sheet, i, col_w, env.config_saves))
        .collect();
    let total_h: f32 = heights.iter().sum::<f32>() + 8.0;
    let rows_bottom = bottom;
    let rows_h = rows_bottom - top;
    let (start, frac) = if full {
        (0, 0.0)
    } else {
        scroll_position(&heights, sheet.scroll, sheet.scroll_px, rows_h)
    };
    let offset = heights[..start.min(heights.len())].iter().sum::<f32>() + frac;
    out.clip = (!full).then_some([top, rows_bottom]);
    // The page fades in while a section change is fresh.
    if let Some((from, t)) = out.anim("page", "fade") {
        out.alpha = (from + (1.0 - from) * t).clamp(0.0, 1.0);
    }

    // Prefix sums give every item's place in the content; cards are drawn first, behind rows.
    let mut tops: Vec<f32> = Vec::with_capacity(items.len());
    let mut acc = 0.0;
    for h in &heights {
        tops.push(acc);
        acc += h;
    }
    let y_of = |i: usize| top - offset + tops[i];
    let mut i = 0;
    while i < items.len() {
        if let Item::Card(_) = items[i] {
            let mut j = i + 1;
            while j < items.len() && !matches!(items[j], Item::Card(_) | Item::Note(_)) {
                j += 1;
            }
            if j > i + 1 {
                let y0 = y_of(i + 1);
                let h: f32 = heights[i + 1..j].iter().sum();
                out.card([cx0, y0, col_w, h], c.surface, CARD_R);
            }
            i = j;
        } else {
            i += 1;
        }
    }

    #[cfg(test)]
    let mut whole = 0usize;
    let mut previous_in_card = false;
    for (n, item) in items.iter().enumerate() {
        let y = y_of(n);
        let h = heights[n];
        let in_view = !(y + h <= top - 1.0 || y >= rows_bottom + 1.0);
        let body = !matches!(item, Item::Card(_) | Item::Note(_));
        if in_view || full {
            match item {
                Item::Card(title) if title.is_empty() => {}
                Item::Card(title) => {
                    out.text(
                        [cx0 + 2.0, y + 10.0, col_w, 18.0],
                        title,
                        c.muted,
                        11.5,
                        true,
                    );
                }
                Item::Row(row) => {
                    let layout = row_layout(sheet, row, col_w, env.config_saves);
                    out.row_rects.push([cx0, y, col_w, h]);
                    if previous_in_card {
                        hairline(&mut out, cx0, y, col_w);
                    }
                    draw_row(&mut out, sheet, row, &layout, [cx0, y, col_w, h], env);
                }
                Item::Action {
                    action,
                    title,
                    help,
                    button,
                } => {
                    if previous_in_card {
                        hairline(&mut out, cx0, y, col_w);
                    }
                    let bw = (tw(button, 13.0) + 36.0).max(96.0);
                    let r = [cx0 + col_w - PAD_X - bw, y + (h - CTL_H) * 0.5, bw, CTL_H];
                    plain_text(&mut out, [cx0, y, col_w, h], title, help, bw + 12.0);
                    // Nothing to reset: the button is shown but not available.
                    let anything = sheet
                        .model
                        .settings
                        .iter()
                        .any(|s| s.changed && !s.consent && s.ctl != Ctl::ReadOnly);
                    if *action == ConfigAction::ResetAll && !anything && base {
                        out.disabled_button(r, button, Target::Config(*action));
                    } else {
                        grey_button(&mut out, r, button, Target::Config(*action), button, base);
                    }
                }
                Item::Link {
                    title,
                    help,
                    section,
                } => {
                    if previous_in_card {
                        hairline(&mut out, cx0, y, col_w);
                    }
                    let r = [
                        cx0 + col_w - PAD_X - 130.0,
                        y + (h - CTL_H) * 0.5,
                        130.0,
                        CTL_H,
                    ];
                    plain_text(&mut out, [cx0, y, col_w, h], title, help, 142.0);
                    grey_button(
                        &mut out,
                        r,
                        "Open page",
                        Target::Link(section.clone()),
                        title,
                        base,
                    );
                }
                Item::Detected(names, loading) => {
                    hairline(&mut out, cx0, y, col_w);
                    if names.is_empty() {
                        let text = if *loading {
                            "Looking for agent programs\u{2026}"
                        } else {
                            "No agent programs found on this machine yet."
                        };
                        out.text(
                            [cx0 + PAD_X, y, col_w - 2.0 * PAD_X, h],
                            text,
                            c.muted,
                            12.0,
                            false,
                        );
                    } else {
                        out.text(
                            [cx0 + PAD_X, y + 8.0, col_w - 2.0 * PAD_X, 16.0],
                            "Found on this machine",
                            c.muted,
                            11.5,
                            false,
                        );
                        let mut py = y + 28.0;
                        for line in detected_lines(names, col_w) {
                            let mut px = cx0 + PAD_X;
                            for (i, w) in line {
                                let pill = [px, py, w, 26.0];
                                out.shape(pill, mix(c.surface, c.accent, 0.12), [0; 4], 13.0, 0.0);
                                out.shape(
                                    [px + 11.0, py + 9.0, 8.0, 8.0],
                                    c.accent,
                                    [0; 4],
                                    4.0,
                                    0.0,
                                );
                                out.text(
                                    [px + 26.0, py, w - 26.0, 26.0],
                                    &names[i],
                                    c.text,
                                    12.5,
                                    false,
                                );
                                px += w + 8.0;
                            }
                            py += 34.0;
                        }
                        out.notes
                            .push(format!("Agents found: {}", names.join(", ")));
                    }
                }
                Item::BindingFilter => {
                    let field = [cx0 + PAD_X, y + 10.0, col_w - 2.0 * PAD_X, 36.0];
                    out.shape(
                        field,
                        mix(c.surface, c.text, 0.06),
                        if sheet.focus == Target::BindingFilter {
                            c.accent
                        } else {
                            [0; 4]
                        },
                        9.0,
                        0.0,
                    );
                    out.field_text(
                        [field[0] + 14.0, field[1], field[2] - 28.0, field[3]],
                        &sheet.binding_filter,
                        "Filter shortcuts",
                        sheet.focus == Target::BindingFilter,
                        (c.text, c.muted),
                        13.0,
                    );
                    out.hit(
                        field,
                        Target::BindingFilter,
                        "Filter shortcuts",
                        HitKind::TextInput,
                        &sheet.binding_filter,
                        None,
                        base,
                    );
                }
                Item::Binding(b) => {
                    hairline(&mut out, cx0, y, col_w);
                    draw_binding(&mut out, sheet, b, [cx0, y, col_w, h], base);
                }
                Item::Preview(p) => {
                    if previous_in_card {
                        hairline(&mut out, cx0, y, col_w);
                    }
                    super::draw_extra::draw_preview(
                        &mut out,
                        sheet,
                        *p,
                        [cx0 + PAD_X, y + 10.0, col_w - 2.0 * PAD_X, h - 20.0],
                    );
                }
                Item::Note(text) => {
                    for (k, line) in wrap(text, 12.5, col_w, 3).iter().enumerate() {
                        out.text(
                            [cx0 + 6.0, y + 8.0 + k as f32 * 18.0, col_w, 18.0],
                            line,
                            c.muted,
                            12.5,
                            false,
                        );
                    }
                }
            }
        }
        #[cfg(test)]
        if y >= top - 0.5 && y + h <= rows_bottom + 0.5 {
            whole += 1;
        }
        previous_in_card = body;
        if matches!(item, Item::Card(_)) {
            previous_in_card = false;
        }
    }
    out.alpha = 1.0;
    out.clip = None;
    // A thin overlay scrollbar, only while the page is being scrolled.
    if total_h > rows_h + 0.5
        && !full
        && let Some((_, t)) = out.anim("scroll", "thumb")
    {
        let track_h = rows_h - 8.0;
        let thumb_h = (track_h * rows_h / total_h).max(24.0);
        let at = offset / (total_h - rows_h).max(1.0);
        let ty = top + 4.0 + (track_h - thumb_h) * at.clamp(0.0, 1.0);
        let mut ink = mix(c.surface, c.text, 0.45);
        ink[3] = (200.0 * (1.0 - t)) as u8;
        out.shape(
            [(cx1 + 6.0).min(ox + vw - 8.0), ty, 4.0, thumb_h],
            ink,
            [0; 4],
            2.0,
            0.0,
        );
    }

    // The strip under the page: where changes are saved, and the switch for setting names.
    let foot_y = oy + vh - FOOTER_H;
    out.shape(
        [ox + nav_w, foot_y, vw - nav_w, 1.0],
        tokens::line(c.dark),
        [0; 4],
        0.0,
        0.0,
    );
    // Portable settings (Core's `client` scope: themes, fonts, cursor, motion, bell and pointer
    // behaviour) go to the config file; the rest to the app data. A capture, a test or an older
    // service writes no config file, and the line says so instead.
    let saves = if env.config_saves {
        "Changes apply at once. Look-and-feel settings save to your config file; the rest to Seyal's app data."
    } else {
        "Changes apply at once. This window does not save to a config file."
    };
    let names = [cx1 - 30.0, foot_y + 8.0, 30.0, 18.0];
    let label = "Setting names";
    let label_w = tw(label, 11.0) + 6.0;
    let label_rect = [names[0] - 8.0 - label_w, foot_y, label_w, FOOTER_H - 2.0];
    out.text_aligned(label_rect, label, c.muted, 11.0, false, 2);
    draw_toggle(
        &mut out,
        names,
        sheet.show_names,
        "names",
        Target::Names,
        "Show setting names",
        base,
    );
    let note_w = (label_rect[0] - cx0 - 12.0).max(0.0);
    // The note wraps to the strip (two lines at most) and is never cut short.
    if note_w > 120.0 {
        let lines = wrap(saves, 11.0, note_w, 2);
        let top = foot_y + (FOOTER_H - 2.0 - lines.len() as f32 * 13.0) * 0.5;
        for (i, line) in lines.iter().enumerate() {
            out.text(
                [cx0 + 2.0, top + i as f32 * 13.0, note_w, 13.0],
                line,
                c.muted,
                11.0,
                false,
            );
        }
    }
    out.notes.push(saves.to_owned());

    // Notice and Undo float over the bottom of the page.
    if snack {
        let bar = [cx0, oy + vh - FOOTER_H - 44.0, col_w, 40.0];
        out.shape(bar, c.surface, mix(c.surface, c.text, 0.1), 20.0, 12.0);
        let mut text_w = bar[2] - 28.0;
        if sheet.undo.is_some() {
            let undo = [bar[0] + bar[2] - 12.0 - 80.0, bar[1] + 5.0, 80.0, 30.0];
            grey_button(&mut out, undo, "Undo", Target::Undo, "Undo", base);
            text_w -= 92.0;
        }
        if let Some(n) = &sheet.notice {
            let line = wrap(n, 12.5, text_w, 1)
                .into_iter()
                .next()
                .unwrap_or_default();
            out.text(
                [bar[0] + 16.0, bar[1], text_w, bar[3]],
                &line,
                c.text,
                12.5,
                false,
            );
        }
    }

    // Popups.
    if let Some(popup) = &sheet.popup {
        draw_popup(&mut out, sheet, popup, panel);
    }
    if let Some(n) = &sheet.notice {
        out.notes.push(n.clone());
    }
    if let Some((rect, text)) = out.tip.take() {
        super::draw_extra::tooltip(&mut out, rect, &text, panel);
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
        rows_area: [cx0, top, col_w, rows_bottom - top],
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

fn hairline(out: &mut Out, x: f32, y: f32, w: f32) {
    let c = out.c;
    out.shape(
        [x + PAD_X, y, w - 2.0 * PAD_X, 1.0],
        mix(c.surface, c.text, 0.08),
        [0; 4],
        0.0,
        0.0,
    );
}

/// Title and help of a simple row, leaving `right` points free at the right.
fn plain_text(out: &mut Out, rect: UiRect, title: &str, help: &str, right: f32) {
    let c = out.c;
    let w = rect[2] - 2.0 * PAD_X - right;
    out.text(
        [rect[0] + PAD_X, rect[1] + 11.0, w, 17.0],
        title,
        c.text,
        13.0,
        false,
    );
    for (i, line) in wrap(help, 11.0, w, 3).iter().enumerate() {
        out.text(
            [rect[0] + PAD_X, rect[1] + 28.0 + i as f32 * 14.0, w, 14.0],
            line,
            c.muted,
            11.0,
            false,
        );
    }
}

pub(super) fn integration_name(kind: &str) -> String {
    let mut c = kind.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn draw_binding(
    out: &mut Out,
    sheet: &SettingsSheet,
    b: &super::model::Binding,
    rect: UiRect,
    active: bool,
) {
    let c = out.c;
    let index = sheet
        .bindings
        .iter()
        .position(|x| x.chord == b.chord && x.context == b.context && x.action == b.action)
        .unwrap_or(0);
    let recording = sheet.recording_binding(index);
    let w = rect[2] - 2.0 * PAD_X - 140.0;
    out.text(
        [rect[0] + PAD_X, rect[1], w, rect[3]],
        &b.title,
        c.text,
        14.0,
        false,
    );
    let button = [
        rect[0] + rect[2] - PAD_X - 130.0,
        rect[1] + (rect[3] - CTL_H) * 0.5,
        130.0,
        CTL_H,
    ];
    let label = if recording {
        "Press keys…".to_owned()
    } else {
        super::rows::pretty_chord(&b.chord)
    };
    super::rows::record_button(
        out,
        button,
        &label,
        recording,
        Target::RecordBinding(index),
        &format!(
            "{}: record a new shortcut, now {}",
            b.title,
            super::rows::pretty_chord(&b.chord)
        ),
        active,
    );
}

fn preview_height(p: Preview) -> f32 {
    match p {
        Preview::Font => 128.0,
        Preview::Cursor => 84.0,
        Preview::Signals => 176.0,
    }
}

fn draw_row(
    out: &mut Out,
    sheet: &SettingsSheet,
    row: &Row,
    layout: &RowLayout,
    rect: UiRect,
    env: &Env,
) {
    let c = out.c;
    let [x, y, w, h] = rect;
    let base = !out.modal;
    #[cfg(test)]
    let n = out.row_rects.len() - 1;
    let tx = x + PAD_X;
    let text_w = layout.text_w;
    for (i, line) in layout.title.iter().enumerate() {
        out.text(
            [tx, y + 11.0 + i as f32 * 17.0, text_w, 17.0],
            line,
            c.text,
            13.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "title",
        [tx, y + 11.0, text_w, layout.title.len() as f32 * 17.0],
    ));
    for (i, line) in layout.help.iter().enumerate() {
        out.text(
            [tx, y + layout.help_y + i as f32 * 14.0, text_w, 14.0],
            line,
            c.muted,
            11.0,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "help",
        [
            tx,
            y + layout.help_y,
            text_w,
            layout.help.len() as f32 * 14.0,
        ],
    ));
    let members: Vec<&super::model::Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let first = members[0];
    for (i, line) in layout.caption.iter().enumerate() {
        out.text(
            [tx, y + layout.caption_y + i as f32 * 13.0, text_w, 13.0],
            line,
            caption_color(&c),
            10.5,
            false,
        );
    }
    #[cfg(test)]
    out.parts.push((
        n,
        "caption",
        [
            tx,
            y + layout.caption_y,
            text_w,
            layout.caption.len() as f32 * 13.0,
        ],
    ));
    let described_from = out.hits.len();
    for (s, r) in members.iter().zip(&layout.controls) {
        let rect = [x + r[0], y + r[1], r[2], r[3]];
        #[cfg(test)]
        out.parts.push((n, "control", rect));
        super::rows::draw_control(out, sheet, s, rect, members.len() > 1, base);
    }
    let mut description = row.help.clone();
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && first.value == false {
        description = format!("{description} If you turn it on: {}", first.consequence);
    }
    for hit in &mut out.hits[described_from..] {
        hit.description.clone_from(&description);
    }
    // A changed row carries a small accent dot. Reset and copy sit left of the control and show
    // only while the row is hovered or one of them has focus; both stay in the tab order.
    let any_changed = members.iter().any(|s| s.changed && s.ctl != Ctl::ReadOnly);
    let row_hover = out.hovered([x, y, w, h]) && base;
    let slots_top = y + layout.slots_y;
    let mut slot_x = x + layout.slots_x;
    let slot_focus =
        matches!(&out.focus, Target::Reset(k) | Target::CopyToml(k) if *k == first.key);
    if (row_hover || slot_focus) && (any_changed || !first.file_only) {
        // The buttons may overlap the end of the text column: they sit on the card's own fill.
        let width =
            if any_changed { RESET_W } else { 0.0 } + if first.file_only { 0.0 } else { COPY_W };
        out.shape(
            [slot_x - 4.0, slots_top - 1.0, width + 8.0, 24.0],
            c.surface,
            [0; 4],
            6.0,
            0.0,
        );
    }
    if any_changed {
        let dot = [x + 4.0, y + 11.0 + 5.0, 5.0, 5.0];
        out.shape(dot, c.accent, [0; 4], 2.5, 0.0);
        let reset = [slot_x, slots_top, RESET_W, 22.0];
        slot_x += RESET_W;
        let target = Target::Reset(first.key.clone());
        if row_hover || out.focus == target {
            out.text_aligned(
                reset,
                "Reset",
                readable(c.accent, c.surface, c.text),
                11.0,
                true,
                1,
            );
        }
        #[cfg(test)]
        out.parts.push((n, "status", reset));
        out.hit(
            reset,
            target,
            &format!("Reset {}", row.title),
            HitKind::Button,
            "",
            None,
            base,
        );
    }
    // A config-file-only row already has its own "Copy TOML" button.
    if !first.file_only {
        let copy = [slot_x, slots_top, COPY_W, 22.0];
        let copy_focus = out.focus == Target::CopyToml(first.key.clone());
        if row_hover || copy_focus {
            // Two overlapped squares.
            let ink = readable(c.muted, c.surface, c.text);
            out.shape(
                [copy[0] + 5.0, copy[1] + 4.0, 9.0, 10.0],
                [0; 4],
                ink,
                2.5,
                0.0,
            );
            out.shape(
                [copy[0] + 8.0, copy[1] + 7.0, 9.0, 10.0],
                c.surface,
                ink,
                2.5,
                0.0,
            );
        }
        out.hit(
            copy,
            Target::CopyToml(first.key.clone()),
            &format!("Copy {} as TOML", row.title),
            HitKind::Button,
            &first.toml(),
            None,
            base,
        );
        if out.hovered(copy) && base {
            out.tip = Some((copy, first.toml()));
        }
    } else if out.hovered([x, y, w, h]) && base && layout.help_cut {
        out.tip = Some(([tx, y, text_w, h], row.help.clone()));
    }
    if layout.help_cut && out.hovered([tx, y, text_w, h]) && base && out.tip.is_none() {
        out.tip = Some(([tx, y, text_w, h], row.help.clone()));
    }
    let _ = env;
    // The consequence of turning a consent setting on.
    if !first.consequence.is_empty() && first.ctl == Ctl::Toggle && first.value == false {
        let lines = super::rows::consequence_lines(&first.consequence, w);
        let bh = 22.0 + lines.len() as f32 * 18.0;
        consent_box(
            out,
            &first.consequence,
            [x + PAD_X, y + h - bh - 14.0, w - 2.0 * PAD_X, bh],
        );
    }
}
