//! Where the lines of a page (or a host's tab) and their controls sit, and how they are drawn.
//! Hit-testing uses the same places the drawing does.

use super::super::{App, UiRect, UiScene, contains};
use super::{Body, Cmd, Control, Line, Look, Popup, Record, Tone};
use crate::app::appearance::{ChromeColors, Status};
use crate::app::chrome::{self, Icon};
use crate::app::connections_activity::Outcome as RecordOutcome;
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::tokens;

const MARGIN: f32 = 16.0;
const SMALL: f32 = 28.0;
const WIDE_TOOLS: f32 = 760.0;
const WIDE_TABLE: f32 = 700.0;
/// Under this width a record takes two lines.
const STACKED: f32 = 560.0;
pub(super) const POPUP_ROWS: usize = 8;
const POPUP_W: f32 = 240.0;
const POPUP_ROW: f32 = 32.0;
const POPUP_HEAD: f32 = 28.0;

pub(super) struct Placed {
    pub rect: UiRect,
    /// One per control of the line, in the same order.
    pub controls: Vec<UiRect>,
}

/// A word of the port-in-use note.
struct Token {
    at: [f32; 2],
    wide: f32,
    text: String,
    bold: bool,
    link: bool,
}

fn note_tokens(before: &str, bold: &str, after: &str, link: &str, width: f32) -> Vec<Token> {
    let mut words: Vec<(String, bool, bool)> = before
        .split_whitespace()
        .map(|w| (w.to_owned(), false, false))
        .collect();
    if !bold.is_empty() {
        words.push((bold.to_owned(), true, false));
    }
    for word in after.split_whitespace() {
        words.push((word.to_owned(), false, false));
    }
    words.push((link.to_owned(), false, true));
    words.push((".".to_owned(), false, false));
    let mut out = Vec::new();
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    for (word, bold, link) in words {
        let weight = if bold || link {
            Weight::Medium
        } else {
            Weight::Regular
        };
        let wide = kit::text_width_w(&word, 12.0, weight) + 1.0;
        let tight = word.starts_with(',') || word == ".";
        let gap = if x == 0.0 || tight { 0.0 } else { 3.5 };
        if x + gap + wide > width && x > 0.0 {
            x = 0.0;
            y += 18.0;
        } else {
            x += gap;
        }
        out.push(Token {
            at: [x, y],
            wide,
            text: word,
            bold,
            link,
        });
        x += wide;
    }
    out
}

fn promise_width() -> f32 {
    kit::text_width(super::PRIVATE, 11.5) + 6.0
}

/// Whether the promise fits between the filter and the button, on their line.
fn promise_beside(width: f32, room: f32) -> bool {
    width >= WIDE_TOOLS && promise_width() <= room - 24.0
}

fn wrapped(text: &str, width: f32) -> Vec<String> {
    kit::wrap_lines(text, width, 12.0, 6)
}

fn word_width(word: &str) -> f32 {
    kit::text_width_w(word, 12.0, Weight::Medium) + 2.0
}

/// The room a forward's sentence has, left of its state word and its `···`.
fn sentence_room(line: &Line, word: &str, width: f32) -> f32 {
    let has_dots = line.controls.iter().any(|c| c.look == Look::Dots);
    let dots = if has_dots { SMALL + 8.0 } else { 0.0 };
    (width - 46.0 - word_width(word) - dots - 10.0).max(0.0)
}

/// An agent's line too long to sit beside its button goes under it, across the whole width.
fn agent_below(detail: &str, width: f32) -> Option<Vec<String>> {
    let beside = width - 40.0 - 120.0;
    (wrapped(detail, beside).len() > 1).then(|| wrapped(detail, width - 40.0))
}

fn button_w(control: &Control) -> f32 {
    kit::button_width(&control.label, None, true)
}

