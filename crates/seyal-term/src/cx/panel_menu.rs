//! The panel's menus: all a host can do (⌘K, `···` and a right press; Core describes the rows),
//! where the primary button's chevron opens, and the lists a field is chosen from.

use crate::app::connections::Link;
use serde_json::{Value, json};
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::super::hosts::Host;
use super::super::quick;
use super::super::view::{self, How};
use super::fields::{self, Field};
use super::{
    App, CLOSE_FIRST, GO_TO_PANE, NEED_PANE, Stop, UiRect, UiScene, ask_group, commit, connect,
    contains, draw, remove, set, shown, switch_tab, test, typed, upload,
};
use crate::app::chrome::Icon;
use crate::app::kit::{self, Leading, RowSpec, RowState};
use crate::app::menu_glyphs::Glyph;
use crate::app::row_actions;
use crate::app::tokens;

const ITEM: f32 = 34.0;
const CAPTION: f32 = 28.0;
const PAD: f32 = 8.0;
const MENU_W: f32 = 270.0;
/// The most rows of a list shown at once.
const SHOWN: usize = 14;

#[derive(Clone, Debug)]
pub(super) enum Kind {
    /// All a host can do, with Core's rows kept to run the ones the panel does not.
    Host(Box<row_actions::Menu>),
    Split,
    Pick(Field),
    /// The saved hosts that match what is typed in `Connect through`.
    Suggest,
}

#[derive(Clone, Debug)]
pub(super) struct Menu {
    pub kind: Kind,
    /// The host it is about.
    host: String,
    /// The lit row, by what it is: rows come and go while the menu is open.
    lit: Option<Lit>,
    /// The first row shown, and wheel travel not yet a whole row.
    first: usize,
    travel: f32,
    /// Where the pointer asked for it.
    point: Option<[f32; 2]>,
}

