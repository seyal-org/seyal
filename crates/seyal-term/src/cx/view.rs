//! The Connections view: it covers the pane area; the sidebar and title bar stay. This file holds
//! what it remembers, asks Core, and acts on keys and presses. The header and rail are in
//! `view_rail.rs`, the list in `view_list.rs`, menus and questions in `view_menus.rs`, what a
//! screen reader is told in `view_a11y.rs`. Opening, browsing and searching contact no machine:
//! only an explicit press asks for a pane.

use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    time::Instant,
};

use serde_json::{Value, json};
use seyal_core::proto::ErrorBody;
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::{
    App, Overlay, TEXT_MAX, UiRect, UiScene, Width, contains, hosts, kube_page, pages, panel,
    panels, view_rect, width_of,
};
use crate::app::backend::CallResult;
use crate::app::connections::Link;
use crate::app::keyboard;

#[path = "view_a11y.rs"]
mod a11y;
#[path = "view_list.rs"]
mod list;
#[path = "view_menus.rs"]
mod menus;
#[path = "view_rail.rs"]
mod rail;
#[cfg(test)]
#[path = "view_tests.rs"]
pub(super) mod tests;

pub(super) use a11y::{accessible, accessible_click};
use list::Cursor;
pub(super) use list::raised;
use menus::{Menu, MenuKind};
#[cfg(test)]
pub(super) use rail::done_rect;

pub(super) const TITLE: &str = "Connections";

/// Trackpad travel that moves a list by one line.
const WHEEL_LINE: f32 = 40.0;
/// How long the panel takes to slide over the list in a narrow window.
const SLIDE: std::time::Duration = std::time::Duration::from_millis(200);
/// The dry run that only lists what the person's OpenSSH config holds.
const IMPORT_DRY_RUN: &str = "host.import_ssh_config";

/// What the view shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    All,
    Favorites,
    Recent,
    Open,
    /// One group, by its name in lower case.
    Group(String),
    Kubernetes,
    Forwards,
    Keys,
    Activity,
    Agents,
}

impl Page {
    /// The name `connections.show` uses.
    fn parse(name: &str) -> Option<Page> {
        Some(match name {
            "hosts" => Page::All,
            "favorites" => Page::Favorites,
            "recent" => Page::Recent,
            "open" => Page::Open,
            "kubernetes" => Page::Kubernetes,
            "forwards" => Page::Forwards,
            "keys" => Page::Keys,
            "activity" => Page::Activity,
            "agents" => Page::Agents,
            _ => return None,
        })
    }

    /// Whether the page is a list of hosts, with a panel beside it.
    pub(super) fn lists_hosts(&self) -> bool {
        matches!(
            self,
            Page::All | Page::Favorites | Page::Recent | Page::Open | Page::Group(_)
        )
    }

    /// What the header's search field asks for; the other pages have no field.
    pub(super) fn search_words(&self) -> Option<&'static str> {
        match self {
            p if p.lists_hosts() => Some("Find a host, group or tag"),
            Page::Kubernetes => Some("Find a context"),
            _ => None,
        }
    }
}

/// The part of the view that has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Column {
    Rail,
    #[default]
    List,
    Panel,
    /// A header control: see [`rail::header_stops`].
    Header(u8),
}

/// What a press at a point means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Done,
    NewHost,
    More,
    PageMenu,
    /// `‹ All Hosts`: from a narrow window's panel back to the list.
    Back,
    Search,
    SearchIcon,
    Rail(Page),
    NewGroup,
    Header(String),
    Row(Cursor),
    Save(String),
    Remove(String),
    BarGroup,
    BarLabel,
    Switch,
}

/// A host remembered from an ssh line typed in a pane.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Typed {
    pub id: String,
    pub display: String,
    pub key_name: Option<String>,
    pub config_file: Option<String>,
    pub other_options: bool,
    pub last_ms: u64,
}

/// An environment label as `connections.environments` reports it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Label {
    pub name: String,
    pub display: String,
    pub protected: bool,
    pub groups: Vec<String>,
}

/// What Core said, parsed and bounded. A count that is not known yet is `None`.
#[derive(Clone, Debug, Default)]
pub(super) struct Data {
    pub hosts: Vec<hosts::Host>,
    pub hosts_known: bool,
    /// What is saved of each host, for the panel.
    pub records: Vec<panel::fields::Record>,
    /// The `token.list` answer the grant counts come from.
    pub tokens: Value,
    /// A host's own label, when it has one of its own (not its group's).
    pub own_label: HashMap<String, String>,
    pub typed: Vec<Typed>,
    pub typed_known: bool,
    pub labels: Vec<Label>,
    pub remember: bool,
    pub contexts: Option<usize>,
    pub keys: Option<usize>,
    pub grants: Option<usize>,
    /// Hosts of the OpenSSH config that are not saved.
    pub unsaved: Option<usize>,
}

#[derive(Default)]
pub(in crate::app) struct State {
    page: Page,
    data: Data,
    /// What is typed in the search field.
    query: String,
    cursor: Option<Cursor>,
    /// Hosts selected together; empty when only the cursor is.
    marked: Vec<String>,
    /// Where a shift selection started.
    anchor: Option<String>,
    focus: Column,
    /// The keyboard has been used, so the focus ring shows.
    ring: bool,
    collapsed: BTreeSet<String>,
    first: usize,
    wheel: f32,
    menu: Option<Menu>,
    /// The panel is over the list (narrow windows).
    panel_up: bool,
    slid_at: Option<Instant>,
    /// The search field shows over the header (narrow windows).
    searching: bool,
    /// Core's words for why the last thing asked did not happen.
    error: Option<String>,
    awaiting_contexts: bool,
    awaiting_keys: bool,
    awaiting_config: bool,
    /// A typed host on its way to being saved: its id and address.
    saving: Option<(String, String)>,
    #[cfg(test)]
    stub: Option<tests::Stub>,
}

