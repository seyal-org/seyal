//! Quick Connect: a card over the dimmed window that finds a host and connects to it. What it
//! lists is in `quick_rows.rs`, where each thing is drawn and hit in `quick_draw.rs`; this file
//! holds what it remembers, asks Core, and acts. Opening it, searching it and reading an address
//! contact no machine: only an explicit press asks for a pane.

use std::{
    collections::HashSet,
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::panels;
use super::{App, HOLD_MAX, Overlay, UiRect, contains, hosts, quick_rect};
use crate::app::backend::CallResult;
use crate::app::connections::Link;
use crate::app::keyboard;
use seyal_protocol::ErrorBody;

#[path = "quick_a11y.rs"]
mod a11y;
#[path = "quick_act.rs"]
mod act;
#[path = "quick_draw.rs"]
mod draw;
#[path = "quick_paint.rs"]
mod paint;
#[path = "quick_place.rs"]
mod place;
#[path = "quick_rows.rs"]
mod rows;
pub(in crate::app) use rows::{Command, Item, Mark, Row, Target, Tile};
pub(super) use rows::{
    Decision, Held, Route, Typed, Unread, address_from, decide, left_out, nickname_stands_for,
    typed_from,
};

pub(super) const OTHER_OPTIONS_LOST: &str =
    "The command had other options or a remote command. They are not saved with the host.";

/// `Save as Host\u{2026}` of a remembered entry: New Host with every field it holds, never
/// its display text or its alias alone. An entry that names an alias of the very config file
/// that was read, and nothing more, goes to that file's import page with the alias ticked.
pub(super) fn save_remembered(app: &mut App, entry: &Typed) {
    let route = entry.route();
    let alias = app.cx.quick.data.config.iter().any(|c| {
        c.alias == route.host && c.file.is_some() && c.file.as_deref() == route.config_file
    }) && route.user.is_none()
        && route.port.is_none()
        && [route.jump, route.identity_file, route.hostname]
            .iter()
            .all(Option::is_none);
    if let Some(file) = route.config_file.filter(|_| alias) {
        show(app, json!({"view": "manage"}));
        super::view::import_alias(app, route.host, file);
    } else {
        save_route(app, &route, entry.other_options || !entry.replay);
    }
}

/// New Host with `route`; `lost` says so when the command held more than a route does.
pub(super) fn save_route(app: &mut App, route: &Route, lost: bool) {
    show(
        app,
        json!({"view": "manage", "new_host": true, "text": route.line()}),
    );
    if lost {
        super::cards::new_host::note(app, OTHER_OPTIONS_LOST);
    }
}

/// For a test of another view: the reads Quick Connect asks of the worker are only recorded.
#[cfg(test)]
pub(super) fn stub_reads(app: &mut App) {
    app.cx.quick.stub = Some(tests::Stub::default());
}

#[cfg(test)]
pub(super) fn reads_asked(app: &App) -> Vec<String> {
    let stub = app.cx.quick.stub.as_ref().expect("stub");
    stub.launched.iter().map(|(name, _)| name.clone()).collect()
}

/// What the card holds that another surface's decision needs too.
type Elsewhere<'a> = (
    &'a [rows::ConfigHost],
    &'a [rows::KubeRecent],
    Vec<&'a str>,
    [bool; 2],
    &'a [rows::KubeRecent],
);

/// The config hosts, recent contexts and unusable names held, and whether the config has yet
/// to answer: a list that shows none of them still must not pick another machine than one.
pub(super) fn held_elsewhere(app: &App) -> Elsewhere<'_> {
    let data = &app.cx.quick.data;
    let barred = data.barred_config.iter().chain(&data.barred_contexts);
    (
        &data.config,
        &data.kube,
        barred.map(String::as_str).collect(),
        // Unread, and read but not whole.
        [!data.config_read, data.config_cut],
        &data.context_names,
    )
}
#[path = "scopes_flow.rs"]
mod flow;
#[path = "quick_pages.rs"]
mod pages;
#[cfg(test)]
#[path = "quick_tests.rs"]
mod tests;

pub(super) use a11y::{accessible, accessible_click};
#[cfg(test)]
pub(super) use act::cancel_connect;
/// What Retry on a host's row asks, for a test of another surface.
#[cfg(test)]
pub(super) fn open_host_in_tab(app: &mut App, id: &str) {
    act::open_host(app, id, How::NewTab);
}
use act::{How, connect, hit, open_actions, press_button, recent_pane};
use draw::Hit;
pub(super) use paint::draw;
pub(in crate::app) use paint::{draw_line, draw_pills, draw_row};
pub(in crate::app) fn row_height(item: &Item) -> f32 {
    flow::height(item)
}
use rows::Data;
pub(super) use rows::Read;

pub(super) const TITLE: &str = "Quick Connect";
pub(super) const PLACEHOLDER: &str = "Type an address, or find a host\u{2026}";

/// The width of the card in the design; narrower windows keep the margins of `quick_rect`.
const WIDTH: f32 = 600.0;
/// Trackpad travel that moves the list by one line.
const WHEEL_LINE: f32 = 40.0;

/// A dry run that only lists what the person's OpenSSH config holds.
const IMPORT_DRY_RUN: &str = "host.import_ssh_config";
pub(super) const CONTEXTS_OWNER: &str = "quick-contexts";
/// How often a read starts again over a config that changed under it.
const CONFIG_RESTARTS: u8 = 3;
/// The most aliases asked of Core in one page.
const CONFIG_PAGE: usize = 256;
/// How long a read of the config serves a search before typing reads it again.
const CONFIG_FRESH: Duration = Duration::from_secs(300);
/// How soon a read the busy service refused is asked again.
const READ_AGAIN: Duration = Duration::from_millis(30);

