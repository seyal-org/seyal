//! Where each part of Quick Connect is, and what a press on it means. Drawing and hit testing
//! read the same [`Layout`].

use super::super::UiRect;
use super::flow;
use super::paint;
use super::rows::{self, Button, Tile};
use super::{App, Item, Row, Target, card, contains, selected};
use crate::app::{keys, kit};

// The design's sizes, in points.
pub(super) const PAD: f32 = 8.0;
pub(super) const FIELD: f32 = 40.0;
const HEAD: f32 = PAD + FIELD + PAD;
const LINKS: f32 = 53.0;
pub(super) const HINT_LINE: f32 = 20.0;
const FOOT_PAD: f32 = 9.0;
const ERROR: f32 = 24.0;
pub(super) const CAPTION: f32 = 31.0;
pub(super) const RULE: f32 = 13.0;
pub(super) const ROW: f32 = 48.0;
const BELOW: f32 = 34.0;
const LINE: f32 = 30.0;
pub(super) const NOTE: f32 = 90.0;

/// The first-run note on one or two lines of a card row `width` wide.
pub(super) fn note_lines(width: f32) -> Vec<String> {
    let room = width - 24.0;
    if kit::text_width_w(rows::NOTE, 13.0, kit::Weight::Regular) <= room {
        vec![rows::NOTE.to_owned()]
    } else {
        kit::wrap_lines(rows::NOTE, room, 13.0, 2)
    }
}

/// Where its button sits, under however many lines there are.
pub(super) fn note_button_top(width: f32) -> f32 {
    if note_lines(width).len() > 1 {
        50.0
    } else {
        42.0
    }
}
const EMPTY: f32 = 134.0;
const BOTTOM: f32 = 6.0;
pub(super) const TILE: f32 = 24.0;

pub(super) const HEADING: &str = "No saved hosts";
pub(super) const EXAMPLE_BEFORE: &str = "Type an address like ";
pub(super) const EXAMPLE: &str = "ops@10.0.4.21";
pub(super) const EXAMPLE_AFTER: &str = " above to connect.";
pub(super) const COME_BACK: &str = "Save it afterwards if you\u{2019}ll come back.";
pub(super) const NEW_HOST: &str = "New Host\u{2026}";
pub(super) const CHOOSE: &str = "Choose an SSH Config File\u{2026}";
pub(super) const MANAGE: &str = "Manage Connections";
pub(super) const READ_AS: &str = "Read as";

/// What a press at a point means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Row(Target),
    Button(Target, Button),
    NewHost,
    Manage,
    SaveThese,
    ChooseConfig,
}

/// A key and what it does, placed in the footer.
pub(super) struct Hint {
    pub cap: String,
    pub word: &'static str,
    pub at: [f32; 2],
}

pub(super) struct Layout {
    pub card: UiRect,
    pub field: UiRect,
    pub error: Option<UiRect>,
    pub list: UiRect,
    /// The lines that show: their place in the list and on screen.
    pub lines: Vec<(usize, UiRect)>,
    pub first: usize,
    pub total: usize,
    /// The buttons that show, in rows and under the list's lines.
    pub buttons: Vec<(Target, Button, UiRect)>,
    pub hits: Vec<(UiRect, Hit)>,
    pub hints: Vec<Hint>,
    /// The line over the links, when the card has them.
    pub rule: Option<f32>,
    /// The line over the hints, when there are any.
    pub foot: Option<f32>,
}

impl Layout {
    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        // Buttons sit over their rows.
        self.buttons
            .iter()
            .find(|(_, _, rect)| contains(*rect, point))
            .map(|(target, button, _)| Hit::Button(target.clone(), *button))
            .or_else(|| {
                self.hits
                    .iter()
                    .find(|(rect, _)| contains(*rect, point))
                    .map(|(_, hit)| hit.clone())
            })
    }
}

/// Whether a row's line of buttons shows: while it is selected, and after the pointer left it
/// for a row below, so that row does not move out from under the pointer.
pub(super) fn expanded(row: &Row, chosen: bool, held: Option<&Target>) -> bool {
    row.buttons_below && (chosen || held == Some(&row.target))
}