/// The places of the lines in `area`, scrolled down by `scroll`.
pub(super) fn place(lines: &[Line], area: UiRect, scroll: f32) -> Vec<Placed> {
    let [ax, ay, aw, _] = area;
    let x = ax + MARGIN;
    let w = (aw - 2.0 * MARGIN).max(0.0);
    let mut y = ay + 4.0 - scroll;
    let split = (w >= 585.0 && lines.iter().any(|l| matches!(l.body, Body::KeyDetails(..))))
        .then_some((w * 0.48, 20.0));
    let mut details = false;
    let mut key_top = y;
    lines
        .iter()
        .map(|line| {
            if matches!(line.body, Body::KeyDetails(..)) {
                details = true;
                if split.is_some() {
                    y = key_top;
                }
            }
            let (x, w) = match (split, details, &line.body) {
                (_, _, Body::Head(..)) | (None, ..) => (x, w),
                (Some((mid, pad)), true, _) => (x + mid + pad, w - mid - pad),
                (Some((mid, pad)), false, _) => (x, mid - pad),
            };
            let right = x + w;
            let mut controls = Vec::new();
            let at_right = |control: &Control, top: f32| {
                let wide = button_w(control);
                [right - wide, top, wide, SMALL]
            };
            let tall = match &line.body {
                Body::Head(..) => {
                    controls.extend(line.controls.iter().map(|c| at_right(c, y + 8.0)));
                    46.0
                }
                Body::Group(_) => 30.0,
                Body::InlineForward(words) => {
                    super::inline::place(words, [x, y, w, 0.0], &mut controls)
                }
                Body::Forward { sentence, word, .. } => {
                    let room = sentence_room(line, word, w);
                    let more = wrapped(sentence, room).len().clamp(1, 2) - 1;
                    for control in &line.controls {
                        controls.push(match control.look {
                            Look::Switch(_) => [x, y + 18.0, 34.0, 20.0],
                            _ => [right - SMALL, y + 14.0, SMALL, SMALL],
                        });
                    }
                    56.0 + more as f32 * 18.0
                }
                Body::Note {
                    before,
                    bold,
                    after,
                } => {
                    let link = line.controls.first().map_or("", |c| c.label.as_str());
                    let tokens = note_tokens(before, bold, after, link, w - 24.0);
                    if let Some(t) = tokens.iter().find(|t| t.link) {
                        controls.push([x + 12.0 + t.at[0], y + 8.0 + t.at[1], t.wide, 18.0]);
                    }
                    let rows = tokens.last().map_or(0.0, |t| t.at[1] + 18.0);
                    rows + 16.0 + 6.0
                }
                Body::KeyDetails(..) => 54.0,
                Body::KeyServer(_) => 34.0,
                Body::KeyActions => {
                    let mut next = x;
                    let mut top = y;
                    for control in &line.controls {
                        let wide = button_w(control).min(w);
                        if next + wide > right && next > x {
                            next = x;
                            top += 36.0;
                        }
                        controls.push([next, top, wide, SMALL]);
                        next += wide + 8.0;
                    }
                    top - y + 38.0
                }
                Body::Key { .. } => {
                    for control in &line.controls {
                        let rect = match control.look {
                            Look::KeyRow => [
                                x,
                                y + 2.0,
                                controls.first().map_or(w, |r: &UiRect| r[0] - x),
                                54.0,
                            ],
                            Look::Dots => [right - SMALL, y + 15.0, SMALL, SMALL],
                            _ => at_right(control, y + 15.0),
                        };
                        controls.push(rect);
                    }
                    58.0
                }
                Body::Agent { detail, .. } => {
                    let below = agent_below(detail, w);
                    let top = if below.is_some() { 6.0 } else { 15.0 };
                    controls.extend(line.controls.iter().map(|c| at_right(c, y + top)));
                    below.map_or(58.0, |rows| 46.0 + rows.len() as f32 * 18.0)
                }
                Body::Tools => {
                    let mut at = x;
                    let search = line.controls.iter().any(|c| c.look == Look::Search);
                    // Where its own words would be cut, the search takes a line to itself and
                    // the filters the next.
                    let mut drop = 0.0;
                    if search {
                        let wide = (w * 0.3).min(230.0);
                        if wide < kit::text_width(super::FIND, 13.0) + 44.0 {
                            controls.push([x, y + 12.0, w, 32.0]);
                            drop = 40.0;
                        } else {
                            controls.push([x, y + 12.0, wide, 32.0]);
                            at += wide + 10.0;
                        }
                    }
                    // The segments are one track of equal parts.
                    let each = line
                        .controls
                        .iter()
                        .filter(|c| matches!(c.look, Look::Segment(_)))
                        .map(|c| kit::text_width(&c.label, 12.0) + 22.0)
                        .fold(0.0, f32::max);
                    at += 2.0;
                    for _ in line
                        .controls
                        .iter()
                        .filter(|c| matches!(c.look, Look::Segment(_)))
                    {
                        controls.push([at, y + drop + 14.0, each, SMALL]);
                        at += each;
                    }
                    let mut end = w;
                    let mut wrapped_button = false;
                    if let Some(export) = line.controls.last() {
                        // Where the filters leave no room, the button takes the next line.
                        wrapped_button = at + 8.0 + button_w(export) > right;
                        if wrapped_button {
                            controls.push([x, y + drop + 52.0, button_w(export), SMALL]);
                        } else {
                            controls.push(at_right(export, y + drop + 14.0));
                            end = right - button_w(export) - x;
                        }
                    }
                    let taken = at - x;
                    drop + if !wrapped_button && promise_beside(w, end - taken) {
                        56.0
                    } else {
                        let top = if wrapped_button { 88.0 } else { 50.0 };
                        top + wrapped(super::PRIVATE, w).len() as f32 * 18.0 + 10.0
                    }
                }
                Body::Record(..) => {
                    if w < STACKED {
                        52.0
                    } else {
                        39.0
                    }
                }
                Body::Quiet(text) | Body::Problem(text) => {
                    let said = 16.0 + wrapped(text, w).len().max(1) as f32 * 18.0;
                    // A button that goes with the words stands under them.
                    if let Some(control) = line.controls.first() {
                        controls.push([x, y + said, button_w(control), 30.0]);
                        said + 38.0
                    } else {
                        said
                    }
                }
                Body::Footer(_) => {
                    if let Some(control) = line.controls.first() {
                        controls.push([x, y + 12.0, button_w(control), 30.0]);
                    }
                    50.0
                }
                Body::Empty(_, detail) => {
                    if let Some(control) = line.controls.first() {
                        let wide = button_w(control);
                        let rows = wrapped(detail, w.min(420.0)).len() as f32;
                        controls.push([x + (w - wide) * 0.5, y + 58.0 + rows * 18.0, wide, 30.0]);
                    }
                    110.0 + wrapped(detail, w.min(420.0)).len() as f32 * 18.0
                }
            };
            let rect = [x, y, w, tall];
            y += tall;
            if matches!(line.body, Body::Head(..)) {
                key_top = y;
            }
            Placed { rect, controls }
        })
        .collect()
}