// ---------------------------------------------------------------- what the panel and pages read

impl App {
    /// The saved host the panel is about: the one selected, unless several are.
    #[allow(dead_code, reason = "read by the panel")]
    pub(in crate::app) fn cx_selected_host(&self) -> Option<String> {
        match list::cursor(self) {
            Some(Cursor::Host(id)) if self.cx.view.marked.is_empty() => Some(id),
            _ => None,
        }
    }

    /// What is typed in the view's search field.
    #[allow(dead_code, reason = "read by the pages")]
    pub(in crate::app) fn cx_view_query(&self) -> &str {
        &self.cx.view.query
    }

    /// Whether the narrow view's panel is still sliding in: frames are drawn until it rests.
    pub(in crate::app) fn cx_sliding(&self, now: Instant) -> bool {
        self.overlay == Overlay::ConnectionsView
            && self
                .cx
                .view
                .slid_at
                .is_some_and(|at| now.saturating_duration_since(at) < SLIDE)
    }

    /// Whether the app's sidebar gives the open view room in a window this wide: `None` when it
    /// does not, else whether it is hidden altogether (else it is its rail). Read when the
    /// layout is made; no setting changes, and closing the view brings the sidebar back.
    pub(in crate::app) fn cx_sidebar_yields(&self, window_width: f32) -> Option<bool> {
        let up = self.overlay == Overlay::ConnectionsView || self.cx_is_under();
        (up && window_width < SIDEBAR_RAIL_UNDER).then_some(window_width < SIDEBAR_HIDDEN_UNDER)
    }

    /// Whether `pane`'s terminal keeps the size it has: the view covers it, and only the view
    /// being open moved the sidebar. A program is not told to redraw for that.
    pub(in crate::app) fn cx_keeps_size(&self, pane: &str) -> bool {
        let window_width = self.viewport_size.0 as f32 / self.scale;
        self.cx_sidebar_yields(window_width).is_some() && self.pane_sizes.contains_key(pane)
    }

    /// An action launched by a form or card that this view opened, or one that opens a pane
    /// from the view's row menu. True when the view did it itself.
    pub(in crate::app) fn cx_action(&mut self, name: &str, params: &Value) -> bool {
        panel::action(self, name, params) || menus::action(self, name, params)
    }
}

// ---------------------------------------------------------------- asking Core

/// A call that answers at once.
fn call(app: &mut App, name: &str, params: Value) -> CallResult {
    #[cfg(test)]
    if let Some(stub) = app.cx.view.stub.as_mut() {
        return stub.call(name, params);
    }
    app.rt.call(name, params)
}

/// A read that may be slow: it runs on the window's worker and answers to [`answered`].
fn launch(app: &mut App, name: &str, params: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.view.stub.as_mut() {
        stub.launched.push((name.to_owned(), params));
        return;
    }
    app.launch_action(name.to_owned(), params);
}

/// Keeps Core's words for why something did not happen, and says them.
fn refused(app: &mut App, error: &ErrorBody) {
    let why = panels::plain(&error.message, 300);
    app.announce(why.clone());
    app.cx.view.error = Some(why);
}

/// Asks Core to show something else, or this view somewhere else.
fn show(app: &mut App, params: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.view.stub.as_mut() {
        stub.sent.push(("connections.show".to_owned(), params));
        return;
    }
    app.cx_ask(params);
}

fn read_hosts(app: &mut App) {
    let Ok(reply) = call(app, "host.list", json!({})) else {
        return;
    };
    let data = &mut app.cx.view.data;
    data.hosts = hosts::hosts_from(&reply);
    data.records = reply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(panel::fields::record)
        .collect();
    data.hosts_known = reply.is_array();
    data.own_label = reply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some((
                panels::plain(row["host_id"].as_str()?, 32),
                panels::plain(row["environment"].as_str()?, 32),
            ))
        })
        .collect();
    // A group exists only while a host has it.
    if let Page::Group(key) = &app.cx.view.page
        && data_known(&app.cx.view.data)
        && !app
            .cx
            .view
            .data
            .hosts
            .iter()
            .any(|h| list::group_key(h.group.as_deref()) == *key)
    {
        app.cx.view.page = Page::All;
    }
}

/// Whether there are hosts to judge by.
fn data_known(data: &Data) -> bool {
    data.hosts_known && !data.hosts.is_empty()
}

fn read_typed(app: &mut App) {
    let reply = call(app, "host.typed_list", json!({}));
    let data = &mut app.cx.view.data;
    data.typed_known = reply.is_ok();
    data.typed = reply.map_or_else(|_| Vec::new(), |v| typed_from(&v));
}