fn height_of(
    item: &Item,
    line: usize,
    chosen: Option<usize>,
    held: Option<&Target>,
    width: f32,
) -> f32 {
    match item {
        Item::Caption(_) | Item::ConfigCaption(_) => CAPTION,
        Item::Rule => RULE,
        Item::ReadAs(chips) => {
            let last = paint::chip_places(chips, width)
                .last()
                .map_or(0.0, |p| p[1]);
            LINE + last
        }
        Item::Message(_) => LINE,
        Item::Row(row) if matches!(row.tile, Tile::Line(_)) => flow::height(item),
        Item::Row(row) if expanded(row, chosen == Some(line), held) => ROW + BELOW,
        Item::Row(_) | Item::Reading => ROW,
        Item::Note => NOTE,
        Item::Empty => EMPTY,
    }
}

/// The key caps of the footer for the selected row: only keys that do something there. The
/// command and option keys are named as the platform names them.
fn hint_words(mac: bool, selected: Option<&Target>) -> Vec<(String, &'static str)> {
    let chord = |labels: &[&str]| {
        let labels: Vec<String> = labels.iter().map(|l| (*l).to_owned()).collect();
        kit::join_labels(&labels, mac)
    };
    let (command, option) = if mac {
        ("\u{2318}", "\u{2325}")
    } else {
        ("Ctrl", "Alt")
    };
    let enter = |word| ("\u{23ce}".to_owned(), word);
    let tab = (chord(&[command, "\u{23ce}"]), "new tab");
    let split = (chord(&[option, "\u{23ce}"]), "split right");
    match selected {
        None => Vec::new(),
        Some(Target::Local | Target::SaveAs(_)) => vec![enter("go")],
        Some(Target::Fill { .. }) => vec![enter("put in the field")],
        // Enter itself opens a new tab for a host that is only in the config file.
        Some(Target::Config(..)) => vec![enter("new tab"), split],
        Some(Target::Typed(_) | Target::Connect(_) | Target::Kube { .. }) => {
            vec![enter("go"), tab, split]
        }
        Some(Target::Host(_)) => vec![
            enter("go"),
            tab,
            split,
            ("\u{21e5}".to_owned(), "what it can do"),
            (chord(&[command, "I"]), "details"),
        ],
        // A pill's rows have the footer `flow::hints` gives, or none.
        Some(_) => Vec::new(),
    }
}

pub(super) fn manage_chord() -> String {
    let command = keys::Command::OpenConnections;
    let mac = kit::MAC;
    keys::chord_of_command(mac, command).map_or_else(String::new, |(mods, key)| {
        kit::join_labels(&keys::chord_labels(mac, mods, key), mac)
    })
}

