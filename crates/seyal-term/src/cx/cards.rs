//! The two cards other parts ask for by name (install a key on a host, test the sign-in), and
//! what they share with the New Host form and the SSH config pages of the Connections view: the
//! controls, their drawing, and the hooks the view calls. A card is modal over the view, a page
//! takes the place of the list and the panel, the form takes the place of the panel.

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::view::{self, Column};
use super::{App, Overlay, UiRect, UiScene, contains, panels};
use crate::app::appearance::ChromeColors;
use crate::app::chrome::{self, Icon};
use crate::app::gpu::{UiColor, UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::tokens;

#[path = "import.rs"]
pub(super) mod import;
#[path = "install_key.rs"]
pub(super) mod install_key;
pub(super) use install_key::update_keys;
#[path = "new_host.rs"]
pub(super) mod new_host;
#[cfg(test)]
#[path = "t4b_tests.rs"]
mod t4b_tests;
#[path = "test_card.rs"]
pub(super) mod test_card;

/// What a card is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Card {
    InstallKey {
        host_id: String,
        key: Option<String>,
    },
    Test {
        host_id: String,
    },
}

/// A control of a card, a page or the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Ctl {
    Address,
    Name,
    More,
    Port,
    User,
    Group,
    Key,
    Through,
    ThroughPick,
    Environment,
    Tags,
    Cancel,
    Save,
    SaveConnect,
    Done,
    Connect,
    ConnectPane,
    InstallThis,
    UseAnother,
    Run,
    KeyRow(usize),
    Row(usize),
    SaveHosts,
    Copy,
    SaveFile,
    /// A row of the open list.
    Choice(usize),
}

/// The height of one row of the import page.
pub(in crate::app) const IMPORT_ROW: f32 = 46.0;

/// A list a field is chosen from.
#[derive(Clone, Debug)]
pub(super) struct Picker {
    pub at: Ctl,
    pub rows: Vec<(String, Choice)>,
    pub sel: usize,
    /// The first row that shows, where they do not all fit.
    pub first: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    None,
    Value(String),
    New,
    /// A line that says something about the list; choosing it chooses nothing.
    Note,
}

/// Everything these surfaces remember (`App::cx.sheets`).
#[derive(Default)]
pub(in crate::app) struct State {
    pub(super) add: new_host::State,
    pub(super) test: Option<test_card::Test>,
    pub(super) install: Option<install_key::Install>,
    pub(super) page: Option<import::Page>,
    /// `Save These Hosts…` was pressed: the next view shows the import page.
    pub(super) import_wanted: bool,
    pub(super) picker: Option<Picker>,
    /// The control of a card or page that has the keyboard.
    pub(super) focus: Option<Ctl>,
    /// Where the wheel left a card taller than its room; `None`: the focused control is kept
    /// in sight.
    low_scroll: Option<f32>,
    /// Whether the focused button changed by itself (`rules`).
    pub(in crate::app) moved: crate::app::rules::Moved,
}

impl App {
    /// Only ever from a person's press: a test signs in once.
    pub(in crate::app) fn cx_card(&mut self, card: Card) {
        let (Card::InstallKey { host_id, .. } | Card::Test { host_id }) = &card;
        let host_id = host_id.clone();
        if self.overlay != Overlay::ConnectionsView {
            self.cx_ask(json!({"view": "manage", "host_id": host_id, "tab": "details"}));
            if self.overlay != Overlay::ConnectionsView {
                return;
            }
        }
        // What is typed for the host is saved first, or nothing is started or asked.
        if !super::panel::settle(self, &host_id) {
            return;
        }
        super::pages::close_popup(self);
        self.cx.card = Some(card.clone());
        self.cx.sheets.picker = None;
        self.cx.sheets.low_scroll = None;
        self.cx.sheets.moved.by_person();
        match card {
            Card::Test { host_id } => test_card::start(self, host_id),
            Card::InstallKey { host_id, key } => install_key::start(self, host_id, key),
        }
        self.force_dirty = true;
    }

    /// The answer of the test this window asked for. False when it asked for none.
    pub(in crate::app) fn card_answered(&mut self, name: &str, value: &Value) -> bool {
        test_card::answered(self, name, value)
    }
}

/// Whether a card is up: it takes every key and press.
pub(super) fn modal(app: &App) -> bool {
    app.cx.sheets.test.is_some() || app.cx.sheets.install.is_some()
}

