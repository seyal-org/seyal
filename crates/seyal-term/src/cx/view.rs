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
use seyal_protocol::ErrorBody;
use winit::event::MouseScrollDelta;

use super::quick::Read;
use super::reuse;
use super::{
    App, Overlay, UiRect, UiScene, Width, cards, contains, hosts, kube_page, pages, panel, panels,
    view_rect, width_of,
};
use crate::app::backend::CallResult;
use crate::app::connections::Link;
use crate::app::keyboard;

#[path = "view_a11y.rs"]
mod a11y;
#[path = "view_data.rs"]
mod data;
#[path = "view_input.rs"]
mod input;
pub(super) use input::text;
use input::view_line;
#[path = "view_list.rs"]
mod list;
#[path = "view_menus.rs"]
mod menus;
#[path = "view_rail.rs"]
mod rail;
#[path = "view_sheets.rs"]
mod sheets;
#[path = "view_tabs.rs"]
mod tabs;
pub(super) use data::{keys_request, need_keys, tick};
use data::{read_grants, read_hosts, read_labels, read_setting, read_typed};
pub(super) use input::key;
use input::primary;
#[cfg(test)]
#[path = "reach_tests.rs"]
mod reach_tests;
#[cfg(test)]
#[path = "view_tabs_tests.rs"]
mod tabs_tests;
#[cfg(test)]
#[path = "view_tests.rs"]
pub(in crate::app) mod tests;

pub(super) use a11y::keys as a11y_keys;
pub(super) use a11y::{SHEET_ID, accessible, accessible_click};
use list::Cursor;
pub(super) use list::raised;
use menus::{Menu, MenuKind};
use sheets::forget_typed;
pub(super) use sheets::{
    ask_export_path, body_area, hop_of, host_saved, keys_known, page_accessible_click, select_host,
    typed,
};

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
            Page::Forwards => Some("Find a forward"),
            Page::Keys => Some("Find a key"),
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
    /// The rail's `+`.
    Add,
    /// A button of the selection bar: `Group…`, then `Label…`.
    Bar(u8),
    /// The Recent page's switch.
    Switch,
    /// A header control: see [`rail::header_stops`].
    Header(u8),
    /// The row of pages under the header.
    Tabs,
}

/// What a press at a point means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    NewHost,
    More,
    PageMenu,
    /// `‹ All Hosts`: from a narrow window's panel back to the list.
    Back,
    Search,
    SearchIcon,
    Rail(Page),
    /// A page in the row under the header.
    Tab(Page),
    NewGroup,
    Header(String),
    Row(Cursor),
    Save(String),
    Remove(String),
    BarGroup,
    BarLabel,
    Switch,
}

pub(super) use super::quick::Typed;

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
    /// Why something listed is not what Core holds now.
    pub unread: Option<String>,
    /// What is saved of each host, for the panel.
    pub records: Vec<panel::fields::Record>,
    /// The `token.list` answer the grant counts come from.
    pub tokens: Value,
    /// A host's own label, when it has one of its own (not its group's).
    pub own_label: HashMap<String, String>,
    pub typed: Vec<Typed>,
    pub typed_known: bool,
    /// How often the read of each failed since it last answered.
    pub typed_failures: u8,
    pub hosts_failures: u8,
    /// Remembered entries left out because they cannot be used: their names.
    pub barred: Vec<String>,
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
    pub(in crate::app::cx) page: Page,
    pub(in crate::app::cx) data: Data,
    /// What is typed in the search field.
    pub(in crate::app) query: String,
    query_edit: crate::app::text_edit::TextEditState,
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
    /// Where the wheel left the rail; `None`: the current section is kept in sight.
    rail_first: Option<usize>,
    wheel: f32,
    menu: Option<Menu>,
    /// The panel is over the list (narrow windows).
    panel_up: bool,
    slid_at: Option<Instant>,
    /// The search field shows over the header (narrow windows).
    searching: bool,
    /// Core's words for why the last thing asked did not happen.
    error: Option<String>,
    pub(in crate::app::cx) awaiting_contexts: Option<u64>,
    awaiting_keys: Option<u64>,
    /// The request number of the config's dry run the view's menu waits for.
    awaiting_config: Option<u64>,
    /// When a failed read is tried again.
    retry: Option<Instant>,
    /// What Core made of the search, and the text it was asked about.
    reading: Option<(String, Read)>,
    /// A Return the search waits on a read for: the text it was pressed on, and how.
    held: Option<(String, How)>,
    /// A typed host on its way to being saved: its id and address.
    saving: Option<Typed>,
    #[cfg(test)]
    pub(in crate::app::cx) stub: Option<tests::Stub>,
}