/// Places the footer's hints, wrapping them to the card; returns them and the number of lines.
fn place_hints(x: f32, width: f32, keys: Vec<(String, &'static str)>) -> (Vec<Hint>, usize) {
    let mut out: Vec<Hint> = Vec::new();
    let (mut at, mut line) = (x + 14.0, 0);
    for (cap, word) in keys {
        let w = kit::keycap_width(&cap) + 5.0 + kit::text_width(word, 12.0);
        if at + w > x + width - 12.0 && at > x + 14.0 {
            at = x + 14.0;
            line += 1;
        }
        out.push(Hint {
            cap,
            word,
            at: [at, line as f32 * HINT_LINE],
        });
        at += w + 12.0;
    }
    let lines = if out.is_empty() { 0 } else { line + 1 };
    (out, lines)
}

/// The room of the card and of its list, whatever the list holds.
struct Frame {
    card: UiRect,
    avail: f32,
    /// The links under the list; the empty card has none.
    links: f32,
    foot: f32,
    error: f32,
    hints: Vec<Hint>,
}

fn frame(app: &App, list: &[Item]) -> Frame {
    let [_, _, width, height] = app.geometry().viewport;
    let card = card(width, height);
    let chosen = selected(app, list).map(|(_, row)| &row.target);
    // With the keyboard on one of the card's controls, its key is the only one.
    let keys = if app.cx.quick.link.is_some() {
        if super::link_available(app, list) {
            vec![("\u{23ce}".to_owned(), "go")]
        } else {
            Vec::new()
        }
    } else {
        flow::hints(app, chosen).unwrap_or_else(|| hint_words(kit::MAC, chosen))
    };
    let (hints, lines) = place_hints(card[0], card[2], keys);
    let foot = if lines == 0 {
        0.0
    } else {
        1.0 + 2.0 * FOOT_PAD + lines as f32 * HINT_LINE
    };
    let links = if list.contains(&Item::Empty) || app.scopes.pilled() {
        0.0
    } else {
        LINKS
    };
    let error = if app.cx.quick.error.is_some() {
        ERROR
    } else {
        0.0
    };
    Frame {
        card,
        avail: (card[3] - HEAD - error - BOTTOM - links - foot).max(ROW),
        links,
        foot,
        error,
        hints,
    }
}

/// The last place the list can be scrolled to and still be full.
fn last_first(heights: &[f32], avail: f32) -> usize {
    let mut used = 0.0;
    for (i, h) in heights.iter().enumerate().rev() {
        used += h;
        if used > avail {
            return (i + 1).min(heights.len() - 1);
        }
    }
    0
}

fn heights(app: &App, list: &[Item]) -> (Vec<f32>, Option<usize>) {
    let chosen = selected(app, list).map(|(line, _)| line);
    let [_, _, width, height] = app.geometry().viewport;
    let row = card(width, height)[2] - 2.0 * PAD;
    let heights = list
        .iter()
        .enumerate()
        .map(|(i, item)| height_of(item, i, chosen, app.cx.quick.held.as_ref(), row))
        .collect();
    (heights, chosen)
}

/// Scrolls as little as needed for the keyboard's row or inline control to show.
pub(super) fn reveal(app: &mut App, list: &[Item]) {
    let avail = frame(app, list).avail;
    let (heights, chosen) = heights(app, list);
    let chosen = match app.cx.quick.link.as_ref() {
        Some(Hit::SaveThese) => list.iter().position(|item| *item == Item::Note),
        _ => chosen,
    };
    let Some(chosen) = chosen else {
        return;
    };
    let mut first = app.cx.quick.first.min(list.len().saturating_sub(1));
    if chosen <= first {
        // Its caption comes with it.
        let captioned =
            chosen > 0 && matches!(list[chosen - 1], Item::Caption(_) | Item::ConfigCaption(_));
        first = chosen - usize::from(captioned);
    }
    while first < chosen && heights[first..=chosen].iter().sum::<f32>() > avail {
        first += 1;
    }
    app.cx.quick.first = first;
}

/// The wheel: whole lines of the list.
pub(super) fn scroll(app: &mut App, list: &[Item], lines: isize) {
    let avail = frame(app, list).avail;
    let (heights, _) = heights(app, list);
    if heights.is_empty() {
        return;
    }
    let capacity = list.len() - last_first(&heights, avail);
    app.cx.quick.first = kit::wheel_window(app.cx.quick.first, list.len(), capacity, lines);
}

pub(super) fn layout(app: &App, list: &[Item]) -> Layout {
    let Frame {
        card: room,
        avail,
        links: links_height,
        foot,
        error,
        mut hints,
    } = frame(app, list);
    let (heights, chosen) = heights(app, list);
    let [x, y, w, _] = room;
    let first = if heights.is_empty() {
        0
    } else {
        app.cx.quick.first.min(last_first(&heights, avail))
    };
    let top = y + HEAD + error;
    let mut at = top;
    let mut lines = Vec::new();
    let mut buttons = Vec::new();
    let mut hits = Vec::new();
    for (i, item) in list.iter().enumerate().skip(first) {
        let h = heights[i];
        if at + h > top + avail + 0.5 {
            break;
        }
        let rect = [x + PAD, at, w - 2.0 * PAD, h];
        lines.push((i, rect));
        match item {
            Item::Row(row) => {
                let held = app.cx.quick.held.as_ref();
                place_buttons(
                    row,
                    rect,
                    expanded(row, chosen == Some(i), held),
                    &mut buttons,
                );
                hits.push((rect, Hit::Row(row.target.clone())));
            }
            Item::Note => {
                let width = kit::button_width(rows::SAVE_THESE, None, false);
                hits.push((
                    [
                        rect[0] + 12.0,
                        rect[1] + note_button_top(rect[2]),
                        width,
                        kit::BUTTON_HEIGHT,
                    ],
                    Hit::SaveThese,
                ));
            }
            Item::Empty => {
                let [new, choose] = empty_buttons(rect);
                hits.push((new, Hit::NewHost));
                hits.push((choose, Hit::ChooseConfig));
            }
            _ => {}
        }
        at += h;
    }
    let list_rect = [x, top, w, at - top];
    let rule = at + BOTTOM;
    if links_height > 0.0 {
        let links = rule + 15.0;
        hits.push(([x + PAD + 4.0, links, new_host_width(), 32.0], Hit::NewHost));
        let manage = manage_width();
        let left = x + w - PAD - 4.0 - manage;
        hits.push(([left, links, manage, 32.0], Hit::Manage));
    }
    let foot_top = rule + links_height;
    for hint in &mut hints {
        hint.at[1] += foot_top + 1.0 + FOOT_PAD;
    }
    Layout {
        card: [x, y, w, foot_top + foot - y],
        field: [x + PAD, y + PAD, w - 2.0 * PAD, FIELD],
        error: (error > 0.0).then_some([x + 18.0, y + HEAD, w - 36.0, ERROR]),
        list: list_rect,
        lines,
        first,
        total: list.len(),
        buttons,
        hits,
        hints,
        rule: (links_height > 0.0).then_some(rule),
        foot: (foot > 0.0).then_some(foot_top),
    }
}

impl Layout {
    pub(super) fn control_rect(&self, hit: &Hit) -> Option<UiRect> {
        self.hits
            .iter()
            .find_map(|(rect, candidate)| (candidate == hit).then_some(*rect))
    }

    /// The targets of the rows that show.
    pub(super) fn hit_rows(&self) -> impl Iterator<Item = &Target> {
        self.hits.iter().filter_map(|(_, hit)| match hit {
            Hit::Row(target) => Some(target),
            _ => None,
        })
    }
}

pub(super) fn new_host_width() -> f32 {
    14.0 + 7.0 + kit::text_width(NEW_HOST, 12.5) + 16.0
}

pub(super) fn manage_width() -> f32 {
    14.0 + 7.0 + kit::text_width(MANAGE, 12.5) + 6.0 + kit::keycap_width(&manage_chord()) + 16.0
}

pub(super) fn empty_buttons([x, y, _, _]: UiRect) -> [UiRect; 2] {
    let new = kit::button_width(NEW_HOST, None, false) + 20.0;
    let choose = kit::button_width(CHOOSE, None, false) + 20.0;
    let top = y + 90.0;
    [
        [x + 10.0, top, new, kit::BUTTON_HEIGHT],
        [x + 18.0 + new, top, choose, kit::BUTTON_HEIGHT],
    ]
}

fn place_buttons(
    row: &Row,
    [x, y, w, _]: UiRect,
    expanded: bool,
    out: &mut Vec<(Target, Button, UiRect)>,
) {
    let width = |b: Button| kit::button_width(b.label(), None, true);
    let h = kit::BUTTON_HEIGHT_SMALL;
    let mut push = |button: Button, rect: UiRect| out.push((row.target.clone(), button, rect));
    if row.buttons_below {
        if expanded {
            let mut left = x + 10.0 + TILE + 10.0;
            for button in &row.buttons {
                push(*button, [left, y + ROW + 4.0, width(*button), h]);
                left += width(*button) + 8.0;
            }
        }
    } else {
        let mut right = x + w - 10.0;
        for button in row.buttons.iter().rev() {
            right -= width(*button);
            push(*button, [right, y + (ROW - h) * 0.5, width(*button), h]);
            right -= 8.0;
        }
    }
}