/// Whether frames are drawn for a test that runs.
pub(super) fn spinning(app: &App) -> bool {
    app.motion_allowed() && test_card::running(app)
}

/// The view was asked for.
pub(super) fn opened(app: &mut App) {
    let wanted = std::mem::take(&mut app.cx.sheets.import_wanted);
    let request = app.cx.request.clone();
    app.cx.sheets.test = None;
    app.cx.sheets.install = None;
    app.cx.sheets.picker = None;
    app.cx.sheets.page = None;
    new_host::opened(app);
    if wanted && request.is_some_and(|r| r.page.as_deref() == Some("hosts")) {
        import::open_import(app);
    }
}

/// The view is closing. A New Host draft stays.
pub(super) fn closed(app: &mut App) {
    app.cx.sheets.test = None;
    app.cx.sheets.install = None;
    app.cx.sheets.picker = None;
    import::close(app);
    new_host::hide(app);
}

/// A slow read or action answered. True when it was one of these surfaces'.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if app.overlay != Overlay::ConnectionsView && !app.cx_is_under() {
        return false;
    }
    let taken = install_key::answered(app, name, value) || import::answered(app, name, value);
    if taken {
        app.force_dirty = true;
        if let Some(window) = &app.window {
            window.request_redraw();
        }
    }
    taken
}

// ---------------------------------------------------------------- input

/// What takes the input now.
#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Test,
    Install,
    Page,
    Form,
}

fn surface(app: &App) -> Option<Surface> {
    let s = &app.cx.sheets;
    if s.test.is_some() {
        Some(Surface::Test)
    } else if s.install.is_some() {
        Some(Surface::Install)
    } else if s.page.is_some() {
        Some(Surface::Page)
    } else if new_host::shown(app) {
        Some(Surface::Form)
    } else {
        None
    }
}

fn stops(app: &App, on: Surface) -> Vec<Ctl> {
    match on {
        Surface::Test => test_card::stops(app),
        Surface::Install => install_key::stops(app),
        Surface::Page => import::stops(app),
        Surface::Form => new_host::stops(app),
    }
}

#[cfg(test)]
pub(super) fn focused(app: &App) -> Option<Ctl> {
    app.cx.sheets.focus
}

pub(super) fn focus(app: &mut App, ctl: Ctl) {
    app.cx.sheets.add.clear_selection();
    app.cx.sheets.focus = Some(ctl);
    app.cx.sheets.low_scroll = None;
    new_host::reveal(app);
    install_key::reveal(app, ctl);
    app.force_dirty = true;
}

fn activate(app: &mut App, ctl: Ctl) {
    if let Ctl::Choice(at) = ctl {
        choose(app, at);
        return;
    }
    match surface(app) {
        Some(Surface::Test) => test_card::activate(app, ctl),
        Some(Surface::Install) => install_key::activate(app, ctl),
        Some(Surface::Page) => import::activate(app, ctl),
        Some(Surface::Form) => new_host::activate(app, ctl),
        None => {}
    }
    app.force_dirty = true;
}

pub(super) fn open_picker(app: &mut App, at: Ctl, rows: Vec<(String, Choice)>, sel: usize) {
    if !rows.is_empty() {
        app.cx.sheets.picker = Some(Picker {
            at,
            rows,
            sel,
            first: 0,
        });
        reveal_choice(app);
    }
    app.force_dirty = true;
}

/// Scrolls the open list as little as needed for the lit row to show.
fn reveal_choice(app: &mut App) {
    let Some((_, rows)) = picker_rects(app) else {
        return;
    };
    if let Some(picker) = app.cx.sheets.picker.as_mut() {
        picker.first = kit::keep_in_view(picker.first, picker.sel, picker.rows.len(), rows.len());
    }
}

/// The wheel over an open list: whole rows. False when none is open.
pub(super) fn picker_wheel(app: &mut App, by: isize) -> bool {
    if app.cx.sheets.picker.is_none() {
        return false;
    }
    let shown = picker_rects(app).map_or(0, |(_, rows)| rows.len());
    if let Some(picker) = app.cx.sheets.picker.as_mut() {
        picker.first = kit::wheel_window(picker.first, picker.rows.len(), shown, by);
    }
    let under = picker_hit(app, app.logical_pointer());
    if let Some(picker) = app.cx.sheets.picker.as_mut() {
        picker.sel = kit::lit_after_wheel(picker.sel, picker.first, shown, under);
    }
    app.force_dirty = true;
    true
}

