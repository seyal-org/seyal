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
use super::{App, Overlay, TEXT_MAX, UiRect, contains, hosts, quick_rect};
use crate::app::backend::CallResult;
use crate::app::connections::Link;
use crate::app::keyboard;
use seyal_core::proto::ErrorBody;

#[path = "quick_a11y.rs"]
mod a11y;
#[path = "quick_act.rs"]
mod act;
#[path = "quick_draw.rs"]
mod draw;
#[path = "quick_paint.rs"]
mod paint;
#[path = "quick_rows.rs"]
mod rows;
pub(in crate::app) use rows::{Command, Item, Mark, Row, Target, Tile};
#[path = "scopes_flow.rs"]
mod flow;
#[cfg(test)]
#[path = "quick_tests.rs"]
mod tests;

pub(super) use a11y::{accessible, accessible_click};
use act::{How, connect, hit, open_actions, press_button, recent_pane};
use draw::Hit;
pub(super) use paint::draw;
pub(in crate::app) use paint::{draw_line, draw_pills, draw_row};
pub(in crate::app) fn row_height(item: &Item) -> f32 {
    flow::height(item)
}
use rows::{Data, Read};

pub(super) const TITLE: &str = "Quick Connect";
pub(super) const PLACEHOLDER: &str = "Type an address, or find a host\u{2026}";

/// The width of the card in the design; narrower windows keep the margins of `quick_rect`.
const WIDTH: f32 = 600.0;
/// Trackpad travel that moves the list by one line.
const WHEEL_LINE: f32 = 40.0;

/// A dry run that only lists what the person's OpenSSH config holds.
const IMPORT_DRY_RUN: &str = "host.import_ssh_config";
/// How long a read of the config serves a search before typing reads it again.
const CONFIG_FRESH: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(in crate::app) struct State {
    /// What is typed, one line.
    pub field: String,
    data: Data,
    read: Read,
    /// `host.read_address` asks not yet answered; only the last answer is for what is typed.
    reads: usize,
    awaiting_contexts: bool,
    /// Dry runs of the config not yet answered, and when the last one was asked.
    config_reads: usize,
    config_at: Option<Instant>,
    /// The card is being set up: what is in the field was not typed here.
    opening: bool,
    /// The row the person chose; the first one when they have not.
    picked: Option<Target>,
    /// A row the pointer selected and left whose buttons still show (see `draw::expanded`).
    held: Option<Target>,
    /// The button of the selected row that has the keyboard.
    focus: Option<usize>,
    /// The first line of the list that shows.
    first: usize,
    wheel: f32,
    /// Core's words for why the last thing asked did not happen.
    error: Option<String>,
    /// Troubles already announced to a screen reader.
    announced: HashSet<String>,
    /// A typed host on its way to being saved: its id and what it showed. Once a host with that
    /// address is added, the typed entry is forgotten.
    saving: Option<(String, String)>,
    #[cfg(test)]
    stub: Option<tests::Stub>,
}

/// Where the card may be drawn (it is as tall as what it lists).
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
        return stub.call(name, params);
    }
    app.rt.call(name, params)
}

/// Keeps Core's words for why something did not happen, to show under the field.
fn refused(app: &mut App, error: &ErrorBody) {
    app.cx.quick.error = Some(panels::plain(&error.message, 200));
}

/// A read that may be slow: it runs on the window's worker and answers to [`answered`].
fn launch(app: &mut App, name: &str, params: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.quick.stub.as_mut() {
        stub.launched.push((name.to_owned(), params));
        return;
    }
    app.launch_action(name.to_owned(), params);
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
    if let Ok(list) = call(app, "host.list", json!({})) {
        app.cx.quick.data.hosts = hosts::hosts_from(&list);
    }
    announce_troubles(app);
}

fn read_typed(app: &mut App) {
    let typed = call(app, "host.typed_list", json!({}));
    app.cx.quick.data.typed = typed.map_or_else(|_| Vec::new(), |v| rows::typed_from(&v));
}

fn read_config(app: &mut App) {
    app.cx.quick.data.reading_config = true;
    app.cx.quick.config_reads += 1;
    app.cx.quick.config_at = Some(Instant::now());
    launch(app, IMPORT_DRY_RUN, json!({}));
}

