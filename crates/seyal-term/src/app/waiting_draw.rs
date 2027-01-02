//! Where the waiting messages of an agent are drawn, and what a press lands on (D13).
//!
//! The strip sits at the bottom of the agent's pane, on whole rows that hold no text and not the
//! line being typed in (`command_place::band_free`), never over a floating pane. Where there is
//! no such room (a small pane, a full-screen agent, text at the bottom) a count in the pane's
//! header opens the same list as a popover.

use super::command_place;
use super::waiting::{self, Button, MOST, Msg, SHOWN, Why};
use super::*;
use crate::app::kit::{self, Radius};
use std::collections::HashMap;

#[path = "waiting_draw/next_card.rs"]
mod next_card;

const TITLE_H: f32 = 32.0;
const ROW_H: f32 = 32.0;
const MORE_H: f32 = 24.0;
const EXTRA_H: f32 = 32.0;
const SIDE: f32 = 14.0;
const BOTTOM: f32 = 6.0;
const SIZE: f32 = 13.0;
/// The strip never takes more than the pane minus this many rows of the terminal's own text.
const KEEP_ROWS: usize = 5;
/// The narrowest pane that gets a strip.
const MIN_WIDTH: f32 = 300.0;
const CHIP_H: f32 = 22.0;
const POPOVER_W: f32 = 480.0;

/// Where one agent pane's list goes this frame.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    /// The strip, when the pane has room for it.
    pub strip: Option<Rect>,
    /// The card of the task this agent waits to start, when a free band has room for it.
    pub next: Option<Rect>,
    /// The count in the header. None where it would cover text or take another pane's clicks:
    /// no pane header, or a popped-out pane's card over the header.
    pub chip: Option<Rect>,
    /// Where the popover hangs: the count, else the middle of the pane.
    pub anchor: Rect,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Hit {
    Button {
        pane: String,
        index: usize,
        button: Button,
    },
    Undo,
    Chip(String),
    /// Start Now on the card of the waiting task.
    StartNow(String),
    /// On the strip or popover, on nothing that acts.
    Inside,
}

/// What shows below the messages: the way back from a removal, or Core's refusal.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Extra {
    Undo,
    Note(String),
}

pub(super) struct Content {
    pub agent: String,
    pub why: Why,
    pub items: Vec<Msg>,
    pub extra: Option<Extra>,
}

pub(super) fn content(app: &App, pane: &str) -> Option<Content> {
    let agent = app.waiting_agent(pane)?;
    let queue = app.waiting.lists.get(&agent);
    let extra = match (&app.waiting.undo, &app.waiting.note) {
        (Some(u), _) if u.agent == agent => Some(Extra::Undo),
        (_, Some((a, text))) if *a == agent => Some(Extra::Note(text.clone())),
        _ => None,
    };
    Some(Content {
        why: queue.map_or(Why::Unknown, |q| q.why),
        items: queue.map(|q| q.items.clone()).unwrap_or_default(),
        agent,
        extra,
    })
}

struct RowAt {
    line: Rect,
    number: Rect,
    text: Rect,
    buttons: [Rect; 3],
}

struct Laid {
    rect: Rect,
    title: Option<Rect>,
    rows: Vec<RowAt>,
    more: Option<Rect>,
    extra: Option<Rect>,
}

fn height(shown: usize, more: bool, title: bool, extra: bool) -> f32 {
    f32::from(u8::from(title)) * TITLE_H
        + shown as f32 * ROW_H
        + f32::from(u8::from(more)) * MORE_H
        + f32::from(u8::from(extra)) * EXTRA_H
        + 6.0
}

fn counts(content: &Content, limit: usize) -> (usize, bool) {
    let shown = content.items.len().min(limit);
    (shown, content.items.len() > shown)
}

fn full_height(content: &Content, limit: usize) -> f32 {
    let (shown, more) = counts(content, limit);
    let empty = content.items.is_empty();
    height(
        shown,
        more,
        !empty || content.extra.is_none(),
        content.extra.is_some(),
    )
}