fn choose(app: &mut App, at: usize) {
    let Some(picker) = app.cx.sheets.picker.take() else {
        return;
    };
    let Some((_, choice)) = picker.rows.into_iter().nth(at) else {
        return;
    };
    match surface(app) {
        Some(Surface::Page) => import::chosen(app, choice),
        Some(Surface::Form) => new_host::chosen(app, picker.at, choice),
        _ => {}
    }
    app.force_dirty = true;
}

fn picker_key(app: &mut App, key: &WinitKey) {
    let Some(picker) = app.cx.sheets.picker.as_mut() else {
        return;
    };
    let count = picker.rows.len();
    match key {
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::Tab) => {
            picker.sel = (picker.sel + 1) % count;
            reveal_choice(app);
        }
        WinitKey::Named(NamedKey::ArrowUp) => {
            picker.sel = (picker.sel + count - 1) % count;
            reveal_choice(app);
        }
        WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
            let at = picker.sel;
            choose(app, at);
        }
        WinitKey::Named(NamedKey::Escape) => app.cx.sheets.picker = None,
        _ => {}
    }
}

/// A key. `None` when none of these surfaces has the keyboard.
pub(super) fn key(app: &mut App, key: &WinitKey, text: Option<&str>) -> Option<bool> {
    let on = surface(app)?;
    // The form has the keyboard only while the panel's column does.
    if on == Surface::Form && view::focus(app) != Column::Panel {
        return None;
    }
    app.force_dirty = true;
    if app.cx.sheets.picker.is_some() {
        picker_key(app, key);
        return Some(true);
    }
    let moved = &app.cx.sheets.moved;
    let ready = match (on, key) {
        (Surface::Form, _) => true,
        (Surface::Test | Surface::Install, WinitKey::Named(NamedKey::Space)) => moved.settled(),
        _ => moved.key(key, app.modifiers),
    };
    if !ready {
        return Some(true);
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    let all = stops(app, on);
    let at = app
        .cx
        .sheets
        .focus
        .and_then(|f| all.iter().position(|c| *c == f));
    if let WinitKey::Named(NamedKey::Tab) = key {
        if !all.is_empty() {
            let back = app.modifiers.shift_key();
            let next = match at {
                Some(at) if back => (at + all.len() - 1) % all.len(),
                Some(at) => (at + 1) % all.len(),
                None => 0,
            };
            focus(app, all[next]);
        }
        return Some(true);
    }
    if on == Surface::Form {
        new_host::key(app, key, text, chorded);
        return Some(true);
    }
    if on == Surface::Page && import::key(app, key, text) {
        return Some(true);
    }
    match key {
        WinitKey::Named(NamedKey::Escape) => match on {
            Surface::Test => test_card::close(app),
            Surface::Install => install_key::close(app),
            Surface::Page => import::close(app),
            Surface::Form => {}
        },
        WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
            if let Some(ctl) = app.cx.sheets.focus.filter(|f| all.contains(f)) {
                activate(app, ctl);
            }
        }
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
            let down = *key == WinitKey::Named(NamedKey::ArrowDown);
            if on == Surface::Page {
                import::step(app, down);
            }
        }
        _ => {}
    }
    Some(true)
}

/// Says why something typed or pasted was not taken, where the person is looking.
pub(super) fn refuse(app: &mut App, why: &str) {
    if surface(app) == Some(Surface::Form) && view::focus(app) == Column::Panel {
        new_host::refuse(app, why);
    } else {
        view::report(app, why.to_owned());
    }
}

/// Typed or pasted text. True when it ends here.
pub(super) fn text(app: &mut App, line: &str) -> bool {
    match surface(app) {
        Some(Surface::Test | Surface::Install) => true,
        Some(Surface::Page) => {
            import::text(app, line);
            true
        }
        Some(Surface::Form) if view::focus(app) == Column::Panel => {
            new_host::text(app, line);
            true
        }
        _ => false,
    }
}