/// What tells the lit row apart: what it does and says, and which of the rows alike in both.
#[derive(Clone, Debug)]
struct Lit {
    act: Act,
    /// `None` for what the host has now, before its row is looked at.
    title: Option<String>,
    nth: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Act {
    GoToPane,
    Connect(How),
    Tab(usize),
    Details,
    Upload,
    Download,
    Favorite,
    InstallKey,
    Test,
    Remove,
    /// An item of Core's the panel has no own handling for.
    Core(usize),
    Hop(String),
    Key(Option<String>),
    Group(Option<String>),
    NewGroup,
    Environment(Option<String>),
}

#[derive(Clone)]
pub(super) struct Row {
    pub title: String,
    pub hint: Option<String>,
    pub leading: Option<Lead>,
    pub enabled: bool,
    /// A line goes above it.
    pub rule: bool,
    pub act: Act,
}

#[derive(Clone, Copy)]
pub(super) enum Lead {
    Glyph(Glyph),
    Icon(Icon),
}

fn row(title: impl Into<String>, hint: Option<String>, act: Act) -> Row {
    Row {
        title: title.into(),
        hint,
        leading: None,
        enabled: true,
        rule: false,
        act,
    }
}

/// What the host's row can do, as Core describes it.
pub(super) fn core_menu(app: &mut App, host: &Host) -> row_actions::Menu {
    let asked = json!({"row": "host", "context": app.palette_scope(), "limit": 20});
    let reply = match view::panel_call(app, "actions.search", asked) {
        Ok(reply) => reply,
        Err(e) => {
            view::report(app, super::super::unread("what this host can do", &e));
            Value::Null
        }
    };
    let subject = row_actions::Subject {
        kind: "host".into(),
        id: host.id.clone(),
        label: host.label.clone(),
    };
    row_actions::Menu::from_reply(subject, &reply)
}

fn chord(chord: &str) -> String {
    let chord = if cfg!(target_os = "macos") {
        chord.to_owned()
    } else {
        chord.replace("cmd", "ctrl")
    };
    kit::format_chord(&chord, kit::MAC)
}

/// Core's rows in the order of the design, with `Go to Pane` first when a pane is open.
fn host_rows(app: &App, host: &Host, core: &row_actions::Menu) -> Vec<Row> {
    let open = !host.panes.is_empty();
    let mut ranked: Vec<(u8, Row)> = Vec::new();
    if open {
        let mut go = row(GO_TO_PANE, Some(chord("enter")), Act::GoToPane);
        go.leading = Some(Lead::Glyph(Glyph::Prompt));
        ranked.push((0, go));
    }
    for (i, item) in core.items.iter().enumerate() {
        // There is nothing to disconnect while no managed connection is up.
        if item.action == crate::app::cx::scopes::DISCONNECT && host.state != Link::Connected {
            continue;
        }
        let preset = |key: &str| item.preset.get(key).and_then(Value::as_str).unwrap_or("");
        use Lead::{Glyph as G, Icon as I};
        let (rank, title, hint, leading, act) = match (item.action.as_str(), preset("tab")) {
            ("remote.open_session", _) if preset("placement") == "split" => (
                1,
                None,
                Some(chord("alt+enter")),
                I(Icon::SplitRight),
                Act::Connect(How::SplitRight),
            ),
            ("remote.open_session", _) => (
                2,
                None,
                Some(chord("cmd+enter")),
                I(Icon::Add),
                Act::Connect(How::NewTab),
            ),
            ("connections.show", "forwards") => (3, None, None, G(Glyph::Arrows), Act::Tab(1)),
            ("host.copy_to", _) => (4, None, None, G(Glyph::Upload), Act::Upload),
            ("host.copy_from", _) => (5, None, None, G(Glyph::Download), Act::Download),
            ("host.edit", _) => (
                6,
                host.favorite.then_some("Remove from Favorites"),
                Some(chord(&app.palette_favorite_key)),
                G(Glyph::Star),
                Act::Favorite,
            ),
            ("connections.show", "details") => {
                (10, None, Some(chord("cmd+i")), G(Glyph::Pen), Act::Details)
            }
            ("host.install_key", _) => (11, None, None, G(Glyph::Key), Act::InstallKey),
            ("host.check", _) => (12, None, None, G(Glyph::Check), Act::Test),
            ("connections.show", "activity") => (13, None, None, G(Glyph::Clock), Act::Tab(2)),
            ("connections.show", "agents") => (14, None, None, G(Glyph::Robot), Act::Tab(3)),
            (crate::app::cx::scopes::DISCONNECT, _) => {
                (20, None, None, I(Icon::Close), Act::Core(i))
            }
            ("host.remove", _) => (30, None, None, G(Glyph::Trash), Act::Remove),
            _ => (20, None, None, G(Glyph::Lines), Act::Core(i)),
        };
        let mut r = row(title.unwrap_or(&item.title), hint, act.clone());
        r.leading = Some(leading);
        r.enabled = item.unavailable.is_none();
        match act {
            Act::Upload | Act::Download if !open => {
                r.enabled = false;
                r.hint = Some(NEED_PANE.to_owned());
            }
            Act::Remove if open => {
                r.enabled = false;
                r.hint = Some(CLOSE_FIRST.to_owned());
            }
            _ => {}
        }
        ranked.push((rank, r));
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    let mut last = 0;
    ranked
        .into_iter()
        .map(|(rank, mut r)| {
            let part = |rank: u8| u8::from(rank >= 10) + u8::from(rank >= 30);
            r.rule = last != 0 && part(rank) != part(last);
            last = rank.max(1);
            r
        })
        .collect()
}

/// The rows of the open menu.
pub(super) fn rows(app: &App) -> Vec<Row> {
    let Some(menu) = app.cx.panel.menu.as_ref() else {
        return Vec::new();
    };
    let Some(host) = view::hosts(app).into_iter().find(|h| h.id == menu.host) else {
        return Vec::new();
    };
    match &menu.kind {
        Kind::Host(core) => host_rows(app, &host, core),
        Kind::Split => {
            let mut out = vec![
                row(
                    "New Tab",
                    Some(chord("cmd+enter")),
                    Act::Connect(How::NewTab),
                ),
                row(
                    "Split Right",
                    Some(chord("alt+enter")),
                    Act::Connect(How::SplitRight),
                ),
            ];
            if !host.panes.is_empty() {
                out.push(row(GO_TO_PANE, Some(chord("enter")), Act::GoToPane));
            }
            out
        }
        Kind::Pick(field) => pick_rows(app, &host, *field),
        Kind::Suggest => hop_rows(app, &host),
    }
}

/// The jump hop that names a saved host: its alias, else `user@host[:port]`.
pub(in super::super) fn hop_of(app: &App, host: &Host) -> String {
    if let Some(alias) = view::record(app, &host.id).and_then(|r| r.ssh_alias.clone()) {
        return alias;
    }
    // ssh takes an IPv6 address as a jump host only in brackets.
    let name = super::super::hosts::bracketed(&host.host);
    let mut hop = match &host.user {
        Some(user) => format!("{user}@{name}"),
        None => name.into_owned(),
    };
    if let Some(port) = host.port.filter(|port| *port != 22) {
        hop = format!("{hop}:{port}");
    }
    hop
}

/// The saved hosts that can be the next hop, filtered by what is typed.
fn hop_rows(app: &App, host: &Host) -> Vec<Row> {
    let Some(record) = view::record(app, &host.id) else {
        return Vec::new();
    };
    let typed = app
        .cx
        .panel
        .drafts
        .get(&host.id, Field::Through)
        .map(|d| crate::app::form::trim_spaces(&d.text).to_owned())
        .unwrap_or_default();
    let folded = crate::app::form::fold(&typed);
    let hops = record.hops();
    let hop_row = |title: &str, hint: Option<String>, hop: String| {
        let mut r = row(title.to_owned(), hint, Act::Hop(hop));
        r.leading = Some(Lead::Glyph(Glyph::Servers));
        r
    };
    let mut found: Vec<(u8, Row)> = view::hosts(app)
        .into_iter()
        .filter(|h| h.id != host.id && crate::app::form::fold(&h.label).starts_with(&folded))
        .filter(|h| !h.readdressed)
        .filter_map(|h| {
            let hop = hop_of(app, &h);
            // The host called exactly what is typed leads; then one that differs in case.
            let rank = if h.label == typed && quick::nickname_stands_for(&typed, &h) {
                0
            } else if crate::app::form::fold(&h.label) == folded {
                2
            } else {
                3
            };
            let listed = hop_row(&h.label, Some(h.address.clone()), hop.clone());
            (!hops.contains(&hop.as_str())).then_some((rank, listed))
        })
        .collect();
    // What is typed is not replaced by another host without being chosen: where no host is
    // called exactly that and ssh could take it, it is a row of its own, ahead of the rest.
    if valid_hop(&typed)
        && !found.iter().any(|(rank, _)| *rank == 0)
        && !hops.contains(&typed.as_str())
    {
        found.push((1, hop_row(&typed, Some("as typed".into()), typed.clone())));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, row)| row).collect()
}

/// Whether `text` is one jump hop as Core takes it: `[user@]host`, a port only in what ssh
/// reads as the host.
fn valid_hop(text: &str) -> bool {
    let (user, host) = match text.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, text),
    };
    let user_ok = user.is_none_or(|user| {
        !user.is_empty()
            && user.len() <= 64
            && !user.starts_with('-')
            && user
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    });
    user_ok
        && !host.is_empty()
        && host.len() <= 255
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:[]%".contains(c))
}

