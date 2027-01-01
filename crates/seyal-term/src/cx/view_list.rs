//! The list of the Connections view: which lines a page holds, where each is, and how it is
//! drawn. Drawing and pressing read the same placement.

use std::cmp::Reverse;
use std::time::{Instant, SystemTime};

use serde_json::json;

use super::super::hosts::{self, Host, effect_words, matches_fields, spoken, trouble_short};
use super::super::quick::{Decision, Held, Target, Unread, address_from, decide, held_elsewhere};
use super::{App, Column, Frame, Hit, Page, Typed, UiRect, UiScene, Width, current_hosts};
use crate::app::appearance::{ChromeColors, Status};
use crate::app::chrome::{self, Icon};
use crate::app::connections::Link;
use crate::app::environment_tag::{self, EnvTag};
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::keys;
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::menu_glyphs::{self, Glyph};
use crate::app::process_tile::TileKind;
use crate::app::tokens;

pub(super) const NO_GROUP: &str = "No group";
pub(super) const EMPTY_TITLE: &str = "No saved hosts";
pub(super) const NEW_HOST: &str = "New Host\u{2026}";
pub(super) const GROUP_BUTTON: &str = "Group\u{2026}";
pub(super) const LABEL_BUTTON: &str = "Label\u{2026}";
pub(super) const SAVE_AS: &str = "Save as Host\u{2026}";
pub(super) const REMOVE: &str = "Remove";
pub(super) const NOT_SAVED: &str = "Not saved";
pub(super) const UNSAVED: &str = "Unsaved";
pub(super) const SWITCH: &str = "Remember hosts I type";

/// The card of the Recent page: headings and what is under them.
pub(super) const CARD: [(&str, &str); 3] = [
    (
        "What Seyal remembers",
        "User, host, port, jump host, and the paths of a key file (-i) or config file (-F), so it connects the same way again. On this computer only.",
    ),
    (
        "What it never keeps",
        "Key contents, passwords, the remote command, other options. If you used others, the row says so.",
    ),
    (
        "What it misses",
        "ssh inside a script, sudo, a terminal multiplexer or another host. An ssh that ends within 30 seconds is skipped, so typos don\u{2019}t pile up.",
    ),
];

/// The sentence of the empty view, with the chord that opens Quick Connect.
pub(super) fn empty_words() -> String {
    let mac = kit::MAC;
    let chord = keys::chord_of_command(mac, keys::Command::ToggleConnections)
        .map_or_else(String::new, |(mods, key)| {
            kit::join_labels(&keys::chord_labels(mac, mods, key), mac)
        });
    format!("Type an address in Quick Connect ({chord}) to connect, or add one here.")
}

pub(super) fn no_match(query: &str) -> String {
    format!("No host matches \u{201c}{query}\u{201d}.")
}

const ROW: f32 = 44.0;
/// A row of a narrow window.
const ROW_NARROW: f32 = 48.0;
/// A row's two lines: the name and what is under it.
const NAME_LINE: f32 = 19.0;
const UNDER_LINE: f32 = 17.0;
const HEADER: f32 = 33.0;
const BAR: f32 = 48.0;
const MESSAGE: f32 = 40.0;
const EMPTY: f32 = 128.0;
const PAD: f32 = 8.0;
const TILE: f32 = 24.0;
const CARD_PAD: f32 = 16.0;
const CARD_LINE: f32 = 18.0;

/// What the cursor is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) enum Cursor {
    /// A group's header, by its name in lower case (empty: hosts without a group).
    Header(String),
    Host(String),
    Typed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    Header {
        key: String,
        name: String,
        count: usize,
        /// The label that protects the group, as it shows.
        protected: Option<String>,
        open: bool,
    },
    Host(Box<Host>),
    Typed(Typed),
    /// The running service is older than this window.
    Older,
    /// Why the last thing asked did not happen.
    Error(String),
    NoMatch(String),
    /// Nothing is saved at all.
    Empty,
    /// What Seyal remembers of typed hosts, with the switch.
    Card,
}

/// The name a group goes by where names compare without case.
pub(super) fn group_key(group: Option<&str>) -> String {
    group.map(str::to_lowercase).unwrap_or_default()
}

/// The key and name of the line that lists the servers that are open now, first on All Hosts. It
/// is not a group a person made: it has no menu, and a host in it is not in its own group's lines.
pub(super) const OPEN_NOW: &str = "\u{1}open now";
const OPEN_NOW_NAME: &str = "Open now";

/// The groups of `hosts`, A to Z, `(key, name, members)`; hosts without one come last.
pub(super) fn groups(hosts: &[Host]) -> Vec<(String, String, Vec<&Host>)> {
    let mut out: Vec<(String, String, Vec<&Host>)> = Vec::new();
    for host in hosts {
        let key = group_key(host.group.as_deref());
        match out.iter_mut().find(|(k, ..)| *k == key) {
            Some((.., members)) => members.push(host),
            None => {
                let name = host.group.clone().unwrap_or_else(|| NO_GROUP.to_owned());
                out.push((key, name, vec![host]));
            }
        }
    }
    out.sort_by(|a, b| (a.0.is_empty(), &a.0).cmp(&(b.0.is_empty(), &b.0)));
    out
}

/// The label that protects a group: the one the config file gives it, else the one all its
/// hosts have.
pub(super) fn protected_by(app: &App, key: &str, members: &[&Host]) -> Option<String> {
    let of_group = app
        .cx
        .view
        .data
        .labels
        .iter()
        .find(|l| !key.is_empty() && l.groups.iter().any(|g| g.to_lowercase() == key));
    if let Some(label) = of_group.filter(|l| l.protected) {
        return Some(label.display.clone());
    }
    let all = !members.is_empty()
        && members
            .iter()
            .all(|h| h.env.as_ref().is_some_and(|e| e.protected));
    all.then(|| members[0].env.as_ref().map(|e| e.display.clone()))
        .flatten()
}