/// A press. True when it ends here; false lets the view act on it, after the form or the page
/// has made way.
pub(super) fn click(app: &mut App, point: [f32; 2]) -> bool {
    let Some(on) = surface(app) else {
        return false;
    };
    if let Some(at) = app
        .cx
        .sheets
        .picker
        .as_ref()
        .map(|_| picker_hit(app, point))
    {
        match at {
            Some(at) => choose(app, at),
            None => app.cx.sheets.picker = None,
        }
        return true;
    }
    let ctl = hits(app, on)
        .into_iter()
        .rev()
        .find(|(rect, _)| contains(*rect, point))
        .map(|(_, ctl)| ctl);
    if let Some(ctl) = ctl {
        if on == Surface::Form {
            view::set_focus(app, Column::Panel);
            app.cx.sheets.add.clear_selection();
        }
        app.cx.sheets.focus = Some(ctl);
        match ctl {
            Ctl::Address | Ctl::Name | Ctl::Port | Ctl::User | Ctl::Through | Ctl::Tags
                if on == Surface::Form =>
            {
                new_host::press_field(app, ctl);
            }
            _ => activate(app, ctl),
        }
        return true;
    }
    match on {
        Surface::Test | Surface::Install => true,
        Surface::Page => {
            let inside = contains(view::body_area(app), point);
            if !inside {
                import::close(app);
            }
            inside
        }
        Surface::Form => {
            if view::panel_rect(app).is_some_and(|r| contains(r, point)) {
                view::set_focus(app, Column::Panel);
                return true;
            }
            new_host::dismiss(app);
            false
        }
    }
}

pub(super) fn hover(app: &mut App) {
    if let Some(at) = app
        .cx
        .sheets
        .picker
        .as_ref()
        .and_then(|_| picker_hit(app, app.logical_pointer()))
        && let Some(picker) = app.cx.sheets.picker.as_mut()
    {
        picker.sel = at;
    }
}

/// True when the wheel was one of these surfaces'.
pub(super) fn wheel(app: &mut App, delta: MouseScrollDelta) -> bool {
    let by = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale,
    };
    match surface(app) {
        Some(Surface::Test) => {
            scroll_low_card(app, by);
            true
        }
        Some(Surface::Install) => {
            // A card taller than its room is scrolled first, then what scrolls inside it.
            if !scroll_low_card(app, by) {
                install_key::scroll(app, by);
            }
            install_key::keep_row_in_view(app);
            true
        }
        Some(Surface::Page) => {
            import::scroll(app, by);
            import::keep_row_in_view(app);
            true
        }
        Some(Surface::Form)
            if view::panel_rect(app).is_some_and(|r| contains(r, app.logical_pointer())) =>
        {
            new_host::scroll(app, by);
            true
        }
        _ => false,
    }
}

fn hits(app: &App, on: Surface) -> Vec<(UiRect, Ctl)> {
    match on {
        Surface::Test => test_card::hits(app),
        Surface::Install => install_key::hits(app),
        Surface::Page => import::hits(app),
        Surface::Form => new_host::hits(app),
    }
}

/// Where a control is now.
#[cfg(test)]
pub(super) fn rect_of(app: &App, ctl: Ctl) -> Option<UiRect> {
    hits(app, surface(app)?)
        .into_iter()
        .find(|(_, c)| *c == ctl)
        .map(|(r, _)| r)
}

// ---------------------------------------------------------------- what is drawn

/// The form, in the panel's place.
pub(super) fn draw_form(app: &App, scene: &mut UiScene, rect: UiRect) {
    let start = scene.len();
    new_host::layout(app, Some(scene), rect);
    scene.clip_from(start, rect);
}

/// Whether a page takes the place of the list and the panel.
pub(super) fn page_up(app: &App) -> bool {
    app.cx.sheets.page.is_some()
}

pub(super) fn draw_page(app: &App, scene: &mut UiScene) {
    let start = scene.len();
    import::layout(app, Some(scene), view::body_area(app));
    scene.clip_from(start, view::body_area(app));
}

/// Cards and open lists, over everything of the view.
pub(super) fn draw_over(app: &App, scene: &mut UiScene) {
    if app.cx.sheets.test.is_some() {
        test_card::layout(app, Some(scene));
    } else if app.cx.sheets.install.is_some() {
        install_key::layout(app, Some(scene));
    }
    draw_picker(app, scene);
}

const CHOICE: f32 = 30.0;