pub(super) fn text(
    scene: &mut UiScene,
    rect: UiRect,
    value: &str,
    size: f32,
    color: UiColor,
    weight: Weight,
    mono: bool,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !value.is_empty() {
        scene.text(UiText {
            rect,
            text: value.to_owned(),
            color,
            size,
            weight: weight == Weight::Semibold,
            medium: weight == Weight::Medium,
            mono,
            ..UiText::default()
        });
    }
}

fn fit(value: &str, size: f32, weight: Weight, width: f32) -> String {
    kit::fit_end(value, size, weight, width)
}

fn divider(scene: &mut UiScene, [x, y, w, _]: UiRect, colors: ChromeColors) {
    scene.shape(UiShape {
        rect: [x, y, w, 1.0],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
}

#[derive(Clone, Copy)]
enum Glyph {
    Key,
    Robot,
    Person,
}

/// A small rounded tile with a line glyph.
fn tile(scene: &mut UiScene, at: [f32; 2], size: f32, glyph: Glyph) {
    let [x, y] = at;
    let (top, bottom) = match glyph {
        Glyph::Key => ([0xa0, 0x8a, 0x4a, 255], [0x7a, 0x66, 0x30, 255]),
        Glyph::Robot => ([0xc0, 0x8a, 0x5a, 255], [0x8f, 0x5d, 0x33, 255]),
        Glyph::Person => ([0x5d, 0x62, 0x6d, 255], [0x44, 0x48, 0x52, 255]),
    };
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill: top,
        fill_end: Some(bottom),
        radii: [size * 0.28; 4],
        ..UiShape::default()
    });
    let white = tokens::ON_LENS;
    // Drawn on a 16 unit square in the middle of the tile.
    let k = size * 0.6 / 16.0;
    let o = [x + size * 0.2, y + size * 0.2];
    let p = |a: f32, b: f32| [o[0] + a * k, o[1] + b * k];
    let mut line = |a: [f32; 2], b: [f32; 2]| scene.shape(UiShape::stroke(a, b, 1.3, white));
    match glyph {
        Glyph::Key => {
            line(p(7.7, 8.0), p(14.0, 8.0));
            line(p(14.0, 8.0), p(14.0, 11.0));
            line(p(11.5, 8.0), p(11.5, 10.0));
            scene.shape(UiShape {
                rect: [o[0] + 2.0 * k, o[1] + 5.0 * k, 6.0 * k, 6.0 * k],
                border: white,
                border_width: Some(1.3),
                radii: [3.0 * k; 4],
                ..UiShape::default()
            });
        }
        Glyph::Robot | Glyph::Person => {
            let robot = matches!(glyph, Glyph::Robot);
            if robot {
                line(p(8.0, 5.0), p(8.0, 2.5));
                line(p(6.0, 9.0), p(6.2, 9.0));
                line(p(10.0, 9.0), p(10.2, 9.0));
            } else {
                line(p(6.0, 13.5), p(10.0, 13.5));
            }
            let body = if robot {
                [3.0, 5.0, 10.0, 8.0]
            } else {
                [2.0, 3.0, 12.0, 8.0]
            };
            scene.shape(UiShape {
                rect: [
                    o[0] + body[0] * k,
                    o[1] + body[1] * k,
                    body[2] * k,
                    body[3] * k,
                ],
                border: white,
                border_width: Some(1.3),
                radii: [2.0 * k; 4],
                ..UiShape::default()
            });
        }
    }
}