/// Whether there is no saved host and nothing typed to list on this page.
pub(super) fn nothing_saved(app: &App) -> bool {
    let data = &app.cx.view.data;
    data.hosts_known && data.hosts.is_empty() && app.cx.view.page != Page::Recent
}

/// The host the person is on: it stays listed wherever it went, until they move on.
fn kept(app: &App) -> Option<&str> {
    match &app.cx.view.cursor {
        Some(Cursor::Host(id)) if app.cx.view.marked.is_empty() => Some(id),
        _ => None,
    }
}

/// Whether what `cursor` names no longer exists. Nothing else is chosen in its place.
pub(super) fn gone(app: &App, cursor: &Cursor) -> bool {
    let data = &app.cx.view.data;
    match cursor {
        Cursor::Host(id) => data.hosts_known && !data.hosts.iter().any(|h| h.id == *id),
        Cursor::Typed(id) => data.typed_known && !data.typed.iter().any(|t| t.id == *id),
        Cursor::Header(key) if key == OPEN_NOW => {
            !current_hosts(app).iter().any(|h| on_page(&Page::Open, h))
        }
        Cursor::Header(key) => {
            data.hosts_known
                && !data
                    .hosts
                    .iter()
                    .any(|h| group_key(h.group.as_deref()) == *key)
        }
    }
}

/// On All Hosts the servers that are open (a pane or a forward, as Open Now says) come first, and
/// are not listed again under their group: `(open, the others)`. Open Now lists them in the same
/// order; every other page keeps its groups as they are.
fn open_first(page: &Page, shown: &[Host]) -> (Vec<Host>, Vec<Host>) {
    if !matches!(page, Page::All | Page::Open) {
        return (Vec::new(), shown.to_vec());
    }
    shown.iter().cloned().partition(|h| on_page(&Page::Open, h))
}

pub(super) fn on_page(page: &Page, host: &Host) -> bool {
    match page {
        Page::Favorites => host.favorite,
        Page::Recent => host.last_opened_ms.is_some(),
        Page::Open => !host.panes.is_empty() || host.forwards_open > 0,
        Page::Group(key) => group_key(host.group.as_deref()) == *key,
        _ => true,
    }
}

/// How many hosts (and, on Recent, typed hosts) a page holds.
pub(super) fn count(app: &App, page: &Page, hosts: &[Host]) -> usize {
    let typed = if *page == Page::Recent {
        app.cx.view.data.typed.len()
    } else {
        0
    };
    hosts.iter().filter(|h| on_page(page, h)).count() + typed
}

/// The lines of the page, as searched and collapsed.
pub(super) fn lines(app: &App) -> Vec<Line> {
    let view = &app.cx.view;
    let mut out = Vec::new();
    out.extend(app.cx.older.then_some(Line::Older));
    out.extend(view.error.clone().map(Line::Error));
    out.extend(view.data.unread.clone().map(Line::Error));
    if super::super::over(&view.query) {
        out.push(Line::Error(super::super::TOO_LONG.to_owned()));
        return out;
    }
    if nothing_saved(app) {
        out.push(Line::Empty);
        return out;
    }
    let query = crate::app::form::trim_spaces(&view.query);
    let all = current_hosts(app);
    let kept = kept(app);
    let is_kept = |h: &Host| kept == Some(h.id.as_str());
    let mut shown: Vec<Host> = hosts::search(all.iter().filter(|h| on_page(&view.page, h)), query)
        .into_iter()
        .map(|(_, h)| h.clone())
        .collect();
    if let Some(host) = all.iter().find(|h| is_kept(h))
        && !shown.iter().any(is_kept)
    {
        shown.push(host.clone());
    }
    let decided = match decision(app) {
        Decision::Pick { target, .. }
        | Decision::AsTyped(Some(target))
        | Decision::Wait(Some(target)) => Some(target),
        _ => None,
    };
    if let Some(Target::Host(id)) = &decided
        && !shown.iter().any(|h| h.id == *id)
        && let Some(host) = all.iter().find(|h| h.id == *id && on_page(&view.page, h))
    {
        shown.push(host.clone());
    }
    let mut found = shown.len();
    let narrow = super::frame(app).mode == Width::Narrow;
    // Recent goes by time and a narrow window shows one plain list: neither has group headers.
    if view.page == Page::Recent {
        let mut rows: Vec<(u64, Line)> = shown
            .into_iter()
            .map(|h| (h.last_opened_ms.unwrap_or(0), Line::Host(Box::new(h))))
            .collect();
        let typed = view
            .data
            .typed
            .iter()
            .filter(|t| {
                matches_fields(&[&t.display, &t.shown()], query).is_some()
                    || matches!(&decided, Some(Target::Typed(id) | Target::Fill { id, .. }) if t.id == *id)
            })
            .map(|t| (t.last_ms, Line::Typed(t.clone())));
        rows.extend(typed);
        rows.sort_by_key(|(when, _)| Reverse(*when));
        found = rows.len();
        out.extend(rows.into_iter().map(|(_, line)| line));
    } else if narrow {
        let (open, rest) = open_first(&view.page, &shown);
        out.extend(open.into_iter().map(|h| Line::Host(Box::new(h.clone()))));
        for (.., members) in groups(&rest) {
            out.extend(members.into_iter().map(|h| Line::Host(Box::new(h.clone()))));
        }
    } else {
        let (open, rest) = open_first(&view.page, &shown);
        if !open.is_empty() {
            let shut = view.collapsed.contains(OPEN_NOW) && query.is_empty();
            out.push(Line::Header {
                protected: None,
                count: open.len(),
                key: OPEN_NOW.to_owned(),
                name: OPEN_NOW_NAME.to_owned(),
                open: !shut,
            });
            if !shut {
                out.extend(open.into_iter().map(|h| Line::Host(Box::new(h.clone()))));
            }
        }
        for (key, name, members) in groups(&rest) {
            // A search opens every group it finds something in.
            let open = !query.is_empty()
                || !view.collapsed.contains(&key)
                || members.iter().any(|h| is_kept(h));
            // The lock is the group's, not only of what matched.
            let whole: Vec<&Host> = all
                .iter()
                .filter(|h| group_key(h.group.as_deref()) == key)
                .collect();
            out.push(Line::Header {
                protected: protected_by(app, &key, &whole),
                count: members.len(),
                key,
                name,
                open,
            });
            if open {
                out.extend(members.into_iter().map(|h| Line::Host(Box::new(h.clone()))));
            }
        }
    }
    if found == 0 && !query.is_empty() {
        out.push(Line::NoMatch(query.to_owned()));
    }
    if view.page == Page::Recent {
        out.push(Line::Card);
    }
    out
}