#[derive(Default)]
pub(in crate::app) struct State {
    /// What is typed, one line.
    pub field: String,
    pub(super) field_edit: crate::app::text_edit::TextEditState,
    data: Data,
    read: Read,
    /// The text `read` answers for.
    read_for: Option<String>,
    /// The card asked for a Kubernetes pane and waits for the answer.
    opening_kube: Option<u64>,
    /// A Return pressed while the busy service had not read this text yet: it is acted on once
    /// that very text is read, and forgotten at any edit, Esc or move of the selection.
    return_for: Option<(String, How)>,
    /// The address whose Return is waiting for contexts, and when it stops waiting.
    contexts_due: Option<(String, Instant)>,
    /// When hosts or remembered entries that could not be read are read again.
    retry: Option<Instant>,
    /// How often each of those reads failed since it last answered.
    host_failures: u8,
    typed_failures: u8,
    /// The reads now made are the ones [`State::retry`] asked for.
    retrying: bool,
    /// The service was busy when the address was to be read: it is asked again then.
    read_due: Option<Instant>,
    awaiting_contexts: Option<u64>,
    /// Dry runs of the config not yet answered, and when the last one was asked.
    config_asked: Option<u64>,
    config_at: Option<Instant>,
    /// The pages of the config read so far, while more are to come.
    config_pages: Option<pages::Pages>,
    config_restarts: u8,
    /// The card is being set up: what is in the field was not typed here.
    opening: bool,
    /// The row the person chose; the first one when they have not.
    picked: Option<Target>,
    /// A row the pointer selected and left whose buttons still show (see `draw::expanded`).
    held: Option<Target>,
    /// The button of the selected row that has the keyboard.
    focus: Option<rows::Button>,
    /// Whether the lit row or button changed by itself (`rules`).
    pub(in crate::app) moved: crate::app::rules::Moved,
    /// The keyboard is on one of the card's own controls ([`links`]), not on a row.
    link: Option<Hit>,
    /// The first line of the list that shows.
    first: usize,
    wheel: f32,
    /// Core's words for why the last thing asked did not happen.
    error: Option<String>,
    /// Troubles already announced to a screen reader.
    announced: HashSet<String>,
    /// A typed host on its way to being saved: its id and what it showed. Once a host with that
    /// address is added, the typed entry is forgotten.
    saving: Option<Typed>,
    #[cfg(test)]
    stub: Option<tests::Stub>,
}

/// The room the card is in now: beside the sidebar's Connections row, or in the middle.
pub(in crate::app) fn card_of(app: &App) -> UiRect {
    place::room(app).rect
}

/// Where the middle card may be drawn (it is as tall as what it lists).
pub(in crate::app) fn card(width: f32, height: f32) -> UiRect {
    let [x, y, w, h] = quick_rect(width, height);
    let narrow = w.min(WIDTH);
    [x + (w - narrow) * 0.5, y, narrow, h]
}

fn now() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

// ---------------------------------------------------------------- asking Core

/// A call that answers at once.
fn call(app: &mut App, name: &str, params: Value) -> CallResult {
    #[cfg(test)]
    if let Some(stub) = app.cx.quick.stub.as_mut() {
        let reply = stub.call(name, params);
        return super::from_service(name, reply);
    }
    super::from_service(name, app.rt.call(name, params))
}

/// Keeps Core's words for why something did not happen, to show under the field.
fn refused(app: &mut App, error: &ErrorBody) {
    app.cx.quick.error = Some(panels::plain(&error.message, 200));
}

/// A read that may be slow: it runs on the window's worker and answers to [`answered`].
fn launch(app: &mut App, name: &str, params: Value) {
    launch_asked(app, name, params, Value::Null);
}

/// [`launch`], for a reply that must be this request's (`requests`).
fn launch_asked(app: &mut App, name: &str, params: Value, asked: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.quick.stub.as_mut() {
        if name == "kube.contexts" {
            stub.context_requests.push(asked);
        }
        stub.launched.push((name.to_owned(), params));
        return;
    }
    app.launch_asked(name.to_owned(), params, asked);
}

/// Asks Core to show something else, which replaces this card.
fn show(app: &mut App, params: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.quick.stub.as_mut() {
        stub.sent.push(("connections.show".to_owned(), params));
        return;
    }
    app.cx_ask(params);
}

fn focus_pane(app: &mut App, pane: &str) {
    app.cx_close();
    #[cfg(test)]
    if let Some(stub) = app.cx.quick.stub.as_mut() {
        stub.sent
            .push(("pane.focus".to_owned(), json!({"pane": pane})));
        return;
    }
    app.action("pane.focus", json!({"pane": pane}));
}

fn read_hosts(app: &mut App) {
    match call(app, "host.list", json!({})) {
        Ok(list) => {
            app.cx.quick.data.hosts = hosts::hosts_from(&list);
            app.cx.quick.data.unread = None;
            app.cx.quick.data.hosts_unread = false;
            app.cx.quick.host_failures = 0;
        }
        // The hosts read before stay, and the card says why it could not read them again.
        Err(e) => {
            app.cx.quick.data.unread = Some(super::unread("your saved hosts", &e));
            app.cx.quick.data.hosts_unread = again(app, |state| &mut state.host_failures);
        }
    }
    announce_troubles(app);
}

/// A list that could not be read is read again for as long as this is open. True while the
/// first such read is still to come: what it holds then is unread. After a second failure it
/// counts as answered, so that nothing is held for good.
fn again(app: &mut App, failures: fn(&mut State) -> &mut u8) -> bool {
    let state = &mut app.cx.quick;
    // A read asked for between is not another try.
    let retrying = state.retrying;
    let count = failures(state);
    if *count == 0 || retrying {
        *count = count.saturating_add(1);
    }
    let first = *count < 2;
    state
        .retry
        .get_or_insert_with(|| Instant::now() + super::READ_RETRY);
    first
}

fn read_typed(app: &mut App) {
    match call(app, "host.typed_list", json!({})) {
        Ok(typed) => {
            let list = rows::typed_from(&typed);
            let kept: Vec<&str> = list.iter().map(|t| t.display.as_str()).collect();
            app.cx.quick.data.barred_typed = rows::left_out(&typed, "hosts", "display", &kept);
            app.cx.quick.data.typed = list;
            app.cx.quick.data.typed_unread = false;
            app.cx.quick.typed_failures = 0;
        }
        Err(_) => app.cx.quick.data.typed_unread = again(app, |state| &mut state.typed_failures),
    }
}

