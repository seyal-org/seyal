//! How the panel is laid out, drawn and spoken. One pass places everything: with a scene it
//! draws, without one it only says where the controls are, so pressing reads what is shown.

use super::super::hosts::{self, Host};
use super::super::view::{self, Column};
use super::fields::{self, Field, Record};
use super::{
    APPLIES, App, CLOSE_FIRST, CONNECT, DOWNLOAD, GO_TO_PANE, NEED_PANE, OVERVIEW, REMOVE, SAVES,
    SETTINGS, Stop, TABS, TEST, UPLOAD, UiRect, UiScene, activate, can_undo, contains, menu,
    read_only, shown, stops, switch_tab, text_of,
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
const KEY_HELP: &str = "The key ssh signs in with. Seyal never opens the key file.";
const LABEL_HELP: &str = "A word such as prod or staging that marks this server. It follows the group unless you set one.";
const DEFAULT_KEY: &str = "Default (ssh decides)";
/// A value of the SSH config that could not be read, or one a short read does not carry.
const NOT_READ: &str = "Not read";
const CONFIG_KEY: &str = "Set by the SSH config";
const UNREAD: &str = "Its settings could not be read.";
const MORE: &str = "More options";
const MORE_WORDS: &str = "upload folder, agent forwarding";
const OPEN_FILE: &str = "Open the File";
const EDIT_HERE: &str = "Edit Here Instead";
const READ_SETTINGS: &str = "Read Settings";
const FROM_GROUP: &str = "from group";
#[path = "panel_card.rs"]
mod card;
use card::{config_card, config_words};
#[path = "panel_draw_fields.rs"]
mod form;
use form::{
    details, effective, environment_words, hop_name, key_words, label, refused, unset_port,
};
#[path = "panel_overview.rs"]
mod overview;

const TAB_NAMES: [&str; 5] = ["Overview", "Forwards", "Activity", "Agents", "Settings"];

/// Where a control is.
#[derive(Clone, Copy)]
struct Hit {
    stop: Stop,
    rect: UiRect,
    text: Option<(UiRect, crate::app::text_edit::Face)>,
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
    body_clip: UiRect,
    /// The control with the keyboard ring.
    ring: Stop,
    pointer: [f32; 2],
}

impl Pen<'_> {
    fn hit(&mut self, stop: Stop, rect: UiRect) {
        self.hits.push(Hit {
            stop,
            rect,
            text: None,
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

/// The subtitle in `room`. The state stays whole while the address keeps a readable part; when
/// the room is too small for that, the address is kept whole with a short state (`2 open`) if it
/// fits, else alone: the address is what a person reads this line for.
fn fitted_subtitle(host: &Host, room: f32) -> String {
    let fit = |text: &str, room: f32| kit::fit_end(text, 12.0, Weight::Regular, room);
    let width = |text: &str| kit::text_width(text, 12.0);
    let Some(state) = state_of(host) else {
        return fit(&host.address, room);
    };
    let tail = format!(" \u{b7} {state}");
    if width(&host.address) + width(&tail) <= room {
        return format!("{}{tail}", host.address);
    }
    let cut = fit(&host.address, room - width(&tail));
    if cut.trim_end_matches('\u{2026}').chars().count() >= READABLE_ADDRESS {
        return format!("{cut}{tail}");
    }
    if !host.panes.is_empty() {
        let short = format!(" \u{b7} {} open", host.panes.len());
        if width(&host.address) + width(&short) <= room {
            return format!("{}{short}", host.address);
        }
    }
    fit(&host.address, room)
}

/// The fewest characters of an address worth showing beside the whole state.
const READABLE_ADDRESS: usize = 10;

fn primary_label(host: &Host) -> &'static str {
    if host.panes.is_empty() {
        CONNECT
    } else {
        GO_TO_PANE
    }
}

fn tab_labels(app: &App, host: &Host) -> [String; 5] {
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
        TAB_NAMES[4].to_owned(),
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
    let text_room = (x + w - SIDE - text_left).max(0.0);
    let room = (text_room - capsule - 8.0).max(0.0);
    let stacked = room < kit::text_width_w(&host.label, 16.0, Weight::Semibold) + 28.0;
    let name_room = if stacked { text_room } else { room };
    let name = kit::fit_end(&host.label, 16.0, Weight::Semibold, name_room - 28.0);
    let name_w = kit::text_width_w(&name, 16.0, Weight::Semibold);
    pen.text(
        [text_left, y + 16.0, (name_room - 24.0).max(0.0), 20.0],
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
            [
                x + w - SIDE - width,
                y + if stacked { 36.0 } else { 23.0 },
                width,
                20.0,
            ],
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
    let label = format!(
        "{} {}",
        primary_label(host),
        kit::format_chord("enter", kit::MAC)
    );
    let compact = w < width(&label) + 36.0 + width(UPLOAD) + width(DOWNLOAD) + 56.0;
    let transfer_width = |title| if compact { 32.0 } else { width(title) };
    let download = [
        dots[0] - 6.0 - transfer_width(DOWNLOAD),
        y,
        transfer_width(DOWNLOAD),
        h,
    ];
    let upload = [
        download[0] - 8.0 - transfer_width(UPLOAD),
        y,
        transfer_width(UPLOAD),
        h,
    ];
    let chevron = [upload[0] - 8.0 - 34.0, y, 34.0, h];
    let primary = [x, y, (chevron[0] - 2.0 - x).max(0.0), h];
    let shown = if primary[2] < width(&label) {
        primary_label(host)
    } else {
        &label
    };
    pen.button(Stop::Primary, primary, shown, ButtonKind::Primary, false);
    pen.button(Stop::Chevron, chevron, "", ButtonKind::Primary, false);
    pen.icon(
        [chevron[0] + 17.0, y + h * 0.5],
        Icon::ChevronDown,
        tokens::ON_LENS,
    );
    for (stop, rect, label, glyph) in [
        (Stop::Upload, upload, UPLOAD, Glyph::Upload),
        (Stop::Download, download, DOWNLOAD, Glyph::Download),
    ] {
        pen.button(
            stop,
            rect,
            if compact { "" } else { label },
            ButtonKind::Secondary,
            !open,
        );
        if compact {
            let ink = if open { pen.colors.text } else { second };
            pen.glyph([rect[0] + rect[2] * 0.5, y + h * 0.5], glyph, ink);
        }
    }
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
    let mut labels = tab_labels(app, host);
    let measure = |labels: &[String], size: f32| -> f32 {
        labels
            .iter()
            .map(|l| kit::text_width_w(l, size, Weight::Medium))
            .sum()
    };
    // In a narrow panel the words get smaller, then lose their counts, before any is cut:
    // Settings, the last tab, must stay whole.
    let room = w - 6.0 - 2.0 * labels.len() as f32;
    let fits =
        |labels: &[String], size: f32| measure(labels, size) + 6.0 * labels.len() as f32 <= room;
    let mut size = 12.5;
    for next in [12.5, 12.0] {
        size = next;
        if fits(&labels, size) {
            break;
        }
    }
    if !fits(&labels, size) {
        labels = TAB_NAMES.map(str::to_owned);
    }
    let words_w = measure(&labels, size);
    let mut left = x + 3.0;
    let pad = ((w - 6.0 - words_w - 2.0 * labels.len() as f32) / (2.0 * labels.len() as f32))
        .clamp(1.0, 11.0);
    for (i, label) in labels.iter().enumerate() {
        let width =
            (kit::text_width_w(label, size, Weight::Medium) + 2.0 * pad).min(x + w - 3.0 - left);
        let item = [left, y + 3.0, width.max(0.0), h - 6.0];
        let on = i == app.cx.panel.tab;
        if on {
            pen.shape(view::raised(item, 8.0, colors.dark));
        }
        pen.hits.push(Hit {
            stop: Stop::Tabs,
            rect: item,
            text: None,
            tab: i,
            body: false,
        });
        let ink = if on { colors.text } else { pen.second() };
        pen.text(
            [
                item[0] + pad,
                y + 8.0,
                (width - 2.0 * pad + 6.0).max(0.0),
                18.0,
            ],
            label,
            size,
            ink,
            Weight::Medium,
        );
        if on {
            pen.ring(Stop::Tabs, item);
        }
        left += width + 2.0;
    }
}

// ---------------------------------------------------------------- footer and the whole

fn footer_height(app: &App) -> f32 {
    if app.cx.panel.tab != SETTINGS {
        return 0.0;
    }
    FOOT
}

/// What the footer says of saving: that it happens by itself and, once something was saved,
/// the chord that undoes the last edit.
fn saves_words(undo: bool) -> String {
    if !undo {
        return SAVES.to_owned();
    }
    format!("Saved. {} undoes it", undo_chord())
}

fn undo_chord() -> String {
    kit::format_chord(
        if cfg!(target_os = "macos") {
            "cmd+z"
        } else {
            "ctrl+z"
        },
        kit::MAC,
    )
}

/// The footer's words for `room` points: the whole sentence, or when the face is too wide for
/// it (a long chord such as Ctrl+Z in a wide sans-serif), just the chord that matters.
fn saves_words_in(undo: bool, room: f32) -> String {
    let words = saves_words(undo);
    if undo && kit::text_width_w(&words, 12.0, Weight::Regular) > room {
        return format!("{} undoes it", undo_chord());
    }
    words
}

fn footer(pen: &mut Pen<'_>, host: &Host, undo: bool, [x, y, w, _]: UiRect) {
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
    let room = (remove[0] - 8.0 - start).max(0.0);
    pen.cut(
        [start, y + 17.0, room, 17.0],
        &saves_words_in(undo, room),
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
    let body = body_area(app, rect);
    let mut pen = Pen {
        scene,
        colors: app.chrome_colors(),
        hits: Vec::new(),
        body: true,
        body_clip: body,
        ring,
        pointer,
    };
    let [x, _, w, _] = rect;
    let mut height = 0.0;
    let start = pen.scene.as_ref().map_or(0, |s| s.len());
    let at = [x + SIDE, body[1] - app.cx.panel.scroll, w - 2.0 * SIDE];
    if app.cx.panel.tab == SETTINGS {
        height = details(app, &mut pen, at, &host, &record) + 4.0;
    } else if app.cx.panel.tab == OVERVIEW {
        height = overview::overview(app, &mut pen, at, &host) + 4.0;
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
        let undo = super::can_undo(app, &host.id);
        footer(
            &mut pen,
            &host,
            undo,
            [x, rect[1] + rect[3] - foot, w, foot],
        );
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

/// The text area of a field, after allowing room for its insets, notes and chips.
pub(super) fn text_area(app: &App, stop: Stop) -> Option<(UiRect, crate::app::text_edit::Face)> {
    let area = view::panel_rect(app)?;
    let (hits, _) = layout(app, None, area);
    hits.iter().find(|hit| hit.stop == stop)?.text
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

/// After the wheel the field or button with the keyboard is one that shows.
pub(super) fn keep_stop_in_view(app: &mut App) {
    let stop = app.cx.panel.stop;
    let Some(area) = view::panel_rect(app) else {
        return;
    };
    let body = body_area(app, area);
    let (hits, _) = layout(app, None, area);
    let shows = |r: UiRect| r[1] >= body[1] - 0.5 && r[1] + r[3] <= body[1] + body[3] + 0.5;
    let Some(hit) = hits.iter().find(|h| h.stop == stop && h.body) else {
        return;
    };
    if shows(hit.rect) {
        return;
    }
    let near = hits
        .iter()
        .filter(|h| h.body && shows(h.rect))
        .min_by(|a, b| {
            let far = |h: &&Hit| (h.rect[1] - hit.rect[1]).abs();
            far(a).total_cmp(&far(b))
        });
    if let Some(near) = near {
        app.cx.panel.stop = near.stop;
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
            format!("{name}, tab, {} of 5{state}", i + 1),
            on(Stop::Tabs) && selected,
        ));
    }
    if app.cx.panel.tab == OVERVIEW {
        let (enter, alt) = overview::chords();
        let off = |words: &str, off: bool| {
            if off {
                format!("{words}, dimmed, {NEED_PANE}")
            } else {
                format!("{words}, button")
            }
        };
        let chord = if open {
            String::new()
        } else {
            format!(" {enter}")
        };
        out.push((
            Press::Stop(Stop::NewPane),
            format!("{}{chord}, button", overview::pane_label(&host)),
            on(Stop::NewPane),
        ));
        out.push((
            Press::Stop(Stop::NewSplit),
            format!("{} {alt}, button", overview::NEW_SPLIT),
            on(Stop::NewSplit),
        ));
        out.push((
            Press::Stop(Stop::CopyFiles),
            off(overview::COPY_FILES, !open),
            on(Stop::CopyFiles),
        ));
        for fact in overview::facts(app, &host) {
            out.push((Press::Nothing, fact, false));
        }
        return out;
    }
    if app.cx.panel.tab != SETTINGS {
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
        (Field::Key, Some(KEY_HELP)),
        (Field::Key, applies.then_some(APPLIES)),
        (Field::Environment, Some(LABEL_HELP)),
    ];
    let note = |words: &str| (Press::Nothing, words.to_owned(), false);
    for stop in stops(app) {
        let said = match stop {
            Stop::CardOpen => format!("{OPEN_FILE}, button"),
            Stop::CardEdit => format!("{EDIT_HERE}, button"),
            Stop::CardRead => format!("{READ_SETTINGS}, button, runs your ssh"),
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
    out.push(note(&saves_words(can_undo(app, &host.id))));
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
    let told = lines(app);
    let go = told.iter().any(|(press, words, _)| {
        matches!(press, Press::Stop(Stop::Primary)) && words.starts_with(GO_TO_PANE)
    });
    app.cx.panel.spoke_go.set(go);
    told.into_iter()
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
    let content = if app.cx.panel.tab == OVERVIEW || app.cx.panel.tab == SETTINGS {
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
    let was_go = app.cx.panel.spoke_go.get();
    let press = lines(app).into_iter().nth(offset as usize).map(|l| l.0);
    match press {
        Some(Press::Stop(Stop::Primary)) if was_go => {
            app.cx.panel.menu = None;
            view::set_focus(app, Column::Panel);
            app.cx.panel.stop = Stop::Primary;
            if let Some((host, _)) = shown(app) {
                view::go_to_host_pane(app, &host.id);
            }
        }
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

/// The control with the keyboard, when scrolling has taken it out of sight.
#[cfg(test)]
pub(super) fn out_of_sight(app: &App) -> Option<Stop> {
    let stop = app.cx.panel.stop;
    let area = view::panel_rect(app)?;
    let body = body_area(app, area);
    let (hits, _) = layout(app, None, area);
    let hit = hits.iter().find(|h| h.stop == stop && h.body)?;
    let shows =
        hit.rect[1] >= body[1] - 0.5 && hit.rect[1] + hit.rect[3] <= body[1] + body[3] + 0.5;
    (!shows).then_some(stop)
}