fn cursor_of(line: &Line) -> Option<Cursor> {
    match line {
        Line::Header { key, .. } => Some(Cursor::Header(key.clone())),
        Line::Host(host) => Some(Cursor::Host(host.id.clone())),
        Line::Typed(typed) => Some(Cursor::Typed(typed.id.clone())),
        _ => None,
    }
}

/// Everything the arrows move over.
pub(super) fn stops(app: &App) -> Vec<Cursor> {
    lines(app).iter().filter_map(cursor_of).collect()
}

/// The saved hosts that show, in order.
pub(super) fn hosts_shown(app: &App) -> Vec<String> {
    lines(app)
        .iter()
        .filter_map(|line| match line {
            Line::Host(host) => Some(host.id.clone()),
            _ => None,
        })
        .collect()
}

/// The row selected while the person has not chosen one: see [`preferred`].
pub(super) fn default_cursor(app: &App) -> Option<Cursor> {
    preferred(app, &lines(app))
}

/// What Return does with the search ([`decide`]), over everything held. Config hosts and
/// contexts are not listed here, so a text that names one picks nothing.
fn decision(app: &App) -> Decision {
    let view = &app.cx.view;
    let (config, kube, mut barred, [config_unread, cut], context_names) = held_elsewhere(app);
    barred.extend(view.data.barred.iter().map(String::as_str));
    let held = Held {
        hosts: &view.data.hosts,
        typed: &view.data.typed,
        config,
        picks_config: true,
        kube,
        context_names,
        late: None,
        barred,
        unread: Unread {
            config: config_unread,
            typed: view.data.typed_failures == 1,
            hosts: view.data.hosts_failures == 1,
            contexts: false,
            cut,
        },
    };
    let query = crate::app::form::trim_spaces(&view.query);
    let read = view.reading.as_ref().filter(|(text, _)| text == query);
    decide(&held, query, read.map(|(_, read)| read))
}

/// Whether Return on the search is held for a source still unread.
pub(super) fn waits(app: &App) -> bool {
    matches!(decision(app), Decision::Wait(_))
}

/// Has Core read the search, and starts the reads a held decision waits for.
pub(super) fn seek(app: &mut App) {
    let query = crate::app::form::trim_spaces(&app.cx.view.query).to_owned();
    if query.is_empty() || super::super::over(&query) {
        return;
    }
    match super::call(app, "host.read_address", json!({"text": query})) {
        Err(e) if e.code == "busy" => {
            app.cx.view.retry = Some(Instant::now() + super::super::READ_RETRY);
        }
        reply => {
            let reply = reply.unwrap_or_default();
            app.cx.view.reading = Some((query, address_from(&reply)));
        }
    }
    let decision = decision(app);
    super::super::quick::seek(app, &decision, false);
}

/// Among `lines` as drawn: under a search, what the text names ([`resolve`]), else the best
/// match wherever its group sits (the first drawn among equals), since Return connects to it.
/// Else the first host or typed host, else the first header.
fn preferred(app: &App, lines: &[Line]) -> Option<Cursor> {
    let query = crate::app::form::trim_spaces(&app.cx.view.query);
    let rows = || {
        lines
            .iter()
            .filter(|l| !matches!(cursor_of(l), None | Some(Cursor::Header(_))))
    };
    if !query.is_empty() {
        let line_of = |target: &Target| {
            rows()
                .find(|line| match (line, target) {
                    (Line::Host(h), Target::Host(id)) => h.id == *id,
                    (Line::Typed(t), Target::Typed(id) | Target::Fill { id, .. }) => t.id == *id,
                    _ => false,
                })
                .and_then(cursor_of)
        };
        match decision(app) {
            Decision::Pick { target, .. } | Decision::AsTyped(Some(target)) => {
                return line_of(&target);
            }
            Decision::AsTyped(None) | Decision::Wait(_) | Decision::Nothing => return None,
            Decision::Search => {}
        }
    }
    let rank = |line: &Line| -> Option<u8> {
        match line {
            Line::Host(h) => hosts::matches(h, query),
            // A typed host has no name: it ranks as a saved one matched by its address.
            Line::Typed(t) => matches_fields(&[&t.display], query).map(|rank| rank + 3),
            _ => None,
        }
    };
    let best = if query.is_empty() {
        None
    } else {
        rows()
            .filter_map(|line| Some((rank(line)?, line)))
            .min_by_key(|(rank, _)| *rank)
    };
    best.and_then(|(_, line)| cursor_of(line))
        .or_else(|| rows().find_map(cursor_of))
        .or_else(|| lines.iter().find_map(cursor_of))
}

/// The cursor, when what it names shows; else the default.
pub(super) fn cursor(app: &App) -> Option<Cursor> {
    cursor_in(app, &lines(app))
}

/// [`cursor`] among lines already built, so that drawing builds them once.
fn cursor_in(app: &App, lines: &[Line]) -> Option<Cursor> {
    let mut all = lines.iter().filter_map(cursor_of);
    match &app.cx.view.cursor {
        Some(cursor) if all.any(|c| c == *cursor) => Some(cursor.clone()),
        Some(cursor) if gone(app, cursor) => None,
        _ => preferred(app, lines),
    }
}

// ---------------------------------------------------------------- placement