/// Starts the reads a held decision waits for. Only for a text a person typed, or one the card
/// or view was opened with.
pub(super) fn seek(app: &mut App, decision: &Decision, contexts: bool) {
    if !matches!(decision, Decision::Wait(_)) {
        return;
    }
    let data = &app.cx.quick.data;
    if !data.config_read && !data.reading_config {
        read_config(app);
    }
    if contexts && !app.cx.quick.data.contexts_read && app.cx.quick.awaiting_contexts.is_none() {
        read_contexts(app);
    }
}

/// A fresh context list belongs to this Quick Connect card or palette.
fn read_contexts(app: &mut App) {
    let n = super::requests::next();
    let state = &mut app.cx.quick;
    state.awaiting_contexts = Some(n);
    state.data.contexts_read = false;
    state.data.contexts_late = None;
    state.data.kube.clear();
    state.data.context_names.clear();
    state.data.barred_contexts.clear();
    let asked = super::requests::tag(CONTEXTS_OWNER, n);
    launch_asked(app, "kube.contexts", json!({}), asked);
}

/// Core's reading of the field, once it has read this text.
fn reading(app: &App) -> Option<&Read> {
    let text = crate::app::form::trim_spaces(flow::field(app));
    (app.cx.quick.read_for.as_deref() == Some(text)).then_some(&app.cx.quick.read)
}

/// Whether the list shows hosts: a level inside one, or inside the contexts, does not.
fn lists_hosts(app: &App) -> bool {
    app.scopes.pills.level().is_none_or(|level| {
        matches!(
            level,
            super::scopes::Level::Hosts | super::scopes::Level::ForwardHosts
        )
    })
}

/// What Return does with the field of the card or of a list of hosts in the palette.
pub(super) fn decision(app: &App) -> Decision {
    if !lists_hosts(app) {
        return Decision::Search;
    }
    let data = Data {
        hosts: current_hosts(app),
        only: flow::only(app),
        ..app.cx.quick.data.clone()
    };
    rows::decide(&rows::Held::of(&data), flow::field(app), reading(app))
}

/// Whether Return on the field is held for a source still unread.
pub(super) fn waiting(app: &App) -> bool {
    matches!(decision(app), Decision::Wait(_))
}

/// [`seek`] for the field of the card or of a list of hosts in the palette.
pub(super) fn seek_for_field(app: &mut App) {
    let decision = decision(app);
    seek(
        app,
        &decision,
        flow::only(app).is_none_or(|only| only == rows::Only::UnderOffer),
    );
}

/// The alias rows belong to the config file they were read from. Another file is named now (or
/// may be): the rows, the names that cannot be used and any reply still out are dropped.
pub(super) fn config_moved(app: &mut App) {
    let state = &mut app.cx.quick;
    state.config_asked = None;
    state.config_at = None;
    state.config_pages = None;
    state.data.reading_config = false;
    state.data.config_read = false;
    state.data.config.clear();
    state.data.barred_config.clear();
    state.data.config_cut = false;
    state.data.config_path = Default::default();
    if app.connections_front() {
        super::view::seek_again(app);
        app.force_dirty = true;
        return;
    }
    let card = app.cx_open() && app.overlay == Overlay::QuickConnect;
    if !card && app.overlay != Overlay::Palette {
        return;
    }
    // A list of config hosts alone is read at once; else when the text needs it.
    if card && app.cx.quick.data.hosts.is_empty() && app.cx.quick.data.unread.is_none() {
        read_config(app);
    }
    flow::refresh(app);
    if card || app.scopes.loaded {
        seek_for_field(app);
    }
}

fn read_config(app: &mut App) {
    app.cx.quick.data.reading_config = true;
    app.cx.quick.config_at = Some(Instant::now());
    app.cx.quick.config_pages = None;
    app.cx.quick.config_restarts = 0;
    ask_config(app, None);
}

/// Asks for one page of the config's aliases: the first, or the one `after` those read.
fn ask_config(app: &mut App, after: Option<(Value, Option<String>)>) {
    let n = super::requests::next();
    app.cx.quick.config_asked = Some(n);
    // Names only: Core starts no process for them, so no `Match exec` line of the file runs.
    let mut params = json!({"names_only": true, "limit": CONFIG_PAGE});
    if let Some((after, stamp)) = after {
        params["after"] = after;
        if let Some(stamp) = stamp {
            params["stamp"] = json!(stamp);
        }
    }
    let asked = super::requests::tag("quick", n);
    launch_asked(app, IMPORT_DRY_RUN, params, asked);
}

pub(super) fn opened(app: &mut App) {
    let text = app.cx.request.as_ref().and_then(|show| show.text.clone());
    let before = std::mem::take(&mut app.cx.quick);
    app.cx.quick = State {
        field: text.unwrap_or_default(),
        announced: before.announced,
        saving: before.saving,
        config_asked: before.config_asked,
        config_at: before.config_at,
        config_pages: before.config_pages,
        opening: true,
        #[cfg(test)]
        stub: before.stub,
        ..State::default()
    };
    // What was read before stands until it is read again.
    app.cx.quick.data.hosts = before.data.hosts;
    app.cx.quick.data.typed = before.data.typed;
    app.cx.quick.data.contexts = before.data.contexts;
    app.cx.quick.data.config = before.data.config;
    app.cx.quick.data.config_path = before.data.config_path;
    app.cx.quick.data.reading_config = before.data.reading_config;
    app.cx.quick.data.config_read = before.data.config_read;
    app.cx.quick.data.barred_config = before.data.barred_config;
    app.cx.quick.data.barred_typed = before.data.barred_typed;
    app.cx.quick.data.config_cut = before.data.config_cut;
    app.scopes_reset();
    app.scopes.loaded = true;
    flow::words(app);
    app.read_list_keys(|app, key| {
        let reply = call(app, "settings.get", json!({"key": key})).ok()?;
        reply["value"].as_str().map(str::to_owned)
    });
    app.cx.quick.data.workspaces = app.last_layout["model"]["workspaces"]
        .as_array()
        .map_or(0, Vec::len);
    read_hosts(app);
    read_typed(app);
    if let Ok(reply) = call(app, "connections.environments", json!({})) {
        app.cx.quick.data.contexts = rows::context_labels(&reply);
    }
    read_contexts(app);
    if app.cx.quick.data.hosts.is_empty() && app.cx.quick.data.unread.is_none() {
        // Nothing read earlier stands in while the file is read again.
        app.cx.quick.data.config.clear();
        app.cx.quick.data.config_read = false;
        read_config(app);
    }
    check_connected(app);
    app.cx.quick.opening = false;
    if !app.scopes.pilled() && !app.cx.quick.field.is_empty() {
        read_address(app);
    }
    seek_for_field(app);
}

