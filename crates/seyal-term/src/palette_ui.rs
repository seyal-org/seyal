//! Drawing and hit-testing of the command palette's list: grouped rows with right-aligned key
//! caps, greyed unavailable rows with their reason, the empty and no-result states, and the
//! footer with the Show advanced switch. Child of `popover` so it shares its drawing helpers.

use serde_json::Value;

use super::{
    CLEAR, Colors, GUTTER, MARGIN, PAD, UiColor, UiRect, UiScene, UiText, column, inset,
    paint_text, shape, text,
};
use crate::app::App;

pub(super) const WIDTH: f32 = 660.0;
const TOP: f32 = 64.0;
const SEARCH: f32 = 34.0;
const HEAD: f32 = SEARCH + 24.0;
const ROW: f32 = 30.0;
const SECTION: f32 = 26.0;
const FOOT: f32 = 40.0;
const NOTICE: f32 = 78.0;
const BUTTON: f32 = 30.0;
const CHIP: f32 = 22.0;

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    Section(String),
    Row(usize),
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Section(_) => SECTION,
            Line::Row(_) => ROW,
        }
    }
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Hit {
    Row(usize),
    Advanced,
    IncludeAdvanced,
}

pub(super) struct Layout {
    pub panel: UiRect,
    pub input: UiRect,
    pub notice: Option<UiRect>,
    pub include_button: Option<UiRect>,
    pub rows: Vec<(usize, UiRect)>,
    pub sections: Vec<(String, UiRect)>,
    pub footer: UiRect,
    pub toggle: UiRect,
}

fn lines(app: &App) -> Vec<Line> {
    let mut out = Vec::new();
    let mut section: Option<&str> = None;
    for (i, row) in app.filtered.iter().enumerate() {
        let own = row["section"].as_str().unwrap_or("");
        if section != Some(own) {
            section = Some(own);
            if !own.is_empty() {
                out.push(Line::Section(own.to_owned()));
            }
        }
        out.push(Line::Row(i));
    }
    out
}

/// The first line to draw so that line `selected` is visible in `room`: from the top while it
/// fits, otherwise the window ends at the selected row.
fn first_line(lines: &[Line], selected: usize, room: f32) -> usize {
    let Some(at) = lines.iter().position(|l| *l == Line::Row(selected)) else {
        return 0;
    };
    let mut first = at;
    let mut used = lines[at].height();
    while first > 0 && used + lines[first - 1].height() <= room {
        first -= 1;
        used += lines[first].height();
    }
    if first <= 1 && lines[..first].iter().all(|l| matches!(l, Line::Section(_))) {
        first = 0;
    }
    first
}

/// A search that found nothing.
fn no_results(app: &App) -> bool {
    app.filtered.is_empty()
        && !app.query.trim().is_empty()
        && !app.palette_pending
        && app.form_prep.is_none()
}

/// Nothing to show yet and the answer is on its way.
fn searching(app: &App) -> bool {
    app.filtered.is_empty() && (app.palette_pending || app.form_prep.is_some())
}

fn has_notice(app: &App) -> bool {
    no_results(app)
        || searching(app)
        || app
            .filtered
            .first()
            .is_some_and(|r| r["section"] == "Popular")
}

pub(super) fn layout(app: &App, width: f32, height: f32) -> Layout {
    let w = (width - 2.0 * MARGIN).clamp(0.0, WIDTH);
    let x = (width - w) * 0.5;
    let top = TOP.min((height * 0.1).max(MARGIN));
    let room_total = (height - top - MARGIN).max(HEAD + FOOT);
    let notice = has_notice(app);
    let notice_h = if notice { NOTICE } else { 0.0 };
    let button_h = if no_results(app) && !app.palette_advanced {
        BUTTON + 12.0
    } else {
        0.0
    };
    let room = (room_total - HEAD - FOOT - notice_h - button_h - 8.0).max(ROW);
    let all = lines(app);
    let first = first_line(&all, app.selected, room);
    let mut y = top + HEAD + notice_h + button_h;
    let mut rows = Vec::new();
    let mut sections = Vec::new();
    let mut used = 0.0;
    for line in all.iter().skip(first) {
        if used + line.height() > room {
            break;
        }
        let rect = [x + 6.0, y, w - 12.0, line.height()];
        match line {
            Line::Section(name) => sections.push((name.clone(), rect)),
            Line::Row(i) => rows.push((*i, rect)),
        }
        y += line.height();
        used += line.height();
    }
    let body_end =
        y.max(top + HEAD + notice_h + button_h + if app.filtered.is_empty() { 0.0 } else { 4.0 });
    let footer = [x, body_end + 6.0, w, FOOT];
    let panel = [x, top, w, footer[1] + FOOT - top];
    Layout {
        panel,
        input: [x + 12.0, top + 12.0, w - 24.0, SEARCH],
        notice: notice.then_some([x, top + HEAD, w, NOTICE]),
        include_button: (button_h > 0.0).then_some([
            x + (w - 210.0) * 0.5,
            top + HEAD + notice_h,
            210.0,
            BUTTON,
        ]),
        rows,
        sections,
        footer,
        toggle: [
            x + w - 14.0 - 36.0,
            footer[1] + (FOOT - 20.0) * 0.5,
            36.0,
            20.0,
        ],
    }
}

