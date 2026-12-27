//! How the panel is laid out, drawn and spoken. One pass places everything: with a scene it
//! draws, without one it only says where the controls are, so pressing reads what is shown.

use super::super::hosts::{self, Host};
use super::super::view::{self, Column};
use super::fields::{self, Field, Record};
use super::{
    APPLIES, App, CLOSE_FIRST, CONNECT, DOWNLOAD, GO_TO_PANE, NEED_PANE, REMOVE, SAVES, Stop, TABS,
    TEST, UPLOAD, UiRect, UiScene, activate, contains, menu, read_only, shown, stops, switch_tab,
    text_of,
};
use crate::app::appearance::{ChromeColors, Status};
use crate::app::chrome::{self, Icon};
use crate::app::environment_tag;
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::menu_glyphs::{self, Glyph};
use crate::app::process_tile::TileKind;
use crate::app::tokens;

const SIDE: f32 = 14.0;
const HEAD: f32 = 158.0;
const FOOT: f32 = 49.0;
const GAP: f32 = 12.0;
const CAP: f32 = 23.0;
const BOX: f32 = 34.0;
const HELP: f32 = 17.0;
const USER_W: f32 = 84.0;
const PORT_W: f32 = 64.0;

const FROM_CONFIG: &str = "From your SSH config";
const CHAIN_HELP: &str = "A jump host. For a chain, choose several in order.";
const DEFAULT_KEY: &str = "Default (ssh decides)";
/// A value of the SSH config that could not be read, or one a short read does not carry.
const NOT_READ: &str = "Not read";
const CONFIG_KEY: &str = "Set by the SSH config";
const UNREAD: &str = "Its settings could not be read.";
const MORE: &str = "More options";
const MORE_WORDS: &str = "upload folder, agent forwarding";
const OPEN_FILE: &str = "Open the File";
const EDIT_HERE: &str = "Edit Here Instead";
const FROM_GROUP: &str = "from group";
const TAB_NAMES: [&str; 4] = ["Details", "Forwards", "Activity", "Agents"];

/// Where a control is.
#[derive(Clone, Copy)]
struct Hit {
    stop: Stop,
    rect: UiRect,
    /// The tab, for the tab list.
    tab: usize,
    /// It scrolls with the fields.
    body: bool,
}

struct Pen<'a> {
    scene: Option<&'a mut UiScene>,
    colors: ChromeColors,
    hits: Vec<Hit>,
    body: bool,
    /// The control with the keyboard ring.
    ring: Stop,
    pointer: [f32; 2],
}

impl Pen<'_> {
    fn hit(&mut self, stop: Stop, rect: UiRect) {
        self.hits.push(Hit {
            stop,
            rect,
            tab: 0,
            body: self.body,
        });
    }

    fn text(&mut self, rect: UiRect, text: &str, size: f32, color: UiColor, weight: Weight) {
        if let Some(scene) = self.scene.as_deref_mut() {
            words(scene, rect, text, size, color, weight);
        }
    }

    /// `text` cut to the rectangle.
    fn cut(&mut self, rect: UiRect, text: &str, size: f32, color: UiColor, weight: Weight) {
        let shown = kit::fit_end(text, size, weight, rect[2]);
        self.text(
            [rect[0], rect[1], rect[2] + 1.0, rect[3]],
            &shown,
            size,
            color,
            weight,
        );
    }

    fn shape(&mut self, shape: UiShape) {
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.shape(shape);
        }
    }

    fn fill(&mut self, rect: UiRect, radius: f32, color: UiColor) {
        self.shape(UiShape {
            rect,
            fill: color,
            border_width: Some(0.0),
            radii: [radius; 4],
            ..UiShape::default()
        });
    }

    fn outline(&mut self, rect: UiRect, radius: f32, color: UiColor, width: f32) {
        self.shape(UiShape {
            rect,
            border: color,
            border_width: Some(width),
            radii: [radius; 4],
            ..UiShape::default()
        });
    }

    fn glyph(&mut self, at: [f32; 2], glyph: Glyph, color: UiColor) {
        if let Some(scene) = self.scene.as_deref_mut() {
            menu_glyphs::draw(scene, at, glyph, color);
        }
    }

    fn icon(&mut self, at: [f32; 2], icon: Icon, color: UiColor) {
        if let Some(scene) = self.scene.as_deref_mut() {
            chrome::icon(scene, at, icon, color);
        }
    }

    /// The keyboard ring of `stop`, when it has it.
    fn ring(&mut self, stop: Stop, rect: UiRect) {
        if self.ring == stop && stop != Stop::None {
            let colors = self.colors;
            if let Some(scene) = self.scene.as_deref_mut() {
                kit::focus_ring(scene, rect, colors);
            }
        }
    }

    fn button(&mut self, stop: Stop, rect: UiRect, label: &str, kind: ButtonKind, disabled: bool) {
        self.hit(stop, rect);
        let hot = !disabled && contains(rect, self.pointer);
        let colors = self.colors;
        let focused = self.ring == stop;
        if let Some(scene) = self.scene.as_deref_mut() {
            kit::pill_button(
                scene,
                rect,
                label,
                kind,
                ButtonState {
                    hot,
                    disabled,
                    focused,
                    ..ButtonState::default()
                },
                None,
                colors,
            );
        }
    }

    fn second(&self) -> UiColor {
        tokens::text_secondary(self.colors.dark)
    }

    fn line(&self) -> UiColor {
        tokens::line(self.colors.dark)
    }
}

pub(super) fn words(
    scene: &mut UiScene,
    rect: UiRect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: Weight,
) {
    if rect[2] <= 0.0 {
        return;
    }
    scene.text(UiText {
        rect,
        text: text.to_owned(),
        color,
        size,
        weight: weight == Weight::Semibold,
        medium: weight == Weight::Medium,
        ..UiText::default()
    });
}

/// `ops@10.0.4.21 · 2 panes open`, or with what is wrong.
fn state_of(host: &Host) -> Option<String> {
    match host.panes.len() {
        0 => hosts::trouble_short(host),
        1 => Some("1 pane open".to_owned()),
        n => Some(format!("{n} panes open")),
    }
}

fn subtitle(host: &Host) -> String {
    match state_of(host) {
        Some(state) => format!("{} \u{b7} {state}", host.address),
        None => host.address.clone(),
    }
}