/// Hosts that look connected are checked again: Core asks only its local control connection.
fn check_connected(app: &mut App) {
    for id in super::connected(&app.cx.quick.data.hosts) {
        launch(app, super::STATUS, json!({"host_id": id}));
    }
}

/// Reads what is typed as an address. Core runs nothing and reads no file for it, so it is
/// asked at once: an answer is always for the text it was asked about.
fn read_address(app: &mut App) {
    let text = crate::app::form::trim_spaces(flow::field(app)).to_owned();
    app.cx.quick.read = Read::Nothing;
    app.cx.quick.read_for = None;
    app.cx.quick.read_due = None;
    if super::over(&text) {
        return;
    }
    if app
        .cx
        .quick
        .return_for
        .as_ref()
        .is_some_and(|(asked, _)| *asked != text)
    {
        app.cx.quick.return_for = None;
    }
    if text.is_empty() {
        return;
    }
    let reply = match call(app, "host.read_address", json!({"text": text})) {
        Ok(reply) => reply,
        Err(e) if e.code == "busy" => {
            app.cx.quick.read_due = Some(Instant::now() + READ_AGAIN);
            return;
        }
        Err(e) => json!({"error": {"code": e.code, "message": e.message}}),
    };
    app.cx.quick.read = rows::address_from(&reply);
    app.cx.quick.read_for = Some(text);
}

impl State {
    /// A Return is held for the contexts right now.
    fn contexts_waited(&self) -> bool {
        self.contexts_due.is_some() && !self.data.contexts_read
    }

    fn context_deadline(&self) -> Option<Instant> {
        self.contexts_due.as_ref().map(|(_, due)| *due)
    }
}

/// How long a Return on a typed address waits for the contexts: a slow or hanging `kubectl`
/// must not hold up `user@host`.
const CONTEXTS_WAIT: Duration = Duration::from_millis(1500);

/// A deadline belongs only to the address the person pressed Return on.
fn context_text_changed(app: &mut App) {
    let text = crate::app::form::trim_spaces(flow::field(app));
    if app
        .cx
        .quick
        .contexts_due
        .as_ref()
        .is_some_and(|(asked, _)| asked != text)
    {
        app.cx.quick.contexts_due = None;
    }
}

/// A Return waits on `text`: an address waits for the contexts only so long.
pub(super) fn limit_context_wait(app: &mut App, text: &str) {
    let text = crate::app::form::trim_spaces(text);
    context_text_changed(app);
    let quick = &mut app.cx.quick;
    if !quick.data.contexts_read && quick.contexts_due.is_none() && rows::is_address(text) {
        quick.contexts_due = Some((text.to_owned(), Instant::now() + CONTEXTS_WAIT));
        app.force_dirty = true;
    }
}

/// Remembers a Return that found nothing to act on because something is still to be read.
fn hold_return(app: &mut App, how: How) {
    if app.cx.quick.read_due.is_some() || waiting(app) {
        let text = crate::app::form::trim_spaces(flow::field(app)).to_owned();
        app.cx.quick.return_for = Some((text.clone(), how));
        limit_context_wait(app, &text);
    }
}

fn press_held_return(app: &mut App) {
    let text = crate::app::form::trim_spaces(flow::field(app)).to_owned();
    if app.cx.quick.read_due.is_some() || waiting(app) {
        return;
    }
    let Some((asked, how)) = app.cx.quick.return_for.take() else {
        return;
    };
    if asked != text {
        return;
    }
    if app.overlay == Overlay::Palette {
        flow::run_selected(app, how);
    } else if app.overlay == Overlay::QuickConnect && app.cx_open() {
        let items = items(app);
        let target = selected(app, &items).map(|(_, row)| row.target.clone());
        if let Some(target) = target {
            connect(app, &target, how);
        }
    }
}

/// Asks again for an address the busy service did not read; returns when to look next.
pub(super) fn tick(app: &mut App, now: Instant) -> Option<Instant> {
    context_text_changed(app);
    if app.cx.quick.read_due.is_some_and(|due| due <= now) {
        read_address(app);
        flow::refresh(app);
        press_held_return(app);
    }
    if app
        .cx
        .quick
        .context_deadline()
        .is_some_and(|due| due <= now)
        && let Some((text, _)) = app.cx.quick.contexts_due.take()
    {
        app.cx.quick.data.contexts_late = Some(text);
        refreshed(app, flow::refresh);
        press_held_return(app);
        app.force_dirty = true;
    }
    if app.cx.quick.retry.is_some_and(|due| due <= now) {
        app.cx.quick.retry = None;
        app.cx.quick.retrying = true;
        refreshed(app, |app| {
            if app.cx_open() && app.overlay == Overlay::QuickConnect {
                read_hosts(app);
                read_typed(app);
                app.force_dirty = true;
            } else if app.overlay == Overlay::Palette {
                flow::reload_hosts(app);
            }
        });
        app.cx.quick.retrying = false;
        press_held_return(app);
    }
    let quick = &app.cx.quick;
    [quick.read_due, quick.retry, quick.context_deadline()]
        .into_iter()
        .flatten()
        .min()
}