fn typed_from(reply: &Value) -> Vec<Typed> {
    let text = |v: &Value, max: usize| {
        v.as_str()
            .map(|s| panels::plain(s, max))
            .filter(|s| !s.is_empty())
    };
    reply["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(Typed {
                id: text(&h["id"], 64)?,
                display: text(&h["display"], 255)?,
                key_name: text(&h["key_name"], 96),
                config_file: text(&h["config_file"], 512)
                    .map(|p| p.rsplit('/').next().unwrap_or(&p).to_owned()),
                other_options: h["other_options"] == true,
                last_ms: h["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .take(256)
        .collect()
}

fn read_labels(app: &mut App) {
    let Ok(reply) = call(app, "connections.environments", json!({})) else {
        return;
    };
    app.cx.view.data.labels = reply["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let name = panels::plain(l["name"].as_str()?, 32);
            let display = panels::plain(l["display"].as_str().unwrap_or(""), 32);
            Some(Label {
                display: if display.is_empty() {
                    name.clone()
                } else {
                    display
                },
                protected: l["protected"] == true,
                groups: l["groups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|g| panels::plain(g, 48))
                    .collect(),
                name,
            })
        })
        .take(32)
        .collect();
}

fn read_setting(app: &mut App) {
    if let Ok(reply) = call(
        app,
        "settings.get",
        json!({"key": "connections.remember_typed"}),
    ) {
        app.cx.view.data.remember = reply["value"] != false;
    }
}

/// How many agent grants are live and name at least one host.
fn read_grants(app: &mut App) {
    let reply = call(app, "token.list", json!({}));
    app.cx.view.data.tokens = reply.clone().unwrap_or(Value::Null);
    app.cx.view.data.grants = reply.ok().and_then(|reply| {
        let all = reply.as_array()?;
        Some(
            all.iter()
                .filter(|g| {
                    g["active"] == true
                        && g["revoked"] != true
                        && g["hosts"].as_array().is_some_and(|h| !h.is_empty())
                })
                .count(),
        )
    });
}

pub(super) fn opened(app: &mut App) {
    let request = app.cx.request.clone();
    let before = std::mem::take(&mut app.cx.view);
    app.cx.view = State {
        data: Data {
            remember: true,
            ..Data::default()
        },
        collapsed: before.collapsed,
        saving: before.saving,
        #[cfg(test)]
        stub: before.stub,
        ..State::default()
    };
    // The favorite chord is the palette's; read the live setting.
    if let Ok(reply) = call(app, "settings.get", json!({"key": "palette.favorite_key"}))
        && let Some(chord) = reply["value"].as_str().filter(|chord| !chord.is_empty())
    {
        app.palette_favorite_key = chord.to_owned();
    }
    read_hosts(app);
    read_typed(app);
    read_labels(app);
    read_setting(app);
    read_grants(app);
    app.cx.view.awaiting_contexts = true;
    launch(app, "kube.contexts", json!({}));
    app.cx.view.awaiting_keys = true;
    launch(app, "sshkey.list", json!({}));

    if let Some(request) = request {
        let view = &mut app.cx.view;
        let group = request.group.as_deref().map(str::to_lowercase);
        view.page = match request.page.as_deref().and_then(Page::parse) {
            Some(page) => page,
            None => group.clone().map_or(Page::All, Page::Group),
        };
        // On the Kubernetes page `text` names a context to show, not a search.
        if !request.new_host && view.page != Page::Kubernetes {
            view.query = request.text.clone().unwrap_or_default();
        }
        if let Some(id) = request.host_id {
            let group = view
                .data
                .hosts
                .iter()
                .find(|h| h.id == id)
                .map(|h| list::group_key(h.group.as_deref()));
            if let Some(group) = group {
                view.collapsed.remove(&group);
            }
            view.cursor = Some(Cursor::Host(id));
            view.panel_up = true;
        }
        view.panel_up |= request.new_host;
    }
    if app.cx.view.cursor.is_none() {
        app.cx.view.cursor = list::default_cursor(app);
    }
    list::reveal(app);
    panel::opened(app);
}

/// A reply to one of the slow reads, or to an action this view launched.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if app.overlay != Overlay::ConnectionsView && !app.cx_is_under() {
        return false;
    }
    let state = &mut app.cx.view;
    let failed = value.get("error").is_some();
    match name {
        "kube.contexts" if state.awaiting_contexts => {
            state.awaiting_contexts = false;
            state.data.contexts = value["contexts"].as_array().map(Vec::len);
        }
        "sshkey.list" if state.awaiting_keys => {
            state.awaiting_keys = false;
            state.data.keys = value["keys"].as_array().map(Vec::len);
        }
        IMPORT_DRY_RUN if state.awaiting_config => {
            state.awaiting_config = false;
            state.data.unsaved = value["candidates"]
                .as_array()
                .filter(|_| !failed)
                .map(|all| all.iter().filter(|c| c["status"] == "new").count());
        }
        // Forgetting typed hosts is Core's own action: a failure is shown as any other is.
        "host.typed_remove" => {
            read_typed(app);
            return false;
        }
        _ => return false,
    }
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
    true
}

/// A Core event: what is listed may have changed.
pub(super) fn core_event(app: &mut App, event: &Value) {
    let kind = event["kind"].as_str().unwrap_or("");
    let ours =
        kind.starts_with("host.") || kind.starts_with("forward.") || kind.starts_with("token.");
    if !ours || (app.overlay != Overlay::ConnectionsView && !app.cx_is_under()) {
        return;
    }
    if kind.starts_with("token.") {
        read_grants(app);
    } else {
        read_hosts(app);
        read_typed(app);
        // A typed host that was saved is no longer remembered as typed.
        let added = event["data"]["host_id"]
            .as_str()
            .filter(|_| kind == "host.added");
        if let (Some(id), Some((typed, address))) = (added, app.cx.view.saving.clone())
            && app
                .cx
                .view
                .data
                .hosts
                .iter()
                .any(|h| h.id == id && h.address.eq_ignore_ascii_case(&address))
        {
            app.cx.view.saving = None;
            // A failure leaves the entry listed, where it can be removed by hand.
            let _ = call(app, "host.typed_remove", json!({"id": typed}));
            read_typed(app);
        }
    }
    panel::sync(app);
    app.force_dirty = true;
}

// ---------------------------------------------------------------- what the panel uses

pub(super) fn panel_call(app: &mut App, name: &str, params: Value) -> CallResult {
    call(app, name, params)
}

pub(super) fn panel_launch(app: &mut App, name: &str, params: Value) {
    launch(app, name, params);
}

pub(super) fn panel_show(app: &mut App, params: Value) {
    show(app, params);
}

#[cfg(test)]
pub(super) fn record_sent(app: &mut App, name: &str, params: Value) {
    if let Some(stub) = app.cx.view.stub.as_mut() {
        stub.sent.push((name.to_owned(), params));
    }
}