fn picker_rects(app: &App) -> Option<(UiRect, Vec<UiRect>)> {
    let picker = app.cx.sheets.picker.as_ref()?;
    let on = surface(app)?;
    let [x, y, w, h] = hits(app, on)
        .into_iter()
        .find(|(_, c)| *c == picker.at)
        .map(|(r, _)| r)?;
    let view = view::view_area(app);
    let width = w.max(220.0).min(view[2] - 16.0);
    let tall = picker.rows.len() as f32 * CHOICE + 12.0;
    let tall = tall.min(view[3] - 16.0);
    let below = y + h + 4.0;
    let top = if below + tall > view[1] + view[3] - 8.0 {
        (y - 4.0 - tall).max(view[1] + 8.0)
    } else {
        below
    };
    let left = x.min(view[0] + view[2] - width - 8.0);
    let shown = ((tall - 12.0) / CHOICE).floor() as usize;
    let first = picker.first.min(picker.rows.len().saturating_sub(shown));
    let rows = (first..picker.rows.len().min(first + shown))
        .map(|i| {
            [
                left + 6.0,
                top + 6.0 + (i - first) as f32 * CHOICE,
                width - 12.0,
                CHOICE,
            ]
        })
        .collect();
    Some(([left, top, width, tall], rows))
}

fn picker_first(app: &App, shown: usize) -> usize {
    app.cx
        .sheets
        .picker
        .as_ref()
        .map_or(0, |p| p.first.min(p.rows.len().saturating_sub(shown)))
}

fn picker_hit(app: &App, point: [f32; 2]) -> Option<usize> {
    let (_, rows) = picker_rects(app)?;
    let first = picker_first(app, rows.len());
    rows.iter()
        .position(|r| contains(*r, point))
        .map(|i| first + i)
}

fn draw_picker(app: &App, scene: &mut UiScene) {
    let Some((surface, rows)) = picker_rects(app) else {
        return;
    };
    let Some(picker) = app.cx.sheets.picker.as_ref() else {
        return;
    };
    let colors = app.chrome_colors();
    kit::popover_surface(scene, surface, kit::Radius::Popover, colors);
    let first = picker_first(app, rows.len());
    let (shown, ends) = (rows.len(), rows.first().copied().zip(rows.last().copied()));
    for (i, rect) in rows.into_iter().enumerate() {
        let state = if picker.sel == first + i {
            kit::RowState::Selected
        } else {
            kit::RowState::Normal
        };
        kit::menu_row(
            scene,
            rect,
            &kit::RowSpec::new(&picker.rows[first + i].0),
            state,
            colors,
        );
    }
    if let Some((top, end)) = ends {
        let area = [top[0], top[1], top[2], end[1] + end[3] - top[1]];
        let all = picker.rows.len();
        kit::scroll_affordance(scene, area, first, shown, all, colors.surface, colors);
    }
}

// ---------------------------------------------------------------- spoken

fn lines(app: &App) -> Vec<(Option<Ctl>, String)> {
    let Some(on) = surface(app) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(picker) = &app.cx.sheets.picker {
        for (i, (words, _)) in picker.rows.iter().enumerate() {
            out.push((Some(Ctl::Choice(i)), words.clone()));
        }
    }
    out.extend(match on {
        Surface::Test => test_card::lines(app),
        Surface::Install => install_key::lines(app),
        Surface::Page => import::lines(app),
        Surface::Form => new_host::lines(app),
    });
    out
}

/// What a screen reader is told: `(offset, words, selected)`. Empty when nothing is up.
pub(super) fn accessible(app: &App) -> Vec<(u64, String, bool)> {
    let here = match &app.cx.sheets.picker {
        Some(p) => Some(Ctl::Choice(p.sel)),
        None => app.cx.sheets.focus,
    };
    lines(app)
        .into_iter()
        .enumerate()
        .map(|(i, (ctl, words))| (i as u64, words, ctl.is_some() && ctl == here))
        .collect()
}

/// The controls of the card, page or form that is up, by the one it is and what each does.
pub(super) fn keys(app: &App) -> Vec<(u64, String)> {
    let card = &app.cx.card;
    let lines = lines(app).into_iter().enumerate();
    lines
        .filter_map(|(at, (ctl, words))| {
            // A numbered control is what it says, not its number.
            let what = match ctl? {
                Ctl::KeyRow(at) => format!("key {}", install_key::key_path(app, at)?),
                Ctl::Row(_) | Ctl::Choice(_) => words,
                ctl => format!("{ctl:?}"),
            };
            Some((at as u64, format!("sheet {card:?} {what}")))
        })
        .collect()
}

