//! Drawing and hit-testing of the command palette's list: grouped rows with right-aligned key
//! caps, greyed unavailable rows with their reason, the empty and no-result states, and the
//! footer with the Show advanced switch. Child of `popover` so it shares its drawing helpers.

//! Drawing and hit-testing of the command palette: the borderless search header with its esc cap,
//! grouped 40 pt rows on the shared menu row (tiles, inline descriptions, plain hint text,
//! status chips on jump rows), the empty and no-result states, and the footer with its caps and
//! the Show advanced switch. Child of `popover`.

use serde_json::Value;

use super::{UiColor, UiRect, UiScene, UiText};
use crate::app::App;
use crate::app::appearance::ChromeColors;
use crate::app::kit::{self, Leading, RowSpec, RowState};
use crate::app::process_tile::TileKind;
use crate::app::tokens;

pub(super) const WIDTH: f32 = 660.0;
const MARGIN: f32 = 12.0;
const TOP: f32 = 74.0;
/// The borderless search header.
const HEAD: f32 = 54.0;
const ROW: f32 = kit::ROW_PALETTE;
const SECTION: f32 = kit::CAPTION_HEIGHT;
const FOOT: f32 = 40.0;
/// The list's padding inside the surface and its tallest extent (rows and captions).
const LIST_PAD: f32 = 6.0;
const LIST_MAX: f32 = 380.0;
/// The text-only "Nothing here yet" note above the popular rows.
const NOTICE: f32 = 64.0;
/// The room of the empty and no-result states.
const EMPTY: f32 = 176.0;
const TOGGLE: [f32; 2] = [38.0, 22.0];
const INCLUDE_ADVANCED: &str = "Include advanced commands";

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

/// What stands in for rows when there are none to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    None,
    /// "Nothing here yet", above the popular rows.
    Nothing,
    /// A search that found nothing, or one still on its way (the K9 empty state).
    Empty,
}

pub(super) struct Layout {
    pub panel: UiRect,
    pub head: UiRect,
    note: Note,
    pub notice: Option<UiRect>,
    pub include_button: Option<UiRect>,
    /// The rows' area (for the scroll cues).
    pub viewport: UiRect,
    pub first_line: usize,
    pub total_lines: usize,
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

/// Whether a row is a jump to a tab.
pub(super) fn is_jump(row: &Value) -> bool {
    row["tab"].is_object()
}

fn note(app: &App) -> Note {
    if no_results(app) || searching(app) {
        Note::Empty
    } else if app.filtered.iter().any(|r| r["section"] == "Popular")
        && !app.filtered.iter().any(is_jump)
    {
        Note::Nothing
    } else {
        Note::None
    }
}

pub(super) fn layout(app: &App, width: f32, height: f32) -> Layout {
    let w = (width - 2.0 * MARGIN).clamp(0.0, WIDTH);
    let x = (width - w) * 0.5;
    let top = TOP.min((height * 0.1).max(MARGIN));
    let note = note(app);
    let note_h = match note {
        Note::None => 0.0,
        Note::Nothing => NOTICE,
        Note::Empty => EMPTY,
    };
    let room_total = (height - top - MARGIN).max(HEAD + FOOT);
    let room = (room_total - HEAD - FOOT - 2.0 * LIST_PAD - note_h).clamp(ROW, LIST_MAX);
    let all = lines(app);
    let first = first_line(&all, app.selected, room);
    let list_top = top + HEAD + LIST_PAD + note_h;
    let mut y = list_top;
    let mut rows = Vec::new();
    let mut sections = Vec::new();
    let mut used = 0.0;
    for line in all.iter().skip(first) {
        // A caption with no row under it is not drawn.
        let needs = line.height()
            + if matches!(line, Line::Section(_)) {
                ROW
            } else {
                0.0
            };
        if used + needs > room {
            break;
        }
        let rect = [x + LIST_PAD, y, w - 2.0 * LIST_PAD, line.height()];
        match line {
            Line::Section(name) => sections.push((name.clone(), rect)),
            Line::Row(i) => rows.push((*i, rect)),
        }
        y += line.height();
        used += line.height();
    }
    let body_end = if app.filtered.is_empty() {
        list_top
    } else {
        y + LIST_PAD
    };
    let footer = [x, body_end, w, FOOT];
    let panel = [x, top, w, footer[1] + FOOT - top];
    let include_button =
        (note == Note::Empty && no_results(app) && !app.palette_advanced).then(|| {
            kit::empty_state_button(
                [x, top + HEAD + LIST_PAD, w, EMPTY],
                &no_results_detail(app),
                INCLUDE_ADVANCED,
            )
        });
    Layout {
        panel,
        head: [x, top, w, HEAD],
        note,
        notice: (note != Note::None).then_some([x, top + HEAD + LIST_PAD, w, note_h]),
        include_button,
        viewport: [x + LIST_PAD, list_top, w - 2.0 * LIST_PAD, used],
        first_line: first,
        total_lines: all.len(),
        rows,
        sections,
        footer,
        toggle: [
            x + w - 16.0 - TOGGLE[0],
            footer[1] + (FOOT - TOGGLE[1]) * 0.5,
            TOGGLE[0],
            TOGGLE[1],
        ],
    }
}

fn no_results_detail(app: &App) -> String {
    if app.palette_advanced {
        "Check the spelling, or try fewer words."
    } else {
        "Check the spelling, or include advanced commands."
    }
    .to_owned()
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

/// The tile a row leads with: the tab's program, or the action tile.
fn tile<'a>(row: &'a Value) -> TileKind<'a> {
    if is_jump(row) {
        TileKind::Process(row["tab"]["process"].as_str())
    } else {
        TileKind::Action(row["icon"].as_str().unwrap_or("command"))
    }
}