fn card_height(width: f32) -> f32 {
    let inner = width - 2.0 * (PAD + CARD_PAD);
    let text: f32 = CARD
        .iter()
        .map(|(_, body)| {
            20.0 + kit::wrap_lines(body, inner, 12.5, 8).len() as f32 * CARD_LINE + 10.0
        })
        .sum();
    PAD + CARD_PAD + text + 42.0 + PAD
}

fn height_of(line: &Line, width: f32, row: f32) -> f32 {
    match line {
        Line::Header { .. } => HEADER,
        Line::Older => MESSAGE + 18.0,
        Line::Host(_) | Line::Typed(_) => row,
        Line::Error(_) | Line::NoMatch(_) => {
            if matches!(line, Line::NoMatch(_)) {
                MESSAGE + 36.0
            } else {
                MESSAGE
            }
        }
        Line::Empty => EMPTY,
        Line::Card => card_height(width),
    }
}

fn row_height(frame: &Frame) -> f32 {
    if frame.mode == Width::Narrow {
        ROW_NARROW
    } else {
        ROW
    }
}

/// How far down a row its two lines start.
fn lines_top(height: f32) -> f32 {
    ((height - NAME_LINE - UNDER_LINE) * 0.5).round()
}

pub(super) struct Layout {
    pub lines: Vec<Line>,
    /// The lines that show: which, and where.
    pub placed: Vec<(usize, UiRect)>,
    /// Where lines may show.
    pub area: UiRect,
    pub first: usize,
    /// The bar of a multiple selection.
    pub bar: Option<UiRect>,
}

/// The area of the list's lines, with room for the selection bar under it.
fn area(app: &App, frame: &Frame) -> (UiRect, Option<UiRect>) {
    let [x, y, w, h] = frame.list;
    // A list that starts with a row, not a header, stands off the line above it.
    let flat = frame.mode == Width::Narrow || app.cx.view.page == Page::Recent;
    let top = if flat { PAD } else { 2.0 };
    let bar = (!app.cx.view.marked.is_empty())
        .then(|| [x + PAD, y + h - BAR - PAD, (w - 2.0 * PAD).max(0.0), BAR]);
    let below = if bar.is_some() { BAR + 2.0 * PAD } else { PAD };
    ([x, y + top, w, (h - top - below).max(0.0)], bar)
}

/// The last place the list can be scrolled to and still be full.
fn last_first(heights: &[f32], room: f32) -> usize {
    let mut used = 0.0;
    for (i, h) in heights.iter().enumerate().rev() {
        used += h;
        if used > room {
            return (i + 1).min(heights.len() - 1);
        }
    }
    0
}

pub(super) fn layout(app: &App, frame: &Frame) -> Layout {
    let lines = lines(app);
    let (area, bar) = area(app, frame);
    let row = row_height(frame);
    let [x, y, w, h] = area;
    let heights: Vec<f32> = lines.iter().map(|line| height_of(line, w, row)).collect();
    let first = if heights.is_empty() {
        0
    } else {
        app.cx.view.first.min(last_first(&heights, h))
    };
    let mut at = y;
    let mut placed = Vec::new();
    for (i, height) in heights.iter().enumerate().skip(first) {
        // A tall line (the card) shows cut off rather than not at all.
        let cut = matches!(lines[i], Line::Card) && y + h - at > 60.0;
        if at + height > y + h + 0.5 && !cut {
            break;
        }
        placed.push((i, [x + PAD, at, (w - 2.0 * PAD).max(0.0), *height]));
        at += height;
    }
    Layout {
        lines,
        placed,
        area,
        first,
        bar,
    }
}

/// Scrolls as little as needed for the cursor to show.
pub(super) fn reveal(app: &mut App) {
    let frame = super::frame(app);
    let lines = lines(app);
    let cursor = cursor_in(app, &lines);
    let Some(at) = lines
        .iter()
        .position(|line| cursor.is_some() && cursor_of(line) == cursor)
    else {
        return;
    };
    let ([_, _, w, h], _) = area(app, &frame);
    let heights: Vec<f32> = lines
        .iter()
        .map(|line| height_of(line, w, row_height(&frame)))
        .collect();
    let mut first = app.cx.view.first.min(lines.len() - 1);
    if at <= first {
        // The first row of a group brings its header.
        let captioned = at > 0 && matches!(lines[at - 1], Line::Header { .. });
        first = at - usize::from(captioned);
    }
    while first < at && heights[first..=at].iter().sum::<f32>() > h {
        first += 1;
    }
    app.cx.view.first = first;
}

/// The wheel: whole lines.
pub(super) fn scroll(app: &mut App, by: isize) {
    let frame = super::frame(app);
    let layout = layout(app, &frame);
    let w = layout.area[2];
    let heights: Vec<f32> = layout
        .lines
        .iter()
        .map(|line| height_of(line, w, row_height(&frame)))
        .collect();
    if heights.is_empty() {
        return;
    }
    let capacity = heights.len() - last_first(&heights, layout.area[3]);
    app.cx.view.first = kit::wheel_window(app.cx.view.first, heights.len(), capacity, by);
}

/// The wheel over the list: what Return acts on stays among the rows that show. While the panel
/// has the keyboard the list scrolls alone, and Tab back to it brings the selection into sight.
pub(super) fn wheel(app: &mut App, by: isize) {
    scroll(app, by);
    if app.cx.view.focus == super::Column::Panel {
        return;
    }
    let layout = layout(app, &super::frame(app));
    let Some(lit) = cursor_in(app, &layout.lines) else {
        return;
    };
    let mut near: Vec<(usize, UiRect, Cursor)> = layout
        .placed
        .iter()
        .filter_map(|&(i, rect)| Some((i, rect, cursor_of(&layout.lines[i])?)))
        .collect();
    if near.iter().any(|(.., c)| *c == lit) {
        return;
    }
    let at = layout
        .lines
        .iter()
        .position(|line| cursor_of(line).as_ref() == Some(&lit))
        .unwrap_or(0);
    let pointer = app.logical_pointer();
    near.sort_by_key(|&(i, rect, _)| (!super::contains(rect, pointer), i.abs_diff(at)));
    if let Some((.., cursor)) = near.into_iter().next() {
        app.cx.view.cursor = Some(cursor);
        app.cx.view.held = None;
    }
}