pub(super) fn opened(app: &mut App) {
    let text = app.cx.request.as_ref().and_then(|show| show.text.clone());
    let before = std::mem::take(&mut app.cx.quick);
    app.cx.quick = State {
        field: text.unwrap_or_default(),
        announced: before.announced,
        saving: before.saving,
        reads: before.reads,
        config_reads: before.config_reads,
        config_at: before.config_at,
        opening: true,
        #[cfg(test)]
        stub: before.stub,
        ..State::default()
    };
    app.cx.quick.data.config = before.data.config;
    app.cx.quick.data.config_path = before.data.config_path;
    app.cx.quick.data.reading_config = before.data.reading_config;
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
    app.cx.quick.awaiting_contexts = true;
    launch(app, "kube.contexts", json!({}));
    if app.cx.quick.data.hosts.is_empty() {
        // Nothing read earlier stands in while the file is read again.
        app.cx.quick.data.config.clear();
        read_config(app);
    }
    check_connected(app);
    flow::typed(app);
    app.cx.quick.opening = false;
    if !app.scopes.pilled() && !app.cx.quick.field.is_empty() {
        read_address(app);
    }
}

/// Hosts that look connected are checked again: Core asks only its local control connection.
fn check_connected(app: &mut App) {
    for id in super::connected(&app.cx.quick.data.hosts) {
        launch(app, super::STATUS, json!({"host_id": id}));
    }
}

fn read_address(app: &mut App) {
    let text = flow::field(app).trim().to_owned();
    app.cx.quick.read = Read::Nothing;
    if text.is_empty() {
        return;
    }
    app.cx.quick.reads += 1;
    launch(app, "host.read_address", json!({"text": text}));
}

/// A reply to one of the slow reads. True when it was one of this card's, which is then shown
/// nowhere else: a missing kubectl or an address that does not read is no error to report.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    let state = &mut app.cx.quick;
    match name {
        "host.read_address" if state.reads > 0 => {
            state.reads -= 1;
            let last = state.reads == 0;
            if last && !flow::field(app).trim().is_empty() {
                app.cx.quick.read = rows::address_from(value);
            }
        }
        "kube.contexts" if state.awaiting_contexts => {
            state.awaiting_contexts = false;
            state.data.kube = rows::recent_contexts(value);
        }
        IMPORT_DRY_RUN if state.config_reads > 0 => {
            state.config_reads -= 1;
            if state.config_reads == 0 {
                state.data.reading_config = false;
                state.data.config = rows::config_from(value);
                let home = std::env::var("HOME").ok();
                state.data.config_path = rows::home_as_tilde(
                    &panels::plain(value["path"].as_str().unwrap_or(""), 512),
                    home.as_deref(),
                );
                // No config file is not a failure: the card then says how to start. A search
                // among saved hosts says nothing either.
                if value.get("error").is_some()
                    && value["error"]["code"] != "not_found"
                    && state.data.hosts.is_empty()
                {
                    let message = value["error"]["message"].as_str().unwrap_or("");
                    state.error = Some(panels::plain(message, 200));
                }
            }
        }
        _ => return false,
    }
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
    true
}

/// A `host.*` event: what is listed may have changed.
pub(super) fn hosts_changed(app: &mut App, event: &Value) {
    let added = event["data"]["host_id"]
        .as_str()
        .filter(|_| event["kind"] == "host.added");
    if let (Some(id), Some((typed, address))) = (added, app.cx.quick.saving.clone())
        && let Ok(list) = call(app, "host.list", json!({}))
        && hosts::hosts_from(&list)
            .iter()
            .any(|h| h.id == id && h.address.eq_ignore_ascii_case(&address))
    {
        app.cx.quick.saving = None;
        // A failure leaves the entry listed, where it can be removed by hand.
        let _ = call(app, "host.typed_remove", json!({"id": typed}));
    }
    if app.overlay == Overlay::QuickConnect {
        read_hosts(app);
        read_typed(app);
        app.force_dirty = true;
    } else if app.scopes.pilled() {
        app.scopes.loaded = false;
        flow::refresh(app);
    }
}

// ---------------------------------------------------------------- the list