/// The subtitle in `room`: the address gives way, so what the host is doing stays whole.
fn fitted_subtitle(host: &Host, room: f32) -> String {
    let fit = |text: &str, room: f32| kit::fit_end(text, 12.0, Weight::Regular, room);
    match state_of(host) {
        Some(state) => {
            let tail = format!(" \u{b7} {state}");
            let address = fit(&host.address, room - kit::text_width(&tail, 12.0));
            format!("{address}{tail}")
        }
        None => fit(&host.address, room),
    }
}

fn primary_label(host: &Host) -> &'static str {
    if host.panes.is_empty() {
        CONNECT
    } else {
        GO_TO_PANE
    }
}

fn tab_labels(app: &App, host: &Host) -> [String; 4] {
    let count = |name: &str, n: usize| {
        if n > 0 {
            format!("{name} {n}")
        } else {
            name.to_owned()
        }
    };
    [
        TAB_NAMES[0].to_owned(),
        count(TAB_NAMES[1], host.forwards_open),
        TAB_NAMES[2].to_owned(),
        count(TAB_NAMES[3], view::grants(app, &host.id)),
    ]
}

// ---------------------------------------------------------------- header

fn header(app: &App, pen: &mut Pen<'_>, host: &Host, [x, y, w, _]: UiRect) {
    let colors = pen.colors;
    let second = pen.second();
    let (left, inner) = (x + SIDE, w - 2.0 * SIDE);
    let status = if !host.panes.is_empty() {
        Some(Status::Succeeded)
    } else if host.last_end.is_some() {
        Some(Status::Failed)
    } else {
        None
    };
    if let Some(scene) = pen.scene.as_deref_mut() {
        kit::glyph_tile(
            scene,
            [left, y + 18.0],
            32.0,
            TileKind::Servers,
            status,
            colors.surface,
            colors,
        );
    }
    let capsule = host.env.as_ref().map_or(0.0, |env| env.width());
    let text_left = left + 42.0;
    let room = (x + w - SIDE - text_left - capsule - 8.0).max(0.0);
    let name = kit::fit_end(&host.label, 16.0, Weight::Semibold, room - 24.0);
    let name_w = kit::text_width_w(&name, 16.0, Weight::Semibold);
    pen.text(
        [text_left, y + 16.0, (room - 20.0).max(0.0), 20.0],
        &name,
        16.0,
        colors.text,
        Weight::Semibold,
    );
    let star = [text_left + name_w + 8.0, y + 16.0, 20.0, 20.0];
    pen.hit(Stop::Star, star);
    let ink = if host.favorite {
        colors.status_color(Status::AwaitingInput)
    } else {
        tokens::text_tertiary(colors.dark)
    };
    pen.glyph([star[0] + 10.0, star[1] + 10.0], Glyph::Star, ink);
    pen.ring(Stop::Star, star);
    pen.text(
        [text_left, y + 36.0, room + 1.0, 17.0],
        &fitted_subtitle(host, room),
        12.0,
        second,
        Weight::Regular,
    );
    if let Some(env) = &host.env
        && let Some(scene) = pen.scene.as_deref_mut()
    {
        let width = capsule.min(inner - 42.0);
        environment_tag::draw(
            scene,
            [x + w - SIDE - width, y + 23.0, width, 20.0],
            env,
            colors,
        );
    }
    buttons(pen, host, [left, y + 64.0, inner, 36.0]);
    tabs(app, pen, host, [left, y + 112.0, inner, 34.0]);
}

fn buttons(pen: &mut Pen<'_>, host: &Host, [x, y, w, h]: UiRect) {
    let open = !host.panes.is_empty();
    let second = pen.second();
    let dots = [x + w - 26.0, y + 5.0, 26.0, 26.0];
    let width = |label: &str| kit::text_width_w(label, 12.5, Weight::Medium) + 20.0;
    let download = [dots[0] - 6.0 - width(DOWNLOAD), y, width(DOWNLOAD), h];
    let upload = [download[0] - 8.0 - width(UPLOAD), y, width(UPLOAD), h];
    let chevron = [upload[0] - 8.0 - 34.0, y, 34.0, h];
    let primary = [x, y, (chevron[0] - 2.0 - x).max(0.0), h];
    let label = format!(
        "{} {}",
        primary_label(host),
        kit::format_chord("enter", kit::MAC)
    );
    pen.button(Stop::Primary, primary, &label, ButtonKind::Primary, false);
    pen.button(Stop::Chevron, chevron, "", ButtonKind::Primary, false);
    pen.icon(
        [chevron[0] + 17.0, y + h * 0.5],
        Icon::ChevronDown,
        tokens::ON_LENS,
    );
    pen.button(Stop::Upload, upload, UPLOAD, ButtonKind::Secondary, !open);
    pen.button(
        Stop::Download,
        download,
        DOWNLOAD,
        ButtonKind::Secondary,
        !open,
    );
    pen.hit(Stop::Dots, dots);
    if contains(dots, pen.pointer) {
        let wash = tokens::hover(pen.colors.dark);
        pen.fill(dots, 8.0, wash);
    }
    pen.icon([dots[0] + 13.0, y + h * 0.5], Icon::Overflow, second);
    pen.ring(Stop::Dots, dots);
    // Why the two transfers are off, under the pointer or the keyboard.
    let asked = |stop, rect| pen.ring == stop || contains(rect, pen.pointer);
    if !open && (asked(Stop::Upload, upload) || asked(Stop::Download, download)) {
        hint(pen, [x, y + h + 2.0, w], NEED_PANE);
    }
}

/// A short reason, hung under a control that is off.
fn hint(pen: &mut Pen<'_>, [x, y, w]: [f32; 3], words: &str) {
    let width = (kit::text_width(words, 12.0) + 20.0).min(w);
    let rect = [x + w - width, y, width, 24.0];
    let colors = pen.colors;
    if let Some(scene) = pen.scene.as_deref_mut() {
        kit::popover_surface(scene, rect, kit::Radius::HoverCard, colors);
    }
    let second = pen.second();
    pen.cut(
        [rect[0] + 10.0, rect[1] + 4.0, width - 16.0, 16.0],
        words,
        12.0,
        second,
        Weight::Regular,
    );
}