/// The buttons of a typed row that is selected, right to left.
fn typed_buttons([x, y, w, h]: UiRect) -> [UiRect; 2] {
    let width = |label| kit::button_width(label, None, true);
    let top = y + (h - kit::BUTTON_HEIGHT_SMALL) * 0.5;
    let remove = [
        x + w - 10.0 - width(REMOVE),
        top,
        width(REMOVE),
        kit::BUTTON_HEIGHT_SMALL,
    ];
    let save = [
        remove[0] - 8.0 - width(SAVE_AS),
        top,
        width(SAVE_AS),
        kit::BUTTON_HEIGHT_SMALL,
    ];
    [save, remove]
}

/// The buttons of the selection bar, `Group…` and `Label…`.
pub(super) fn bar_buttons([x, y, w, h]: UiRect) -> [UiRect; 2] {
    let width = |label| kit::button_width(label, None, false);
    let top = y + (h - kit::BUTTON_HEIGHT) * 0.5;
    let label = [
        x + w - 10.0 - width(LABEL_BUTTON),
        top,
        width(LABEL_BUTTON),
        kit::BUTTON_HEIGHT,
    ];
    let group = [
        label[0] - 8.0 - width(GROUP_BUTTON),
        top,
        width(GROUP_BUTTON),
        kit::BUTTON_HEIGHT,
    ];
    [group, label]
}

fn new_host_button([x, y, _, _]: UiRect, centre: bool) -> UiRect {
    let width = kit::button_width(NEW_HOST, None, false);
    let top = if centre { y + 84.0 } else { y + 34.0 };
    [x + 10.0, top, width, kit::BUTTON_HEIGHT]
}

/// The switch's row at the foot of the card.
fn switch_rect([x, y, w, h]: UiRect) -> UiRect {
    [
        x + CARD_PAD,
        y + h - PAD - 34.0,
        (w - 2.0 * CARD_PAD).max(0.0),
        30.0,
    ]
}

pub(super) fn hits(app: &App, frame: &Frame) -> Vec<(UiRect, Hit)> {
    let layout = layout(app, frame);
    let mut out = Vec::new();
    if let Some(bar) = layout.bar {
        let [group, label] = bar_buttons(bar);
        out.push((group, Hit::BarGroup));
        out.push((label, Hit::BarLabel));
    }
    let cursor = cursor_in(app, &layout.lines);
    for (i, rect) in &layout.placed {
        let rect = *rect;
        match &layout.lines[*i] {
            Line::Header { key, .. } => out.push((rect, Hit::Header(key.clone()))),
            Line::Host(host) => out.push((rect, Hit::Row(Cursor::Host(host.id.clone())))),
            Line::Typed(typed) => {
                if cursor == Some(Cursor::Typed(typed.id.clone())) {
                    let [save, remove] = typed_buttons(rect);
                    out.push((save, Hit::Save(typed.id.clone())));
                    out.push((remove, Hit::Remove(typed.id.clone())));
                }
                out.push((rect, Hit::Row(Cursor::Typed(typed.id.clone()))));
            }
            Line::Empty => out.push((new_host_button(rect, true), Hit::NewHost)),
            Line::NoMatch(_) => out.push((new_host_button(rect, false), Hit::NewHost)),
            Line::Card => {
                if rect[1] + rect[3] <= layout.area[1] + layout.area[3] + 0.5 {
                    out.push((switch_rect(rect), Hit::Switch));
                }
            }
            Line::Older | Line::Error(_) => {}
        }
    }
    out
}

// ---------------------------------------------------------------- drawing

#[allow(clippy::too_many_arguments)]
pub(super) fn words(
    scene: &mut UiScene,
    rect: UiRect,
    text: impl Into<String>,
    size: f32,
    color: UiColor,
    weight: Weight,
) {
    if rect[2] <= 0.0 {
        return;
    }
    scene.text(UiText {
        rect,
        text: text.into(),
        color,
        size,
        weight: weight == Weight::Semibold,
        medium: weight == Weight::Medium,
        ..UiText::default()
    });
}

/// `text` cut to `width`, drawn.
#[allow(clippy::too_many_arguments)]
fn cut(
    scene: &mut UiScene,
    [x, y, w, h]: UiRect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: Weight,
) {
    let shown = kit::fit_end(text, size, weight, w);
    words(scene, [x, y, w + 1.0, h], shown, size, color, weight);
}

pub(super) fn fill(scene: &mut UiScene, rect: UiRect, radius: f32, color: UiColor) {
    scene.shape(UiShape {
        rect,
        fill: color,
        border_width: Some(0.0),
        radii: [radius; 4],
        ..UiShape::default()
    });
}

fn checkbox(scene: &mut UiScene, [x, y]: [f32; 2], on: bool, colors: ChromeColors) {
    let rect = [x, y, 16.0, 16.0];
    if on {
        fill(scene, rect, 5.0, colors.accent);
        menu_glyphs::draw(scene, [x + 8.0, y + 8.0], Glyph::Check, tokens::ON_LENS);
    } else {
        scene.shape(UiShape {
            rect,
            border: tokens::text_secondary(colors.dark),
            border_width: Some(1.5),
            radii: [5.0; 4],
            ..UiShape::default()
        });
    }
}

fn tile(scene: &mut UiScene, at: [f32; 2], host: &Host, surface: UiColor, colors: ChromeColors) {
    let status = if !host.panes.is_empty() {
        Some(Status::Succeeded)
    } else if host.state != Link::Connecting && host.last_end.is_some() {
        Some(Status::Failed)
    } else {
        None
    };
    kit::glyph_tile(scene, at, TILE, TileKind::Servers, status, surface, colors);
}