/// Reads the config for a search among saved hosts, when the last read is old. Never on opening
/// and not for each key; with no saved host it was read on opening.
fn config_for_typing(app: &mut App) {
    let state = &app.cx.quick;
    if state.opening
        || state.data.hosts.is_empty()
        || flow::field(app).trim().is_empty()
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
const NARROW_CARD: f32 = 520.0;

fn items(app: &App) -> Vec<Item> {
    let state = &app.cx.quick;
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
    // In a narrow card a row's buttons would cut what it says, so they go on a line under it.
    let [_, _, width, height] = app.geometry().viewport;
    if quick_rect(width, height)[2] < NARROW_CARD {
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

/// The selected row and its line: the one chosen, else the saved host the typed address names,
/// else the first.
fn selected<'a>(app: &App, items: &'a [Item]) -> Option<(usize, &'a Row)> {
    let state = &app.cx.quick;
    let named = match &state.read {
        Read::Is(address) => address.saved_host_id.clone().map(Target::Host),
        _ => None,
    };
    [state.picked.as_ref(), named.as_ref()]
        .into_iter()
        .flatten()
        .find_map(|target| rows::rows(items).find(|(_, row)| row.target == *target))
        .or_else(|| rows::rows(items).next())
}

fn announce_troubles(app: &mut App) {
    for host in current_hosts(app) {
        let key = match &host.last_end {
            _ if host.state == Link::Connecting => format!("{}/connecting", host.id),
            Some(end) if host.panes.is_empty() => format!("{}/{}", host.id, end.at_ms),
            _ => continue,
        };
        if app.cx.quick.announced.insert(key) {
            app.announce(hosts::spoken(&host));
        }
    }
}

fn select_step(app: &mut App, down: bool) {
    let items = items(app);
    let list: Vec<(usize, &Row)> = rows::rows(&items).collect();
    let Some((line, _)) = selected(app, &items) else {
        return;
    };
    let at = list.iter().position(|(l, _)| *l == line).unwrap_or(0);
    let next = if down {
        (at + 1).min(list.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    app.cx.quick.picked = list.get(next).map(|(_, row)| row.target.clone());
    app.cx.quick.focus = None;
    app.cx.quick.held = None;
    draw::reveal(app, &items);
}

fn changed(app: &mut App) {
    let state = &mut app.cx.quick;
    state.picked = None;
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
    }
}

fn tab_key(app: &mut App, back: bool) {
    let items = items(app);
    let Some((_, row)) = selected(app, &items) else {
        return;
    };
    let stops = row.buttons.len() + 1;
    if stops > 1 {
        // The row, then each of its buttons, then the row again.
        let at = app.cx.quick.focus.map_or(0, |f| f + 1);
        let next = (at + if back { stops - 1 } else { 1 }) % stops;
        app.cx.quick.picked = Some(row.target.clone());
        app.cx.quick.focus = next.checked_sub(1);
        draw::reveal(app, &items);
    } else if let Target::Host(id) = &row.target {
        open_actions(app, id, &row.title);
    }
}

fn enter(app: &mut App) {
    let items = items(app);
    let Some((_, row)) = selected(app, &items) else {
        return;
    };
    let target = row.target.clone();
    if let Some(button) = app.cx.quick.focus.and_then(|at| row.buttons.get(at)) {
        press_button(app, &target, *button);
        return;
    }
    let how = if app.modifiers.alt_key() {
        How::SplitRight
    } else if primary(app) {
        How::NewTab
    } else {
        How::Return
    };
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
    let row = selected(app, &items(app)).map(|(_, row)| row.clone());
    if flow::card_key(app, key, row) {
        return true;
    }
    if chord_on_host(app, key) {
        return true;
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    match key {
        WinitKey::Named(NamedKey::Backspace) => {
            if app.cx.quick.field.pop().is_some() {
                changed(app);
            }
        }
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

pub(super) fn text(app: &mut App, line: &str) {
    let field = &mut app.cx.quick.field;
    let room = TEXT_MAX.saturating_sub(field.chars().count());
    if room > 0 && !line.is_empty() {
        field.extend(line.chars().take(room));
        changed(app);
        flow::typed(app);
    }
}

pub(super) fn click(app: &mut App) {
    let point = app.logical_pointer();
    let layout = draw::layout(app, &items(app));
    if !contains(layout.card, point) {
        app.cx_close();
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
}