fn pick_rows(app: &App, host: &Host, field: Field) -> Vec<Row> {
    let Some(record) = view::record(app, &host.id) else {
        return Vec::new();
    };
    match field {
        Field::Through => hop_rows(app, host),
        Field::Key => {
            let mut out: Vec<Row> = app
                .cx
                .panel
                .keys
                .iter()
                .map(|key| {
                    row(
                        fields::leaf(&key.path),
                        Some(key.state.to_owned()),
                        Act::Key(Some(key.path.clone())),
                    )
                })
                .collect();
            if let Some(words) = fields::left_out_words(app.cx.panel.keys_left) {
                let mut note = row(&words, None, Act::Key(None));
                note.enabled = false;
                out.push(note);
            }
            out.push(row("Default (ssh decides)", None, Act::Key(None)));
            out
        }
        Field::Group => {
            let mut out: Vec<Row> = view::group_names(app)
                .into_iter()
                .map(|g| row(g.clone(), None, Act::Group(Some(g))))
                .collect();
            out.push(row("New group\u{2026}", None, Act::NewGroup));
            out.push(row("None", None, Act::Group(None)));
            out
        }
        Field::Environment => {
            let mut out: Vec<Row> = view::labels(app)
                .iter()
                .map(|l| {
                    row(
                        l.display.clone(),
                        l.protected.then(|| "Protected".to_owned()),
                        Act::Environment(Some(l.name.clone())),
                    )
                })
                .collect();
            out.push(row(
                "From group",
                record.environment.is_none().then(|| "In use".to_owned()),
                Act::Environment(None),
            ));
            out
        }
        _ => Vec::new(),
    }
}