/// The view's own dry run of the config is out.
pub(super) fn awaiting_config(app: &App) -> bool {
    app.cx.view.awaiting_config
}

/// Where the panel is, when it shows.
pub(super) fn panel_rect(app: &App) -> Option<UiRect> {
    (panel_shown(app) && app.cx.view.page.lists_hosts())
        .then(|| frame(app).panel)
        .flatten()
}

/// The whole view.
pub(super) fn view_area(app: &App) -> UiRect {
    frame(app).view
}

pub(super) fn hosts(app: &App) -> Vec<hosts::Host> {
    current_hosts(app)
}

pub(super) fn selected_host(app: &App) -> Option<hosts::Host> {
    let id = app.cx_selected_host()?;
    current_hosts(app).into_iter().find(|h| h.id == id)
}

pub(super) fn record<'a>(app: &'a App, id: &str) -> Option<&'a panel::fields::Record> {
    app.cx.view.data.records.iter().find(|r| r.id == id)
}

pub(super) fn labels(app: &App) -> &[Label] {
    &app.cx.view.data.labels
}

pub(super) fn group_names(app: &App) -> Vec<String> {
    list::groups(&app.cx.view.data.hosts)
        .into_iter()
        .filter(|(key, ..)| !key.is_empty())
        .map(|(_, name, _)| name)
        .collect()
}

/// Active grants that name the host.
pub(super) fn grants(app: &App, id: &str) -> usize {
    crate::app::connections_agents::count_for(&app.cx.view.data.tokens, id)
}

pub(super) fn focus(app: &App) -> Column {
    app.cx.view.focus
}

pub(super) fn set_focus(app: &mut App, focus: Column) {
    app.cx.view.focus = focus;
}

/// The keyboard has been used, so focus rings show.
pub(super) fn ring(app: &App) -> bool {
    app.cx.view.ring
}

pub(super) fn reload(app: &mut App) {
    read_hosts(app);
}

pub(super) fn toggle_favorite(app: &mut App, id: &str) {
    favorite(app, id);
}

/// The panel's primary button and its chords: what Enter on the row does.
pub(super) fn connect_host(app: &mut App, id: &str, how: How) {
    connect(app, &Cursor::Host(id.to_owned()), how);
    if app.overlay == Overlay::ConnectionsView {
        app.cx.view.focus = Column::Panel;
    }
}

/// Changes a host's group, asking first when that takes a protected label off it.
pub(super) fn set_group(app: &mut App, id: &str, group: Option<&str>) {
    let params = json!({"ids": [id], "group": group.unwrap_or("")});
    menus::action(app, menus::SET_GROUP, &params);
}

/// Changes a host's own label (`None`: its group's), asking first the same way.
pub(super) fn set_environment(app: &mut App, id: &str, label: Option<&str>) {
    let params = json!({"ids": [id], "environment": label.unwrap_or("")});
    menus::action(app, menus::SET_LABEL, &params);
}

// ---------------------------------------------------------------- layout

const RAIL_W: f32 = 182.0;
const PANEL_W: f32 = 404.0;
/// The panel's share of a view that has no rail.
const PANEL_SHARE: f32 = 0.44;
const LIST_MIN: f32 = 360.0;
/// The line of the page menu button above the list, where there is no rail.
const PAGE_MENU_LINE: f32 = 36.0;
/// Under this window width the app's sidebar is its rail while the view is open.
const SIDEBAR_RAIL_UNDER: f32 = 1100.0;
/// Under this window width the app's sidebar is hidden while the view is open.
const SIDEBAR_HIDDEN_UNDER: f32 = 640.0;

/// The header's height.
pub(super) fn head_height(mode: Width) -> f32 {
    if mode == Width::Narrow { 50.0 } else { 54.0 }
}

/// The columns under the header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    view: UiRect,
    mode: Width,
    rail: Option<UiRect>,
    /// The list of a host page.
    list: UiRect,
    /// The panel beside (or, narrow, over) the list.
    panel: Option<UiRect>,
    /// Where a page that is not a list draws.
    page: UiRect,
}

fn frame(app: &App) -> Frame {
    let [_, _, width, height] = app.geometry().viewport;
    let view = view_rect(app, width, height);
    let [x, y, w, h] = view;
    let mode = width_of(view);
    let head = head_height(mode);
    let (top, tall) = (y + head, (h - head).max(0.0));
    let rail = (mode == Width::Full).then_some([x, top, RAIL_W.min(w), tall]);
    let left = rail.map_or(x, |r| r[0] + r[2]);
    let wide = (x + w - left).max(0.0);
    let menu = if mode == Width::Medium {
        PAGE_MENU_LINE.min(tall)
    } else {
        0.0
    };
    let page = [left, top + menu, wide, tall - menu];
    let (list, panel) = if mode == Width::Narrow {
        let all = [x, top, w, tall];
        (all, app.cx.view.panel_up.then_some(all))
    } else {
        let share = if mode == Width::Medium {
            (wide * PANEL_SHARE).round().min(PANEL_W)
        } else {
            PANEL_W
        };
        let panel_w = share.min(wide - LIST_MIN).max(0.0);
        (
            [left, top + menu, wide - panel_w, tall - menu],
            (panel_w > 0.0).then_some([x + w - panel_w, top, panel_w, tall]),
        )
    };
    Frame {
        view,
        mode,
        rail,
        list,
        panel,
        page,
    }
}

/// Whether the panel is shown: a host page with one selection, or a new host being written.
fn panel_shown(app: &App) -> bool {
    let state = &app.cx.view;
    let new_host = app.cx.request.as_ref().is_some_and(|show| show.new_host);
    state.page.lists_hosts() && state.marked.is_empty() && (new_host || !list::nothing_saved(app))
}