/// The contexts arrived late, on a card nobody has typed in or moved on yet: the row Return
/// would have acted on stays the one it acts on.
fn keep_default(app: &mut App) {
    let state = &app.cx.quick;
    if app.overlay != Overlay::QuickConnect
        || state.opening
        || state.picked.is_some()
        || !flow::field(app).is_empty()
    {
        return;
    }
    let items = items(app);
    let shown = selected(app, &items).map(|(_, row)| row.target.clone());
    app.cx.quick.picked = shown;
}

/// A reply to one of the slow reads. True when it was one of this card's, which is then shown
/// nowhere else: a missing kubectl or an address that does not read is no error to report.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if name == "kube.contexts"
        && !app
            .cx
            .quick
            .awaiting_contexts
            .is_some_and(|n| super::requests::answers(value, CONTEXTS_OWNER, n))
    {
        return false;
    }
    // A list that was slow to arrive may put another row under Return: that one waits.
    let before = matches!(name, "kube.contexts" | IMPORT_DRY_RUN).then(|| lit(app));
    if name == "kube.contexts" {
        keep_default(app);
    }
    let state = &mut app.cx.quick;
    match name {
        "kube.open_pane"
            if super::requests::asked(value)["owner"] == "quick-kube"
                || state
                    .opening_kube
                    .is_some_and(|n| super::requests::answers(value, "quick-kube", n)) =>
        {
            // The card that asked may be gone by now: then the window says how it went.
            let waiting = state
                .opening_kube
                .is_some_and(|n| super::requests::answers(value, "quick-kube", n));
            if waiting {
                state.opening_kube = None;
            }
            // A card that is fading out is gone already: `cx_open` knows.
            let up = waiting && app.overlay == Overlay::QuickConnect && app.cx_open();
            act::opened_kube(app, name, value, up);
        }
        "kube.contexts" => {
            state.awaiting_contexts = None;
            state.contexts_due = None;
            state.data.contexts_read = true;
            if value.get("error").is_none() {
                state.data.kube = rows::recent_contexts(value);
                state.data.context_names = rows::all_contexts(value);
                let kept: Vec<&str> = state.data.kube.iter().map(|k| k.context.as_str()).collect();
                state.data.barred_contexts = rows::left_out(value, "recent", "context", &kept);
            }
        }
        IMPORT_DRY_RUN
            if state
                .config_asked
                .is_some_and(|n| super::requests::answers(value, "quick", n)) =>
        {
            state.config_asked = None;
            let read = match pages::took(&mut state.config_pages, value) {
                pages::Step::More(after, stamp) => {
                    ask_config(app, Some((after, stamp)));
                    return true;
                }
                pages::Step::Again if state.config_restarts < CONFIG_RESTARTS => {
                    state.config_restarts += 1;
                    ask_config(app, None);
                    return true;
                }
                // Changing faster than it can be read: nothing of it is listed.
                pages::Step::Again => pages::Read::changing(),
                pages::Step::Done(read) => read,
            };
            {
                state.data.reading_config = false;
                state.data.config_read = true;
                state.data.config = read.rows;
                state.data.config_cut = read.cut;
                state.data.barred_config = read.barred;
                let home = std::env::var("HOME").ok();
                state.data.config_path =
                    rows::home_as_tilde(&panels::plain(&read.path, 512), home.as_deref());
                // No config file is not a failure: the card then says how to start. A search
                // among saved hosts says nothing either. A failed read lists none, is not
                // remembered as read, and is made again shortly.
                if let Some((code, message)) = read.failed
                    && code != "not_found"
                {
                    if state.data.hosts.is_empty() {
                        state.error = Some(panels::plain(&message, 200));
                    }
                    // Not at once: with no worker the answer arrives inside the ask.
                    state.config_at = Instant::now().checked_sub(CONFIG_FRESH - super::READ_RETRY);
                }
            }
        }
        _ => return false,
    }
    if matches!(name, "kube.contexts" | IMPORT_DRY_RUN) {
        // The Return that waited for this answer acts on the list as it is now.
        if name == "kube.contexts" {
            app.scopes_answered(name, value);
        } else {
            flow::refresh(app);
        }
        if let Some(before) = before {
            let after = lit(app);
            app.cx.quick.moved.by_itself(before, after);
        }
        press_held_return(app);
        super::view::exact_read(app);
    }
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
    true
}

/// What Return would act on now, in the card or in a pill's list: the row and what it does.
type Lit = Option<(Target, Option<&'static str>)>;

fn lit(app: &App) -> Lit {
    let row = if app.overlay == Overlay::QuickConnect {
        selected(app, &items(app)).map(|(_, row)| row.clone())
    } else if app.overlay == Overlay::Palette && app.scopes.pilled() {
        flow::row_at(app, app.selected).cloned()
    } else {
        None
    };
    row.map(|row| (row.target, row.action))
}

/// Something other than the person changed what is listed: the lit row stays the one it was,
/// and where it cannot, or it now does something else, it waits (`rules`).
pub(super) fn refreshed(app: &mut App, change: impl FnOnce(&mut App)) {
    let before = lit(app);
    // Kept by identity, not by its place in the list.
    let state = &mut app.cx.quick;
    if app.overlay == Overlay::QuickConnect && !state.opening && state.picked.is_none() {
        state.picked = before.as_ref().map(|(target, _)| target.clone());
    }
    app.scopes.defaulted = None;
    change(app);
    let after = lit(app);
    app.cx.quick.moved.by_itself(before, after);
}

/// A `host.*` event: what is listed may have changed.
pub(super) fn hosts_changed(app: &mut App, event: &Value) {
    let added = event["data"]["host_id"]
        .as_str()
        .filter(|_| event["kind"] == "host.added");
    if let (Some(id), Some(entry)) = (added, app.cx.quick.saving.clone())
        && let Ok(list) = call(app, "host.list", json!({}))
        && list
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["host_id"] == id && entry.all_kept_by(row))
    {
        app.cx.quick.saving = None;
        // A failure leaves the entry listed, where it can be removed by hand.
        let _ = call(app, "host.typed_remove", json!({"id": entry.id}));
    }
    // The palette reads its lists once; this one is out of date.
    app.scopes.hosts_read = false;
    refreshed(app, |app| {
        if app.overlay == Overlay::QuickConnect {
            read_hosts(app);
            read_typed(app);
            app.force_dirty = true;
        } else if app.scopes.pilled() {
            app.scopes.loaded = false;
            flow::refresh(app);
        }
    });
}