pub(super) fn hit(
    app: &App,
    width: f32,
    height: f32,
    pointer: crate::app::scene::Point,
) -> Option<Hit> {
    let l = layout(app, width, height);
    let inside = |r: UiRect| crate::app::scene::contains(r, pointer);
    if inside(l.toggle) {
        return Some(Hit::Advanced);
    }
    if l.include_button.is_some_and(inside) {
        return Some(Hit::IncludeAdvanced);
    }
    l.rows
        .iter()
        .find(|(i, r)| inside(*r) && app.filtered[*i]["available"] != false)
        .map(|(i, _)| Hit::Row(*i))
}

fn key_caps(
    scene: &mut UiScene,
    right: f32,
    y: f32,
    caps: &[String],
    colors: &Colors,
    muted: UiColor,
) {
    let mut x = right;
    for cap in caps.iter().rev() {
        let wide = cap.chars().count() > 1;
        let w = if wide {
            10.0 + 7.0 * cap.chars().count() as f32
        } else {
            CHIP
        };
        x -= w;
        shape(
            scene,
            [x, y + (ROW - CHIP) * 0.5, w, CHIP],
            colors.inset,
            colors.border,
            6.0,
            0.0,
        );
        paint_text(
            scene,
            UiText {
                rect: [x, y + (ROW - CHIP) * 0.5, w, CHIP],
                text: cap.clone(),
                color: muted,
                size: 12.0,
                align_center: true,
                ..Default::default()
            },
        );
        x -= 4.0;
    }
}