// ---------------------------------------------------------------- selection and moves

/// The pane of `panes` most likely used last: the focused one, else one a tab of the shown
/// workspace remembers, else one any tab remembers, else the first.
fn recent_pane(app: &App, panes: &[String]) -> Option<String> {
    let has = |id: &str| panes.iter().any(|p| p == id);
    if has(&app.focused) {
        return Some(app.focused.clone());
    }
    let workspaces = app.last_layout["model"]["workspaces"].as_array();
    let remembered = |here: bool| {
        workspaces
            .into_iter()
            .flatten()
            .filter(|w| !here || w["id"] == app.workspace.as_str())
            .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
            .filter_map(|tab| tab["focus"].as_str())
            .find(|id| has(id))
            .map(str::to_owned)
    };
    remembered(true)
        .or_else(|| remembered(false))
        .or_else(|| panes.first().cloned())
}

/// The hosts as they are now: their panes, and a connect that is still running.
fn current_hosts(app: &App) -> Vec<hosts::Host> {
    let mut list = app.cx.view.data.hosts.clone();
    hosts::attach_panes(&mut list, &app.panels.rows);
    for host in &mut list {
        if app.conn.connecting.contains(&host.id) {
            host.state = Link::Connecting;
        }
    }
    list
}

/// Which pane a connect asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum How {
    /// Enter: to the host's pane when it has one, else a new tab.
    Return,
    NewTab,
    SplitRight,
}

/// Asks Core for something that opens a pane: the view closes when it did, and stays with
/// Core's message when it did not.
fn open(app: &mut App, name: &str, mut params: Value, how: How) {
    params["pane"] = json!(app.focused);
    if how == How::SplitRight {
        params["placement"] = json!("split");
        params["dir"] = json!("right");
    } else {
        params["placement"] = json!("new_tab");
    }
    match call(app, name, params) {
        Ok(value) => {
            app.result = None;
            app.cx_close();
            app.after_action(name, &value);
            app.refresh_layout();
        }
        Err(e) => refused(app, &e),
    }
}

fn connect(app: &mut App, target: &Cursor, how: How) {
    app.cx.view.error = None;
    match target {
        Cursor::Host(id) => {
            let panes: Vec<String> = current_hosts(app)
                .into_iter()
                .find(|h| h.id == *id)
                .map(|h| h.panes.into_iter().map(|p| p.pane).collect())
                .unwrap_or_default();
            match recent_pane(app, &panes).filter(|_| how == How::Return) {
                Some(pane) => {
                    app.cx_close();
                    #[cfg(test)]
                    if let Some(stub) = app.cx.view.stub.as_mut() {
                        stub.sent
                            .push(("pane.focus".to_owned(), json!({"pane": pane})));
                        return;
                    }
                    app.action("pane.focus", json!({"pane": pane}));
                }
                None => open(app, "remote.open_session", json!({"host_id": id}), how),
            }
        }
        Cursor::Typed(id) => open(app, "remote.open_typed", json!({"typed_id": id}), how),
        Cursor::Header(key) => toggle(app, key, None),
    }
}

/// Collapses or expands a group (`open`: what it should be, else the other).
fn toggle(app: &mut App, key: &str, open: Option<bool>) {
    let open = open.unwrap_or_else(|| app.cx.view.collapsed.contains(key));
    if open {
        app.cx.view.collapsed.remove(key);
        return;
    }
    app.cx.view.collapsed.insert(key.to_owned());
    // A hidden row is not acted on.
    let gone: BTreeSet<String> = app
        .cx
        .view
        .data
        .hosts
        .iter()
        .filter(|h| list::group_key(h.group.as_deref()) == key)
        .map(|h| h.id.clone())
        .collect();
    app.cx.view.marked.retain(|id| !gone.contains(id));
}

fn set_page(app: &mut App, page: Page) {
    let view = &mut app.cx.view;
    view.page = page;
    view.marked.clear();
    view.anchor = None;
    view.first = 0;
    view.panel_up = false;
    view.error = None;
    view.cursor = None;
    app.cx.view.cursor = list::default_cursor(app);
}

/// The search changed: the first host that still matches is selected.
fn changed(app: &mut App) {
    let view = &mut app.cx.view;
    view.marked.clear();
    view.anchor = None;
    view.first = 0;
    view.panel_up = false;
    view.error = None;
    view.cursor = None;
    view.focus = Column::List;
    app.cx.view.cursor = list::default_cursor(app);
}

fn favorite(app: &mut App, id: &str) {
    let Some(on) = app
        .cx
        .view
        .data
        .hosts
        .iter()
        .find(|h| h.id == id)
        .map(|h| h.favorite)
    else {
        return;
    };
    match call(app, "host.edit", json!({"host_id": id, "favorite": !on})) {
        Ok(_) => read_hosts(app),
        Err(e) => refused(app, &e),
    }
}

/// Selects `id` as a press with Shift (`range`) or the command key held does.
fn mark(app: &mut App, id: &str, range: bool) {
    let shown = list::hosts_shown(app);
    let view = &mut app.cx.view;
    let from = view.anchor.clone().or_else(|| match &view.cursor {
        Some(Cursor::Host(id)) => Some(id.clone()),
        _ => None,
    });
    if range {
        let from = from.unwrap_or_else(|| id.to_owned());
        let at = |id: &str| shown.iter().position(|s| s == id);
        if let (Some(a), Some(b)) = (at(&from), at(id)) {
            view.marked = shown[a.min(b)..=a.max(b)].to_vec();
        }
        view.anchor = Some(from);
    } else {
        if view.marked.is_empty()
            && let Some(Cursor::Host(current)) = &view.cursor
            && current != id
        {
            view.marked.push(current.clone());
        }
        match view.marked.iter().position(|m| m == id) {
            Some(at) => {
                view.marked.remove(at);
            }
            None => view.marked.push(id.to_owned()),
        }
        view.anchor = Some(id.to_owned());
    }
    view.cursor = Some(Cursor::Host(id.to_owned()));
}