fn switch(scene: &mut UiScene, rect: UiRect, on: bool, colors: ChromeColors) {
    for shape in kit::switch_shapes(rect, if on { 1.0 } else { 0.0 }, colors) {
        scene.shape(shape);
    }
}

fn button(app: &App, scene: &mut UiScene, rect: UiRect, control: &Control, colors: ChromeColors) {
    let kind = if control.look == Look::Primary {
        ButtonKind::Primary
    } else {
        ButtonKind::Secondary
    };
    let state = ButtonState {
        hot: contains(rect, app.logical_pointer()),
        ..ButtonState::default()
    };
    if control.look == Look::Danger {
        kit::pill_button(scene, rect, "", kind, state, None, colors);
        let wide = kit::text_width_w(&control.label, 12.0, Weight::Medium) + 2.0;
        text(
            scene,
            [rect[0] + (rect[2] - wide) * 0.5, rect[1], wide, rect[3]],
            &control.label,
            12.0,
            colors.danger,
            Weight::Medium,
            false,
        );
    } else {
        kit::pill_button(scene, rect, &control.label, kind, state, None, colors);
    }
}

fn dots(app: &App, scene: &mut UiScene, rect: UiRect, colors: ChromeColors) {
    if contains(rect, app.logical_pointer()) {
        chrome::shape(scene, rect, 8.0, tokens::hover(colors.dark), [0; 4]);
    }
    chrome::icon(
        scene,
        [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
        Icon::Overflow,
        tokens::text_secondary(colors.dark),
    );
}

struct Columns {
    who: f32,
    host: f32,
    outcome: f32,
    age: f32,
}

fn columns(w: f32) -> Columns {
    if w >= WIDE_TABLE {
        Columns {
            who: 150.0,
            host: 130.0,
            outcome: 120.0,
            age: 100.0,
        }
    } else {
        Columns {
            who: 96.0,
            host: 84.0,
            outcome: 90.0,
            age: 84.0,
        }
    }
}

fn record(scene: &mut UiScene, rect: UiRect, r: &Record, age: &str, colors: ChromeColors) {
    let [x, y, w, h] = rect;
    divider(scene, rect, colors);
    let second = tokens::text_secondary(colors.dark);
    let glyph = if r.agent { Glyph::Robot } else { Glyph::Person };
    tile(scene, [x, y + (h - 20.0) * 0.5], 20.0, glyph);
    let tone = match r.kind {
        RecordOutcome::Done => colors.status_color(Status::Succeeded),
        RecordOutcome::Failed => colors.danger,
        RecordOutcome::Started => colors.status_color(Status::Working),
        RecordOutcome::Uncertain => colors.status_color(Status::AwaitingInput),
    };
    if w < STACKED {
        let outcome = kit::text_width(&r.outcome, 12.0) + 4.0;
        let ago = kit::text_width(age, 12.0) + 4.0;
        let right = x + w;
        let room = (w - 28.0 - outcome.max(ago) - 8.0).max(0.0);
        let names = format!("{} \u{b7} {}", r.who, r.host);
        let names = fit(&names, 13.0, Weight::Regular, room);
        let what = fit(&r.what, 12.0, Weight::Regular, room);
        let top = [x + 28.0, y + 7.0, room, 19.0];
        text(
            scene,
            top,
            &names,
            13.0,
            colors.text,
            Weight::Regular,
            false,
        );
        let under = [x + 28.0, y + 28.0, room, 17.0];
        text(
            scene,
            under,
            &what,
            12.0,
            second,
            Weight::Regular,
            r.command,
        );
        let at = [right - outcome, y + 7.0, outcome, 19.0];
        text(scene, at, &r.outcome, 12.0, tone, Weight::Regular, false);
        let at = [right - ago, y + 28.0, ago, 17.0];
        text(scene, at, age, 12.0, second, Weight::Regular, false);
        return;
    }
    let col = columns(w);
    let cell = |scene: &mut UiScene, at: f32, wide: f32, value: &str, color, mono: bool| {
        let size = if mono { 12.0 } else { 13.0 };
        let shown = if mono {
            // A monospace column is 0.6 em wide.
            let room = (wide / (size * 0.6)).max(1.0) as usize;
            if value.chars().count() > room {
                let head: String = value.chars().take(room.saturating_sub(1)).collect();
                format!("{head}\u{2026}")
            } else {
                value.to_owned()
            }
        } else {
            fit(value, size, Weight::Regular, wide)
        };
        text(
            scene,
            [at, y, wide, h],
            &shown,
            size,
            color,
            Weight::Regular,
            mono,
        );
    };
    cell(scene, x + 28.0, col.who - 36.0, &r.who, colors.text, false);
    cell(
        scene,
        x + col.who,
        col.host - 8.0,
        &r.host,
        colors.text,
        false,
    );
    let what_at = x + col.who + col.host;
    let what = (w - col.who - col.host - col.outcome - col.age).max(0.0);
    cell(scene, what_at, what - 10.0, &r.what, colors.text, r.command);
    let tone = match r.kind {
        RecordOutcome::Done => colors.status_color(Status::Succeeded),
        RecordOutcome::Failed => colors.danger,
        RecordOutcome::Started => colors.status_color(Status::Working),
        RecordOutcome::Uncertain => colors.status_color(Status::AwaitingInput),
    };
    cell(
        scene,
        what_at + what,
        col.outcome - 8.0,
        &r.outcome,
        tone,
        false,
    );
    cell(
        scene,
        what_at + what + col.outcome,
        col.age,
        age,
        second,
        false,
    );
}

fn draw_line(app: &App, scene: &mut UiScene, line: &Line, at: &Placed, colors: ChromeColors) {
    let [x, y, w, h] = at.rect;
    let second = tokens::text_secondary(colors.dark);
    let ok = colors.status_color(Status::Succeeded);
    match &line.body {
        Body::Head(title, sub) => {
            let wide = kit::text_width_w(title, 15.0, Weight::Semibold) + 4.0;
            text(
                scene,
                [x, y + 8.0, wide, SMALL],
                title,
                15.0,
                colors.text,
                Weight::Semibold,
                false,
            );
            text(
                scene,
                [x + wide + 8.0, y + 8.0, w - wide - 160.0, SMALL],
                sub,
                12.0,
                second,
                Weight::Regular,
                false,
            );
        }
        Body::Group(name) => text(
            scene,
            [x, y + 6.0, w, 20.0],
            &fit(name, 12.0, Weight::Semibold, w),
            12.0,
            second,
            Weight::Semibold,
            false,
        ),
        Body::Forward {
            title,
            sentence,
            word,
            tone,
        } => {
            divider(scene, at.rect, colors);
            let has_dots = line.controls.iter().any(|c| c.look == Look::Dots);
            let word_w = word_width(word);
            let word_x = x + w - word_w - if has_dots { SMALL + 8.0 } else { 0.0 };
            let left = x + 46.0;
            let room = sentence_room(line, word, w);
            text(
                scene,
                [left, y + 9.0, room, 19.0],
                &fit(title, 13.0, Weight::Medium, room),
                13.0,
                colors.text,
                Weight::Medium,
                false,
            );
            let rows = wrapped(sentence, room);
            for (i, row) in rows.iter().take(2).enumerate() {
                // A sentence longer than two lines ends in an ellipsis.
                let shown = if i == 1 && rows.len() > 2 {
                    fit(&rows[1..].join(" "), 12.0, Weight::Regular, room)
                } else {
                    row.clone()
                };
                text(
                    scene,
                    [left, y + 29.0 + i as f32 * 18.0, room + 4.0, 18.0],
                    &shown,
                    12.0,
                    second,
                    Weight::Regular,
                    false,
                );
            }
            let color = match tone {
                Tone::Ok => ok,
                Tone::Bad => colors.danger,
                Tone::Plain => second,
            };
            text(
                scene,
                [word_x, y + 18.0, word_w, 20.0],
                word,
                12.0,
                color,
                Weight::Medium,
                false,
            );
        }
        Body::InlineForward(words) => super::inline::draw(app, scene, line, words, at),
        Body::Note {
            before,
            bold,
            after,
        } => {
            chrome::shape(
                scene,
                [x, y, w, h - 6.0],
                9.0,
                tokens::tray(colors.dark),
                [0; 4],
            );
            let link = line.controls.first().map_or("", |c| c.label.as_str());
            for t in note_tokens(before, bold, after, link, w - 24.0) {
                let color = if t.link {
                    tokens::accent_ink(colors.accent, colors.dark)
                } else {
                    colors.text
                };
                let weight = if t.bold || t.link {
                    Weight::Medium
                } else {
                    Weight::Regular
                };
                let rect = [x + 12.0 + t.at[0], y + 8.0 + t.at[1], t.wide + 3.0, 18.0];
                text(scene, rect, &t.text, 12.0, color, weight, false);
            }
        }
        Body::KeyDetails(name, state) => {
            text(
                scene,
                [x, y + 5.0, w, 21.0],
                &fit(name, 16.0, Weight::Semibold, w),
                16.0,
                colors.text,
                Weight::Semibold,
                false,
            );
            text(
                scene,
                [x, y + 30.0, w, 18.0],
                &fit(state, 12.0, Weight::Regular, w),
                12.0,
                second,
                Weight::Regular,
                false,
            );
        }
        Body::KeyActions => {}
        Body::KeyServer(server) => {
            divider(scene, at.rect, colors);
            text(
                scene,
                [x, y + 7.0, w, 20.0],
                &fit(server, 13.0, Weight::Medium, w),
                13.0,
                colors.text,
                Weight::Medium,
                false,
            );
        }
        Body::Key {
            name,
            state,
            detail,
            selected,
            ..
        } => {
            divider(scene, at.rect, colors);
            if *selected {
                chrome::shape(
                    scene,
                    [x, y + 2.0, w, h - 4.0],
                    8.0,
                    tokens::hover(colors.dark),
                    [0; 4],
                );
            }
            tile(scene, [x + 4.0, y + 16.0], 26.0, Glyph::Key);
            let left = x + 40.0;
            let room = at
                .controls
                .first()
                .map_or(w - 40.0, |r| r[0] - left - 6.0)
                .max(0.0);
            text(
                scene,
                [left, y + 9.0, room, 19.0],
                &fit(name, 13.0, Weight::Medium, room),
                13.0,
                colors.text,
                Weight::Medium,
                false,
            );
            let summary = detail.split(" · Your key agent").next().unwrap_or(detail);
            let summary = if summary.starts_with("Your key agent") || summary.is_empty() {
                state
            } else {
                summary
            };
            text(
                scene,
                [left, y + 30.0, room, 18.0],
                &fit(summary, 12.0, Weight::Regular, room),
                12.0,
                second,
                Weight::Regular,
                false,
            );
        }
        Body::Agent { label, detail } => {
            divider(scene, at.rect, colors);
            tile(scene, [x, y + 14.0], 26.0, Glyph::Robot);
            let left = x + 38.0;
            let room = (w - 40.0 - 120.0).max(0.0);
            text(
                scene,
                [left, y + 9.0, room, 19.0],
                &fit(label, 13.0, Weight::Medium, room),
                13.0,
                colors.text,
                Weight::Medium,
                false,
            );
            let (top, wide, rows) = match agent_below(detail, w) {
                Some(rows) => (y + 37.0, w - 40.0, rows),
                None => (y + 30.0, room, wrapped(detail, room)),
            };
            for (i, row) in rows.iter().enumerate() {
                text(
                    scene,
                    [left, top + i as f32 * 18.0, wide + 4.0, 18.0],
                    row,
                    12.0,
                    second,
                    Weight::Regular,
                    false,
                );
            }
        }
        Body::Tools => tools(app, scene, line, at, colors),
        Body::Record(r, age) => record(scene, at.rect, r, age, colors),
        Body::Quiet(value) | Body::Problem(value) => {
            let color = if matches!(line.body, Body::Problem(_)) {
                colors.danger
            } else {
                second
            };
            for (i, row) in wrapped(value, w).iter().enumerate() {
                let rect = [x, y + 8.0 + i as f32 * 18.0, w, 18.0];
                text(scene, rect, row, 12.0, color, Weight::Regular, false);
            }
        }
        Body::Footer(note) => {
            divider(scene, at.rect, colors);
            let wide = kit::text_width(note, 12.0) + 4.0;
            text(
                scene,
                [x + w - wide, y + 12.0, wide, 30.0],
                note,
                12.0,
                second,
                Weight::Regular,
                false,
            );
        }
        Body::Empty(title, detail) => {
            let centred = |scene: &mut UiScene, top: f32, value: &str, size, color, weight| {
                let wide = kit::text_width_w(value, size, weight) + 4.0;
                let rect = [x + (w - wide) * 0.5, top, wide, 20.0];
                text(scene, rect, value, size, color, weight, false);
            };
            centred(scene, y + 24.0, title, 14.0, colors.text, Weight::Semibold);
            for (i, row) in wrapped(detail, w.min(420.0)).iter().enumerate() {
                let top = y + 48.0 + i as f32 * 18.0;
                centred(scene, top, row, 12.0, second, Weight::Regular);
            }
        }
    }
    for (rect, control) in at.controls.iter().zip(&line.controls) {
        match control.look {
            Look::Switch(on) => switch(scene, *rect, on, colors),
            Look::Button | Look::Danger | Look::Primary => {
                button(app, scene, *rect, control, colors)
            }
            Look::Dots => dots(app, scene, *rect, colors),
            // Drawn with their line.
            Look::Link | Look::Search | Look::Segment(_) | Look::Inline | Look::KeyRow => {}
        }
    }
}

pub(super) fn search_area([x, y, w, h]: UiRect) -> UiRect {
    [x + 32.0, y, (w - 40.0).max(0.0), h]
}

fn tools(app: &App, scene: &mut UiScene, line: &Line, at: &Placed, colors: ChromeColors) {
    let [x, y, w, _] = at.rect;
    let second = tokens::text_secondary(colors.dark);
    let mut segments: Vec<(UiRect, &str, bool)> = Vec::new();
    let mut end = x;
    let mut export = x + w;
    // A search that has a line to itself pushes everything else down one.
    let drop = at
        .controls
        .first()
        .filter(|search| search[2] >= w)
        .map_or(0.0, |_| 40.0);
    for (rect, control) in at.controls.iter().zip(&line.controls) {
        match control.look {
            Look::Search => {
                let [sx, sy, _, sh] = *rect;
                chrome::shape(scene, *rect, 9.0, tokens::field(colors.dark), [0; 4]);
                chrome::icon(scene, [sx + 16.0, sy + sh * 0.5], Icon::Search, second);
                let state = app.cx.pages.0.borrow();
                crate::app::field_editor::Line {
                    text: &control.label,
                    edit: &state.query_edit,
                    preedit: (state.popup.is_none() && state.row == 0 && state.column == 0)
                        .then_some(&app.preedit),
                }
                .draw(scene, search_area(*rect), 13.0, super::FIND, colors);
            }
            Look::Segment(on) => {
                segments.push((*rect, control.label.as_str(), on));
                end = rect[0] + rect[2] + 2.0;
            }
            _ if rect[1] <= y + drop + 20.0 => export = rect[0],
            _ => {}
        }
    }
    if let Some((first, ..)) = segments.first() {
        let track = [
            first[0] - 2.0,
            first[1] - 2.0,
            first[2] * segments.len() as f32 + 4.0,
            first[3] + 4.0,
        ];
        let labels: Vec<&str> = segments.iter().map(|s| s.1).collect();
        let on = segments.iter().position(|s| s.2).unwrap_or(0);
        kit::segmented(scene, track, &labels, on, kit::SegSize::Standard, colors);
    }
    // The promise sits beside the filter where there is room, else under it; never cut.
    let wide = promise_width();
    let below = at
        .controls
        .last()
        .is_some_and(|button| button[1] > y + drop + 20.0);
    if !below && promise_beside(w, export - end) {
        let rect = [export - wide - 12.0, y + drop + 14.0, wide, SMALL];
        text(
            scene,
            rect,
            super::PRIVATE,
            11.5,
            second,
            Weight::Regular,
            false,
        );
    } else {
        let top = y + drop + if below { 88.0 } else { 50.0 };
        for (i, row) in wrapped(super::PRIVATE, w).iter().enumerate() {
            let rect = [x, top + i as f32 * 18.0, w, 18.0];
            text(scene, rect, row, 11.5, second, Weight::Regular, false);
        }
    }
}

/// The popup's rectangle and its rows.
fn popup_places(popup: &Popup, area: UiRect) -> (UiRect, Vec<(usize, UiRect)>) {
    let shown = popup.items.len().min(POPUP_ROWS);
    let tall = POPUP_HEAD + shown as f32 * POPUP_ROW + 12.0;
    let wide = POPUP_W.min(area[2] - 16.0);
    let [fx, fy, fw, fh] = popup.from;
    let x = (fx + fw - wide)
        .max(area[0] + 8.0)
        .min(area[0] + area[2] - wide - 8.0);
    let mut y = fy + fh + 4.0;
    if y + tall > area[1] + area[3] {
        y = (fy - tall - 4.0).max(area[1] + 4.0);
    }
    let rows = (popup.first..popup.first + shown)
        .enumerate()
        .map(|(line, index)| {
            let top = y + 6.0 + POPUP_HEAD + line as f32 * POPUP_ROW;
            (index, [x + 6.0, top, wide - 12.0, POPUP_ROW])
        })
        .collect();
    ([x, y, wide, tall], rows)
}

/// The item of the row at `point`.
pub(super) fn popup_row(popup: &Popup, area: UiRect, point: [f32; 2]) -> Option<usize> {
    let (_, rows) = popup_places(popup, area);
    let found = rows.into_iter().find(|(_, r)| contains(*r, point));
    found.map(|(index, _)| index)
}

pub(super) fn popup_hit(popup: &Popup, area: UiRect, point: [f32; 2]) -> Option<Cmd> {
    let index = popup_row(popup, area, point)?;
    popup.items.get(index).map(|(_, cmd)| cmd.clone())
}

fn popup(app: &App, scene: &mut UiScene, popup: &Popup, area: UiRect, colors: ChromeColors) {
    let (rect, rows) = popup_places(popup, area);
    kit::popover_surface(scene, rect, kit::Radius::Popover, colors);
    text(
        scene,
        [rect[0] + 16.0, rect[1] + 8.0, rect[2] - 32.0, 20.0],
        &fit(&popup.title, 11.5, Weight::Semibold, rect[2] - 32.0),
        11.5,
        tokens::text_tertiary(colors.dark),
        Weight::Semibold,
        false,
    );
    let pointer = app.logical_pointer();
    let (shown, ends) = (rows.len(), rows.first().copied().zip(rows.last().copied()));
    for (index, row) in rows {
        let Some((label, _)) = popup.items.get(index) else {
            continue;
        };
        let lit = index == popup.at || contains(row, pointer);
        let title = fit(label, 13.0, Weight::Medium, row[2] - 24.0);
        kit::menu_row(
            scene,
            row,
            &kit::RowSpec::new(&title),
            if lit {
                kit::RowState::Selected
            } else {
                kit::RowState::Normal
            },
            colors,
        );
    }
    if let Some(((_, top), (_, end))) = ends {
        let area = [top[0], top[1], top[2], end[1] + end[3] - top[1]];
        let all = popup.items.len();
        kit::scroll_affordance(scene, area, popup.first, shown, all, colors.surface, colors);
    }
}

pub(super) fn page_bottom(placed: &[Placed], area: UiRect) -> f32 {
    placed
        .iter()
        .map(|p| p.rect[1] + p.rect[3])
        .fold(area[1], f32::max)
}

pub(super) fn draw(app: &App, scene: &mut UiScene, lines: &[Line], area: UiRect, keys: bool) {
    let colors = app.chrome_colors();
    let (row, column, ring, scroll, open) = {
        let mut state = app.cx.pages.0.borrow_mut();
        let end = page_bottom(&place(lines, area, 0.0), area);
        let most = (end - area[1] - area[3] + 8.0).max(0.0);
        state.scroll = state.scroll.min(most);
        (
            state.row,
            state.column,
            state.ring && keys,
            state.scroll,
            state.popup.clone(),
        )
    };
    let placed = place(lines, area, scroll);
    let start = scene.len();
    let mut focus = 0;
    for (line, at) in lines.iter().zip(&placed) {
        let visible = at.rect[1] < area[1] + area[3] && at.rect[1] + at.rect[3] > area[1];
        if visible {
            draw_line(app, scene, line, at, colors);
            if ring
                && !line.controls.is_empty()
                && focus == row
                && let Some(rect) = at.controls.get(column)
            {
                kit::focus_ring(scene, *rect, colors);
            }
        }
        focus += usize::from(!line.controls.is_empty());
    }
    scene.clip_rows_from(start, area);
    if let Some(open) = open {
        popup(app, scene, &open, area, colors);
    }
}