// ---------------------------------------------------------------- the list

/// Reads the config for a search among saved hosts, when the last read is old. Never on opening
/// and not for each key; with no saved host it was read on opening.
fn config_for_typing(app: &mut App) {
    let state = &app.cx.quick;
    if state.opening
        || state.data.hosts.is_empty()
        || crate::app::form::trim_spaces(flow::field(app)).is_empty()
        || state
            .config_at
            .is_some_and(|at| at.elapsed() < CONFIG_FRESH)
    {
        return;
    }
    read_config(app);
}

/// The hosts as they are now: their panes, and a connect that is still running.
fn current_hosts(app: &App) -> Vec<hosts::Host> {
    let mut list = app.cx.quick.data.hosts.clone();
    hosts::attach_panes(&mut list, &app.panels.rows);
    for host in &mut list {
        if app.conn.connecting.contains(&host.id) {
            host.state = Link::Connecting;
        }
    }
    list
}
/// Under this width a row's buttons do not fit beside its words.
const NARROW_CARD: f32 = 400.0;

fn items(app: &App) -> Vec<Item> {
    let state = &app.cx.quick;
    // Nothing is listed for a line that cannot be run: Return has nothing to act on.
    if super::over(flow::field(app)) {
        return vec![Item::Message(super::TOO_LONG.to_owned())];
    }
    if let Some(level) = app.scopes.pills.level()
        && let Some(list) = flow::level_items(app, level)
    {
        return list;
    }
    let offered = flow::offered(app);
    let data = Data {
        hosts: current_hosts(app),
        only: flow::only(app).or(offered
            .filter(|_| app.overlay == Overlay::QuickConnect)
            .map(|_| rows::Only::UnderOffer)),
        commands: app.scopes.commands.clone(),
        ..state.data.clone()
    };
    let panes: Vec<String> = app.panels.rows.iter().map(|r| r.pane.clone()).collect();
    let mut list = rows::build(&data, flow::field(app), &state.read, &panes, now());
    if state.contexts_waited() {
        list.push(Item::Message(rows::READING_CONTEXTS.to_owned()));
    }
    if app.cx.older && app.overlay == Overlay::QuickConnect {
        let lines = super::OLDER_LINES.map(|line| Item::Message(line.to_owned()));
        list.splice(0..0, lines);
    }
    if !app.scopes.pilled() {
        place::with_panes(app, &data.hosts, &mut list);
    }
    let mut list = place::flatten(list);
    // In a narrow card a row's buttons would cut what it says, so they go on a line under it.
    if place::room(app).rect[2] < NARROW_CARD {
        for item in &mut list {
            if let Item::Row(row) = item
                && !row.buttons.is_empty()
                && !row.buttons_below
            {
                row.buttons_below = true;
                // `⏎` still runs the row; its word would take the room just made.
                (row.action, row.return_mark) = (None, false);
            }
        }
    }
    match offered {
        Some(kind) if app.overlay == Overlay::QuickConnect => {
            let offer = Item::Row(Box::new(flow::offer_row(app, kind)));
            std::iter::once(offer).chain(list).collect()
        }
        _ => list,
    }
}

/// The selected row and its line: the one the person chose, else what [`rows::default_row`]
/// says Return may act on. `None` while it may act on nothing.
fn selected<'a>(app: &App, items: &'a [Item]) -> Option<(usize, &'a Row)> {
    let state = &app.cx.quick;
    state
        .picked
        .as_ref()
        .and_then(|target| rows::rows(items).find(|(_, row)| row.target == *target))
        .or_else(|| {
            let line = default_line(app, items)?;
            rows::rows(items).find(|(at, _)| *at == line)
        })
}

fn default_line(app: &App, items: &[Item]) -> Option<usize> {
    // A level inside a host or the contexts lists other things than hosts.
    let data = if lists_hosts(app) {
        Data {
            hosts: current_hosts(app),
            only: flow::only(app),
            ..app.cx.quick.data.clone()
        }
    } else {
        Data::default()
    };
    let read = if lists_hosts(app) {
        reading(app)
    } else {
        Some(&Read::Nothing)
    };
    rows::default_row(items, &data, flow::field(app), read)
}

fn announce_troubles(app: &mut App) {
    // All that is new in one message: each announcement replaces the one before it.
    let mut new = Vec::new();
    for host in current_hosts(app) {
        let key = match &host.last_end {
            _ if host.state == Link::Connecting => format!("{}/connecting", host.id),
            Some(end) if host.panes.is_empty() => format!("{}/{}", host.id, end.at_ms),
            _ => continue,
        };
        if !app.cx.quick.announced.contains(&key) {
            new.push((key, hosts::spoken(&host)));
        }
    }
    if new.is_empty() {
        return;
    }
    let (keys, said): (Vec<_>, Vec<_>) = new.into_iter().unzip();
    app.announce(said.join(". "));
    app.cx.quick.announced.extend(keys);
}

fn select_step(app: &mut App, down: bool) {
    app.cx.quick.link = None;
    app.cx.quick.return_for = None;
    let items = items(app);
    let list: Vec<(usize, &Row)> = rows::rows(&items).collect();
    if list.is_empty() {
        return;
    }
    let next = match selected(app, &items) {
        Some((line, _)) => {
            let at = list.iter().position(|(l, _)| *l == line).unwrap_or(0);
            if down {
                (at + 1).min(list.len() - 1)
            } else {
                at.saturating_sub(1)
            }
        }
        // Return may act on nothing yet: the first arrow chooses a row.
        None => 0,
    };
    app.cx.quick.picked = list.get(next).map(|(_, row)| row.target.clone());
    app.cx.quick.focus = None;
    app.cx.quick.held = None;
    draw::reveal(app, &items);
}