/// The row of a pick that is what the host has now; it need not be listed yet.
fn current(app: &App, host: &str, field: Field) -> Option<Act> {
    let record = view::record(app, host)?;
    let group = view::hosts(app)
        .into_iter()
        .find(|h| h.id == host)
        .and_then(|h| h.group);
    match field {
        Field::Key => Some(Act::Key(record.identity_file.clone())),
        Field::Group => Some(Act::Group(group)),
        Field::Environment => Some(Act::Environment(record.environment.clone())),
        _ => None,
    }
}

fn put(app: &mut App, kind: Kind, host: String, at: Option<usize>, point: Option<[f32; 2]>) {
    app.cx.panel.menu = Some(Menu {
        kind,
        host,
        lit: None,
        first: 0,
        travel: 0.0,
        point,
    });
    if rows(app).is_empty() {
        app.cx.panel.menu = None;
    } else if let Some(at) = at {
        light(app, at);
    }
    app.force_dirty = true;
}

/// All a host can do: under `···`, or where the pointer asked.
pub(in super::super) fn open_host_menu(app: &mut App, id: &str, point: Option<[f32; 2]>) {
    let Some(host) = view::hosts(app).into_iter().find(|h| h.id == id) else {
        return;
    };
    let core = core_menu(app, &host);
    if core.items.is_empty() {
        return;
    }
    let first = point.is_none().then_some(0);
    put(app, Kind::Host(Box::new(core)), host.id, first, point);
}

pub(super) fn open_split(app: &mut App, host: &Host) {
    put(app, Kind::Split, host.id.clone(), Some(0), None);
}

pub(super) fn open_pick(app: &mut App, field: Field) {
    let Some((host, _)) = shown(app) else {
        return;
    };
    if field == Field::Key {
        view::need_keys(app);
    }
    if field == Field::Through {
        put(app, Kind::Pick(field), host.id, Some(0), None);
        return;
    }
    put(app, Kind::Pick(field), host.id.clone(), None, None);
    let now = current(app, &host.id, field);
    if let Some(menu) = app.cx.panel.menu.as_mut() {
        menu.lit = now.map(|act| Lit {
            act,
            title: None,
            nth: 0,
        });
    }
    if let Some(at) = lit(app) {
        light(app, at);
    }
}

/// The matches for what is being typed in `Connect through`, under the field.
pub(super) fn open_suggestions(app: &mut App) {
    let Some((host, record)) = shown(app) else {
        return;
    };
    let empty = app
        .cx
        .panel
        .drafts
        .get(&record.id, Field::Through)
        .is_none_or(|d| d.text.trim().is_empty());
    app.cx.panel.menu = None;
    if !empty {
        put(app, Kind::Suggest, host.id, Some(0), None);
    }
}

/// Whether typing narrows the open menu.
pub(super) fn filters(app: &App) -> bool {
    app.cx
        .panel
        .menu
        .as_ref()
        .is_some_and(|m| matches!(m.kind, Kind::Suggest | Kind::Pick(Field::Through)))
}

fn close(app: &mut App) {
    app.cx.panel.menu = None;
    app.force_dirty = true;
}