fn draw_row(scene: &mut UiScene, rect: UiRect, row: &Value, selected: bool, colors: &Colors) {
    let available = row["available"] != false;
    if selected {
        scene.shape(crate::app::tokens::menu_lens_shape(
            rect,
            9.0,
            colors.accent,
        ));
    }
    let caps: Vec<String> = row["chips"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let caps_width: f32 = caps
        .iter()
        .map(|c| {
            if c.chars().count() > 1 {
                14.0 + 7.0 * c.chars().count() as f32
            } else {
                26.0
            }
        })
        .sum();
    let label = inset(rect, GUTTER, 0.0);
    let title_w = (label[2] * 0.36).min(230.0);
    let title_color = if selected {
        crate::app::tokens::ON_LENS
    } else if available {
        colors.primary
    } else {
        colors.muted
    };
    text(
        scene,
        column(label, 0.0, title_w),
        row["title"].as_str().unwrap_or(""),
        title_color,
        14.0,
        true,
    );
    let described = if available {
        row["description"].as_str().unwrap_or("").to_owned()
    } else {
        format!(
            "Unavailable: {}.",
            row["reason"].as_str().unwrap_or("not possible right now")
        )
    };
    text(
        scene,
        column(
            label,
            title_w + GUTTER,
            (label[2] - title_w - GUTTER - caps_width - 8.0).max(0.0),
        ),
        described,
        if selected {
            crate::app::tokens::ON_LENS_MUTED
        } else {
            colors.muted
        },
        13.0,
        false,
    );
    key_caps(
        scene,
        rect[0] + rect[2] - 8.0,
        rect[1],
        &caps,
        colors,
        if selected {
            crate::app::tokens::ON_LENS_MUTED
        } else {
            colors.muted
        },
    );
}

fn draw_toggle(scene: &mut UiScene, rect: UiRect, on: bool, colors: &Colors) {
    let fill = if on { colors.blue } else { colors.border };
    shape(scene, rect, fill, CLEAR, 10.0, 0.0);
    let knob = if on {
        rect[0] + rect[2] - 18.0
    } else {
        rect[0] + 2.0
    };
    shape(
        scene,
        [knob, rect[1] + 2.0, 16.0, 16.0],
        [255; 4],
        CLEAR,
        8.0,
        0.0,
    );
}

fn hint(scene: &mut UiScene, x: f32, y: f32, cap: &str, label: &str, colors: &Colors) -> f32 {
    let cap_w = 10.0 + 7.0 * cap.chars().count() as f32;
    shape(
        scene,
        [x, y + 9.0, cap_w, 22.0],
        colors.inset,
        colors.border,
        6.0,
        0.0,
    );
    paint_text(
        scene,
        UiText {
            rect: [x, y + 9.0, cap_w, 22.0],
            text: cap.into(),
            color: colors.muted,
            size: 12.0,
            align_center: true,
            ..Default::default()
        },
    );
    let label_w = 8.0 * label.chars().count() as f32;
    text(
        scene,
        [x + cap_w + 6.0, y + 9.0, label_w, 22.0],
        label,
        colors.muted,
        13.0,
        false,
    );
    cap_w + 6.0 + label_w + 14.0
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let l = layout(app, width, height);
    shape(scene, l.panel, colors.surface, colors.border, 14.0, 22.0);
    // Search field with its focus ring.
    shape(scene, l.input, colors.inset, colors.blue, 9.0, 0.0);
    let field = inset(l.input, GUTTER, 0.0);
    let value = format!("{}{}", app.query, app.preedit);
    if value.is_empty() {
        text(
            scene,
            column(field, 2.0, field[2]),
            "Type a command, setting or pane name",
            colors.muted,
            15.0,
            false,
        );
    }
    paint_text(
        scene,
        UiText {
            rect: field,
            text: value,
            color: colors.primary,
            size: 15.0,
            caret: true,
            ..Default::default()
        },
    );
    if let Some(n) = l.notice {
        let (title, sub) = if searching(app) {
            (
                if app.form_prep.is_some() {
                    "Loading\u{2026}"
                } else {
                    "Searching\u{2026}"
                }
                .to_owned(),
                "",
            )
        } else if no_results(app) {
            (
                format!("No commands match \u{201c}{}\u{201d}", app.query.trim()),
                if app.palette_advanced {
                    "Check the spelling, or try fewer words."
                } else {
                    "Check the spelling, or include advanced commands."
                },
            )
        } else {
            (
                "Nothing here yet".to_owned(),
                "Commands you run will appear under Recent. Try one of these.",
            )
        };
        paint_text(
            scene,
            UiText {
                rect: [n[0], n[1] + 14.0, n[2], 24.0],
                text: title,
                color: colors.primary,
                size: 16.0,
                weight: true,
                align_center: true,
                ..Default::default()
            },
        );
        paint_text(
            scene,
            UiText {
                rect: [n[0], n[1] + 42.0, n[2], 20.0],
                text: sub.into(),
                color: colors.muted,
                size: 13.0,
                align_center: true,
                ..Default::default()
            },
        );
    }
    if let Some(b) = l.include_button {
        shape(scene, b, colors.inset, colors.border, 8.0, 0.0);
        paint_text(
            scene,
            UiText {
                rect: b,
                text: "Include advanced commands".into(),
                color: colors.primary,
                size: 13.0,
                align_center: true,
                ..Default::default()
            },
        );
    }
    for (name, rect) in &l.sections {
        text(
            scene,
            [rect[0] + GUTTER, rect[1] + 6.0, rect[2] - GUTTER, 18.0],
            name.as_str(),
            colors.muted,
            12.0,
            true,
        );
    }
    for (i, rect) in &l.rows {
        draw_row(scene, *rect, &app.filtered[*i], *i == app.selected, colors);
    }
    // Footer: key hints, then the switch.
    shape(
        scene,
        [l.footer[0], l.footer[1], l.footer[2], 1.0],
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
    // Only keys that do something now, and only the ones nobody can guess: Tab (Show advanced)
    // and Esc are covered by the switch and by convention. Nothing to select or run, no hint.
    let mut x = l.footer[0] + PAD + 2.0;
    if !app.filtered.is_empty() {
        for (cap, label) in [("\u{2191}\u{2193}", "Select"), ("\u{21b5}", "Run")] {
            x += hint(scene, x, l.footer[1], cap, label, colors);
        }
    }
    text(
        scene,
        [l.toggle[0] - 120.0, l.toggle[1], 112.0, 20.0],
        "Show advanced",
        colors.muted,
        13.0,
        false,
    );
    draw_toggle(scene, l.toggle, app.palette_advanced, colors);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_keeps_the_selected_row_and_its_section_name_in_view() {
        let lines = vec![
            Line::Section("A".into()),
            Line::Row(0),
            Line::Row(1),
            Line::Section("B".into()),
            Line::Row(2),
            Line::Row(3),
        ];
        assert_eq!(first_line(&lines, 0, 100.0), 0);
        // Room for three lines (a section is 26, a row 30): selecting the last row scrolls.
        let first = first_line(&lines, 3, 90.0);
        assert!(first > 0);
        let shown: f32 = lines[first..].iter().map(Line::height).sum();
        assert!(shown <= 90.0 + 30.0, "{first}");
        assert!(lines[first..].contains(&Line::Row(3)));
    }
}