// ---------------------------------------------------------------- what the panel and pages read

impl App {
    /// The saved host the panel is about: the one selected, unless several are.
    pub(in crate::app) fn cx_selected_host(&self) -> Option<String> {
        match list::cursor(self) {
            Some(Cursor::Host(id)) if self.cx.view.marked.is_empty() => Some(id),
            _ => None,
        }
    }

    /// What is typed in the view's search field.
    pub(in crate::app) fn cx_view_query(&self) -> &str {
        &self.cx.view.query
    }

    /// Whether the narrow view's panel is still sliding in: frames are drawn until it rests.
    pub(in crate::app) fn cx_sliding(&self, now: Instant) -> bool {
        self.connections_front()
            && (cards::spinning(self)
                || self
                    .cx
                    .view
                    .slid_at
                    .is_some_and(|at| now.saturating_duration_since(at) < SLIDE))
    }

    /// Whether the app's sidebar gives the open page room in a window this wide: `None` when it
    /// does not, else whether it is hidden altogether (else it is its rail). Under 640 pt it is
    /// hidden, and the tabs then stand in the title bar (`ui.tabs` says they do whenever the
    /// sidebar is hidden), so the list of tabs is still the way out. Read when the layout is
    /// made; no setting changes, and leaving the page brings the sidebar back.
    pub(in crate::app) fn cx_sidebar_yields(&self, window_width: f32) -> Option<bool> {
        let up = self.connections_front();
        (up && window_width < SIDEBAR_RAIL_UNDER).then_some(window_width < SIDEBAR_HIDDEN_UNDER)
    }

    /// Whether `pane`'s terminal keeps the size it has: a page tab covers it, and only the page
    /// being in front moved the sidebar and the side panel. A program is not told to redraw for
    /// that.
    pub(in crate::app) fn cx_keeps_size(&self, pane: &str) -> bool {
        self.window_tab_front() && self.pane_sizes.contains_key(pane)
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
        let reply = stub.call(name, params);
        return super::from_service(name, reply);
    }
    super::from_service(name, app.rt.call(name, params))
}

/// A read that may be slow: it runs on the window's worker and answers to [`answered`].
fn launch(app: &mut App, name: &str, params: Value) {
    launch_asked(app, name, params, Value::Null);
}

/// [`launch`], for a reply that must be this request's (`requests`).
fn launch_asked(app: &mut App, name: &str, params: Value, asked: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.view.stub.as_mut() {
        if name == "kube.contexts" {
            stub.context_requests.push(asked.clone());
        } else if name == KEYS_ACTION {
            stub.key_requests.push(asked.clone());
        }
        stub.launched.push((name.to_owned(), params));
        if name == KEYS_ACTION && stub.key_launch_fails {
            app.launch_failed_asked(
                name,
                "queue_full",
                "Window action queue is full".into(),
                &asked,
            );
        }
        return;
    }
    app.launch_asked(name.to_owned(), params, asked);
}