/// Runs row `at` of the open menu.
pub(super) fn run(app: &mut App, at: usize) {
    let Some(menu) = app.cx.panel.menu.clone() else {
        return;
    };
    let Some(chosen) = rows(app).into_iter().nth(at).filter(|r| r.enabled) else {
        return;
    };
    close(app);
    let Some(host) = view::hosts(app).into_iter().find(|h| h.id == menu.host) else {
        return;
    };
    match chosen.act {
        Act::GoToPane => view::go_to_host_pane(app, &host.id),
        Act::Connect(how) => connect(app, &host.id, how),
        Act::Tab(tab) => show_tab(app, &host.id, tab),
        Act::Details => show_tab(app, &host.id, super::SETTINGS),
        Act::Upload => upload(app, &host),
        Act::Download => super::download(app, &host),
        Act::Favorite => view::toggle_favorite(app, &host.id),
        Act::InstallKey => app.cx_card(super::Card::InstallKey {
            host_id: host.id,
            key: None,
        }),
        Act::Test => test(app, &host.id),
        Act::Remove => remove(app, &host),
        Act::Core(item) => {
            if let Kind::Host(core) = &menu.kind {
                app.cx_keep_under();
                app.query.clear();
                app.pick = None;
                app.set_overlay(super::Overlay::Palette);
                app.run_row_item(core, item);
            }
        }
        Act::Hop(hop) => {
            if let Some(record) = view::record(app, &host.id).cloned() {
                typed(app, &record, Field::Through, hop);
                commit(app, &host.id, Field::Through);
                app.cx.panel.reset_editor("", 0);
            }
        }
        Act::Key(path) => set(app, &host.id, Field::Key, json!({"identity_file": path})),
        Act::Group(group) => view::set_group(app, &host.id, group.as_deref()),
        Act::NewGroup => ask_group(app, &host.id),
        Act::Environment(label) => view::set_environment(app, &host.id, label.as_deref()),
    }
    app.force_dirty = true;
}

/// `connections.show` on a tab of the host: the open view only switches to it.
fn show_tab(app: &mut App, host: &str, tab: usize) {
    switch_tab(app, tab);
    view::panel_show(
        app,
        json!({"view": "manage", "host_id": host, "tab": super::TABS[tab]}),
    );
}

/// A key while a menu is open. False for a character that should be typed into the field.
pub(super) fn key(app: &mut App, key: &WinitKey) -> bool {
    if app.cx.panel.menu.is_none() {
        return false;
    }
    let all = rows(app);
    let count = all.len().max(1);
    let now = lit(app);
    let step = |down: bool| {
        let mut at = now.unwrap_or(if down { count - 1 } else { 0 });
        for _ in 0..count {
            at = (at + if down { 1 } else { count - 1 }) % count;
            if all.get(at).is_some_and(|r| r.enabled) {
                break;
            }
        }
        at
    };
    match key {
        WinitKey::Named(NamedKey::ArrowDown) => light(app, step(true)),
        WinitKey::Named(NamedKey::ArrowUp) => light(app, step(false)),
        WinitKey::Named(NamedKey::Tab) => {
            let back = app.modifiers.shift_key();
            light(app, step(!back));
        }
        WinitKey::Named(NamedKey::Enter) => {
            if let Some(at) = now {
                run(app, at);
            }
        }
        WinitKey::Named(NamedKey::Escape) => {
            // Esc leaves the field as it was: what was typed to find a host is not kept.
            if filters(app)
                && let Some(host) = app.cx.panel.menu.as_ref().map(|m| m.host.clone())
            {
                app.cx.panel.drafts.drop(&host, Field::Through);
                app.cx.panel.reset_editor("", 0);
            }
            close(app);
        }
        WinitKey::Named(NamedKey::Backspace) if filters(app) => {
            close(app);
            return super::key(app, key);
        }
        WinitKey::Named(NamedKey::Space) | WinitKey::Character(_) if filters(app) => return false,
        _ => {}
    }
    app.force_dirty = true;
    true
}

/// Whether `row` is one of those `lit` may be: the same act, and the same words once known.
fn alike(row: &Row, lit: &Lit) -> bool {
    row.act == lit.act && lit.title.as_ref().is_none_or(|title| *title == row.title)
}