/// A raised surface. On a white surface the fill alone does not show: it gets a hairline.
pub(in super::super) fn raised(rect: UiRect, radius: f32, dark: bool) -> UiShape {
    let mut shape = tokens::raised_shape(rect, radius, dark);
    if !dark {
        shape.border = tokens::line(dark);
        shape.border_width = Some(1.0);
    }
    shape
}

/// The background of a row: raised when selected, a wash under the pointer.
fn row_ground(
    app: &App,
    scene: &mut UiScene,
    rect: UiRect,
    (selected, here): (bool, bool),
    colors: ChromeColors,
) -> UiColor {
    if selected {
        scene.shape(raised(rect, 10.0, colors.dark));
        if app.cx.view.ring && app.cx.view.focus == Column::List && here {
            kit::row_focus_ring(scene, rect, colors);
        }
        kit::surface_fill(colors)
    } else {
        if super::contains(rect, app.logical_pointer()) && app.cx.view.menu.is_none() {
            fill(scene, rect, 10.0, tokens::row_hover(colors.dark));
        }
        colors.surface
    }
}

/// How wide the name column of a row is.
fn name_column(width: f32) -> f32 {
    // The design's 200 pt; a narrower list takes it from the name, not from the state words.
    (width - 270.0).clamp(120.0, 200.0)
}

/// A tag chip; the width it took.
fn chip(scene: &mut UiScene, left: f32, mid: f32, text: &str, colors: ChromeColors) -> f32 {
    let width = kit::text_width(text, 11.5) + 14.0;
    fill(
        scene,
        [left, mid - 11.0, width, 22.0],
        6.0,
        tokens::field(colors.dark),
    );
    words(
        scene,
        [left + 7.0, mid - 10.0, width - 7.0, 20.0],
        text,
        11.5,
        tokens::text_secondary(colors.dark),
        Weight::Regular,
    );
    width
}

/// The capsule and at most two tags, then how many more, within `room`.
fn chips(
    scene: &mut UiScene,
    (mut left, room): (f32, f32),
    mid: f32,
    env: Option<&EnvTag>,
    tags: &[String],
    colors: ChromeColors,
) {
    let end = left + room;
    if let Some(env) = env {
        let width = environment_tag::compact_width(env);
        if left + width <= end {
            environment_tag::draw(scene, [left, mid - 10.0, width, 20.0], env, colors);
            left += width + 6.0;
        }
    }
    let mut shown = 0;
    for tag in tags.iter().take(2) {
        let more = tags.len() - shown - 1;
        let reserve = if more > 0 { 32.0 } else { 0.0 };
        if left + kit::text_width(tag, 11.5) + 14.0 + reserve > end {
            break;
        }
        left += chip(scene, left, mid, tag, colors) + 6.0;
        shown += 1;
    }
    let rest = tags.len() - shown;
    // A count alone, beside no tag, would not say what it counts.
    if shown > 0 && rest > 0 && left + 28.0 <= end {
        chip(scene, left, mid, &format!("+{rest}"), colors);
    }
}

/// The right-aligned state of a row: what it is doing, else what is wrong.
fn state_words(host: &Host) -> Option<String> {
    if host.state == Link::Connecting {
        return trouble_short(host);
    }
    effect_words(host).or_else(|| trouble_short(host))
}

fn draw_host(
    app: &App,
    scene: &mut UiScene,
    host: &Host,
    rect: UiRect,
    (narrow, here): (bool, bool),
    colors: ChromeColors,
) {
    let view = &app.cx.view;
    let [x, y, w, h] = rect;
    let marked = view.marked.contains(&host.id);
    let selected = if view.marked.is_empty() { here } else { marked };
    let surface = row_ground(app, scene, rect, (selected, here), colors);
    let mid = y + h * 0.5;
    let mut left = x + 10.0;
    if !view.marked.is_empty() {
        checkbox(scene, [left, mid - 8.0], marked, colors);
        left += 26.0;
    }
    tile(scene, [left, mid - TILE * 0.5], host, surface, colors);
    left += TILE + 10.0;
    let second = tokens::text_secondary(colors.dark);
    let mut right = x + w - 10.0;
    let column = if narrow {
        // Two lines: the state takes the second, the capsule and a chevron the right.
        chrome::icon(scene, [right - 6.0, mid], Icon::ChevronRight, second);
        right -= 22.0;
        if let Some(env) = &host.env {
            let width = environment_tag::compact_width(env);
            right -= width;
            environment_tag::draw(scene, [right, mid - 10.0, width, 20.0], env, colors);
            right -= 8.0;
        }
        (right - left).max(0.0)
    } else {
        name_column(w).min((right - left).max(0.0))
    };
    let star = if host.favorite { 16.0 } else { 0.0 };
    let name = kit::fit_end(&host.label, 13.0, Weight::Medium, column - star);
    let name_w = kit::text_width_w(&name, 13.0, Weight::Medium);
    let top = y + lines_top(h);
    words(
        scene,
        [left, top, column - star + 1.0, NAME_LINE],
        name,
        13.0,
        colors.text,
        Weight::Medium,
    );
    if host.favorite {
        let at = [left + name_w + 10.0, top + NAME_LINE * 0.5];
        let star = colors.status_color(Status::AwaitingInput);
        menu_glyphs::draw(scene, at, Glyph::Star, star);
    }
    let under = if narrow {
        state_words(host).unwrap_or_else(|| host.address.clone())
    } else {
        host.address.clone()
    };
    cut(
        scene,
        [left, top + NAME_LINE, column, UNDER_LINE],
        &under,
        12.0,
        second,
        Weight::Regular,
    );
    if narrow {
        if app.cx.panel.drafts.of_host(&host.id) {
            let width = kit::text_width(UNSAVED, 11.5) + 14.0;
            chip(scene, right - width, mid, UNSAVED, colors);
        }
        return;
    }
    let start = left + column + 10.0;
    if app.cx.panel.drafts.of_host(&host.id) {
        let width = kit::text_width(UNSAVED, 11.5) + 14.0;
        if right - width >= start {
            right -= width;
            chip(scene, right, mid, UNSAVED, colors);
            right -= 8.0;
        }
    }
    if let Some(mut state) = state_words(host) {
        // The words give way to the capsule, not to the tags.
        let capsule = host
            .env
            .as_ref()
            .map_or(0.0, |env| environment_tag::compact_width(env) + 10.0);
        let room = right - start - capsule;
        // Short of room, `2 panes, 1 forward` says its first part, as the design does.
        if kit::text_width(&state, 12.0) + 2.0 > room
            && let Some(at) = state.find(", ")
        {
            state.truncate(at);
        }
        let width = (kit::text_width(&state, 12.0) + 2.0).min(room);
        if width >= 40.0 {
            right -= width;
            cut(
                scene,
                [right, mid - 9.0, width, 18.0],
                &state,
                12.0,
                second,
                Weight::Regular,
            );
            right -= 10.0;
        }
    }
    chips(
        scene,
        (start, (right - start).max(0.0)),
        mid,
        host.env.as_ref(),
        &host.tags,
        colors,
    );
}

