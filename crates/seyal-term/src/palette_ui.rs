//! Drawing and hit-testing of the command palette's list: grouped rows with right-aligned key
//! caps, greyed unavailable rows with their reason, the empty and no-result states, and the
//! footer caption. Child of `popover` so it shares its drawing helpers.

//! Drawing and hit-testing of the command palette: the borderless search header with its esc cap,
//! grouped 40 pt rows on the shared menu row (tiles, inline descriptions, plain hint text,
//! status chips on jump rows), the empty and no-result states, and the footer with its caps and
//! a footer caption. Child of `popover`.

use serde_json::Value;

use super::{UiRect, UiScene, UiText};
use crate::app::App;
use crate::app::appearance::ChromeColors;
use crate::app::cx::quick::{
    Item, draw_line as scope_line, draw_pills, draw_row as scope_row, row_height,
};
use crate::app::kit::{self, Leading, RowSpec, RowState};
use crate::app::pick::recently_closed;
use crate::app::process_tile::TileKind;
use crate::app::tokens;

pub(super) const WIDTH: f32 = 560.0;
const MARGIN: f32 = 12.0;
const TOP: f32 = 74.0;
/// The borderless search header.
const HEAD: f32 = 54.0;
const ROW: f32 = kit::ROW_PALETTE;
const SECTION: f32 = kit::CAPTION_HEIGHT;
const FOOT: f32 = 40.0;
/// The list's padding inside the surface and its tallest extent (rows and captions).
const LIST_PAD: f32 = 6.0;
/// The room a scrolling list keeps for its thumb, right of the rows.
const THUMB_LANE: f32 = 7.0;
const LIST_MAX: f32 = 380.0;
/// The text-only "Nothing here yet" note above the popular rows.
const NOTICE: f32 = 64.0;
/// The room of the empty and no-result states.
const EMPTY: f32 = 176.0;

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    Section(String),
    Row(usize),
    Closed(usize, f32),
    /// A row of a scope pill, or of its offer, with its own height.
    Scope(usize, f32),
}

/// The item a scope row stands for.
fn scope_item<'a>(app: &'a App, row: &Value) -> Option<&'a Item> {
    app.scopes.items.get(row["pill_row"].as_u64()? as usize)
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Section(_) => SECTION,
            Line::Row(_) => ROW,
            Line::Closed(_, height) | Line::Scope(_, height) => *height,
        }
    }

    fn row(&self) -> Option<usize> {
        match self {
            Line::Section(_) => None,
            Line::Row(i) | Line::Closed(i, _) | Line::Scope(i, _) => Some(*i),
        }
    }
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Hit {
    Row(usize),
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
    /// The move picker's preview, right of its rows (left out in a narrow window).
    pub preview: Option<UiRect>,
    pub panel: UiRect,
    pub head: UiRect,
    note: Note,
    pub notice: Option<UiRect>,
    /// The rows' area (for the scroll cues).
    pub viewport: UiRect,
    pub first_line: usize,
    pub total_lines: usize,
    pub rows: Vec<(usize, UiRect)>,
    pub sections: Vec<(String, UiRect)>,
    pub footer: UiRect,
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
        if row["closed_row"] == true {
            out.push(Line::Closed(
                i,
                recently_closed::draw::row_height(text_scale(app)),
            ));
            continue;
        }
        out.push(match scope_item(app, row) {
            Some(item) => Line::Scope(i, row_height(item)),
            None => Line::Row(i),
        });
    }
    out
}