fn lay(at: [f32; 2], width: f32, content: &Content, limit: usize) -> Laid {
    let (shown, more) = counts(content, limit);
    let title = !content.items.is_empty() || content.extra.is_none();
    let h = full_height(content, limit);
    let rect = [at[0], at[1], width, h];
    let mut y = rect[1];
    let title_rect = title.then(|| {
        let r = [rect[0] + SIDE, y, width - 2.0 * SIDE, TITLE_H];
        y += TITLE_H;
        r
    });
    let mut rows = Vec::new();
    for _ in 0..shown {
        let line = [rect[0], y, width, ROW_H];
        let mut right = rect[0] + width - SIDE + 6.0;
        let mut buttons = [[0.0; 4]; 3];
        for (i, button) in Button::ALL.iter().enumerate().rev() {
            let w = kit::text_width(button.label(), SIZE) + 12.0;
            right -= w;
            buttons[i] = [right, y + 4.0, w, ROW_H - 8.0];
            right -= 4.0;
        }
        let number = [rect[0] + SIDE, y, 18.0, ROW_H];
        let text_x = number[0] + number[2] + 6.0;
        let text = [text_x, y, (right - 8.0 - text_x).max(0.0), ROW_H];
        rows.push(RowAt {
            line,
            number,
            text,
            buttons,
        });
        y += ROW_H;
    }
    let more_rect = more.then(|| {
        let r = [rect[0] + SIDE, y, width - 2.0 * SIDE, MORE_H];
        y += MORE_H;
        r
    });
    let extra = content
        .extra
        .is_some()
        .then(|| [rect[0] + SIDE, y, width - 2.0 * SIDE, EXTRA_H]);
    Laid {
        rect,
        title: title_rect,
        rows,
        more: more_rect,
        extra,
    }
}

fn undo_button(extra: Rect) -> Rect {
    let w = kit::text_width("Undo", SIZE) + 12.0;
    [
        extra[0] + extra[2] - w + 6.0,
        extra[1] + 4.0,
        w,
        extra[3] - 8.0,
    ]
}

/// Whether a popped-out pane other than `pane` lies over `rect`.
fn under_floating_card(
    app: &App,
    pane: &str,
    rect: Rect,
    geometry: &super::scene::Geometry,
) -> bool {
    app.views
        .iter()
        .filter(|v| v.floating && v.pane != pane)
        .any(|v| {
            let card = geometry.view(v).card;
            rect[0] < card[0] + card[2]
                && card[0] < rect[0] + rect[2]
                && rect[1] < card[1] + card[3]
                && card[1] < rect[1] + rect[3]
        })
}

/// The count's words, and its width.
fn chip_text(count: usize, content: &Content, header_width: f32) -> String {
    match (count, &content.extra) {
        (0, Some(Extra::Undo)) => "Undo".into(),
        (0, _) => "None waiting".into(),
        (n, _) if header_width >= 360.0 => format!("{n} waiting"),
        (n, _) => n.to_string(),
    }
}

fn chip_rect(app: &App, view: &PaneView, geo: &PaneGeometry, text: &str) -> Rect {
    let header = geo.header;
    let mut left = header[0] + header[2] - 8.0;
    for (rect, _) in chrome::header_buttons(header, app.pop_out_state(&view.pane).is_some()) {
        left = left.min(rect[0] - 2.0);
    }
    // The arrows through a request's agents have their place first.
    if let Some(pager) = app.agent_pager(&view.pane, header) {
        left = left.min(pager.left(header));
    }
    let w = kit::text_width(text, 12.0) + 20.0;
    [
        left - 6.0 - w,
        header[1] + (super::scene::HEADER_HEIGHT - CHIP_H) * 0.5,
        w,
        CHIP_H,
    ]
}

/// The rows at the bottom of the pane a strip would take, when the pane has room for one: wide
/// enough, at least `KEEP_ROWS` rows left for the terminal's own text, and those rows free of
/// text, pictures and the line being typed in. A full-screen program never has room.
pub(super) fn strip_rows(screen: &Screen, content: &Content, ch: f32, width: f32) -> Option<usize> {
    if ch <= 0.0 || width < MIN_WIDTH || (content.items.is_empty() && content.extra.is_none()) {
        return None;
    }
    let total = screen.rows.len();
    let needed = ((full_height(content, SHOWN) + BOTTOM) / ch).ceil() as usize;
    (total >= needed + KEEP_ROWS && command_place::band_free(screen, total - needed..total))
        .then_some(needed)
}