/// The words under a typed host's name.
pub(super) fn typed_under(typed: &Typed, selected: bool) -> String {
    if !selected {
        let now = SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        return format!("You typed this, {}", hosts::ago(typed.last_ms, now));
    }
    let mut words = vec!["Typed".to_owned()];
    words.extend(typed.key_name.as_ref().map(|k| format!("key {k}")));
    words.extend(typed.config_file.as_ref().map(|c| format!("config {c}")));
    if !typed.replay {
        words.push(hosts::LOSSY.to_owned());
    } else if typed.other_options {
        words.push("used other options".to_owned());
    }
    words.join(" \u{b7} ")
}

fn draw_typed(
    app: &App,
    scene: &mut UiScene,
    typed: &Typed,
    rect: UiRect,
    here: bool,
    colors: ChromeColors,
) {
    let [x, y, w, h] = rect;
    let selected = app.cx.view.marked.is_empty() && here;
    let surface = row_ground(app, scene, rect, (selected, selected), colors);
    let mid = y + h * 0.5;
    kit::glyph_tile(
        scene,
        [x + 10.0, mid - TILE * 0.5],
        TILE,
        TileKind::Servers,
        None,
        surface,
        colors,
    );
    let left = x + 10.0 + TILE + 10.0;
    let second = tokens::text_secondary(colors.dark);
    let mut right = x + w - 10.0;
    let pointer = app.logical_pointer();
    if selected {
        let [save, remove] = typed_buttons(rect);
        for (button, label) in [(save, SAVE_AS), (remove, REMOVE)] {
            kit::pill_button(
                scene,
                button,
                label,
                ButtonKind::Secondary,
                ButtonState {
                    hot: super::contains(button, pointer),
                    ..ButtonState::default()
                },
                None,
                colors,
            );
        }
        right = save[0] - 10.0;
    } else {
        let width = kit::text_width(NOT_SAVED, 11.5) + 14.0;
        right -= width;
        chip(scene, right, mid, NOT_SAVED, colors);
        right -= 10.0;
    }
    let room = (right - left).max(0.0);
    cut(
        scene,
        [left, y + lines_top(h), room, NAME_LINE],
        &typed.shown(),
        13.0,
        colors.text,
        Weight::Medium,
    );
    cut(
        scene,
        [left, y + lines_top(h) + NAME_LINE, room, UNDER_LINE],
        &typed_under(typed, selected),
        12.0,
        second,
        Weight::Regular,
    );
}

fn draw_card(app: &App, scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    let [x, y, w, h] = rect;
    fill(
        scene,
        [x, y + PAD, w, h - 2.0 * PAD],
        14.0,
        tokens::tray(colors.dark),
    );
    let inner = w - 2.0 * CARD_PAD;
    let second = tokens::text_secondary(colors.dark);
    let mut at = y + PAD + 14.0;
    for (title, body) in CARD {
        words(
            scene,
            [x + CARD_PAD, at, inner, 18.0],
            title,
            13.0,
            colors.text,
            Weight::Semibold,
        );
        at += 20.0;
        for line in kit::wrap_lines(body, inner, 12.5, 8) {
            words(
                scene,
                [x + CARD_PAD, at, inner + 8.0, CARD_LINE],
                line,
                12.5,
                second,
                Weight::Regular,
            );
            at += CARD_LINE;
        }
        at += 10.0;
    }
    let row = switch_rect(rect);
    fill(
        scene,
        [row[0], row[1] - 2.0, row[2], 1.0],
        0.0,
        tokens::line(colors.dark),
    );
    words(
        scene,
        [row[0], row[1] + 6.0, row[2] - 44.0, 19.0],
        SWITCH,
        13.0,
        colors.text,
        Weight::Regular,
    );
    if app.cx.view.ring && app.cx.view.focus == Column::Switch {
        kit::row_focus_ring(scene, row, colors);
    }
    let at = if app.cx.view.data.remember { 1.0 } else { 0.0 };
    let knob = [row[0] + row[2] - 34.0, row[1] + 6.0, 34.0, 20.0];
    for shape in kit::switch_shapes(knob, at, colors) {
        scene.shape(shape);
    }
}

fn button(app: &App, scene: &mut UiScene, rect: UiRect, label: &str, colors: ChromeColors) {
    kit::pill_button(
        scene,
        rect,
        label,
        ButtonKind::Secondary,
        ButtonState {
            hot: super::contains(rect, app.logical_pointer()),
            ..ButtonState::default()
        },
        None,
        colors,
    );
}