/// The first line to draw so that line `selected` is visible in `room`: from the top while it
/// fits, otherwise the window ends at the selected row.
fn first_line(lines: &[Line], selected: usize, room: f32) -> usize {
    let Some(at) = lines.iter().position(|l| l.row() == Some(selected)) else {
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
        && app.pick.is_none()
        && !app.query.trim().is_empty()
        && !app.palette_pending
        && app.form_prep.is_none()
}

/// Nothing to show yet and the answer is on its way.
fn searching(app: &App) -> bool {
    app.filtered.is_empty()
        && app.pick.is_none()
        && (app.palette_pending || app.form_prep.is_some())
}

/// Whether a row is a jump to a tab.
pub(super) fn is_jump(row: &Value) -> bool {
    row["tab"].is_object()
}

fn note(app: &App) -> Note {
    if no_results(app) || searching(app) || app.pick_empty().is_some() {
        Note::Empty
    } else if app.filtered.iter().any(|r| r["section"] == "Popular")
        && !app.filtered.iter().any(is_jump)
    {
        Note::Nothing
    } else {
        Note::None
    }
}

/// The footer of the offer of a pill, or of a pill's level, when one of them is up.
fn footer_keys(app: &App) -> Option<Vec<(String, &'static str)>> {
    let target = app
        .filtered
        .get(app.selected)
        .and_then(|row| scope_item(app, row))
        .and_then(|item| match item {
            Item::Row(row) => Some(&row.target),
            _ => None,
        });
    app.scopes_hints(target)
}

fn is_recently_closed(app: &App) -> bool {
    app.pick.as_ref().is_some_and(|pick| pick.closed.is_some())
}

fn text_scale(app: &App) -> f32 {
    if is_recently_closed(app) {
        (app.appearance.metrics.text_size / 12.0).clamp(1.0, 2.0)
    } else {
        1.0
    }
}

fn mover(app: &App) -> Option<&crate::app::move_pick::MovePick> {
    app.pick.as_ref().and_then(|pick| pick.mover.as_ref())
}

pub(super) fn layout(app: &App, width: f32, height: f32) -> Layout {
    let mover_on = mover(app).is_some();
    let w = (width - 2.0 * MARGIN).clamp(0.0, if mover_on { 760.0 } else { WIDTH });
    let preview_w = if mover_on && width >= crate::app::move_pick_draw::PREVIEW_AT {
        (w * 0.4).round()
    } else {
        0.0
    };
    let x = (width - w) * 0.5;
    let top = TOP.min((height * 0.1).max(MARGIN));
    let note = note(app);
    let note_h = match note {
        Note::None => 0.0,
        Note::Nothing => NOTICE,
        Note::Empty => EMPTY,
    };
    // A pill's level with no key to tell has no footer.
    let foot = if footer_keys(app).is_some_and(|keys| keys.is_empty()) {
        0.0
    } else {
        FOOT
    };
    let head = if is_recently_closed(app) {
        HEAD.max(32.0 * text_scale(app))
    } else {
        HEAD
    };
    let row = if is_recently_closed(app) {
        recently_closed::draw::row_height(text_scale(app))
    } else {
        ROW
    };
    let room_total = (height - top - MARGIN).max(head + foot);
    let room = (room_total - head - foot - 2.0 * LIST_PAD - note_h).clamp(row, LIST_MAX);
    let all = lines(app);
    let first = first_line(&all, app.selected, room);
    // A list that scrolls gives its thumb a lane: the rows end short of it, so the selected row
    // and its glow never touch it.
    let lane = if all.iter().map(Line::height).sum::<f32>() > room {
        THUMB_LANE
    } else {
        0.0
    };
    let list_top = top + head + LIST_PAD + note_h;
    let mut y = list_top;
    let mut rows = Vec::new();
    let mut sections = Vec::new();
    let mut used = 0.0;
    for line in all.iter().skip(first) {
        // A caption with no row under it is not drawn.
        let needs = line.height()
            + if matches!(line, Line::Section(_)) {
                row
            } else {
                0.0
            };
        if used + needs > room {
            if is_recently_closed(app) && matches!(line, Line::Section(_)) {
                continue;
            }
            break;
        }
        let rect = [
            x + LIST_PAD,
            y,
            w - 2.0 * LIST_PAD - lane - preview_w,
            line.height(),
        ];
        match line {
            Line::Section(name) => sections.push((name.clone(), rect)),
            Line::Row(i) | Line::Closed(i, _) | Line::Scope(i, _) => rows.push((*i, rect)),
        }
        y += line.height();
        used += line.height();
    }
    let mut body_end = if app.filtered.is_empty() {
        list_top
    } else {
        y + LIST_PAD
    };
    if preview_w > 0.0 {
        body_end = body_end.max(list_top + crate::app::move_pick_draw::PREVIEW_HEIGHT);
    }
    let footer = [x, body_end, w, foot];
    let panel = [x, top, w, footer[1] + foot - top];
    Layout {
        preview: (preview_w > 0.0).then_some([
            x + w - preview_w,
            top + head,
            preview_w,
            body_end - top - head,
        ]),
        panel,
        head: [x, top, w, head],
        note,
        notice: (note != Note::None).then_some([x, top + head + LIST_PAD, w, note_h]),
        viewport: [x + LIST_PAD, list_top, w - 2.0 * LIST_PAD - lane, used],
        first_line: first,
        total_lines: all.len(),
        rows,
        sections,
        footer,
    }
}

const NO_RESULTS_DETAIL: &str = "Check the spelling, or try fewer words.";

pub(super) fn hit(
    app: &App,
    width: f32,
    height: f32,
    pointer: crate::app::scene::Point,
) -> Option<Hit> {
    let l = layout(app, width, height);
    let inside = |r: UiRect| crate::app::scene::contains(r, pointer);
    l.rows
        .iter()
        .find(|(i, r)| inside(*r) && app.filtered[*i]["available"] != false)
        .map(|(i, _)| Hit::Row(*i))
}

/// The tile a row leads with: the tab's program, or the action tile.
fn tile<'a>(row: &'a Value, app: &'a App, scratch: &'a mut String) -> TileKind<'a> {
    if is_jump(row) {
        // The tab's tile as the sidebar resolves it (an agent running an unlisted program shows
        // the agent glyph), else its program.
        TileKind::Process(
            row["tab"]["id"]
                .as_str()
                .and_then(|id| app.panels.tab_tile(id))
                .or_else(|| row["tab"]["process"].as_str()),
        )
    } else if let Some(thing) = row["thing"].as_str() {
        // A chooser of agents, tabs or panes shows each one's own mark, as the sidebar does.
        let name = row["name"].as_str().unwrap_or("");
        match thing {
            "agent" => match app
                .panels
                .activity
                .agents
                .iter()
                .find(|agent| agent.name == name)
            {
                // The sidebar's own resolution: one row, one mark.
                Some(agent) => {
                    *scratch = crate::app::panels::agents::agent_tile(&app.panels, agent);
                    TileKind::Process(Some(scratch.as_str()))
                }
                None => TileKind::Action("agent"),
            },
            "tab" => TileKind::Process(app.panels.tab_tile(name)),
            "pane" | "session" => TileKind::Process(
                app.panels
                    .pane_metadata(name)
                    .and_then(|pane| pane.tile.as_deref().or(pane.process.as_deref())),
            ),
            _ => TileKind::Action("layout"),
        }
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
    if hint.is_none() {
        hint = row["badge"]
            .as_str()
            .filter(|b| !b.is_empty())
            .map(str::to_owned);
    }
    let move_notice = row["palette_destination"].is_string() && row["reason"] == row["description"];
    let described = if available || move_notice {
        let text = row["description"].as_str().unwrap_or("");
        match row["conflict"].as_str() {
            Some(note) => format!("{text} {note}"),
            None => text.to_owned(),
        }
    } else {
        format!(
            "Unavailable: {}.",
            row["reason"].as_str().unwrap_or("not possible right now")
        )
    };
    let mut scratch = String::new();
    let leading = serde_json::from_value(row["swatch"].clone())
        .map(|color| Leading::Orb {
            color,
            checked: false,
        })
        .unwrap_or_else(|_| Leading::Tile(tile(row, app, &mut scratch)));
    let spec = RowSpec {
        subtitle: (!described.is_empty()).then_some(described.as_str()),
        hint: hint.as_deref(),
        leading,
        status,
        ..RowSpec::new(row["title"].as_str().unwrap_or(""))
    };
    // A choice that cannot be picked is still a row the keyboard can rest on: the lens shows
    // where it is and the line under it says why it will not run.
    let state = if !available && !(selected && row["pick"].is_u64()) {
        RowState::Disabled
    } else if selected {
        RowState::Selected
    } else {
        RowState::Normal
    };
    kit::menu_row(scene, rect, &spec, state, chrome);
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
    let label_w = kit::text_width(label, 12.0) + 4.0;
    scene.text(UiText {
        rect: [x + cap_w + 6.0, mid - 9.0, label_w, 18.0],
        text: label.to_owned(),
        color: tokens::text_tertiary(chrome.dark),
        size: 12.0,
        ..Default::default()
    });
    cap_w + 6.0 + label_w + 14.0
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let chrome = app.chrome_colors();
    let l = layout(app, width, height);
    let closed = is_recently_closed(app);
    let text_scale = text_scale(app);
    kit::popover_surface(scene, l.panel, kit::Radius::Dialog, chrome);
    // The header: search icon, the query, the esc cap, a hairline underneath.
    let [hx, hy, hw, hh] = l.head;
    crate::app::chrome::icon(
        scene,
        [hx + 18.0 + 7.0, hy + hh * 0.5],
        crate::app::chrome::Icon::Search,
        tokens::text_tertiary(chrome.dark),
    );
    // While choosing, Esc goes back, not away: the footer says so, and the header's close cap
    // would say the opposite.
    // A scope pill, or the offer of one, has its own footer and no close cap.
    let header = app.scopes_header();
    let scoped = header.is_some() || app.filtered.iter().any(|r| r["pill_row"].is_u64());
    let esc_w = if app.pick.is_some() || scoped {
        0.0
    } else {
        kit::keycap_width("esc")
    };
    // Choosing in place: the command's title as a token ("Open Saved Layout ›") before the filter.
    let keep_w = if closed {
        recently_closed::draw::retention(scene, l.head, chrome, text_scale)
    } else {
        0.0
    };
    let token_w = app.pick.as_ref().filter(|_| !closed).map_or(0.0, |chosen| {
        let token = format!("{} \u{203a}", chosen.title());
        kit::keycap(
            scene,
            hx + 44.0,
            hy + hh * 0.5,
            &token,
            kit::CapSurface::Plain,
            chrome,
        ) + 8.0
    });
    let token_w = header.as_ref().map_or(token_w, |(pills, _)| {
        draw_pills(scene, hx + 44.0, hy + hh * 0.5, pills, chrome)
    });
    let field = [
        hx + 44.0 + token_w,
        hy,
        (hw - 44.0 - token_w - 18.0 - esc_w - keep_w - 12.0).max(0.0),
        hh,
    ];
    let placeholder = app.pick.as_ref().map_or_else(
        || {
            header.as_ref().map_or_else(
                || "Jump to a tab, pane or action…".to_owned(),
                |(_, words)| (*words).to_owned(),
            )
        },
        |chosen| chosen.placeholder(),
    );
    crate::app::field_editor::Line {
        text: &app.query,
        edit: &app.query_edit,
        preedit: Some(&app.preedit),
    }
    .draw(scene, field, 15.0 * text_scale, &placeholder, chrome);
    if app.pick.is_none() && !scoped {
        kit::keycap(
            scene,
            hx + hw - 18.0 - esc_w,
            hy + hh * 0.5,
            "esc",
            kit::CapSurface::Plain,
            chrome,
        );
    }
    scene.shape(crate::app::gpu::UiShape {
        rect: [hx, hy + hh - 1.0, hw, 1.0],
        fill: tokens::line(chrome.dark),
        border_width: Some(0.0),
        ..Default::default()
    });
    if let Some(n) = l.notice {
        match l.note {
            Note::Empty => {
                let (title, detail) = if let Some(words) = app.pick_empty() {
                    words
                } else if searching(app) {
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
                        NO_RESULTS_DETAIL.to_owned(),
                    )
                };
                let tile = if app
                    .pick
                    .as_ref()
                    .and_then(|pick| pick.closed.as_ref())
                    .is_some_and(|list| matches!(list, recently_closed::RecentlyClosed::Failed(_)))
                {
                    TileKind::Problem
                } else {
                    TileKind::Process(None)
                };
                kit::empty_state(scene, n, tile, &title, &detail, None, chrome);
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
        let (row, chosen) = (&app.filtered[*i], *i == app.selected);
        if row["closed_row"] == true {
            recently_closed::draw::row(scene, *rect, row, chosen, chrome, text_scale);
            continue;
        }
        if let Some(mover) = mover(app) {
            crate::app::move_pick_draw::row(scene, *rect, row, mover, chosen, chrome);
            continue;
        }
        match scope_item(app, row) {
            Some(Item::Row(item)) => {
                scope_row(app, scene, item, *rect, chosen, &[], chrome);
            }
            Some(item) => scope_line(app, scene, item, *rect, chrome),
            None => draw_row(scene, *rect, row, chosen, app, chrome),
        }
    }
    if let (Some(area), Some(mover)) = (l.preview, mover(app)) {
        crate::app::move_pick_draw::preview(
            scene,
            area,
            mover,
            app.filtered.get(app.selected),
            chrome,
        );
    }
    // The thumb rides in the margin right of the rows, against the panel's edge, so it clears the
    // selected row and its glow (the kit draws it 3 pt in from the rect's right edge).
    let [vx, vy, vw, vh] = l.viewport;
    kit::scroll_affordance(
        scene,
        [vx, vy, vw + LIST_PAD + THUMB_LANE + 1.0, vh],
        l.first_line,
        l.rows.len() + l.sections.len(),
        l.total_lines,
        kit::surface_fill(chrome),
        chrome,
    );
    if l.footer[3] <= 0.0 {
        return;
    }
    // Footer: a hairline, the keys that do something now, then the caption.
    scene.shape(crate::app::gpu::UiShape {
        rect: [l.footer[0], l.footer[1], l.footer[2], 1.0],
        fill: tokens::line(chrome.dark),
        border_width: Some(0.0),
        ..Default::default()
    });
    // Only keys that do something now, and only the ones nobody can guess: Esc is covered by the
    // header's cap. Nothing to select or run, no hint.
    let mid = l.footer[1] + FOOT * 0.5;
    let mut x = l.footer[0] + 16.0;
    if mover(app).is_some() {
        crate::app::move_pick_draw::footer(scene, l.footer, chrome);
        return;
    }
    if closed {
        if app.filtered.iter().any(|row| row["available"] == true) {
            x += hint(scene, x, mid, "↵", "bring back", chrome);
        }
        // The row's own actions, from the live `palette.actions_key`, as in every list.
        if app.highlighted_subject().is_some() {
            let cap = kit::format_chord(&app.palette_actions_key, cfg!(target_os = "macos"));
            x += hint(scene, x, mid, &cap, "actions", chrome);
        }
        if x + 160.0 < l.footer[0] + l.footer[2] - 52.0 {
            let shortcut = crate::app::keys::chord_of_command(
                kit::MAC,
                crate::app::keys::Command::ReopenClosed,
            );
            if let Some((mods, key)) = shortcut {
                let chord = crate::app::palette_rows::chord_string(mods, key);
                if matches!(
                    crate::app::keyboard::key_sequence_step(&app.user_bindings, &chord),
                    crate::app::keyboard::KeySequenceStep::None
                ) {
                    let cap = kit::format_chord(&chord, kit::MAC);
                    hint(scene, x, mid, &cap, "the last one", chrome);
                }
            }
        }
        if l.footer[2] >= 154.0 {
            let right = l.footer[0] + l.footer[2] - 16.0 - kit::keycap_width("esc");
            kit::keycap(scene, right, mid, "esc", kit::CapSurface::Plain, chrome);
        }
        return;
    }
    if let Some(keys) = footer_keys(app) {
        for (cap, label) in keys {
            x += hint(scene, x, mid, &cap, label, chrome);
        }
        return;
    }
    if !app.filtered.is_empty() {
        let go = match app.pick.as_ref() {
            Some(pick) if pick.saves_layout() => "save",
            Some(_) => "choose",
            None => "open",
        };
        for (cap, label) in [("\u{2191}\u{2193}", "move"), ("\u{21b5}", go)] {
            x += hint(scene, x, mid, cap, label, chrome);
        }
        // The favorite key, from the live `palette.favorite_key`, while the row can be one.
        if let Some(label) = favorite_hint(app) {
            let cap = kit::format_chord(&app.palette_favorite_key, cfg!(target_os = "macos"));
            x += hint(scene, x, mid, &cap, label, chrome);
        }
        // The row's own actions, from the live `palette.actions_key`, while the row has some.
        if app.highlighted_subject().is_some()
            || app
                .pick
                .as_ref()
                .is_some_and(|pick| pick.can_replace_layout(&app.query))
        {
            let cap = kit::format_chord(&app.palette_actions_key, cfg!(target_os = "macos"));
            x += hint(scene, x, mid, &cap, "actions", chrome);
        }
    }
    // While choosing, Esc goes back rather than closing, which nobody can guess.
    if app.pick.is_some() {
        let back = if app.query.is_empty() && app.preedit.is_empty() {
            "esc \u{232b}"
        } else {
            "esc"
        };
        hint(scene, x, mid, back, "back", chrome);
    }
}

/// "favorite" or "unfavorite" for the selected row, or None when it cannot be a favorite.
fn favorite_hint(app: &App) -> Option<&'static str> {
    if app.pick.is_some() {
        return None;
    }
    let row = app.filtered.get(app.selected)?;
    let key = crate::app::palette_rows::favorite_key(row)?;
    Some(if app.palette_favorites.iter().any(|f| f == key) {
        "unfavorite"
    } else {
        "favorite"
    })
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