/// Shift+Up and Shift+Down.
fn extend(app: &mut App, down: bool) {
    let shown = list::hosts_shown(app);
    let at = match &app.cx.view.cursor {
        Some(Cursor::Host(id)) => shown.iter().position(|s| s == id),
        _ => None,
    };
    let next = match at {
        Some(at) if down => (at + 1).min(shown.len().saturating_sub(1)),
        Some(at) => at.saturating_sub(1),
        None => 0,
    };
    let Some(id) = shown.get(next).cloned() else {
        return;
    };
    mark(app, &id, true);
    list::reveal(app);
}

fn step(app: &mut App, down: bool) {
    let stops = list::stops(app);
    let at = list::cursor(app).and_then(|c| stops.iter().position(|s| *s == c));
    let next = match at {
        Some(at) if down => (at + 1).min(stops.len().saturating_sub(1)),
        Some(at) => at.saturating_sub(1),
        None => 0,
    };
    app.cx.view.cursor = stops.get(next).cloned();
    app.cx.view.marked.clear();
    app.cx.view.anchor = None;
    list::reveal(app);
}

/// The columns Tab goes round, in order.
fn columns(app: &App) -> Vec<Column> {
    let mode = frame(app).mode;
    let mut out = Vec::new();
    if mode == Width::Full {
        out.push(Column::Rail);
    }
    out.push(Column::List);
    if panel_shown(app) && (mode != Width::Narrow || app.cx.view.panel_up) {
        out.push(Column::Panel);
    }
    out.extend((0..rail::stops(app, mode).len()).map(|i| Column::Header(i as u8)));
    out
}

fn tab(app: &mut App, back: bool) {
    let all = columns(app);
    let at = all
        .iter()
        .position(|c| *c == app.cx.view.focus)
        .unwrap_or(0);
    let step = if back { all.len() - 1 } else { 1 };
    app.cx.view.focus = all[(at + step) % all.len()];
    if app.cx.view.focus == Column::Panel {
        panel::entered(app, back);
    }
}

// ---------------------------------------------------------------- input

/// The platform's command key is held.
fn primary(app: &App) -> bool {
    if cfg!(target_os = "macos") {
        app.modifiers.super_key()
    } else {
        app.modifiers.control_key()
    }
}

/// A key. False leaves it to the shared keys (Esc closes).
pub(super) fn key(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    let taken = keyed(app, key, text);
    panel::sync(app);
    taken
}

fn keyed(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    if app.cx.view.menu.is_some() {
        menus::key(app, key);
        return true;
    }
    if panel::menu_open(app) {
        let chorded = app.modifiers.control_key() || app.modifiers.super_key();
        if !panel::key(app, key)
            && !chorded
            && let Some(text) = text
        {
            app.cx_text(text);
        }
        return true;
    }
    let page = app.cx.view.page.clone();
    if !page.lists_hosts() && app.cx.view.focus == Column::List && pages::key(app, page, key) {
        return true;
    }
    if app.cx.view.focus == Column::Panel && panel::key(app, key) {
        return true;
    }
    let favorite_chord = keyboard::key_chord(key, app.modifiers).as_deref()
        == Some(app.palette_favorite_key.as_str());
    if favorite_chord {
        if let Some(Cursor::Host(id)) = list::cursor(app) {
            favorite(app, &id);
        }
        return true;
    }
    let letter = |l: &str| matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case(l));
    if primary(app) && letter("k") {
        menus::open_for_cursor(app);
        return true;
    }
    if primary(app) && letter("i") {
        if matches!(list::cursor(app), Some(Cursor::Host(_))) && panel_shown(app) {
            app.cx.view.focus = Column::Panel;
            app.cx.view.ring = true;
            slide_up(app);
            panel::focus_address(app);
        }
        return true;
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    match key {
        WinitKey::Named(NamedKey::Tab) => {
            app.cx.view.ring = true;
            tab(app, app.modifiers.shift_key());
        }
        WinitKey::Named(NamedKey::ArrowDown) => arrow(app, true),
        WinitKey::Named(NamedKey::ArrowUp) => arrow(app, false),
        WinitKey::Named(side @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
            sideways(app, *side == NamedKey::ArrowRight);
        }
        WinitKey::Named(NamedKey::Enter) => enter(app),
        WinitKey::Named(NamedKey::Space) if matches!(app.cx.view.focus, Column::Header(_)) => {
            enter(app);
        }
        WinitKey::Named(NamedKey::Backspace) => {
            if app.cx.view.query.pop().is_some() {
                changed(app);
            }
        }
        WinitKey::Named(NamedKey::Escape) => return escape(app),
        WinitKey::Character(_) | WinitKey::Named(NamedKey::Space) if !chorded => {
            if let Some(text) = text {
                app.cx_text(text);
            }
        }
        _ => return false,
    }
    true
}

/// Left and Right: a group header collapses or expands; in the header they move along it.
fn sideways(app: &mut App, right: bool) {
    match (app.cx.view.focus, list::cursor(app)) {
        (Column::List, Some(Cursor::Header(key))) => toggle(app, &key, Some(right)),
        (Column::Header(at), _) => {
            let n = rail::stops(app, frame(app).mode).len() as u8;
            app.cx.view.focus = Column::Header((at + if right { 1 } else { n - 1 }) % n);
        }
        _ => {}
    }
}