/// Lights row `at`, and shows it.
fn light(app: &mut App, at: usize) {
    let all = rows(app);
    let count = all.len();
    let found = all.get(at).map(|row| {
        let lit = Lit {
            act: row.act.clone(),
            title: Some(row.title.clone()),
            nth: 0,
        };
        let nth = all[..at].iter().filter(|r| r.enabled && alike(r, &lit));
        Lit {
            nth: nth.count(),
            ..lit
        }
    });
    let fit = fit(app, view::view_area(app));
    if let Some(menu) = app.cx.panel.menu.as_mut() {
        menu.lit = found;
        menu.first = kit::keep_in_view(menu.first, at, count, fit);
    }
}

/// How many rows the menu shows at once in `view`: no more than the surface holds.
fn fit(app: &App, view: UiRect) -> usize {
    let head = if caption(app).is_some() { CAPTION } else { 0.0 };
    let rules = rows(app).iter().filter(|r| r.rule).count() as f32;
    // The surface keeps a margin in the view, and its rows a padding in the surface.
    let room = view[3] - 4.0 * PAD - head - rules * kit::RULE_HEIGHT;
    ((room / ITEM).floor().max(1.0) as usize).min(SHOWN)
}

/// The wheel over an open menu moves what is shown of a long list.
pub(super) fn wheel(app: &mut App, delta: MouseScrollDelta) {
    let count = rows(app).len();
    let fit = fit(app, view::view_area(app));
    let scale = app.scale;
    let Some(menu) = app.cx.panel.menu.as_mut() else {
        return;
    };
    menu.travel += match delta {
        MouseScrollDelta::LineDelta(_, y) => -y,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / scale / ITEM,
    };
    let whole = menu.travel.trunc();
    menu.travel -= whole;
    menu.first = kit::wheel_window(menu.first, count, fit, whole as isize);
    let first = menu.first.min(count.saturating_sub(fit));
    let under = row_at(app, app.logical_pointer());
    match lit(app) {
        Some(at) => light(app, kit::lit_after_wheel(at, first, fit, under)),
        None => {
            if let Some(at) = under {
                light(app, at);
            }
        }
    }
    app.force_dirty = true;
}

/// The surface of the open menu and its rows, in `view`.
pub(super) fn placed(app: &App, view: UiRect) -> Option<(UiRect, Vec<(usize, UiRect)>)> {
    let menu = app.cx.panel.menu.as_ref()?;
    let all = rows(app);
    let head = if caption(app).is_some() { CAPTION } else { 0.0 };
    let wanted = all.iter().fold(MENU_W, |width, r| {
        let hint = r
            .hint
            .as_ref()
            .map_or(0.0, |h| kit::text_width(h, 12.0) + 22.0);
        width.max(kit::text_width_w(&r.title, 13.0, kit::Weight::Medium) + hint + 68.0 + 2.0 * PAD)
    });
    let [x, y, w, h] = view;
    let width = wanted.min(w - 2.0 * PAD);
    let fit = fit(app, view);
    let first = menu.first.min(all.len().saturating_sub(fit));
    let shown: Vec<usize> = (first..all.len().min(first + fit)).collect();
    let rules = shown.iter().filter(|i| all[**i].rule).count() as f32;
    let tall = head + shown.len() as f32 * ITEM + rules * kit::RULE_HEIGHT + 2.0 * PAD;
    let anchor = match menu.kind {
        Kind::Host(_) => draw::rect_of(app, Stop::Dots).map(|r| (r, true)),
        Kind::Split => draw::rect_of(app, Stop::Chevron).map(|r| (r, false)),
        Kind::Pick(field) => draw::rect_of(app, Stop::Field(field)).map(|r| (r, false)),
        Kind::Suggest => draw::rect_of(app, Stop::Field(Field::Through)).map(|r| (r, false)),
    };
    let [left, top] = match (menu.point, anchor) {
        (Some(point), _) => point,
        (None, Some(([ax, ay, aw, ah], to_right))) => {
            let below = ay + ah + 4.0;
            let top = if below + tall > y + h - PAD && ay - tall - 4.0 >= y {
                ay - tall - 4.0
            } else {
                below
            };
            [if to_right { ax + aw - width } else { ax }, top]
        }
        // No panel to hang it on: in the middle of the view.
        (None, None) => [x + (w - width) * 0.5, y + (h - tall) * 0.3],
    };
    let left = left.clamp(x + PAD, (x + w - width - PAD).max(x + PAD));
    let top = top.clamp(y + PAD, (y + h - tall - PAD).max(y + PAD));
    let mut at = top + PAD + head;
    let placed = shown
        .into_iter()
        .map(|i| {
            if all[i].rule {
                at += kit::RULE_HEIGHT;
            }
            let rect = [left + PAD, at, width - 2.0 * PAD, ITEM];
            at += ITEM;
            (i, rect)
        })
        .collect();
    Some(([left, top, width, tall.min(h - 2.0 * PAD)], placed))
}