fn changed(app: &mut App) {
    context_text_changed(app);
    app.cx.quick.link = None;
    let state = &mut app.cx.quick;
    state.picked = None;
    state.return_for = None;
    state.held = None;
    state.focus = None;
    state.first = 0;
    state.error = None;
    flow::words(app);
    if app.scopes.pilled() {
        flow::text_changed(app);
    } else {
        read_address(app);
        config_for_typing(app);
        seek_for_field(app);
    }
}

/// The card's own controls beside its rows, in the order they are drawn: `Save These Hosts…`
/// on a first run, then the empty card's two buttons or the two links under the list. A pill's
/// level has none.
fn links(app: &App, list: &[Item]) -> Vec<Hit> {
    if app.scopes.pilled() || super::over(flow::field(app)) {
        return Vec::new();
    }
    let save = list.contains(&Item::Note).then_some(Hit::SaveThese);
    let below = if list.contains(&Item::Empty) {
        [Hit::NewHost, Hit::ChooseConfig]
    } else {
        [Hit::NewHost, Hit::Manage]
    };
    save.into_iter().chain(below).collect()
}

/// Whether the control holding focus is still part of this card.
fn link_available(app: &App, list: &[Item]) -> bool {
    app.cx
        .quick
        .link
        .as_ref()
        .is_some_and(|link| links(app, list).contains(link))
}

/// `Tab` goes round the selected row, its buttons and then the card's own controls;
/// `Shift+Tab` the other way. On a saved host with no buttons `Tab` still opens what it can do,
/// and `Shift+Tab` goes to the controls.
fn tab_key(app: &mut App, back: bool) {
    let items = items(app);
    let row = selected(app, &items).map(|(_, row)| row);
    let links = links(app, &items);
    let buttons = row.map_or(0, |row| row.buttons.len());
    let on_row = app.cx.quick.link.is_none() && app.cx.quick.focus.is_none();
    if let Some(row) = row
        && let Target::Host(id) = &row.target
        && buttons == 0
        && on_row
        && !back
    {
        open_actions(app, id, &row.title);
        return;
    }
    // The stops before the controls: the row and its buttons.
    let first_link = row.map_or(0, |_| 1 + buttons);
    let total = first_link + links.len();
    if total == 0 {
        return;
    }
    let at = match (app.cx.quick.link.as_ref(), app.cx.quick.focus) {
        (Some(link), _) => links
            .iter()
            .position(|candidate| candidate == link)
            .map(|at| first_link + at),
        (None, Some(button)) => row
            .and_then(|row| row.buttons.iter().position(|b| *b == button))
            .map(|at| 1 + at),
        (None, None) => row.map(|_| 0),
    };
    let next = match at {
        Some(at) => (at + if back { total - 1 } else { 1 }) % total,
        None if back => total - 1,
        None => 0,
    };
    app.cx.quick.link = next
        .checked_sub(first_link)
        .and_then(|at| links.get(at))
        .cloned();
    app.cx.quick.focus = next
        .checked_sub(1)
        .and_then(|at| row.and_then(|row| row.buttons.get(at).copied()));
    if let Some(row) = row {
        app.cx.quick.picked = Some(row.target.clone());
    }
    draw::reveal(app, &items);
}

fn enter(app: &mut App) {
    let items = items(app);
    let how = if app.modifiers.alt_key() {
        How::SplitRight
    } else if primary(app) {
        How::NewTab
    } else {
        How::Return
    };
    let Some((_, row)) = selected(app, &items) else {
        return hold_return(app, how);
    };
    let target = row.target.clone();
    if let Some(button) = app.cx.quick.focus {
        // Only the very button the keyboard was put on: where it is gone, or its row is, the
        // Return does nothing.
        if app.cx.quick.picked.as_ref() == Some(&target) && row.buttons.contains(&button) {
            press_button(app, &target, button);
        } else {
            app.cx.quick.focus = None;
        }
        return;
    }
    connect(app, &target, how);
}

/// The platform's command key is held.
fn primary(app: &App) -> bool {
    if cfg!(target_os = "macos") {
        app.modifiers.super_key()
    } else {
        app.modifiers.control_key()
    }
}

/// Cmd/Ctrl+I and the favorite chord, for the selected saved host.
fn chord_on_host(app: &mut App, key: &WinitKey) -> bool {
    let details =
        primary(app) && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("i"));
    let favorite = keyboard::key_chord(key, app.modifiers).as_deref()
        == Some(app.palette_favorite_key.as_str());
    if !details && !favorite {
        return false;
    }
    let items = items(app);
    let Some(Target::Host(id)) = selected(app, &items).map(|(_, row)| row.target.clone()) else {
        return true;
    };
    if details {
        show(
            app,
            json!({"view": "manage", "host_id": id, "tab": "details"}),
        );
        return true;
    }
    let Some(on) = app
        .cx
        .quick
        .data
        .hosts
        .iter()
        .find(|h| h.id == id)
        .map(|h| h.favorite)
    else {
        return true;
    };
    match call(app, "host.edit", json!({"host_id": id, "favorite": !on})) {
        Ok(_) => {
            // The row may move to another section: it stays selected.
            app.cx.quick.picked = Some(Target::Host(id));
            read_hosts(app);
        }
        Err(e) => refused(app, &e),
    }
    true
}

// ---------------------------------------------------------------- input