fn draw_row(
    scene: &mut UiScene,
    rect: UiRect,
    row: &Value,
    selected: bool,
    app: &App,
    chrome: ChromeColors,
) {
    let available = row["available"] != false;
    let caps: Vec<String> = row["chips"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let mut hint = (!caps.is_empty()).then(|| kit::join_labels(&caps, kit::MAC));
    let mut status = None;
    if is_jump(row) {
        let id = row["tab"]["id"].as_str().unwrap_or("");
        // Only a tab that needs the person carries a chip; running and done tabs stay plain.
        status = app.panels.tab_status(id).filter(|s| s.needs_you());
        hint = row["tab"]["slot"]
            .as_u64()
            .map(|n| kit::format_chord(&format!("cmd+{n}"), kit::MAC));
    }
    let described = if available {
        row["description"].as_str().unwrap_or("").to_owned()
    } else {
        format!(
            "Unavailable: {}.",
            row["reason"].as_str().unwrap_or("not possible right now")
        )
    };
    let spec = RowSpec {
        subtitle: (!described.is_empty()).then_some(described.as_str()),
        hint: hint.as_deref(),
        leading: Leading::Tile(tile(row)),
        status,
        ..RowSpec::new(row["title"].as_str().unwrap_or(""))
    };
    let state = if !available {
        RowState::Disabled
    } else if selected {
        RowState::Selected
    } else {
        RowState::Normal
    };
    kit::menu_row(scene, rect, &spec, state, chrome);
}

/// The Show advanced switch: a tray-filled track that takes the accent gradient when on, and a
/// white knob.
fn draw_toggle(scene: &mut UiScene, rect: UiRect, on: bool, chrome: ChromeColors) {
    let accent = chrome.accent;
    let lit = std::array::from_fn(|i| {
        (f32::from(accent[i]) + (255.0 - f32::from(accent[i])) * 0.15).round() as u8
    });
    scene.shape(crate::app::gpu::UiShape {
        rect,
        fill: if on { lit } else { tokens::tray(chrome.dark) },
        fill_end: on.then_some(accent),
        border: if on {
            [0; 4]
        } else {
            tokens::line(chrome.dark)
        },
        border_width: Some(if on { 0.0 } else { 0.5 }),
        radii: [rect[3] * 0.5; 4],
        ..Default::default()
    });
    let knob = if on {
        rect[0] + rect[2] - 20.0
    } else {
        rect[0] + 2.0
    };
    scene.shape(crate::app::gpu::UiShape {
        rect: [knob, rect[1] + 2.0, 18.0, 18.0],
        fill: [255; 4],
        border_width: Some(0.0),
        radii: [9.0; 4],
        shadows: [
            crate::app::gpu::UiShadow {
                color: [0, 0, 0, 64],
                offset: [0.0, 1.0],
                blur: 1.5,
                spread: 0.0,
            },
            Default::default(),
        ],
        ..Default::default()
    });
}

/// A footer hint: a plain cap and its label. Returns the width taken.
fn hint(
    scene: &mut UiScene,
    x: f32,
    mid: f32,
    cap: &str,
    label: &str,
    chrome: ChromeColors,
) -> f32 {
    let cap_w = kit::keycap(scene, x, mid, cap, kit::CapSurface::Plain, chrome);
    let label_w = kit::text_width(label, 11.0) + 4.0;
    scene.text(UiText {
        rect: [x + cap_w + 6.0, mid - 9.0, label_w, 18.0],
        text: label.to_owned(),
        color: tokens::text_tertiary(chrome.dark),
        size: 11.0,
        ..Default::default()
    });
    cap_w + 6.0 + label_w + 14.0
}

fn text_line(scene: &mut UiScene, rect: UiRect, text: &str, color: UiColor, size: f32) {
    scene.text(UiText {
        rect,
        text: text.to_owned(),
        color,
        size,
        ..Default::default()
    });
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let chrome = app.chrome_colors();
    let l = layout(app, width, height);
    kit::popover_surface(scene, l.panel, kit::Radius::Dialog, chrome);
    // The header: search icon, the query, the esc cap, a hairline underneath.
    let [hx, hy, hw, hh] = l.head;
    crate::app::chrome::icon(
        scene,
        [hx + 18.0 + 7.0, hy + hh * 0.5],
        crate::app::chrome::Icon::Search,
        tokens::text_tertiary(chrome.dark),
    );
    let esc_w = kit::keycap_width("esc");
    let field = [
        hx + 44.0,
        hy,
        (hw - 44.0 - 18.0 - esc_w - 12.0).max(0.0),
        hh,
    ];
    let value = format!("{}{}", app.query, app.preedit);
    if value.is_empty() {
        text_line(
            scene,
            [field[0] + 2.0, field[1], field[2], field[3]],
            "Jump to a tab or run a command\u{2026}",
            tokens::text_tertiary(chrome.dark),
            15.0,
        );
    }
    scene.text(UiText {
        rect: field,
        text: value,
        color: chrome.text,
        size: 15.0,
        caret: true,
        ..Default::default()
    });
    kit::keycap(
        scene,
        hx + hw - 18.0 - esc_w,
        hy + hh * 0.5,
        "esc",
        kit::CapSurface::Plain,
        chrome,
    );
    scene.shape(crate::app::gpu::UiShape {
        rect: [hx, hy + hh - 1.0, hw, 1.0],
        fill: tokens::line(chrome.dark),
        border_width: Some(0.0),
        ..Default::default()
    });
    if let Some(n) = l.notice {
        match l.note {
            Note::Empty => {
                let (title, detail) = if searching(app) {
                    (
                        if app.form_prep.is_some() {
                            "Loading\u{2026}"
                        } else {
                            "Searching\u{2026}"
                        }
                        .to_owned(),
                        String::new(),
                    )
                } else {
                    (
                        format!("No commands match \u{201c}{}\u{201d}", app.query.trim()),
                        no_results_detail(app),
                    )
                };
                kit::empty_state(
                    scene,
                    n,
                    TileKind::Process(None),
                    &title,
                    &detail,
                    l.include_button
                        .map(|_| (INCLUDE_ADVANCED, kit::ButtonKind::Secondary)),
                    chrome,
                );
            }
            _ => {
                scene.text(UiText {
                    rect: [n[0], n[1] + 10.0, n[2], 20.0],
                    text: "Nothing here yet".into(),
                    color: chrome.text,
                    size: 13.0,
                    weight: true,
                    align_center: true,
                    ..Default::default()
                });
                scene.text(UiText {
                    rect: [n[0], n[1] + 32.0, n[2], 18.0],
                    text: "Commands you run will appear under Recent. Try one of these.".into(),
                    color: tokens::text_secondary(chrome.dark),
                    size: 12.0,
                    align_center: true,
                    ..Default::default()
                });
            }
        }
    }
    for (name, rect) in &l.sections {
        kit::section_header(
            scene,
            *rect,
            name,
            None,
            None,
            kit::HeaderStyle::Caption(None),
            chrome,
        );
    }
    for (i, rect) in &l.rows {
        draw_row(
            scene,
            *rect,
            &app.filtered[*i],
            *i == app.selected,
            app,
            chrome,
        );
    }
    kit::scroll_affordance(
        scene,
        l.viewport,
        l.first_line,
        l.rows.len() + l.sections.len(),
        l.total_lines,
        kit::surface_fill(chrome),
        chrome,
    );
    // Footer: a hairline, the keys that do something now, then the switch.
    scene.shape(crate::app::gpu::UiShape {
        rect: [l.footer[0], l.footer[1], l.footer[2], 1.0],
        fill: tokens::line(chrome.dark),
        border_width: Some(0.0),
        ..Default::default()
    });
    // Only keys that do something now, and only the ones nobody can guess: Tab (Show advanced)
    // and Esc are covered by the switch and by the header's cap. Nothing to select or run, no hint.
    let mid = l.footer[1] + FOOT * 0.5;
    let mut x = l.footer[0] + 16.0;
    if !app.filtered.is_empty() {
        for (cap, label) in [("\u{2191}\u{2193}", "Select"), ("\u{21b5}", "Run")] {
            x += hint(scene, x, mid, cap, label, chrome);
        }
    }
    scene.text(UiText {
        rect: [l.toggle[0] - 120.0, l.toggle[1], 108.0, l.toggle[3]],
        text: "Show advanced".into(),
        color: tokens::text_secondary(chrome.dark),
        size: 12.0,
        align_right: true,
        ..Default::default()
    });
    draw_toggle(scene, l.toggle, app.palette_advanced, chrome);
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