fn tabs(app: &App, pen: &mut Pen<'_>, host: &Host, [x, y, w, h]: UiRect) {
    let colors = pen.colors;
    pen.fill([x, y, w, h], 10.0, tokens::tray(colors.dark));
    let labels = tab_labels(app, host);
    let mut left = x + 3.0;
    for (i, label) in labels.iter().enumerate() {
        let width = (kit::text_width_w(label, 12.5, Weight::Medium) + 22.0).min(x + w - 3.0 - left);
        let item = [left, y + 3.0, width.max(0.0), h - 6.0];
        let on = i == app.cx.panel.tab;
        if on {
            pen.shape(view::raised(item, 8.0, colors.dark));
        }
        pen.hits.push(Hit {
            stop: Stop::Tabs,
            rect: item,
            tab: i,
            body: false,
        });
        let ink = if on { colors.text } else { pen.second() };
        pen.text(
            [item[0] + 11.0, y + 8.0, (width - 16.0).max(0.0), 18.0],
            label,
            12.5,
            ink,
            Weight::Medium,
        );
        if on {
            pen.ring(Stop::Tabs, item);
        }
        left += width + 2.0;
    }
}

// ---------------------------------------------------------------- fields

/// What a box holds.
struct Box_<'a> {
    stop: Stop,
    value: String,
    placeholder: &'a str,
    mono: bool,
    read_only: bool,
    invalid: bool,
    /// Words at the right, and their colour.
    note: Option<(String, UiColor)>,
    chevron: bool,
}

impl<'a> Box_<'a> {
    fn new(stop: Stop, value: String) -> Self {
        Self {
            stop,
            value,
            placeholder: "",
            mono: false,
            read_only: false,
            invalid: false,
            note: None,
            chevron: false,
        }
    }
}

fn label(pen: &mut Pen<'_>, at: [f32; 2], width: f32, text: &str) {
    let second = pen.second();
    pen.text(
        [at[0], at[1], width, 17.0],
        text,
        12.0,
        second,
        Weight::Semibold,
    );
}

/// The ground of a box: its fill, and the outline of the keyboard or of a refusal.
fn ground(app: &App, pen: &mut Pen<'_>, stop: Stop, rect: UiRect, invalid: bool) {
    let colors = pen.colors;
    pen.hit(stop, rect);
    pen.fill(rect, 9.0, tokens::field(colors.dark));
    let here = view::focus(app) == Column::Panel && app.cx.panel.stop == stop;
    if invalid {
        pen.outline(rect, 9.0, colors.danger, 1.5);
        pen.ring(stop, rect);
    } else if here {
        pen.outline(rect, 9.0, colors.accent, 2.0);
    }
}

/// The text of a typed box, with the caret while it has the keyboard.
fn entry(app: &App, pen: &mut Pen<'_>, rect: UiRect, item: &Box_<'_>) {
    let [x, y, w, _] = rect;
    let here = view::focus(app) == Column::Panel
        && app.cx.panel.stop == item.stop
        && !item.read_only
        && app
            .cx
            .panel
            .menu
            .as_ref()
            .is_none_or(|_| menu::filters(app));
    let ink = if item.read_only {
        pen.second()
    } else {
        pen.colors.text
    };
    let size = if item.mono { 12.5 } else { 13.0 };
    let line = [x, y + 8.0, w.max(0.0), 18.0];
    if item.value.is_empty() && !item.placeholder.is_empty() && (!here || app.preedit.is_empty()) {
        let faint = tokens::text_tertiary(pen.colors.dark);
        pen.cut(
            [x + if here { 3.0 } else { 0.0 }, y + 8.0, w - 3.0, 18.0],
            item.placeholder,
            size,
            faint,
            Weight::Regular,
        );
        if !here {
            return;
        }
    }
    let caret = app.cx.panel.caret.min(item.value.chars().count());
    let text = if here && !app.preedit.is_empty() {
        let mut chars: Vec<char> = item.value.chars().collect();
        chars.splice(caret..caret, app.preedit.chars());
        chars.into_iter().collect()
    } else {
        item.value.clone()
    };
    if let Some(scene) = pen.scene.as_deref_mut()
        && w > 0.0
    {
        scene.text(UiText {
            rect: line,
            text,
            color: ink,
            size,
            mono: item.mono,
            caret: here,
            caret_index: here.then_some(caret + app.preedit.chars().count()),
            ellipsize_start: here,
            clip: Some(line),
            ..UiText::default()
        });
    }
}

/// One box with one value.
fn boxed(app: &App, pen: &mut Pen<'_>, rect: UiRect, item: Box_<'_>) {
    let [x, y, w, h] = rect;
    ground(app, pen, item.stop, rect, item.invalid);
    let second = pen.second();
    let mut right = x + w - 11.0;
    if item.chevron {
        pen.icon([right - 6.0, y + h * 0.5], Icon::ChevronDown, second);
        right -= 20.0;
    }
    if let Some((note, color)) = &item.note {
        let width = (kit::text_width(note, 12.0) + 2.0).min(w * 0.6);
        right -= width;
        pen.cut(
            [right, y + 9.0, width, 17.0],
            note,
            12.0,
            *color,
            Weight::Regular,
        );
        right -= 8.0;
    }
    let room = (right - x - 11.0).max(0.0);
    if item.chevron {
        // A chosen value, not typed.
        if let Some(scene) = pen.scene.as_deref_mut() {
            let size = if item.mono { 12.5 } else { 13.0 };
            scene.text(UiText {
                rect: [x + 11.0, y + 8.0, room + 1.0, 18.0],
                text: kit::fit_end(&item.value, size, Weight::Regular, room),
                color: pen.colors.text,
                size,
                mono: item.mono,
                ..UiText::default()
            });
        }
    } else {
        entry(app, pen, [x + 11.0, y, room, h], &item);
    }
}