/// Shows `why` over the list.
pub(super) fn report(app: &mut App, why: String) {
    app.cx.view.error = Some(why);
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

/// The tab comes back to the front: what it lists may have changed while another tab was shown
/// (events and answers for it are taken meanwhile, but a read may have been lost), so every list
/// is read again as it was when the page opened. What was typed and chosen stays.
pub(super) fn returned(app: &mut App) {
    pages::close_popup(app);
    pages::reset_keys(app);
    app.cx.view.awaiting_contexts = None;
    // A keys read that was on its way while away is not waited for: the list is asked again.
    app.cx.view.awaiting_keys = None;
    app.cx.view.data.keys = None;
    read_all_lists(app);
    if app.cx.view.page == Page::Keys {
        need_keys(app);
    }
    app.force_dirty = true;
}

/// Reads everything the page lists: the keys of the list, hosts, typed hosts, labels, the
/// setting, grants, the state of connected hosts and the Kubernetes contexts.
fn read_all_lists(app: &mut App) {
    app.read_list_keys(|app, key| {
        let reply = call(app, "settings.get", json!({"key": key})).ok()?;
        reply["value"].as_str().map(str::to_owned)
    });
    read_hosts(app);
    read_typed(app);
    read_labels(app);
    read_setting(app);
    read_grants(app);
    for id in super::connected(&app.cx.view.data.hosts) {
        launch(app, super::STATUS, json!({"host_id": id}));
    }
    // A request that names a page again needs a fresh kubeconfig.
    kube_page::reset(app);
    let n = super::requests::next();
    app.cx.view.awaiting_contexts = Some(n);
    launch_asked(
        app,
        "kube.contexts",
        json!({}),
        super::requests::tag(CONTEXTS_OWNER, n),
    );
}

pub(super) fn opened(app: &mut App) {
    // What is shown anew, New Host too, has no page's list left open over it.
    pages::close_popup(app);
    pages::reset_keys(app);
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
    read_all_lists(app);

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
    if app.cx.view.page == Page::Keys {
        need_keys(app);
    }
    seek_hosts(app);
    if app.cx.view.cursor.is_none() {
        app.cx.view.cursor = list::default_cursor(app);
    }
    list::reveal(app);
    panel::opened(app);
    cards::opened(app);
    say_page_in_tab(app);
}

/// The list of tabs says the page under the tab's name.
pub(super) fn say_page_in_tab(app: &mut App) {
    let page = rail::page_title(app);
    app.cx_tab_detail(page);
}

pub(super) const CONTEXTS_OWNER: &str = "view-contexts";
pub(super) const KEYS_ACTION: &str = "sshkey.list";
pub(super) const KEYS_OWNER: &str = "view-keys";

/// A reply to one of the slow reads, or to an action this view launched.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    // An answer is the tab's while it exists, in front or not: it waits for no one.
    if !app.connections_exists() {
        return false;
    }
    let state = &mut app.cx.view;
    match name {
        "kube.contexts"
            if state
                .awaiting_contexts
                .is_some_and(|n| super::requests::answers(value, CONTEXTS_OWNER, n)) =>
        {
            state.awaiting_contexts = None;
            state.data.contexts = value["contexts"].as_array().map(Vec::len);
            kube_page::take_contexts(app, value);
        }
        KEYS_ACTION
            if state
                .awaiting_keys
                .is_some_and(|n| super::requests::answers(value, KEYS_OWNER, n))
                || cfg!(test) && super::requests::asked(value).is_null() =>
        {
            state.awaiting_keys = None;
            state.data.keys = value["keys"].as_array().map(Vec::len);
            cards::update_keys(app, value);
            pages::keys_answered(app, value);
        }
        IMPORT_DRY_RUN
            if state
                .awaiting_config
                .is_some_and(|n| super::requests::answers(value, "view", n)) =>
        {
            let n = state.awaiting_config.unwrap_or_default();
            // While there is more to read this answer is the menu's all the same.
            let Some(value) = super::config_pages::whole(app, "view", n, value) else {
                return true;
            };
            let state = &mut app.cx.view;
            state.awaiting_config = None;
            state.data.unsaved = value["candidates"]
                .as_array()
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
    // A gap in the events (a service that restarted or handed over) may hide any change: the
    // page reads its lists again and keeps what was typed.
    let gap = kind == crate::app::backend::GAP_KIND;
    let ours = gap
        || kind.starts_with("host.")
        || kind.starts_with("forward.")
        || kind.starts_with("token.");
    if !ours || !app.connections_exists() {
        return;
    }
    let lit = menus::lit(app);
    if gap {
        read_grants(app);
    }
    if kind.starts_with("token.") {
        read_grants(app);
    } else {
        read_hosts(app);
        read_typed(app);
        if let Some(id) = event["data"]["host_id"]
            .as_str()
            .filter(|_| kind == "host.added")
        {
            forget_typed(app, id);
        }
    }
    menus::relight(app, lit);
    panel::sync(app);
    app.force_dirty = true;
}

// ---------------------------------------------------------------- what the panel uses

pub(super) fn panel_call(app: &mut App, name: &str, params: Value) -> CallResult {
    call(app, name, params)
}

pub(super) fn panel_launch_asked(app: &mut App, name: &str, params: Value, asked: Value) {
    launch_asked(app, name, params, asked);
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
    app.cx.view.awaiting_config.is_some()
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

/// The list has the keyboard again, and in a narrow window the panel no longer covers it.
pub(super) fn back_to_list(app: &mut App) {
    app.cx.view.panel_up = false;
    app.cx.view.focus = Column::List;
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
    if app.connections_front() {
        app.cx.view.focus = Column::Panel;
    }
}

pub(super) use menus::{set_environment, set_group};

// ---------------------------------------------------------------- layout

const RAIL_W: f32 = 182.0;
const PANEL_W: f32 = 404.0;
/// The panel's share of a view that has no rail.
const PANEL_SHARE: f32 = 0.5;
const LIST_MIN: f32 = 340.0;
/// The least the panel takes beside the list, so its five tab words (12 pt) stay whole.
const PANEL_MIN: f32 = 330.0;
/// The line of the page menu button above the list, where there is no rail.
/// Under this window width the app's sidebar is its rail while the view is open.
const SIDEBAR_RAIL_UNDER: f32 = 1100.0;
/// Under this window width the app's sidebar is hidden while the page is open.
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
    /// The row of pages.
    tabs: UiRect,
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
    let tabs = tabs::strip(view, head, mode);
    let head = head + tabs::height(mode);
    let (top, tall) = (y + head, (h - head).max(0.0));
    let rail = (mode == Width::Full).then_some([x, top, RAIL_W.min(w), tall]);
    let left = rail.map_or(x, |r| r[0] + r[2]);
    let wide = (x + w - left).max(0.0);
    let menu = 0.0;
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
        let panel_w = share
            .min(wide - LIST_MIN)
            .max(PANEL_MIN.min(wide * 0.55))
            .max(0.0);
        (
            [left, top + menu, wide - panel_w, tall - menu],
            (panel_w > 0.0).then_some([x + w - panel_w, top, panel_w, tall]),
        )
    };
    Frame {
        view,
        mode,
        tabs,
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

/// Where the pane `how` asks for is to be.
fn placed(app: &App, mut params: Value, how: How) -> Value {
    params["pane"] = json!(app.focused);
    if how == How::SplitRight {
        params["placement"] = json!("split");
        params["dir"] = json!("right");
    } else {
        params["placement"] = json!("new_tab");
    }
    params
}

/// `name` opened a pane: the window shows it; the Connections tab stays in its list.
fn pane_opened(app: &mut App, name: &str, value: &Value) {
    app.result = None;
    app.leave_window_tab();
    app.after_action(name, value);
    app.refresh_layout();
}

/// Leaves the view for a pane that is there.
/// Go to Pane: one pane that is open on the host now. When it is gone, it says so and opens
/// nothing, and no setting of the host is read.
pub(super) fn go_to_host_pane(app: &mut App, id: &str) {
    app.cx.view.error = None;
    if !panel::settle(app, id) {
        return;
    }
    let panes: Vec<String> = current_hosts(app)
        .into_iter()
        .find(|h| h.id == id)
        .map(|h| h.panes.into_iter().map(|p| p.pane).collect())
        .unwrap_or_default();
    match recent_pane(app, &panes) {
        Some(pane) => go_to(app, &pane),
        None => {
            let said = "That pane is closed. Nothing was opened.".to_owned();
            app.announce(said.clone());
            app.cx.view.error = Some(said);
        }
    }
}

fn go_to(app: &mut App, pane: &str) {
    app.leave_window_tab();
    #[cfg(test)]
    if let Some(stub) = app.cx.view.stub.as_mut() {
        stub.sent
            .push(("pane.focus".to_owned(), json!({"pane": pane})));
        return;
    }
    app.action("pane.focus", json!({"pane": pane}));
}

/// Asks Core for something that opens a pane: the view closes when it did, and stays with
/// Core's message when it did not.
fn open(app: &mut App, name: &str, params: Value, how: How) {
    let params = placed(app, params, how);
    match call(app, name, params) {
        Ok(value) => pane_opened(app, name, &value),
        Err(e) => refused(app, &e),
    }
}

/// A remembered host, or the pane that already runs it.
fn open_typed(app: &mut App, params: Value, how: How) {
    let params = placed(app, params, how);
    let name = "remote.open_typed";
    let asked = reuse::open_typed(params, how == How::Return, |p| call(app, name, p));
    match asked {
        Ok(reuse::Opened::New(value)) => pane_opened(app, name, &value),
        Ok(reuse::Opened::Existing(panes)) => {
            if let Some(pane) = recent_pane(app, &panes) {
                go_to(app, &pane);
            }
        }
        Err(e) => refused(app, &e),
    }
}

fn connect(app: &mut App, target: &Cursor, how: How) {
    app.cx.view.error = None;
    match target {
        Cursor::Host(id) => {
            if !panel::settle(app, id) {
                return;
            }
            let panes: Vec<String> = current_hosts(app)
                .into_iter()
                .find(|h| h.id == *id)
                .map(|h| h.panes.into_iter().map(|p| p.pane).collect())
                .unwrap_or_default();
            match recent_pane(app, &panes).filter(|_| how == How::Return) {
                Some(pane) => go_to(app, &pane),
                None => open(app, "remote.open_session", json!({"host_id": id}), how),
            }
        }
        Cursor::Typed(id) => {
            let filled = app
                .cx
                .view
                .data
                .typed
                .iter()
                .find(|t| t.id == *id && !t.replay);
            match filled.map(|t| t.display.clone()) {
                // Its line cannot be run again as it was: the person decides.
                Some(text) => app.cx_ask(json!({"view": "quick", "text": text})),
                None => open_typed(app, json!({"typed_id": id}), how),
            }
        }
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
    trim_marks(app);
}

/// What the person was on is gone: nothing is chosen, and the keyboard goes to the list. What
/// was typed for it goes too, so that it can be saved on nothing else.
fn release_gone(app: &mut App, before: &[String]) {
    let listed = |id: &String| app.cx.view.data.hosts.iter().any(|h| h.id == *id);
    let removed: Vec<String> = before.iter().filter(|id| !listed(id)).cloned().collect();
    panel::forget_gone(app, &removed);
    let Some(cursor) = &app.cx.view.cursor else {
        return;
    };
    if list::gone(app, cursor) && app.cx.view.focus == Column::Panel {
        back_to_list(app);
    } else if list::gone(app, cursor) {
        app.cx.view.panel_up = false;
    }
}

/// Keeps of the hosts selected together those still there and shown.
fn trim_marks(app: &mut App) {
    if app.cx.view.marked.is_empty() {
        return;
    }
    let shown = list::hosts_shown(app);
    app.cx.view.marked.retain(|id| shown.contains(id));
    if app.cx.view.marked.is_empty() {
        app.cx.view.anchor = None;
        leave_bar(app);
    }
}

/// The bar is gone with its selection, and so is its place for the keyboard.
fn leave_bar(app: &mut App) {
    if matches!(app.cx.view.focus, Column::Bar(_)) && app.cx.view.marked.is_empty() {
        app.cx.view.focus = Column::List;
    }
}

fn set_page(app: &mut App, page: Page) {
    pages::close_popup(app);
    let view = &mut app.cx.view;
    view.page = page;
    view.marked.clear();
    view.anchor = None;
    view.first = 0;
    view.rail_first = None;
    view.panel_up = false;
    view.error = None;
    view.cursor = None;
    // A search carried from a page without hosts is read here, as Return needs it.
    seek_hosts(app);
    app.cx.view.cursor = list::default_cursor(app);
    if app.cx.view.page == Page::Keys {
        need_keys(app);
    }
    say_page_in_tab(app);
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
    view.held = None;
    seek_hosts(app);
    app.cx.view.cursor = list::default_cursor(app);
}

/// Another config file is named: the search's reads start again, so that a held Return ends.
pub(super) fn seek_again(app: &mut App) {
    seek_hosts(app);
    exact_read(app);
}

fn seek_hosts(app: &mut App) {
    if app.cx.view.page.lists_hosts() {
        list::seek(app);
    }
}

/// A read a near name waited for answered: a Return pressed meanwhile, on the same text, acts.
pub(super) fn exact_read(app: &mut App) {
    if !app.connections_front() || list::waits(app) {
        return;
    }
    let Some((text, how)) = app.cx.view.held.take() else {
        return;
    };
    if app.cx.view.focus == Column::List
        && text == app.cx.view.query
        && let Some(cursor) = list::cursor(app)
    {
        connect(app, &cursor, how);
    }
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
    trim_marks(app);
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

/// The raised surface of a selected row, as the list draws it.
pub(super) fn raised_row(rect: UiRect, radius: f32, dark: bool) -> crate::app::gpu::UiShape {
    list::raised(rect, radius, dark)
}

/// The import page of the SSH config, opened to save `alias` alone.
pub(super) fn import_alias(app: &mut App, alias: &str, file: &str) {
    cards::import::open_import_of(app, Some(file));
    app.ssh_import_only(alias);
}

pub(super) fn menu_closed(app: &App) -> bool {
    app.cx.view.menu.is_none()
}

fn slide_up(app: &mut App) {
    if frame(app).mode == Width::Narrow && !app.cx.view.panel_up {
        app.cx.view.panel_up = true;
        app.cx.view.slid_at = app.motion_allowed().then(Instant::now);
    }
}

/// What a press on `hit` does.
fn press(app: &mut App, hit: Hit) {
    app.cx.view.held = None;
    match hit {
        Hit::NewHost => show(app, json!({"view": "manage", "new_host": true})),
        Hit::More => menus::open(app, MenuKind::More, None),
        Hit::PageMenu => menus::open(app, MenuKind::Pages, None),
        Hit::Back => back_to_list(app),
        Hit::Tab(page) => tabs::press(app, page),
        Hit::Search => {
            pages::focus_search(app);
            if app.cx.view.page == Page::Kubernetes {
                kube_page::focus_search(app);
            }
            app.cx.view.focus = Column::List;
            app.cx.view.searching = true;
            if let Some(rect) = rail::head(app, &frame(app)).search {
                let position =
                    view_line(app).hit(rail::search_area(rect), 13.0, app.logical_pointer()[0]);
                let view = &mut app.cx.view;
                view.query_edit
                    .with_editor(&mut view.query, false, super::HOLD_MAX, |editor| {
                        editor.point(position, false, app.modifiers.shift_key());
                    });
            }
        }
        Hit::SearchIcon => {
            pages::focus_search(app);
            if app.cx.view.page == Page::Kubernetes {
                kube_page::focus_search(app);
            }
            app.cx.view.searching = !app.cx.view.searching;
        }
        Hit::Rail(page) => {
            // A press leaves the rail where it is.
            let kept = frame(app).rail.map(|r| rail::first(app, r));
            set_page(app, page);
            app.cx.view.rail_first = kept;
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
            if let Some(entry) = typed.cloned() {
                app.cx.view.saving = Some(entry.clone());
                super::quick::save_remembered(app, &entry);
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
    if panel::click_menu(app, point) || cards::click(app, point) {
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
    // Nothing under a card or a page is pressed.
    if cards::modal(app) || cards::page_up(app) {
        return;
    }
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
        _ => {
            super::kube_page::right_click(app, point);
        }
    }
    unlit(app);
    panel::sync(app);
}

pub(super) fn hover(app: &mut App) {
    if app.cx.view.menu.is_some() {
        menus::hover(app);
    }
    cards::hover(app);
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
    let whole = whole as isize;
    // An open menu or list takes the wheel: nothing moves behind it.
    if app.cx.view.menu.is_some() {
        menus::scroll(app, whole);
        return;
    }
    if pages::popup_wheel(app, whole) || cards::picker_wheel(app, whole) {
        return;
    }
    let free = !cards::modal(app) && !cards::page_up(app) && !panel::menu_open(app);
    let pointer = app.logical_pointer();
    if free && frame(app).rail.is_some_and(|r| contains(r, pointer)) {
        rail::scroll(app, whole);
        return;
    }
    if cards::wheel(app, delta) || panel::wheel(app, delta) {
        return;
    }
    let page = app.cx.view.page.clone();
    if page.lists_hosts() {
        list::wheel(app, whole);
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
    if cards::page_up(app) {
        cards::draw_page(app, scene);
    } else if page.lists_hosts() {
        draw_hosts(app, scene, &frame, colors);
    } else {
        let start = scene.len();
        pages::draw(app, scene, page, frame.page);
        scene.clip_from(start, frame.page);
    }
    menus::draw(app, scene, &frame, colors);
    panel::draw_menu(app, scene, frame.view);
    cards::draw_over(app, scene);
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
    if app.cx.sheets.add.is_shown() {
        cards::draw_form(app, scene, rect);
    } else {
        panel::draw(app, scene, rect);
    }
    if narrow {
        let t = app.cx.view.slid_at.map_or(1.0, |at| {
            (at.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).clamp(0.0, 1.0)
        });
        let eased = t * t * (3.0 - 2.0 * t);
        scene.transform_from_x(start, (1.0 - eased) * rect[2]);
        scene.clip_from(start, rect);
    }
}