/// Esc goes one step back: the panel, the search, the selection, then (false) the view.
fn escape(app: &mut App) -> bool {
    let narrow = frame(app).mode == Width::Narrow;
    let view = &mut app.cx.view;
    if narrow && view.panel_up {
        view.panel_up = false;
        view.focus = Column::List;
    } else if !view.query.is_empty() {
        view.query.clear();
        view.searching = false;
        changed(app);
    } else if view.searching {
        view.searching = false;
    } else if !view.marked.is_empty() {
        view.marked.clear();
        view.anchor = None;
    } else {
        return false;
    }
    true
}

fn arrow(app: &mut App, down: bool) {
    app.cx.view.ring = true;
    match app.cx.view.focus {
        Column::Rail => rail::step(app, down),
        Column::List if app.modifiers.shift_key() => extend(app, down),
        Column::List => step(app, down),
        _ => {}
    }
}

fn enter(app: &mut App) {
    match app.cx.view.focus {
        Column::Header(at) => {
            let stops = rail::stops(app, frame(app).mode);
            if let Some(hit) = stops.get(usize::from(at)).cloned() {
                press(app, hit);
            }
        }
        Column::Rail => app.cx.view.focus = Column::List,
        _ => {
            let how = if app.modifiers.alt_key() {
                How::SplitRight
            } else if primary(app) {
                How::NewTab
            } else {
                How::Return
            };
            if let Some(cursor) = list::cursor(app) {
                connect(app, &cursor, how);
            }
        }
    }
}

/// The raised surface of a selected row, as the list draws it.
pub(super) fn raised_row(rect: UiRect, radius: f32, dark: bool) -> crate::app::gpu::UiShape {
    list::raised(rect, radius, dark)
}

/// Typed or pasted text: the page's own field when it has one that wants it, else the search.
pub(super) fn typed(app: &mut App, line: &str) {
    if !page_text(app, line) {
        text(app, line);
    }
}

/// True when a page's own field took the text.
fn page_text(app: &mut App, line: &str) -> bool {
    let page = app.cx.view.page.clone();
    app.cx.view.menu.is_none()
        && match page {
            Page::Kubernetes => kube_page::text(app, line),
            page => pages::text(app, page, line),
        }
}

/// A screen reader's press on a node of a page that is not a list of hosts.
pub(super) fn page_accessible_click(app: &mut App, node: accesskit::NodeId) -> bool {
    let page = app.cx.view.page.clone();
    app.cx.view.menu.is_none() && !page.lists_hosts() && pages::accessible_click(app, page, node.0)
}

pub(super) fn text(app: &mut App, line: &str) {
    if app.cx.view.menu.is_none() && panel::text(app, line) {
        return;
    }
    if app.cx.view.menu.is_some() || app.cx.view.page.search_words().is_none() {
        return;
    }
    let field = &mut app.cx.view.query;
    let room = TEXT_MAX.saturating_sub(field.chars().count());
    if room > 0 && !line.is_empty() {
        field.extend(line.chars().take(room));
        app.cx.view.searching = true;
        changed(app);
    }
}

fn slide_up(app: &mut App) {
    if frame(app).mode == Width::Narrow && !app.cx.view.panel_up {
        app.cx.view.panel_up = true;
        app.cx.view.slid_at = app.motion_allowed().then(Instant::now);
    }
}

/// What a press on `hit` does.
fn press(app: &mut App, hit: Hit) {
    match hit {
        Hit::Done => app.cx_close(),
        Hit::NewHost => show(app, json!({"view": "manage", "new_host": true})),
        Hit::More => menus::open(app, MenuKind::More, None),
        Hit::PageMenu => menus::open(app, MenuKind::Pages, None),
        Hit::Back => {
            app.cx.view.panel_up = false;
            app.cx.view.focus = Column::List;
        }
        Hit::Search => app.cx.view.focus = Column::List,
        Hit::SearchIcon => app.cx.view.searching = !app.cx.view.searching,
        Hit::Rail(page) => {
            set_page(app, page);
            app.cx.view.focus = Column::List;
        }
        Hit::NewGroup => menus::ask_group(app),
        Hit::Header(key) => {
            app.cx.view.cursor = Some(Cursor::Header(key.clone()));
            app.cx.view.marked.clear();
            toggle(app, &key, None);
        }
        Hit::Row(Cursor::Host(id)) if primary(app) => mark(app, &id, false),
        Hit::Row(Cursor::Host(id)) if app.modifiers.shift_key() => mark(app, &id, true),
        Hit::Row(cursor) => {
            let host = matches!(cursor, Cursor::Host(_));
            app.cx.view.cursor = Some(cursor);
            app.cx.view.marked.clear();
            app.cx.view.anchor = None;
            app.cx.view.focus = Column::List;
            app.cx.view.error = None;
            if host {
                slide_up(app);
            }
        }
        Hit::Save(id) => {
            let typed = app.cx.view.data.typed.iter().find(|t| t.id == id);
            if let Some(display) = typed.map(|t| t.display.clone()) {
                app.cx.view.saving = Some((id, display.clone()));
                show(
                    app,
                    json!({"view": "manage", "new_host": true, "text": display}),
                );
            }
        }
        Hit::Remove(id) => match call(app, "host.typed_remove", json!({"id": id})) {
            Ok(_) => {
                read_typed(app);
                app.cx.view.cursor = None;
                app.cx.view.cursor = list::default_cursor(app);
            }
            Err(e) => refused(app, &e),
        },
        Hit::BarGroup => menus::ask_group(app),
        Hit::BarLabel => menus::ask_label(app),
        Hit::Switch => menus::switch(app),
    }
}

/// What is under `point`, from the same layout the view is drawn from.
fn hit_at(app: &App, point: [f32; 2]) -> Option<Hit> {
    let frame = frame(app);
    let covered = frame.mode == Width::Narrow && app.cx.view.panel_up;
    let mut hits = rail::hits(app, &frame);
    if app.cx.view.page.lists_hosts() && !covered {
        hits.extend(list::hits(app, &frame));
    }
    hits.into_iter()
        .find(|(rect, _)| contains(*rect, point))
        .map(|(_, hit)| hit)
}