pub(super) fn accessible_click(app: &mut App, offset: u64) {
    if let Some((Some(ctl), _)) = lines(app).into_iter().nth(offset as usize) {
        if !matches!(ctl, Ctl::Choice(_)) {
            app.cx.sheets.add.clear_selection();
            app.cx.sheets.focus = Some(ctl);
        }
        match (surface(app), ctl) {
            (
                Some(Surface::Form),
                Ctl::Address | Ctl::Name | Ctl::Port | Ctl::User | Ctl::Through | Ctl::Tags,
            ) => {
                view::set_focus(app, Column::Panel);
                new_host::press_field(app, ctl);
            }
            _ => activate(app, ctl),
        }
    }
    app.force_dirty = true;
}

// ---------------------------------------------------------------- drawing

/// One pass that places everything: with a scene it draws, without one it says where the
/// controls are.
pub(in crate::app) struct Pen<'a> {
    pub scene: Option<&'a mut UiScene>,
    pub colors: ChromeColors,
    pub pointer: [f32; 2],
    /// The control with the keyboard ring.
    pub ring: Option<Ctl>,
    pub hits: Vec<(UiRect, Ctl)>,
}

impl<'a> Pen<'a> {
    pub(in crate::app) fn new(app: &App, scene: Option<&'a mut UiScene>) -> Self {
        Self {
            scene,
            colors: app.chrome_colors(),
            pointer: app.logical_pointer(),
            ring: app.cx.sheets.focus,
            hits: Vec::new(),
        }
    }

    pub(in crate::app) fn second(&self) -> UiColor {
        tokens::text_secondary(self.colors.dark)
    }

    pub(in crate::app) fn text(
        &mut self,
        rect: UiRect,
        text: &str,
        size: f32,
        color: UiColor,
        weight: Weight,
    ) {
        if rect[2] > 0.0
            && let Some(scene) = self.scene.as_deref_mut()
        {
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
    }

    /// `text` cut to the rectangle.
    pub(in crate::app) fn cut(
        &mut self,
        rect: UiRect,
        text: &str,
        size: f32,
        color: UiColor,
        weight: Weight,
    ) {
        let shown = kit::fit_end(text, size, weight, rect[2]);
        self.text(
            [rect[0], rect[1], rect[2] + 1.0, rect[3]],
            &shown,
            size,
            color,
            weight,
        );
    }

    /// `text` in `color`, wrapped to `width`; returns the height used.
    pub(in crate::app) fn para(
        &mut self,
        [x, y, w]: [f32; 3],
        text: &str,
        size: f32,
        color: UiColor,
    ) -> f32 {
        let line = (size * 1.45).round();
        let mut at = y;
        for row in wrap(text, w, size, Weight::Regular) {
            self.text([x, at, w + 4.0, line], &row, size, color, Weight::Regular);
            at += line;
        }
        at - y
    }

    pub(in crate::app) fn fill(&mut self, rect: UiRect, radius: f32, color: UiColor) {
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.shape(UiShape {
                rect,
                fill: color,
                border_width: Some(0.0),
                radii: [radius; 4],
                ..UiShape::default()
            });
        }
    }

