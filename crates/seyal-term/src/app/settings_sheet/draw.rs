//! Layout, drawing and hit targets of the settings sheet. One pass builds all three: drawing
//! writes into the scene when there is one, and every interactive control is recorded as a [`Hit`]
//! in tab order, so the pixels, the pointer, the keyboard and the accessibility tree agree.

use serde_json::Value;

use super::draw_extra::{draw_keyboard, draw_popup, draw_signal_preview};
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
    pub panel: UiRect,
    /// Rows drawn from the scroll position, and how many exist.
    pub visible: usize,
    pub total: usize,
}

fn contains(r: UiRect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// Estimated advance of proportional UI text.
pub(super) fn tw(s: &str, size: f32) -> f32 {
    s.chars().count() as f32 * size * 0.54
}

pub(super) fn wrap(text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let per_line = (width / (size * 0.54)).floor().max(8.0) as usize;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > per_line {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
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
}

impl Out<'_> {
    pub(super) fn shape(
        &mut self,
        rect: UiRect,
        fill: UiColor,
        border: UiColor,
        radius: f32,
        shadow: f32,
    ) {
        if let Some(scene) = self.scene.as_deref_mut()
            && rect[2] > 0.0
            && rect[3] > 0.0
        {
            scene.shape(UiShape {
                rect,
                fill,
                border,
                radii: [radius.min(rect[2].min(rect[3]) * 0.5); 4],
                shadow,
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
        if let Some(scene) = self.scene.as_deref_mut()
            && rect[2] > 0.0
            && rect[3] > 0.0
            && !s.is_empty()
        {
            scene.text(UiText {
                rect,
                text: s
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect(),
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
        Ctl::Font => (tw(fonts_label, 13.0) + 48.0).clamp(180.0, 260.0),
        Ctl::Stepper => 150.0,
        Ctl::Swatch if s.key == "ui.workspace_colors" => 4.0 * 36.0,
        Ctl::Swatch if in_group => 28.0 + 8.0 + tw(&s.label, 13.0) + 14.0,
        Ctl::Swatch => 36.0 + 140.0,
        Ctl::Text | Ctl::ReadOnly => 240.0,
    }
}

fn row_controls_width(sheet: &SettingsSheet, row: &Row) -> f32 {
    row.members
        .iter()
        .map(|&m| {
            control_width(
                &sheet.model.settings[m],
                row.members.len() > 1,
                &sheet.font_label(),
            ) + 10.0
        })
        .sum()
}

fn row_height(sheet: &SettingsSheet, row: &Row, text_w: f32, width: f32) -> f32 {
    let help = wrap(&row.help, 13.0, text_w, 3).len() as f32;
    let left = 10.0 + 22.0 + help * 17.0 + 18.0 + 8.0;
    let right = 12.0 + CTL_H + 4.0 + 20.0 + 8.0;
    let mut h = left.max(right);
    if let Some(&m) = row.members.first() {
        let s = &sheet.model.settings[m];
        if !s.consequence.is_empty() && s.ctl == Ctl::Toggle && s.value == false {
            h += 14.0 + wrap(&s.consequence, 13.0, width - 40.0, 4).len() as f32 * 18.0 + 22.0;
        }
        if s.key == "ui.pane_signals" {
            h += 176.0;
        }
    }
    h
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
    }

    // Rows from the scroll position, whole rows only.
    let keyboard_section = sections
        .get(sheet.section)
        .is_some_and(|s| s.0 == "keyboard")
        && sheet.query.is_empty();
    let mut y = top;
    let mut drawn = 0usize;
    let start = sheet.scroll.min(items.len().saturating_sub(1));
    let width = cx1 - cx0;
    // Leave room for the "more below" pill only when rows do not all fit.
    let needed: f32 = items
        .iter()
        .skip(start)
        .map(|item| match item {
            Item::Heading(_) => 34.0,
            Item::Row(row) => {
                let cw = row_controls_width(sheet, row);
                row_height(sheet, row, (width - cw - 32.0).max(220.0), width)
            }
        })
        .sum();
    let rows_bottom = if top + needed <= bottom {
        bottom
    } else {
        bottom - 40.0
    };
    for item in items.iter().skip(start) {
        match item {
            Item::Heading(prefix) => {
                if y + 34.0 > rows_bottom {
                    break;
                }
                out.text([cx0, y + 8.0, width, 22.0], prefix, c.muted, 12.0, true);
                y += 34.0;
            }
            Item::Row(row) => {
                let cw = row_controls_width(sheet, row);
                let text_w = (width - cw - 32.0).max(220.0);
                let rh = row_height(sheet, row, text_w, width);
                if y + rh > rows_bottom && drawn > 0 {
                    break;
                }
                draw_row(&mut out, sheet, env, row, [cx0, y, width, rh], text_w, cw);
                y += rh;
            }
        }
        drawn += 1;
    }
    if keyboard_section {
        draw_keyboard(&mut out, env.bindings, [cx0, top, width, bottom - top]);
    }

    if start + drawn < items.len() {
        let more = items.len() - start - drawn;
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
            "Changes apply immediately. Visual settings are saved to your config file.".to_owned()
        } else {
            "Changes apply immediately. This window is not saving to a config file.".to_owned()
        }
    });
    let foot_y = bottom + 1.0;
    let mut notice_w = cx1 - cx0 - 280.0;
    if sheet.undo.is_some() {
        let undo = [cx0 + notice_w - 70.0, foot_y + 10.0, 70.0, 32.0];
        out.button(undo, "Undo", Target::Undo, false, base);
        notice_w -= 80.0;
    }
    out.text(
        [cx0, foot_y, notice_w, FOOT - 1.0],
        &notice,
        c.muted,
        12.5,
        false,
    );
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
        hits: out.hits,
        panel,
        visible: drawn,
        total: items.len(),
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

fn draw_row(
    out: &mut Out,
    sheet: &SettingsSheet,
    env: &Env,
    row: &Row,
    rect: UiRect,
    text_w: f32,
    cw: f32,
) {
    let c = out.c;
    let [x, y, w, h] = rect;
    let base = !out.modal;
    out.shape([x, y + h - 1.0, w, 1.0], c.border, [0; 4], 0.0, 0.0);
    out.text([x, y + 10.0, text_w, 22.0], &row.title, c.text, 15.0, true);
    let lines = wrap(&row.help, 13.0, text_w, 3);
    for (i, line) in lines.iter().enumerate() {
        out.text(
            [x, y + 33.0 + i as f32 * 17.0, text_w, 17.0],
            line,
            c.muted,
            13.0,
            false,
        );
    }
    let members: Vec<&Setting> = row
        .members
        .iter()
        .map(|&m| &sheet.model.settings[m])
        .collect();
    let first = members[0];
    let caption_y = y + 33.0 + lines.len() as f32 * 17.0 + 1.0;
    let saved = saved_to(first, env.config_saves);
    let caption = if sheet.show_names {
        let names: Vec<String> = members.iter().map(|s| s.file_name()).collect();
        format!("{} · {saved}", names.join(", "))
    } else {
        saved.to_owned()
    };
    out.text(
        [x, caption_y, text_w, 18.0],
        &caption,
        caption_color(&c),
        11.5,
        false,
    );

    // Controls, right-aligned.
    let described_from = out.hits.len();
    let mut cx = x + w - cw + 10.0;
    for s in &members {
        let width = control_width(s, members.len() > 1, &sheet.font_label());
        draw_control(
            out,
            sheet,
            s,
            [cx, y + 12.0, width, CTL_H],
            members.len() > 1,
            base,
        );
        cx += width + 10.0;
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
    let sy = y + 12.0 + CTL_H + 4.0;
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
        let lines = wrap(&first.consequence, 13.0, w - 40.0, 4);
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
            let t = if i == 0 {
                format!("If you turn it on: {line}")
            } else {
                line.clone()
            };
            out.text(
                [x + 14.0, below + 11.0 + i as f32 * 18.0, w - 28.0, 18.0],
                &t,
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