pub(super) fn click(app: &mut App) {
    clicked(app);
    panel::sync(app);
}

fn clicked(app: &mut App) {
    let point = app.logical_pointer();
    app.cx.view.ring = false;
    if app.cx.view.menu.is_some() {
        menus::click(app, point);
        return;
    }
    if panel::click_menu(app, point) {
        return;
    }
    if let Some(hit) = hit_at(app, point) {
        // The keyboard leaves the panel with the press.
        if app.cx.view.focus == Column::Panel {
            app.cx.view.focus = Column::List;
        }
        press(app, hit);
        unlit(app);
        return;
    }
    let frame = frame(app);
    let page = app.cx.view.page.clone();
    if !page.lists_hosts() {
        if contains(frame.page, point) {
            app.cx.view.focus = Column::List;
            pages::click(app, page, point);
        }
    } else if frame.panel.is_some_and(|panel| contains(panel, point)) && panel_shown(app) {
        app.cx.view.focus = Column::Panel;
        panel::click(app, point);
    }
}

/// A menu a press just opened has no row lit.
fn unlit(app: &mut App) {
    if let Some(menu) = app.cx.view.menu.as_mut() {
        menu.at = None;
    }
}

pub(super) fn right_click(app: &mut App) {
    let point = app.logical_pointer();
    app.cx.view.menu = None;
    match hit_at(app, point) {
        Some(Hit::Header(key) | Hit::Rail(Page::Group(key))) => {
            menus::open(app, MenuKind::Group(key), Some(point));
        }
        Some(Hit::Row(cursor @ Cursor::Host(_))) => {
            app.cx.view.cursor = Some(cursor);
            app.cx.view.marked.clear();
            if let Some(id) = app.cx_selected_host() {
                panel::open_host_menu(app, &id, Some(point));
            }
        }
        _ => {}
    }
    unlit(app);
    panel::sync(app);
}

pub(super) fn hover(app: &mut App) {
    if app.cx.view.menu.is_some() {
        menus::hover(app);
    }
    panel::hover(app);
    app.force_dirty = true;
}

pub(super) fn wheel(app: &mut App, delta: MouseScrollDelta) {
    let lines = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale / WHEEL_LINE,
    };
    let travel = app.cx.view.wheel + lines;
    let whole = travel.trunc();
    app.cx.view.wheel = travel - whole;
    if app.cx.view.menu.is_some() || panel::wheel(app, delta) {
        return;
    }
    let page = app.cx.view.page.clone();
    if page.lists_hosts() {
        list::scroll(app, whole as isize);
    } else {
        pages::wheel(app, page, delta);
    }
}

pub(super) fn drop_file(_app: &mut App, _path: &Path) {}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    use crate::app::gpu::UiShape;
    let colors = app.chrome_colors();
    scene.start_overlay();
    scene.start_popover();
    // The whole pane area is covered, so nothing of a pane shows round the view.
    scene.shape(UiShape {
        rect: super::pane_area(&app.geometry(), width, height),
        fill: colors.canvas,
        ..UiShape::default()
    });
    let frame = frame(app);
    let [_, _, w, h] = frame.view;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    scene.shape(UiShape {
        rect: frame.view,
        fill: colors.surface,
        border: colors.border,
        border_width: Some(0.5),
        radii: [colors.metrics.pane_radius; 4],
        ..UiShape::default()
    });
    rail::draw(app, scene, &frame, colors);
    let page = app.cx.view.page.clone();
    if page.lists_hosts() {
        draw_hosts(app, scene, &frame, colors);
    } else {
        let start = scene.len();
        pages::draw(app, scene, page, frame.page);
        scene.clip_from(start, frame.page);
    }
    menus::draw(app, scene, &frame, colors);
    panel::draw_menu(app, scene, frame.view);
}

fn draw_hosts(
    app: &App,
    scene: &mut UiScene,
    frame: &Frame,
    colors: crate::app::appearance::ChromeColors,
) {
    use crate::app::gpu::UiShape;
    use crate::app::tokens;
    let narrow = frame.mode == Width::Narrow;
    // Under a narrow window's panel the list shows only while the panel slides over it.
    if !(narrow && app.cx.view.panel_up && !app.cx_sliding(Instant::now())) {
        list::draw(app, scene, frame, colors);
    }
    let Some(rect) = frame.panel else {
        return;
    };
    // The line belongs to the panel, or to the column the selection bar leaves empty.
    if !narrow && (panel_shown(app) || !app.cx.view.marked.is_empty()) {
        scene.shape(UiShape {
            rect: [rect[0], rect[1], 0.5, rect[3]],
            fill: tokens::line(colors.dark),
            ..UiShape::default()
        });
    }
    if !panel_shown(app) {
        return;
    }
    let start = scene.len();
    if narrow {
        // Inside the view's own border.
        scene.shape(UiShape {
            rect: [rect[0] + 0.5, rect[1] + 0.5, rect[2] - 1.0, rect[3] - 1.0],
            fill: colors.surface,
            radii: [
                0.0,
                0.0,
                colors.metrics.pane_radius,
                colors.metrics.pane_radius,
            ],
            ..UiShape::default()
        });
    }
    panel::draw(app, scene, rect);
    if narrow {
        let t = app.cx.view.slid_at.map_or(1.0, |at| {
            (at.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).clamp(0.0, 1.0)
        });
        let eased = t * t * (3.0 - 2.0 * t);
        scene.transform_from_x(start, (1.0 - eased) * rect[2]);
        scene.clip_from(start, rect);
    }
}