/// Where every agent pane's list goes: a strip where a free band of rows lies at the bottom,
/// else the count in the header. Panes with nothing to say get nothing.
pub(super) fn place_all(app: &App, geometry: &super::scene::Geometry) -> HashMap<String, Place> {
    let mut out = HashMap::new();
    let ch = app.cell.1 / app.scale;
    for view in &app.views {
        let Some(content) = content(app, &view.pane) else {
            continue;
        };
        let opened = app
            .waiting
            .popover
            .as_ref()
            .is_some_and(|p| p.pane == view.pane);
        let next = app
            .waiting
            .lists
            .get(&content.agent)
            .and_then(|q| q.next.as_ref());
        if content.items.is_empty() && content.extra.is_none() && !opened && next.is_none() {
            continue;
        }
        let geo = geometry.view(view);
        let count = content.items.len();
        // A card alone has no count to show in the header.
        let has_list = !content.items.is_empty() || content.extra.is_some() || opened;
        let chip = (has_list && geo.header[3] >= super::scene::HEADER_HEIGHT)
            .then(|| chip_rect(app, view, &geo, &chip_text(count, &content, geo.header[2])))
            .filter(|r| !under_floating_card(app, &view.pane, *r, geometry));
        let anchor = chip.unwrap_or_else(|| {
            let c = geo.content;
            [c[0] + c[2] * 0.5, c[1] + c[3] * 0.3, 0.0, 0.0]
        });
        let mut strip = None;
        let mut card = None;
        if let Some((screen, _)) = app.rt.screen(&view.session) {
            let below = strip_rows(&screen, &content, ch, geo.content[2]).unwrap_or(0);
            card = next
                .and_then(|n| next_card::place(n, &screen, geo.content, ch, below))
                .filter(|r| !under_floating_card(app, &view.pane, *r, geometry));
        }
        if let Some((screen, _)) = app.rt.screen(&view.session)
            && let Some(needed) = strip_rows(&screen, &content, ch, geo.content[2])
        {
            let total = screen.rows.len();
            let h = full_height(&content, SHOWN);
            let bottom = (geo.content[1] + total as f32 * ch).min(geo.content[1] + geo.content[3]);
            let rect = [
                geo.content[0] + 8.0,
                bottom - BOTTOM - h,
                geo.content[2] - 16.0,
                h,
            ];
            debug_assert!(needed as f32 * ch >= h);
            if !under_floating_card(app, &view.pane, rect, geometry) {
                strip = Some(rect);
            }
        }
        out.insert(
            view.pane.clone(),
            Place {
                strip,
                next: card,
                chip,
                anchor,
                count,
            },
        );
    }
    out
}

/// One thing drawn and pressed: a strip or the popover, with its laid-out rows.
struct Surface {
    pane: String,
    popover: bool,
    content: Content,
    laid: Laid,
}

fn surfaces(app: &App) -> Vec<Surface> {
    let mut out = Vec::new();
    for view in &app.views {
        let Some(place) = app.waiting.placed.get(&view.pane) else {
            continue;
        };
        if let (Some(rect), Some(content)) = (place.strip, content(app, &view.pane)) {
            let laid = lay([rect[0], rect[1]], rect[2], &content, SHOWN);
            out.push(Surface {
                pane: view.pane.clone(),
                popover: false,
                content,
                laid,
            });
        }
    }
    if let Some(open) = &app.waiting.popover
        && let Some(place) = app.waiting.placed.get(&open.pane)
        && let Some(content) = content(app, &open.pane)
    {
        let [_, _, vw, vh] = app.geometry().viewport;
        let w = POPOVER_W.min(vw - 16.0);
        let h = full_height(&content, MOST);
        let a = place.anchor;
        let x = if place.chip.is_some() {
            a[0] + a[2] - w
        } else {
            a[0] - w * 0.5
        }
        .clamp(8.0, (vw - w - 8.0).max(8.0));
        let below = a[1] + a[3] + if place.chip.is_some() { 6.0 } else { 0.0 };
        let y = if below + h <= vh - 8.0 {
            below
        } else {
            (vh - 8.0 - h).max(8.0)
        };
        let laid = lay([x, y], w, &content, MOST);
        out.push(Surface {
            pane: open.pane.clone(),
            popover: true,
            content,
            laid,
        });
    }
    out
}