fn draw_line(
    app: &App,
    scene: &mut UiScene,
    line: &Line,
    rect: UiRect,
    (narrow, here): (bool, bool),
    colors: ChromeColors,
) {
    let [x, y, w, h] = rect;
    let second = tokens::text_secondary(colors.dark);
    match line {
        Line::Header {
            name,
            count,
            protected,
            open,
            ..
        } => {
            let mid = y + h - 13.0;
            let chevron = if *open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            chrome::icon(scene, [x + 16.0, mid], chevron, colors.text);
            let room = (w - 80.0).max(0.0);
            let shown = kit::fit_end(name, 12.0, Weight::Semibold, room);
            let width = kit::text_width_w(&shown, 12.0, Weight::Semibold);
            words(
                scene,
                [x + 29.0, mid - 9.0, width + 2.0, 18.0],
                shown,
                12.0,
                colors.text,
                Weight::Semibold,
            );
            words(
                scene,
                [x + 29.0 + width + 7.0, mid - 9.0, 40.0, 18.0],
                count.to_string(),
                12.0,
                second,
                Weight::Regular,
            );
            if protected.is_some() {
                menu_glyphs::draw(scene, [x + w - 16.0, mid], Glyph::Lock, colors.danger);
            }
            if app.cx.view.ring && app.cx.view.focus == Column::List && here {
                kit::row_focus_ring(scene, [x, mid - 12.0, w, 24.0], colors);
            }
        }
        Line::Host(host) => draw_host(app, scene, host, rect, (narrow, here), colors),
        Line::Typed(typed) => draw_typed(app, scene, typed, rect, here, colors),
        Line::Older => {
            for (i, words) in super::super::OLDER_LINES.iter().enumerate() {
                let top = y + 9.0 + 16.0 * i as f32;
                cut(
                    scene,
                    [x + 10.0, top, w - 20.0, 16.0],
                    words,
                    12.0,
                    colors.muted,
                    Weight::Regular,
                );
            }
        }
        Line::Error(why) => cut(
            scene,
            [x + 10.0, y + 11.0, w - 20.0, 18.0],
            why,
            12.0,
            colors.danger,
            Weight::Regular,
        ),
        Line::NoMatch(query) => {
            cut(
                scene,
                [x + 10.0, y + 10.0, w - 20.0, 18.0],
                &no_match(query),
                13.0,
                second,
                Weight::Regular,
            );
            button(app, scene, new_host_button(rect, false), NEW_HOST, colors);
        }
        Line::Empty => {
            words(
                scene,
                [x + 10.0, y + 16.0, w - 20.0, 20.0],
                EMPTY_TITLE,
                15.0,
                colors.text,
                Weight::Semibold,
            );
            let text = empty_words();
            for (i, part) in kit::wrap_lines(&text, w - 20.0, 13.0, 3).iter().enumerate() {
                words(
                    scene,
                    [x + 10.0, y + 44.0 + i as f32 * 19.0, w - 12.0, 19.0],
                    part.clone(),
                    13.0,
                    second,
                    Weight::Regular,
                );
            }
            button(app, scene, new_host_button(rect, true), NEW_HOST, colors);
        }
        Line::Card => draw_card(app, scene, rect, colors),
    }
}

fn draw_bar(app: &App, scene: &mut UiScene, bar: UiRect, colors: ChromeColors) {
    fill(scene, bar, 11.0, tokens::tray(colors.dark));
    words(
        scene,
        [bar[0] + 10.0, bar[1] + (bar[3] - 19.0) * 0.5, 140.0, 19.0],
        format!("{} selected", app.cx.view.marked.len()),
        13.0,
        colors.text,
        Weight::Semibold,
    );
    let [group, label] = bar_buttons(bar);
    button(app, scene, group, GROUP_BUTTON, colors);
    button(app, scene, label, LABEL_BUTTON, colors);
    if let Column::Bar(at) = app.cx.view.focus
        && app.cx.view.ring
    {
        kit::focus_ring(scene, if at == 0 { group } else { label }, colors);
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, frame: &Frame, colors: ChromeColors) {
    let layout = layout(app, frame);
    let start = scene.len();
    let narrow = frame.mode == Width::Narrow;
    let cursor = cursor_in(app, &layout.lines);
    for (i, rect) in &layout.placed {
        let line = &layout.lines[*i];
        let here = cursor.is_some() && cursor_of(line) == cursor;
        draw_line(app, scene, line, *rect, (narrow, here), colors);
    }
    scene.clip_from(start, layout.area);
    // Drawn only while the list scrolls, and clear of the line beside it.
    let [x, y, w, h] = layout.area;
    kit::scroll_affordance(
        scene,
        [x, y, (w - 2.0).max(0.0), h],
        layout.first,
        layout.placed.len(),
        layout.lines.len(),
        colors.surface,
        colors,
    );
    if let Some(bar) = layout.bar {
        draw_bar(app, scene, bar, colors);
    }
}

/// What a screen reader is told about a line.
pub(super) fn line_spoken(app: &App, line: &Line) -> String {
    match line {
        Line::Header {
            name,
            count,
            protected,
            open,
            ..
        } => {
            let hosts = if *count == 1 { "host" } else { "hosts" };
            let mut parts = vec![name.clone(), format!("{count} {hosts}")];
            if protected.is_some() {
                parts.push("protected".to_owned());
            }
            parts.push(if *open { "expanded" } else { "collapsed" }.to_owned());
            parts.join(", ")
        }
        Line::Host(host) => {
            let mut said = spoken(host);
            if app.cx.panel.drafts.of_host(&host.id) {
                said.push_str(", unsaved");
            }
            if app.cx.view.marked.contains(&host.id) {
                said.push_str(", selected");
            }
            said
        }
        Line::Typed(typed) => format!(
            "{}, not saved, {}",
            typed.shown(),
            typed_under(typed, false)
        ),
        Line::Older => super::super::OLDER_SERVICE.to_owned(),
        Line::Error(why) => why.clone(),
        Line::NoMatch(query) => no_match(query),
        Line::Empty => format!("{EMPTY_TITLE}. {}", empty_words()),
        Line::Card => CARD
            .iter()
            .map(|(title, body)| format!("{title}. {body}"))
            .collect::<Vec<_>>()
            .join(" "),
    }
}