/// A key. False leaves it to the shared keys (Esc closes).
pub(super) fn key(app: &mut App, key: &WinitKey, text: Option<&str>) -> bool {
    if !app.field_history_chord(key) && !app.cx.quick.moved.key(key, app.modifiers) {
        return true;
    }
    if app.cx.quick.link.is_some()
        && matches!(key, WinitKey::Named(NamedKey::Enter | NamedKey::Space))
    {
        let list = items(app);
        let layout = draw::layout(app, &list);
        if let Some(control) = app
            .cx
            .quick
            .link
            .clone()
            .filter(|hit| layout.control_rect(hit).is_some())
        {
            hit(app, control);
        } else {
            // A vanished or scrolled-away control consumes the press without passing it to a row.
            app.cx.quick.link = None;
            app.force_dirty = true;
        }
        return true;
    }
    if matches!(key, WinitKey::Named(NamedKey::Tab)) {
        app.cx.quick.return_for = None;
    }
    let row = selected(app, &items(app)).map(|(_, row)| row.clone());
    if flow::card_key(app, key, row) {
        return true;
    }
    if chord_on_host(app, key) {
        return true;
    }
    let selected = quick_line(app).selected();
    if let Some(edit) = app.line_key(key, selected) {
        use crate::app::field_editor::LineKey;
        match edit {
            LineKey::Paste(text) => app.cx_text(&text),
            LineKey::Edit(command) => {
                let quick = &mut app.cx.quick;
                let changed_text =
                    quick
                        .field_edit
                        .with_editor(&mut quick.field, false, HOLD_MAX, |editor| {
                            let before = editor.text().to_owned();
                            editor.apply(command);
                            editor.text() != before
                        });
                if changed_text {
                    changed(app);
                }
            }
            LineKey::Consumed => {}
        }
        app.force_dirty = true;
        return true;
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    match key {
        WinitKey::Named(NamedKey::ArrowDown) => select_step(app, true),
        WinitKey::Named(NamedKey::ArrowUp) => select_step(app, false),
        WinitKey::Named(NamedKey::Enter) => enter(app),
        WinitKey::Named(NamedKey::Tab) => tab_key(app, app.modifiers.shift_key()),
        WinitKey::Character(_) | WinitKey::Named(NamedKey::Space) if !chorded => {
            if let Some(text) = text {
                app.cx_text(text);
            }
        }
        _ => return false,
    }
    true
}

/// Says why something typed or pasted was not taken.
pub(super) fn refuse(app: &mut App, why: &str) {
    app.cx.quick.error = Some(why.to_owned());
}

pub(super) fn text(app: &mut App, line: &str) {
    if line.is_empty() {
        return;
    }
    let quick = &mut app.cx.quick;
    if !quick.field_edit.insert(&mut quick.field, line, HOLD_MAX) {
        quick.error = Some(super::HOLD_LENGTH.to_owned());
        return;
    }
    changed(app);
}

pub(super) fn quick_line(app: &App) -> crate::app::field_editor::Line<'_> {
    crate::app::field_editor::Line {
        text: &app.cx.quick.field,
        edit: &app.cx.quick.field_edit,
        preedit: Some(&app.preedit),
    }
}

pub(super) fn click(app: &mut App) {
    let point = app.logical_pointer();
    let layout = draw::layout(app, &items(app));
    if !contains(layout.card, point) {
        app.cx_close();
    } else if contains(layout.field, point) {
        let rect = paint::field_area(layout.field, &app.scopes.pills.tokens());
        let at = quick_line(app).hit(rect, 14.0, point[0]);
        let quick = &mut app.cx.quick;
        quick
            .field_edit
            .with_editor(&mut quick.field, false, HOLD_MAX, |e| {
                e.point(at, false, app.modifiers.shift_key());
            });
        app.force_dirty = true;
    } else if let Some(at) = layout.hit(point) {
        hit(app, at);
    }
}

pub(super) fn hover(app: &mut App) {
    let point = app.logical_pointer();
    let list = items(app);
    let layout = draw::layout(app, &list);
    let over = match layout.hit(point) {
        Some(Hit::Row(target) | Hit::Button(target, _)) => Some(target),
        _ => None,
    };
    if let Some(target) = over
        && app.cx.quick.picked.as_ref() != Some(&target)
    {
        if let Some((_, row)) = selected(app, &list)
            && row.buttons_below
        {
            app.cx.quick.held = Some(row.target.clone());
        }
        app.cx.quick.picked = Some(target);
        app.cx.quick.focus = None;
        app.cx.quick.return_for = None;
    }
    app.force_dirty = true;
}

pub(super) fn wheel(app: &mut App, delta: MouseScrollDelta) {
    let lines = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale / WHEEL_LINE,
    };
    let travel = app.cx.quick.wheel + lines;
    let whole = travel.trunc();
    app.cx.quick.wheel = travel - whole;
    let items = items(app);
    draw::scroll(app, &items, whole as isize);
    keep_lit_in_view(app, &items);
}

/// Return never acts on a row the wheel has taken out of sight: the row under the pointer, else
/// the nearest one that shows, is selected instead.
fn keep_lit_in_view(app: &mut App, list: &[Item]) {
    let Some((lit, _)) = selected(app, list) else {
        return;
    };
    let layout = draw::layout(app, list);
    let shows = |i: usize| layout.lines.iter().any(|(at, _)| *at == i);
    if shows(lit) {
        return;
    }
    app.cx.quick.return_for = None;
    app.cx.quick.focus = None;
    app.cx.quick.held = None;
    // The person's own scroll moved it: it is no change to wait out (`rules`).
    app.cx.quick.moved.by_person();
    let under = layout.hit(app.logical_pointer()).and_then(|at| match at {
        Hit::Row(target) | Hit::Button(target, _) => Some(target),
        _ => None,
    });
    let mut near: Vec<(usize, Target)> = rows::rows(list)
        .filter(|(i, _)| shows(*i))
        .map(|(i, row)| (i, row.target.clone()))
        .collect();
    near.sort_by_key(|(i, target)| (under.as_ref() != Some(target), i.abs_diff(lit)));
    for (_, target) in near {
        app.cx.quick.picked = Some(target.clone());
        // Selecting a row can make it taller: it must still show.
        let layout = draw::layout(app, list);
        if layout.hit_rows().any(|row| *row == target) {
            return;
        }
    }
}