/// What is under `point`: the popover first (it lies over everything), then the strips, then
/// the counts in headers.
pub(super) fn hit_at(app: &App, point: Point) -> Option<Hit> {
    let all = surfaces(app);
    let popped = all
        .iter()
        .any(|s| s.popover && contains(s.laid.rect, point));
    if !popped {
        for (pane, place) in &app.waiting.placed {
            let (Some(rect), Some(card)) = (
                place.next,
                app.waiting_queue(pane).and_then(|(_, q)| q.next.as_ref()),
            ) else {
                continue;
            };
            if next_card::hit(card, rect, point).is_some() {
                return Some(Hit::StartNow(pane.clone()));
            }
            if contains(rect, point) {
                return Some(Hit::Inside);
            }
        }
    }
    for surface in all.iter().rev() {
        if !contains(surface.laid.rect, point) {
            continue;
        }
        for (index, row) in surface.laid.rows.iter().enumerate() {
            for (i, button) in Button::ALL.iter().enumerate() {
                if contains(row.buttons[i], point) {
                    return Some(Hit::Button {
                        pane: surface.pane.clone(),
                        index,
                        button: *button,
                    });
                }
            }
        }
        if let Some(extra) = surface.laid.extra
            && matches!(surface.content.extra, Some(Extra::Undo))
            && contains(undo_button(extra), point)
        {
            return Some(Hit::Undo);
        }
        return Some(Hit::Inside);
    }
    app.waiting
        .placed
        .iter()
        .find(|(_, place)| {
            place.strip.is_none() && place.chip.is_some_and(|chip| contains(chip, point))
        })
        .map(|(pane, _)| Hit::Chip(pane.clone()))
}

pub(super) fn draw(app: &App, scene: &mut UiScene, colors: ChromeColors) {
    let point = app.logical_pointer();
    for (pane, place) in &app.waiting.placed {
        let Some(content) = content(app, pane) else {
            continue;
        };
        let Some(chip) = place.chip.filter(|_| place.strip.is_none()) else {
            continue;
        };
        let text = chip_text(place.count, &content, 400.0);
        let text = if chip[2] < kit::text_width(&text, 12.0) + 19.0 {
            place.count.to_string()
        } else {
            text
        };
        let [r, g, b, _] = colors.accent;
        let lit = contains(chip, point)
            || app
                .waiting
                .popover
                .as_ref()
                .is_some_and(|p| p.pane == *pane);
        chrome::shape(
            scene,
            chip,
            CHIP_H * 0.5,
            [r, g, b, if lit { 70 } else { 40 }],
            [0; 4],
        );
        chrome::label(
            scene,
            [chip[0] + 10.0, chip[1], chip[2] - 10.0, chip[3]],
            &text,
            12.0,
            colors.accent,
            false,
        );
    }
    for (pane, place) in &app.waiting.placed {
        if let (Some(rect), Some((_, queue))) = (place.next, app.waiting_queue(pane))
            && let Some(card) = &queue.next
        {
            let bg = app
                .views
                .iter()
                .find(|v| v.pane == *pane)
                .and_then(|v| app.rt.screen(&v.session))
                .map(|(s, _)| chrome::rgb(s.background));
            let colors = bg.map_or(colors, |bg| colors.on_card(bg));
            next_card::draw(scene, rect, card, point, colors);
        }
    }
    for surface in surfaces(app) {
        let screen_bg = app
            .views
            .iter()
            .find(|v| v.pane == surface.pane)
            .and_then(|v| app.rt.screen(&v.session))
            .map(|(s, _)| chrome::rgb(s.background));
        let colors = match (surface.popover, screen_bg) {
            (false, Some(bg)) => colors.on_card(bg),
            _ => colors,
        };
        draw_surface(app, scene, &surface, colors, point);
    }
}