    pub(in crate::app) fn outline(
        &mut self,
        rect: UiRect,
        radius: f32,
        color: UiColor,
        width: f32,
    ) {
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.shape(UiShape {
                rect,
                border: color,
                border_width: Some(width),
                radii: [radius; 4],
                ..UiShape::default()
            });
        }
    }

    pub(in crate::app) fn hline(&mut self, x: f32, y: f32, w: f32) {
        let color = tokens::line(self.colors.dark);
        self.fill([x, y, w, 1.0], 0.0, color);
    }

    pub(in crate::app) fn stroke(&mut self, a: [f32; 2], b: [f32; 2], color: UiColor) {
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.shape(UiShape::stroke(a, b, 1.6, color));
        }
    }

    pub(in crate::app) fn icon(&mut self, at: [f32; 2], icon: Icon, color: UiColor) {
        if let Some(scene) = self.scene.as_deref_mut() {
            chrome::icon(scene, at, icon, color);
        }
    }

    pub(in crate::app) fn check(&mut self, [x, y]: [f32; 2], color: UiColor) {
        self.stroke([x - 4.5, y + 0.2], [x - 1.5, y + 3.2], color);
        self.stroke([x - 1.5, y + 3.2], [x + 4.5, y - 3.5], color);
    }

    pub(in crate::app) fn cross(&mut self, [x, y]: [f32; 2], color: UiColor) {
        self.stroke([x - 4.0, y - 4.0], [x + 4.0, y + 4.0], color);
        self.stroke([x + 4.0, y - 4.0], [x - 4.0, y + 4.0], color);
    }

    pub(in crate::app) fn dots(&mut self, [x, y]: [f32; 2], color: UiColor) {
        for dx in [-5.0, 0.0, 5.0] {
            self.fill([x + dx - 1.2, y - 1.2, 2.4, 2.4], 1.2, color);
        }
    }

    pub(in crate::app) fn button(
        &mut self,
        ctl: Ctl,
        rect: UiRect,
        label: &str,
        kind: ButtonKind,
        disabled: bool,
    ) {
        // An accent button that is off would keep its fill and lose its words.
        let kind = if disabled {
            ButtonKind::Secondary
        } else {
            kind
        };
        if !disabled {
            self.hits.push((rect, ctl));
        }
        let hot = !disabled && contains(rect, self.pointer);
        let focused = self.ring == Some(ctl);
        let colors = self.colors;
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

    /// The ground of a box, with the accent ring of the keyboard or the red one of a refusal.
    pub(in crate::app) fn ground(&mut self, ctl: Ctl, rect: UiRect, here: bool, invalid: bool) {
        self.hits.push((rect, ctl));
        let colors = self.colors;
        self.fill(rect, 9.0, tokens::field(colors.dark));
        if invalid {
            self.outline(rect, 9.0, colors.danger, 1.5);
        } else if here {
            self.outline(rect, 9.0, colors.accent, 2.0);
        }
    }

    /// The warning mark and the words under a refused field; returns the height.
    pub(in crate::app) fn warning(&mut self, [x, y, w]: [f32; 3], why: &str) -> f32 {
        let danger = self.colors.danger;
        let mid = [x + 7.0, y + 9.0];
        let p = |dx: f32, dy: f32| [mid[0] + dx, mid[1] + dy];
        self.stroke(p(0.0, -5.5), p(6.0, 5.0), danger);
        self.stroke(p(6.0, 5.0), p(-6.0, 5.0), danger);
        self.stroke(p(-6.0, 5.0), p(0.0, -5.5), danger);
        self.stroke(p(0.0, -1.5), p(0.0, 1.5), danger);
        self.stroke(p(0.0, 3.2), p(0.1, 3.2), danger);
        self.para([x + 20.0, y, w - 20.0], why, 12.0, danger)
    }
}

/// Where a card sits: over the panel, else in the middle of the view.
pub(super) fn card_column(app: &App) -> UiRect {
    let view = view::view_area(app);
    let [vx, vy, vw, vh] = view;
    let (x, w) = match view::panel_rect(app) {
        Some([px, _, pw, _]) if pw >= 320.0 => (px + 8.0, pw - 16.0),
        _ => {
            let w = 460.0_f32.min(vw - 16.0);
            (vx + (vw - w) * 0.5, w)
        }
    };
    [x, vy + 8.0, w.max(0.0), (vh - 16.0).max(0.0)]
}

/// The veil over the view and the card's surface, `height` tall in the column.
pub(super) fn card_surface(app: &App, pen: &mut Pen<'_>, height: f32) -> UiRect {
    let view = view::view_area(app);
    let [x, y, w, h] = card_column(app);
    let tall = height.min(h);
    // Just under the view's header, so the card covers the panel's and not half of it.
    let top = (y + 54.0).min(y + h - tall);
    let colors = pen.colors;
    let rect = [x, top, w, tall];
    if let Some(scene) = pen.scene.as_deref_mut() {
        scene.shape(UiShape {
            rect: view,
            fill: tokens::scrim(colors.dark),
            radii: [colors.metrics.pane_radius; 4],
            ..UiShape::default()
        });
        kit::popover_surface(scene, rect, kit::Radius::Dialog, colors);
    }
    rect
}

/// The height of a card's foot: the line and the buttons under it, which always show.
const CARD_FOOT: f32 = 58.0;