/// The lit row of the open menu, where it is now.
pub(super) fn lit(app: &App) -> Option<usize> {
    let lit = app.cx.panel.menu.as_ref()?.lit.as_ref()?;
    let all = rows(app);
    // A line that only says something may carry the act of a row that does it.
    let mut doing = (all.iter().enumerate()).filter(|(_, r)| r.enabled && alike(r, lit));
    let found = doing.nth(lit.nth).map(|(at, _)| at);
    found.or_else(|| {
        let same = |r: &Row| r.act == lit.act;
        let doing = all.iter().position(|r| r.enabled && same(r));
        doing.or_else(|| all.iter().position(same))
    })
}

/// The host's name, over its menu.
pub(super) fn caption(app: &App) -> Option<String> {
    let menu = app.cx.panel.menu.as_ref()?;
    matches!(menu.kind, Kind::Host(_)).then(|| {
        view::hosts(app)
            .into_iter()
            .find(|h| h.id == menu.host)
            .map(|h| h.label)
            .unwrap_or_default()
    })
}

pub(super) fn paint(app: &App, scene: &mut UiScene, view: UiRect) {
    let Some((surface, placed)) = placed(app, view) else {
        return;
    };
    let colors = app.chrome_colors();
    let at = lit(app);
    kit::popover_surface(scene, surface, kit::Radius::Popover, colors);
    let start = scene.len();
    if let Some(title) = caption(app) {
        let room = surface[2] - 40.0;
        draw::words(
            scene,
            [surface[0] + PAD + 10.0, surface[1] + PAD + 5.0, room, 18.0],
            &kit::fit_end(&title, 12.0, kit::Weight::Semibold, room),
            12.0,
            tokens::text_secondary(colors.dark),
            kit::Weight::Semibold,
        );
    }
    let all = rows(app);
    for (i, rect) in placed {
        let item = &all[i];
        if item.rule {
            kit::menu_rule(scene, rect[0], rect[1] - kit::RULE_HEIGHT, rect[2], colors);
        }
        let mut spec = RowSpec::new(&item.title);
        spec.hint = item.hint.as_deref();
        spec.leading = match item.leading {
            Some(Lead::Glyph(g)) => Leading::Glyph(g),
            Some(Lead::Icon(i)) => Leading::Icon(i),
            None => Leading::None,
        };
        let state = if !item.enabled {
            RowState::Disabled
        } else if at == Some(i) {
            RowState::Selected
        } else {
            RowState::Normal
        };
        kit::menu_row(scene, rect, &spec, state, colors);
    }
    scene.clip_from(start, surface);
}

fn row_at(app: &App, point: [f32; 2]) -> Option<usize> {
    let (_, placed) = placed(app, view::view_area(app))?;
    placed
        .iter()
        .find(|(_, r)| contains(*r, point))
        .map(|(i, _)| *i)
}

pub(super) fn click(app: &mut App, point: [f32; 2]) {
    let inside = placed(app, view::view_area(app)).is_some_and(|(s, _)| contains(s, point));
    match row_at(app, point) {
        Some(at) => run(app, at),
        None if !inside => close(app),
        None => {}
    }
}

pub(super) fn hover(app: &mut App) {
    if app.cx.panel.menu.is_some()
        && let Some(at) = row_at(app, app.logical_pointer())
    {
        light(app, at);
    }
}