fn draw_surface(app: &App, scene: &mut UiScene, s: &Surface, colors: ChromeColors, point: Point) {
    let laid = &s.laid;
    if s.popover {
        kit::popover_surface(scene, laid.rect, Radius::Popover, colors);
    } else {
        chrome::shape(
            scene,
            laid.rect,
            12.0,
            tokens::tray(colors.dark),
            colors.border,
        );
    }
    let dim = [colors.muted[0], colors.muted[1], colors.muted[2], 150];
    if let Some(title) = laid.title {
        let words = if s.content.items.is_empty() {
            "Nothing is waiting for this agent"
        } else {
            waiting::title_of(s.content.why, &s.content.items)
        };
        chrome::label(scene, title, words, SIZE, colors.text, true);
    }
    let open = app.waiting.popover.as_ref().filter(|_| s.popover);
    let refuses = s.content.why.refuses().is_some();
    for (index, (row, msg)) in laid.rows.iter().zip(&s.content.items).enumerate() {
        if index > 0 {
            chrome::shape(
                scene,
                [
                    row.line[0] + SIDE,
                    row.line[1],
                    row.line[2] - 2.0 * SIDE,
                    1.0,
                ],
                0.0,
                [colors.border[0], colors.border[1], colors.border[2], 90],
                [0; 4],
            );
        }
        if open.is_some_and(|p| p.row == index) {
            chrome::shape(scene, row.line, 6.0, tokens::hover(colors.dark), [0; 4]);
        }
        chrome::label(
            scene,
            row.number,
            &(index + 1).to_string(),
            SIZE,
            colors.muted,
            false,
        );
        let said = if msg.maybe_sent {
            format!("May have been sent: {}", msg.text)
        } else {
            msg.text.clone()
        };
        chrome::label(scene, row.text, &said, SIZE, colors.text, false);
        for (i, button) in Button::ALL.iter().enumerate() {
            let rect = row.buttons[i];
            let off = *button == Button::SendNow && refuses;
            if contains(rect, point) {
                chrome::shape(scene, rect, 5.0, tokens::hover(colors.dark), [0; 4]);
            }
            if open.is_some_and(|p| p.row == index && p.button == *button) {
                chrome::shape(scene, rect, 5.0, [0; 4], colors.accent);
            }
            let sending = *button == Button::SendNow
                && app
                    .waiting
                    .sending
                    .iter()
                    .any(|(a, _, id)| *a == s.content.agent && *id == msg.id);
            let ink = if off || sending { dim } else { colors.accent };
            chrome::label(
                scene,
                [rect[0] + 6.0, rect[1], rect[2] - 6.0, rect[3]],
                if sending {
                    "Sending\u{2026}"
                } else {
                    button.label()
                },
                SIZE,
                ink,
                false,
            );
        }
    }
    if let Some(more) = laid.more {
        let left = s.content.items.len() - laid.rows.len();
        chrome::label(
            scene,
            more,
            &format!("and {left} more"),
            12.0,
            colors.muted,
            false,
        );
    }
    if let (Some(extra), Some(what)) = (laid.extra, &s.content.extra) {
        match what {
            Extra::Undo => {
                chrome::label(scene, extra, "Message removed", SIZE, colors.muted, false);
                let button = undo_button(extra);
                let at = s.content.items.len();
                if contains(button, point) {
                    chrome::shape(scene, button, 5.0, tokens::hover(colors.dark), [0; 4]);
                }
                if open.is_some_and(|p| p.row == at) {
                    chrome::shape(scene, button, 5.0, [0; 4], colors.accent);
                }
                chrome::label(
                    scene,
                    [button[0] + 6.0, button[1], button[2] - 6.0, button[3]],
                    "Undo",
                    SIZE,
                    colors.accent,
                    false,
                );
            }
            Extra::Note(text) => chrome::label(scene, extra, text, SIZE, colors.danger, false),
        }
    }
}

/// The count chip's room, for the header's words to stop short of it.
pub(super) fn chip_left(app: &App, pane: &str) -> Option<f32> {
    let place = app.waiting.placed.get(pane)?;
    place.chip.filter(|_| place.strip.is_none()).map(|c| c[0])
}