/// The rule under a refused field: a warning mark and the words, wrapped.
fn rule(pen: &mut Pen<'_>, x: f32, y: f32, w: f32, why: &str) -> f32 {
    let danger = pen.colors.danger;
    if let Some(scene) = pen.scene.as_deref_mut() {
        let mid = [x + 7.0, y + 8.0];
        let point = |dx: f32, dy: f32| [mid[0] + dx, mid[1] + dy];
        for (a, b) in [
            (point(0.0, -5.5), point(6.0, 5.0)),
            (point(6.0, 5.0), point(-6.0, 5.0)),
            (point(-6.0, 5.0), point(0.0, -5.5)),
            (point(0.0, -1.5), point(0.0, 1.5)),
            (point(0.0, 3.2), point(0.1, 3.2)),
        ] {
            scene.shape(UiShape::stroke(a, b, 1.4, danger));
        }
    }
    let mut at = y;
    for line in kit::wrap_lines(why, w - 20.0, 12.0, 4) {
        pen.text(
            [x + 20.0, at, w - 16.0, HELP],
            &line,
            12.0,
            danger,
            Weight::Regular,
        );
        at += HELP;
    }
    at - y
}

/// The words of the refusal of a field, if it has one.
fn refused<'a>(app: &'a App, record: &Record, field: Field) -> Option<&'a str> {
    app.cx.panel.drafts.get(&record.id, field)?.error.as_deref()
}

/// What a field shows when the host follows the SSH config and is not edited here: the value
/// saved here, else the one the config gives.
fn effective(app: &App, record: &Record, field: Field) -> String {
    let read = app.cx.panel.effective.get(&record.id);
    let found = read.and_then(Option::as_ref);
    let saved = record.saved(field);
    // A read that failed says so; an empty field would claim the file sets nothing.
    let failed = matches!(read, Some(None));
    let from = |get: fn(&fields::Effective) -> &str| {
        let missing = if failed { NOT_READ } else { "" };
        found.map_or(missing, get).to_owned()
    };
    match field {
        Field::Address => found
            .map(|e| e.host.clone())
            .filter(|h| !h.is_empty())
            .unwrap_or(saved),
        _ if !saved.is_empty() => saved,
        Field::User => from(|e| &e.user),
        Field::Port => from(|e| &e.port),
        _ => saved,
    }
}

fn typed_box<'a>(
    app: &App,
    record: &Record,
    field: Field,
    locked: bool,
    placeholder: &'a str,
) -> Box_<'a> {
    // Under `ssh_alias` the address is the config's: it is shown, not typed.
    let locked = locked || (field == Field::Address && record.ssh_alias.is_some());
    let value = if locked {
        effective(app, record, field)
    } else {
        text_of(app, record, field)
    };
    let mut item = Box_::new(Stop::Field(field), value);
    item.placeholder = placeholder;
    item.mono = matches!(field, Field::Address | Field::User | Field::Port);
    item.read_only = locked;
    item.invalid = refused(app, record, field).is_some();
    item
}

/// Chips, then the entry, wrapping; returns the box's height.
fn chip_box(
    app: &App,
    pen: &mut Pen<'_>,
    [x, y, w]: [f32; 3],
    chips: &[String],
    item: Box_<'_>,
    chevron: bool,
) -> f32 {
    let room = w - 22.0 - if chevron { 20.0 } else { 0.0 };
    let typed = kit::text_width(&item.value, 13.0) + 24.0;
    // Where each chip and the entry go.
    let (mut left, mut line) = (0.0, 0usize);
    let mut places = Vec::new();
    for chip in chips {
        let width = (kit::text_width(chip, 11.5) + 14.0).min(room);
        if left > 0.0 && left + width > room {
            (left, line) = (0.0, line + 1);
        }
        places.push((left, line, width));
        left += width + 4.0;
    }
    if left > 0.0 && left + typed.min(room).max(40.0) > room {
        (left, line) = (0.0, line + 1);
    }
    let height = BOX + line as f32 * 26.0;
    ground(app, pen, item.stop, [x, y, w, height], item.invalid);
    let colors = pen.colors;
    let second = pen.second();
    for (chip, (at, row, width)) in chips.iter().zip(&places) {
        let top = y + 6.0 + *row as f32 * 26.0;
        pen.fill(
            [x + 11.0 + at, top, *width, 22.0],
            6.0,
            tokens::field(colors.dark),
        );
        pen.cut(
            [x + 18.0 + at, top + 3.0, width - 12.0, 17.0],
            chip,
            11.5,
            second,
            Weight::Regular,
        );
    }
    let top = y + line as f32 * 26.0;
    let gap = if left > 0.0 { 4.0 } else { 0.0 };
    entry(
        app,
        pen,
        [x + 11.0 + left + gap, top, room - left - gap, BOX],
        &item,
    );
    if chevron {
        pen.icon([x + w - 17.0, y + 17.0], Icon::ChevronDown, second);
    }
    height
}

/// The host a hop names, else the hop itself.
fn hop_name(app: &App, hop: &str) -> String {
    view::hosts(app)
        .iter()
        .find(|h| menu::hop_of(app, h) == hop)
        .map_or_else(|| hop.to_owned(), |h| h.label.clone())
}

fn environment_words(app: &App, host: &Host, record: &Record) -> (String, bool) {
    let shown = |name: &str| {
        view::labels(app)
            .iter()
            .find(|l| l.name == name)
            .map_or_else(|| name.to_owned(), |l| l.display.clone())
    };
    match &record.environment {
        Some(own) => (shown(own), false),
        None => match &host.env {
            Some(env) => (env.display.clone(), true),
            None => ("None".to_owned(), false),
        },
    }
}

fn key_words(app: &App, record: &Record) -> (String, Option<&'static str>) {
    let read = app.cx.panel.effective.get(&record.id);
    let found = read.and_then(Option::as_ref);
    let path = record
        .identity_file
        .as_deref()
        .or_else(|| found.and_then(|e| e.key.as_deref()));
    // A host of the SSH config whose key was not read is not said to use the default.
    let unread = match read {
        Some(None) => Some(NOT_READ),
        Some(Some(e)) if !e.key_read => Some(CONFIG_KEY),
        _ => None,
    };
    match path {
        Some(path) => (
            fields::leaf(path).to_owned(),
            app.cx
                .panel
                .keys
                .iter()
                .find(|k| k.path == path)
                .map(|k| k.state),
        ),
        None => (unread.unwrap_or(DEFAULT_KEY).to_owned(), None),
    }
}