/// How far the body of a card `height` tall is scrolled in `room`: where the wheel left it, else
/// far enough for the control with the keyboard.
fn low_offset(app: &App, hits: &[(UiRect, Ctl)], top: f32, height: f32, room: f32) -> f32 {
    let most = (height - room).max(0.0);
    let body = room - CARD_FOOT;
    let wanted = app.cx.sheets.low_scroll.unwrap_or_else(|| {
        let focused = hits.iter().find(|(_, c)| Some(*c) == app.cx.sheets.focus);
        // A button of the foot shows wherever the body is.
        focused
            .filter(|(r, _)| r[1] - top < height - CARD_FOOT)
            .map_or(0.0, |(r, _)| (r[1] + r[3] + 8.0 - top - body).max(0.0))
    });
    wanted.clamp(0.0, most)
}

/// The wheel over a card that does not fit. False where it fits, or cannot go further.
fn scroll_low_card(app: &mut App, by: f32) -> bool {
    let Some(on) = surface(app) else {
        return false;
    };
    let column = card_column(app);
    let measure = |app: &App| {
        let mut pen = Pen::new(app, None);
        let height = match on {
            Surface::Test => test_card::place(app, &mut pen, column),
            Surface::Install => install_key::place(app, &mut pen, column),
            _ => 0.0,
        };
        (height, pen.hits)
    };
    let (height, hits) = measure(app);
    if height <= column[3] {
        return false;
    }
    let now = low_offset(app, &hits, column[1], height, column[3]);
    let next = (now + by).clamp(0.0, height - column[3]);
    app.cx.sheets.low_scroll = Some(next);
    app.force_dirty = true;
    next != now
}

/// Lays a card out on its surface. One taller than its room keeps its foot and scrolls the rest.
pub(super) fn card_layout(
    app: &App,
    scene: Option<&mut UiScene>,
    place: fn(&App, &mut Pen<'_>, UiRect) -> f32,
) -> Vec<(UiRect, Ctl)> {
    let column = card_column(app);
    let mut measure = Pen::new(app, None);
    let height = place(app, &mut measure, column);
    let mut pen = Pen::new(app, scene);
    let rect = card_surface(app, &mut pen, height);
    let start = pen.scene.as_deref().map_or(0, UiScene::len);
    let [x, y, w, tall] = rect;
    if height <= tall {
        place(app, &mut pen, rect);
        if let Some(scene) = pen.scene.as_deref_mut() {
            scene.clip_from(start, rect);
        }
        return pen.hits;
    }
    let up = low_offset(app, &measure.hits, column[1], height, tall);
    let body = [x, y, w, (tall - CARD_FOOT).max(0.0)];
    let foot = [x, y + body[3], w, tall - body[3]];
    // The body from where it is scrolled to, then the foot from the card's end.
    let mut hits = Vec::new();
    for (area, up) in [(body, up), (foot, height - tall)] {
        let from = pen.scene.as_deref().map_or(0, UiScene::len);
        let first = pen.hits.len();
        place(app, &mut pen, [x, y - up, w, height]);
        if let Some(scene) = pen.scene.as_deref_mut() {
            scene.clip_rows_from(from, area);
        }
        let seen = |r: &UiRect| r[1] >= area[1] - 0.5 && r[1] + r[3] <= area[1] + area[3] + 0.5;
        hits.extend(pen.hits[first..].iter().filter(|(r, _)| seen(r)).copied());
    }
    hits
}

/// `text` wrapped at spaces to `width` as it is measured; a longer word is split.
pub(super) fn wrap(text: &str, width: f32, size: f32, weight: Weight) -> Vec<String> {
    let fits = |s: &str| kit::text_width_w(s, size, weight) <= width;
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let joined = if row.is_empty() {
            word.to_owned()
        } else {
            format!("{row} {word}")
        };
        if fits(&joined) {
            row = joined;
            continue;
        }
        if !row.is_empty() {
            rows.push(std::mem::take(&mut row));
        }
        for c in word.chars() {
            row.push(c);
            if !fits(&row) && row.chars().count() > 1 {
                row.pop();
                rows.push(std::mem::replace(&mut row, c.to_string()));
            }
        }
    }
    rows.extend((!row.is_empty()).then_some(row));
    rows
}

/// Core's words, bounded and printable.
pub(super) fn words(value: &Value, max: usize) -> String {
    panels::plain(value.as_str().unwrap_or(""), max)
}