/// The card of a host that follows the SSH config; returns its height.
fn config_card(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3], record: &Record) -> f32 {
    let second = pen.second();
    let text = config_words(app, record);
    let lines = kit::wrap_lines(&text, w - 46.0, 12.0, 9);
    let box_h = lines.len() as f32 * HELP + 18.0;
    pen.fill([x, y, w, box_h], 9.0, tokens::tray(pen.colors.dark));
    pen.glyph([x + 18.0, y + box_h * 0.5], Glyph::Lines, second);
    let ink = pen.colors.text;
    for (i, line) in lines.iter().enumerate() {
        pen.text(
            [x + 35.0, y + 9.0 + i as f32 * HELP, w - 42.0, HELP],
            line,
            12.0,
            ink,
            Weight::Regular,
        );
    }
    let top = y + box_h + 10.0;
    let width = |label| kit::button_width(label, None, true);
    let open = [x, top, width(OPEN_FILE), 28.0];
    pen.button(
        Stop::CardOpen,
        open,
        OPEN_FILE,
        ButtonKind::Secondary,
        false,
    );
    let mut height = box_h + 38.0;
    if read_only(app, record) {
        let edit = [open[0] + open[2] + 8.0, top, width(EDIT_HERE), 28.0];
        pen.button(
            Stop::CardEdit,
            edit,
            EDIT_HERE,
            ButtonKind::Secondary,
            false,
        );
        height += GAP;
        pen.text(
            [x, y + height, w, HELP],
            FROM_CONFIG,
            12.0,
            second,
            Weight::Regular,
        );
        height += HELP;
    }
    height
}

/// The path as a person writes it, with the home folder as `~`.
fn home_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home).filter(|_| !home.is_empty()) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// What the card of a host of the SSH config says.
fn config_words(app: &App, record: &Record) -> String {
    let follows = follows(record);
    match app.cx.panel.effective.get(&record.id) {
        Some(None) => format!("{follows} {UNREAD}"),
        _ => follows,
    }
}

fn follows(record: &Record) -> String {
    let path = record
        .source
        .as_deref()
        .map_or_else(|| "your SSH config".to_owned(), home_path);
    format!("Follows {path}. Edit that file and this host changes too. A value you set here wins.")
}

/// What an empty port means: 22, or for a host that follows the SSH config what the config
/// gives, when that was read.
fn unset_port(app: &App, record: &Record) -> String {
    if record.ssh_alias.is_none() {
        return "22".to_owned();
    }
    let found = app.cx.panel.effective.get(&record.id);
    let found = found.and_then(Option::as_ref);
    let port = found.map(|e| e.port.clone()).filter(|p| !p.is_empty());
    port.unwrap_or_else(|| FROM_CONFIG.to_owned())
}

/// The Details tab's fields from `y` down; returns their height.
fn details(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3], host: &Host, record: &Record) -> f32 {
    let second = pen.second();
    let locked = read_only(app, record);
    let mut at = y;
    if record.ssh_alias.is_some() {
        at += config_card(app, pen, [x, at, w], record) + GAP;
    }
    // Address, user and port on one line.
    let port = unset_port(app, record);
    // Wider where it says in words that the port is not known here, so they are read whole.
    let port_w = if port == FROM_CONFIG && record.port.is_none() {
        kit::text_width(FROM_CONFIG, 13.0) + 24.0
    } else {
        PORT_W
    };
    let address = w - USER_W - port_w - 16.0;
    let columns = [
        (Field::Address, x, address, ""),
        (Field::User, x + address + 8.0, USER_W, FROM_CONFIG),
        (Field::Port, x + w - port_w, port_w, port.as_str()),
    ];
    for (field, left, width, placeholder) in columns {
        label(pen, [left, at], width, field.label());
        let item = typed_box(app, record, field, locked, placeholder);
        boxed(app, pen, [left, at + CAP, width, BOX], item);
    }
    at += CAP + BOX;
    for field in [Field::Address, Field::User, Field::Port] {
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 6.0;
            at += rule(pen, x, at, w, &why);
        }
    }
    at += GAP;
    // Connect through.
    label(pen, [x, at], w, Field::Through.label());
    at += CAP;
    let hops: Vec<String> = match (&record.proxy_jump, locked) {
        (None, true) => app
            .cx
            .panel
            .effective
            .get(&record.id)
            .and_then(Option::as_ref)
            .and_then(|e| e.through.clone())
            .into_iter()
            .collect(),
        _ => record.hops().iter().map(|h| hop_name(app, h)).collect(),
    };
    let mut through = typed_box(app, record, Field::Through, false, "");
    through.read_only = locked;
    at += chip_box(app, pen, [x, at, w], &hops, through, !locked) + 6.0;
    for line in kit::wrap_lines(CHAIN_HELP, w, 12.0, 3) {
        pen.text([x, at, w + 4.0, HELP], &line, 12.0, second, Weight::Regular);
        at += HELP;
    }
    if let Some(why) = refused(app, record, Field::Through) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    // Key.
    label(pen, [x, at], w, Field::Key.label());
    at += CAP;
    let (name, loaded) = key_words(app, record);
    let mut key = Box_::new(Stop::Field(Field::Key), name);
    key.mono = record.identity_file.is_some() || loaded.is_some();
    key.chevron = true;
    key.invalid = refused(app, record, Field::Key).is_some();
    key.note = loaded.map(|state| {
        let ink = if state == "Loaded" {
            pen.colors.status_color(Status::Succeeded)
        } else {
            second
        };
        (state.to_owned(), ink)
    });
    boxed(app, pen, [x, at, w, BOX], key);
    at += BOX;
    if let Some(why) = refused(app, record, Field::Key) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    if app.cx.panel.applies.contains(&record.id) && !host.panes.is_empty() {
        at += 6.0;
        pen.text([x, at, w, HELP], APPLIES, 12.0, second, Weight::Regular);
        at += HELP;
    }
    at += GAP;
    let line = pen.line();
    pen.fill([x, at, w, 1.0], 0.0, line);
    at += 1.0 + GAP;
    // Group and environment.
    let half = (w - 8.0) * 0.5;
    label(pen, [x, at], half, Field::Group.label());
    label(pen, [x + half + 8.0, at], half, Field::Environment.label());
    at += CAP;
    let mut group = Box_::new(
        Stop::Field(Field::Group),
        host.group.clone().unwrap_or_else(|| "None".to_owned()),
    );
    group.chevron = true;
    boxed(app, pen, [x, at, half, BOX], group);
    let (words, inherited) = environment_words(app, host, record);
    let mut environment = Box_::new(Stop::Field(Field::Environment), words);
    environment.chevron = true;
    environment.note = inherited.then(|| (FROM_GROUP.to_owned(), second));
    boxed(app, pen, [x + half + 8.0, at, half, BOX], environment);
    at += BOX;
    for field in [Field::Group, Field::Environment] {
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 6.0;
            at += rule(pen, x, at, w, &why);
        }
    }
    at += GAP;
    // Tags.
    label(pen, [x, at], w, Field::Tags.label());
    at += CAP;
    let mut tags = typed_box(app, record, Field::Tags, false, "");
    tags.read_only = locked;
    at += chip_box(app, pen, [x, at, w], &record.tags, tags, false);
    if let Some(why) = refused(app, record, Field::Tags) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    at += more(app, pen, [x, at, w], record, locked);
    at - y
}

fn more(app: &App, pen: &mut Pen<'_>, [x, y, w]: [f32; 3], record: &Record, locked: bool) -> f32 {
    let second = pen.second();
    let colors = pen.colors;
    let row = [x, y, w, 28.0];
    pen.hit(Stop::MoreOptions, row);
    let chevron = if app.cx.panel.more {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    pen.icon([x + 7.0, y + 14.0], chevron, second);
    let width = kit::text_width_w(MORE, 13.0, Weight::Medium);
    pen.text(
        [x + 20.0, y + 5.0, width + 4.0, 18.0],
        MORE,
        13.0,
        colors.text,
        Weight::Medium,
    );
    pen.cut(
        [x + 28.0 + width, y + 6.0, (w - 28.0 - width).max(0.0), 17.0],
        MORE_WORDS,
        12.0,
        second,
        Weight::Regular,
    );
    pen.ring(Stop::MoreOptions, row);
    let mut at = y + 28.0;
    if !app.cx.panel.more {
        return at - y;
    }
    at += GAP;
    label(pen, [x, at], w, Field::UploadDir.label());
    at += CAP;
    let upload = typed_box(app, record, Field::UploadDir, locked, "~");
    boxed(app, pen, [x, at, w, BOX], upload);
    at += BOX;
    if let Some(why) = refused(app, record, Field::UploadDir) {
        let why = why.to_owned();
        at += 6.0;
        at += rule(pen, x, at, w, &why);
    }
    at += GAP;
    let mut switches = vec![(Field::ForwardAgent, record.forward_agent)];
    if record.identity_file.is_some() {
        switches.push((Field::IdentitiesOnly, record.identities_only));
    }
    for (field, on) in switches {
        let stop = Stop::Field(field);
        let row = [x, at, w, 28.0];
        pen.hit(stop, row);
        pen.cut(
            [x, at + 5.0, w - 46.0, 18.0],
            field.label(),
            13.0,
            colors.text,
            Weight::Regular,
        );
        if let Some(scene) = pen.scene.as_deref_mut() {
            let knob = [x + w - 34.0, at + 4.0, 34.0, 20.0];
            for shape in kit::switch_shapes(knob, if on { 1.0 } else { 0.0 }, colors) {
                scene.shape(shape);
            }
        }
        pen.ring(stop, row);
        at += 28.0;
        if let Some(why) = refused(app, record, field) {
            let why = why.to_owned();
            at += 4.0;
            at += rule(pen, x, at, w, &why);
        }
        at += 6.0;
    }
    at - y
}

// ---------------------------------------------------------------- footer and the whole

fn footer_height(app: &App) -> f32 {
    if app.cx.panel.tab != 0 {
        return 0.0;
    }
    FOOT
}

fn footer(pen: &mut Pen<'_>, host: &Host, [x, y, w, _]: UiRect) {
    let colors = pen.colors;
    let second = pen.second();
    let line = pen.line();
    pen.fill([x, y, w, 1.0], 0.0, line);
    let test = [
        x + SIDE,
        y + 11.0,
        kit::button_width(TEST, None, true),
        28.0,
    ];
    pen.button(Stop::Test, test, TEST, ButtonKind::Secondary, false);
    let width = kit::button_width(REMOVE, None, true);
    let remove = [x + w - SIDE - width, y + 11.0, width, 28.0];
    let open = !host.panes.is_empty();
    pen.button(Stop::Remove, remove, "", ButtonKind::Secondary, open);
    let ink = if open {
        tokens::text_tertiary(colors.dark)
    } else {
        colors.danger
    };
    let text = kit::text_width_w(REMOVE, 12.0, Weight::Medium);
    pen.text(
        [remove[0] + (width - text) * 0.5, y + 16.0, text + 8.0, 18.0],
        REMOVE,
        12.0,
        ink,
        Weight::Medium,
    );
    let start = test[0] + test[2] + 8.0;
    pen.cut(
        [start, y + 17.0, (remove[0] - 8.0 - start).max(0.0), 17.0],
        SAVES,
        12.0,
        second,
        Weight::Regular,
    );
    if open && (pen.ring == Stop::Remove || contains(remove, pen.pointer)) {
        hint(pen, [x + SIDE, y - 16.0, w - 2.0 * SIDE], CLOSE_FIRST);
    }
}

/// Where the fields scroll.
fn body_area(app: &App, [x, y, w, h]: UiRect) -> UiRect {
    [x, y + HEAD, w, (h - HEAD - footer_height(app)).max(0.0)]
}

/// Whether `point` is where the host's tab draws, or a menu of the tab is up.
pub(super) fn in_body(app: &App, host: &str, point: [f32; 2]) -> bool {
    let Some(area) = view::panel_rect(app) else {
        return false;
    };
    shown(app)
        .filter(|(h, _)| h.id == host)
        .is_some_and(|_| contains(body_area(app, area), point))
}

/// Lays the panel out in `rect`, drawing when there is a scene. Returns the controls and the
/// height of what scrolls.
fn layout(app: &App, scene: Option<&mut UiScene>, rect: UiRect) -> (Vec<Hit>, f32) {
    let Some((host, record)) = shown(app) else {
        return (Vec::new(), 0.0);
    };
    let ring = if view::ring(app) && view::focus(app) == Column::Panel {
        app.cx.panel.stop
    } else {
        Stop::None
    };
    let pointer = if app.cx.panel.menu.is_some() {
        [-1.0, -1.0]
    } else {
        app.logical_pointer()
    };
    let mut pen = Pen {
        scene,
        colors: app.chrome_colors(),
        hits: Vec::new(),
        body: true,
        ring,
        pointer,
    };
    let [x, _, w, _] = rect;
    let body = body_area(app, rect);
    let mut height = 0.0;
    let start = pen.scene.as_ref().map_or(0, |s| s.len());
    if app.cx.panel.tab == 0 {
        let at = [x + SIDE, body[1] - app.cx.panel.scroll, w - 2.0 * SIDE];
        height = details(app, &mut pen, at, &host, &record) + 4.0;
    } else if let Some(scene) = pen.scene.as_deref_mut() {
        super::pages::host_tab(app, scene, &host.id, TABS[app.cx.panel.tab], body);
    }
    if let Some(scene) = pen.scene.as_deref_mut() {
        scene.clip_rows_from(start, [x, body[1] - 4.0, w, body[3] + 4.0]);
    }
    pen.body = false;
    header(app, &mut pen, &host, rect);
    let foot = footer_height(app);
    if foot > 0.0 {
        footer(&mut pen, &host, [x, rect[1] + rect[3] - foot, w, foot]);
    }
    (pen.hits, height)
}

pub(super) fn draw(app: &App, scene: &mut UiScene, rect: UiRect) {
    let _ = layout(app, Some(scene), rect);
}

/// Where `stop` is now.
pub(super) fn rect_of(app: &App, stop: Stop) -> Option<UiRect> {
    let area = view::panel_rect(app)?;
    let (hits, _) = layout(app, None, area);
    hits.iter()
        .find(|h| h.stop == stop && (stop != Stop::Tabs || h.tab == app.cx.panel.tab))
        .map(|h| h.rect)
}

/// The control under `point`, and the tab when it is one.
pub(super) fn stop_at(app: &App, point: [f32; 2]) -> Option<(Stop, usize)> {
    let area = view::panel_rect(app)?;
    shown(app)?;
    let body = body_area(app, area);
    let (hits, _) = layout(app, None, area);
    // A control that cannot be edited now takes no press.
    let live = stops(app);
    hits.iter()
        .find(|h| {
            contains(h.rect, point) && (!h.body || contains(body, point)) && live.contains(&h.stop)
        })
        .map(|h| (h.stop, h.tab))
}

fn farthest(app: &App) -> f32 {
    let Some(area) = view::panel_rect(app) else {
        return 0.0;
    };
    if shown(app).is_none() {
        return 0.0;
    };
    let (_, height) = layout(app, None, area);
    (height - body_area(app, area)[3]).max(0.0)
}

pub(super) fn scroll_by(app: &mut App, by: f32) {
    app.cx.panel.scroll = (app.cx.panel.scroll + by).clamp(0.0, farthest(app));
    app.force_dirty = true;
}

/// Scrolls as little as needed for the control with the keyboard to show.
pub(super) fn reveal(app: &mut App) {
    let stop = app.cx.panel.stop;
    let Some(area) = view::panel_rect(app) else {
        return;
    };
    if shown(app).is_none() {
        return;
    };
    let body = body_area(app, area);
    let (hits, _) = layout(app, None, area);
    let Some(hit) = hits.iter().find(|h| h.stop == stop && h.body) else {
        return;
    };
    let above = body[1] + 26.0 - hit.rect[1];
    let below = hit.rect[1] + hit.rect[3] + 8.0 - (body[1] + body[3]);
    if above > 0.0 {
        scroll_by(app, -above);
    } else if below > 0.0 {
        scroll_by(app, below);
    }
}

// ---------------------------------------------------------------- what is spoken

/// What a press of a spoken line does.
#[derive(Clone, Copy)]
enum Press {
    Nothing,
    Stop(Stop),
    Tab(usize),
    Row(usize),
    /// A line of the Forwards, Activity or Agents tab.
    Content(usize),
}

fn lines(app: &App) -> Vec<(Press, String, bool)> {
    let mut out = Vec::new();
    if app.cx.panel.menu.is_some() {
        if let Some(title) = menu::caption(app) {
            out.push((Press::Nothing, format!("{title}, menu"), false));
        }
        let at = menu::lit(app);
        for (i, row) in menu::rows(app).into_iter().enumerate() {
            let mut said = row.title;
            if let Some(hint) = row.hint {
                said = format!("{said}, {hint}");
            }
            if !row.enabled {
                said.push_str(", dimmed");
            }
            out.push((Press::Row(i), said, at == Some(i)));
        }
    }
    let Some((host, record)) = shown(app) else {
        return out;
    };
    let focus = view::focus(app) == Column::Panel && app.cx.panel.menu.is_none();
    let on = |stop| focus && app.cx.panel.stop == stop;
    out.push((
        Press::Nothing,
        format!("{}, {}, heading", host.label, subtitle(&host)),
        false,
    ));
    if let Some(env) = &host.env {
        out.push((Press::Nothing, env.words(), false));
    }
    let favorite = if host.favorite { "on" } else { "off" };
    out.push((
        Press::Stop(Stop::Star),
        format!("Favorite, switch, {favorite}"),
        on(Stop::Star),
    ));
    let open = !host.panes.is_empty();
    let off = |words: &str, why: &str, off: bool| {
        if off {
            format!("{words}, dimmed, {why}")
        } else {
            format!("{words}, button")
        }
    };
    for (stop, said) in [
        (Stop::Primary, off(primary_label(&host), "", false)),
        (
            Stop::Chevron,
            "Choose where it opens, menu button".to_owned(),
        ),
        (Stop::Upload, off(UPLOAD, NEED_PANE, !open)),
        (Stop::Download, off(DOWNLOAD, NEED_PANE, !open)),
        (Stop::Dots, "More actions, menu button".to_owned()),
    ] {
        out.push((Press::Stop(stop), said, on(stop)));
    }
    out.push((Press::Nothing, "Host sections, tab list".to_owned(), false));
    for (i, name) in tab_labels(app, &host).into_iter().enumerate() {
        let selected = i == app.cx.panel.tab;
        let state = if selected { ", selected" } else { "" };
        out.push((
            Press::Tab(i),
            format!("{name}, tab, {} of 4{state}", i + 1),
            on(Stop::Tabs) && selected,
        ));
    }
    if app.cx.panel.tab != 0 {
        let tab = TABS[app.cx.panel.tab];
        let rows = super::pages::host_tab_accessible(app, &host.id, tab);
        for (i, (words, lit)) in rows.into_iter().enumerate() {
            out.push((Press::Content(i), words, lit && super::in_tab(app)));
        }
        return out;
    }
    if record.ssh_alias.is_some() {
        out.push((Press::Nothing, config_words(app, &record), false));
    }
    // The notes drawn under Connect through and Key, each read after its field.
    let applies = app.cx.panel.applies.contains(&record.id) && !host.panes.is_empty();
    let mut notes = [
        (Field::Through, Some(CHAIN_HELP)),
        (Field::Key, applies.then_some(APPLIES)),
    ];
    let note = |words: &str| (Press::Nothing, words.to_owned(), false);
    for stop in stops(app) {
        let said = match stop {
            Stop::CardOpen => format!("{OPEN_FILE}, button"),
            Stop::CardEdit => format!("{EDIT_HERE}, button"),
            Stop::MoreOptions => {
                let state = if app.cx.panel.more {
                    "expanded"
                } else {
                    "collapsed"
                };
                format!("{MORE}, {MORE_WORDS}, {state}")
            }
            Stop::Field(field) => spoken_field(app, &host, &record, field),
            _ => continue,
        };
        out.push((Press::Stop(stop), said, on(stop)));
        for (field, words) in &mut notes {
            if stop == Stop::Field(*field) {
                out.extend(words.take().map(note));
            }
        }
    }
    // A note whose field is no stop now is drawn all the same.
    out.extend(notes.iter().filter_map(|(_, words)| *words).map(note));
    // A host that follows the config is read before it can be edited.
    if read_only(app, &record) {
        for field in [Field::Address, Field::User, Field::Port] {
            let (label, value) = (field.label(), effective(app, &record, field));
            // Nothing read is no value: the port is never said to be what it may not be.
            let said = if value.is_empty() {
                format!("{label}, {FROM_CONFIG}")
            } else {
                format!("{label}, {value}, {FROM_CONFIG}")
            };
            out.push((Press::Nothing, said, false));
        }
    }
    out.push((
        Press::Stop(Stop::Test),
        format!("{TEST}, button"),
        on(Stop::Test),
    ));
    out.push(note(SAVES));
    out.push((
        Press::Stop(Stop::Remove),
        off(REMOVE, CLOSE_FIRST, open),
        on(Stop::Remove),
    ));
    out
}

fn spoken_field(app: &App, host: &Host, record: &Record, field: Field) -> String {
    let label = field.label();
    if let Some(why) = refused(app, record, field) {
        return format!("{label}, invalid. {why}");
    }
    let or = |value: String, empty: &str| {
        if value.is_empty() {
            empty.to_owned()
        } else {
            value
        }
    };
    let value = match field {
        Field::Address | Field::UploadDir => or(text_of(app, record, field), "empty"),
        Field::User => or(text_of(app, record, field), FROM_CONFIG),
        Field::Port => or(text_of(app, record, field), &unset_port(app, record)),
        Field::Through => {
            let hops: Vec<String> = record.hops().iter().map(|h| hop_name(app, h)).collect();
            or(hops.join(", "), "none")
        }
        Field::Tags => or(record.tags.join(", "), "none"),
        Field::Key => {
            let (name, loaded) = key_words(app, record);
            match loaded {
                Some(state) => format!("{name}, {state}"),
                None => name,
            }
        }
        Field::Group => host.group.clone().unwrap_or_else(|| "None".to_owned()),
        Field::Environment => {
            let (words, inherited) = environment_words(app, host, record);
            if inherited {
                format!("{words}, {FROM_GROUP}")
            } else {
                words
            }
        }
        Field::ForwardAgent => {
            let on = if record.forward_agent { "on" } else { "off" };
            format!("switch, {on}")
        }
        Field::IdentitiesOnly => {
            let on = if record.identities_only { "on" } else { "off" };
            format!("switch, {on}")
        }
    };
    format!("{label}, {value}")
}

/// What a screen reader is told of the panel and its menu: `(id offset, words, selected)`.
pub(in super::super) fn accessible(app: &App) -> Vec<(u64, String, bool)> {
    lines(app)
        .into_iter()
        .enumerate()
        .map(|(i, (_, words, on))| (i as u64, words, on))
        .collect()
}

/// The panel's controls by the host they act on.
pub(in super::super) fn keys(app: &App) -> Vec<(u64, String)> {
    let Some((host, _)) = shown(app) else {
        return Vec::new();
    };
    let menu = if app.cx.panel.menu.is_some() {
        menu::rows(app)
    } else {
        Vec::new()
    };
    let content = if app.cx.panel.tab == 0 {
        Vec::new()
    } else {
        super::pages::host_tab_keys(app, &host.id, TABS[app.cx.panel.tab])
    };
    let lines = lines(app).into_iter().enumerate();
    lines
        .filter_map(|(at, (press, words, _))| {
            let what = match press {
                Press::Nothing => return None,
                Press::Row(row) => format!("menu {}", menu.get(row)?.title),
                Press::Tab(tab) => format!("tab {tab}"),
                Press::Content(line) => content.get(line)?.clone()?,
                // The same button says Connect or Go to Pane: two different things.
                Press::Stop(Stop::Primary) => words,
                Press::Stop(stop) => format!("{stop:?}"),
            };
            Some((at as u64, format!("panel {} {what}", host.id)))
        })
        .collect()
}

pub(in super::super) fn accessible_click(app: &mut App, offset: u64) {
    let press = lines(app).into_iter().nth(offset as usize).map(|l| l.0);
    match press {
        Some(Press::Row(at)) => menu::run(app, at),
        Some(Press::Tab(tab)) => switch_tab(app, tab),
        Some(Press::Content(at)) => {
            if let Some((host, tab)) = super::shown_tab(app) {
                view::set_focus(app, Column::Panel);
                app.cx.panel.stop = Stop::Content;
                super::pages::host_tab_accessible_click(app, &host, tab, at);
            }
        }
        Some(Press::Stop(stop)) => {
            app.cx.panel.menu = None;
            view::set_focus(app, Column::Panel);
            app.cx.panel.stop = stop;
            let typed = matches!(stop, Stop::Field(f) if f.typed() && f != Field::Through);
            if !typed {
                activate(app, stop);
            }
        }
        _ => {}
    }
    app.force_dirty = true;
}
