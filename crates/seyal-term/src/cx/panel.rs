//! The panel of the selected host, beside the Connections view's list (over it in a narrow
//! window): its state, what has the keyboard, and what each control does. A field saves when it
//! is left; what Core does not take stays typed, with the rule under it. The field model is in
//! `panel_fields.rs`, the menus in `panel_menu.rs`, the drawing in `panel_draw.rs`. Showing a
//! host contacts no machine; only a press on a button or a menu row does.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::cards::Card;
use super::hosts::Host;
use super::view::{self, Column, How};
use super::{App, Overlay, Show, UiRect, UiScene, contains, pages};
use crate::app::confirm::{Confirm, Rich};
use crate::app::field_editor::{Line, LineKey};
use crate::app::text_edit::{EditCommand, TextEditState};

#[path = "panel_draw.rs"]
mod draw;
#[path = "panel_fields.rs"]
pub(in crate::app) mod fields;
#[path = "panel_menu.rs"]
mod menu;
#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;

pub(super) use draw::keys as a11y_keys;
pub(super) use draw::{accessible, accessible_click};
pub(super) use fields::Field;
use fields::{Check, Drafts, Effective, KeyRow, Record};
pub(super) use menu::{hop_of, open_host_menu};

pub(super) const GO_TO_PANE: &str = "Go to Pane";
pub(super) const CONNECT: &str = "Connect";
pub(super) const UPLOAD: &str = "Upload\u{2026}";
pub(super) const DOWNLOAD: &str = "Download\u{2026}";
pub(super) const NEED_PANE: &str = "Open a pane on this host first";
pub(super) const CLOSE_FIRST: &str = "Close panes first";
pub(super) const TEST: &str = "Test Connection";
pub(super) const SAVES: &str = "Edits save as you go";
pub(super) const REMOVE: &str = "Remove\u{2026}";
pub(super) const APPLIES: &str = "Applies on next connect";
/// The tabs in order. The last keeps Core's name `details` (`connections.show`); people see Settings.
const TABS: [&str; 5] = ["overview", "forwards", "activity", "agents", "details"];
/// A host opens on what can be done with it.
const OVERVIEW: usize = 0;
/// Its saved settings, the last tab.
const SETTINGS: usize = 4;
/// The submit names of the panel's own forms and cards; they are not Core's.
const NEW_GROUP: &str = "cx.panel.new_group";
const FORWARD_AGENT: &str = "cx.panel.forward_agent";
const IMPORT_DRY_RUN: &str = "host.import_ssh_config";

/// The control of the panel that has the keyboard. `Tab` goes through them in the order
/// [`stops`] lists: fields, then buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stop {
    Star,
    Primary,
    Chevron,
    Upload,
    Download,
    Dots,
    Tabs,
    /// The Overview tab's three buttons: a pane, a split, the files.
    NewPane,
    NewSplit,
    CopyFiles,
    /// The controls of the Forwards, Activity or Agents tab (`pages.rs` steps through them).
    Content,
    CardOpen,
    CardEdit,
    /// `Read Settings`, for a host of the SSH config whose settings `ssh` was not asked for.
    CardRead,
    Field(Field),
    MoreOptions,
    Test,
    Remove,
    #[default]
    None,
}

#[derive(Default)]
pub(in crate::app) struct State {
    pub(super) stop: Stop,
    /// The primary button was last told to a screen reader as Go to Pane: a press queued on it
    /// goes to a pane or says it is gone, and never connects.
    pub(super) spoke_go: std::cell::Cell<bool>,
    /// The text field that had the keyboard when input was last handled, by host.
    active: Option<(String, Field)>,
    /// The host shown when input was last handled.
    shown: Option<String>,
    edit: TextEditState,
    /// Typed and not saved; kept while the view is closed and another host is shown.
    pub(in crate::app) drafts: Drafts,
    tab: usize,
    more: bool,
    /// Hosts of the SSH config whose fields are edited here.
    unlocked: BTreeSet<String>,
    /// What `ssh -G` makes of a host's alias, by host.
    /// `None` for a host whose settings could not be read.
    effective: HashMap<String, Option<Effective>>,
    /// The host, alias and request number of the dry run the panel waits for.
    awaiting: Option<(String, String, u64, bool)>,
    keys: Vec<KeyRow>,
    /// Keys `sshkey.list` found and the pickers do not offer.
    keys_left: usize,
    menu: Option<menu::Menu>,
    scroll: f32,
    /// Hosts changed in a way that open panes do not have yet.
    applies: BTreeSet<String>,
    /// The host whose settings this window saved last: its Cmd-Z asks Core's shared undo.
    saved: Option<(String, u64)>,
}

// ---------------------------------------------------------------- what is shown

/// The host the panel is about, when it is shown.
fn shown(app: &App) -> Option<(Host, Record)> {
    view::panel_rect(app)?;
    // New Host takes the panel's place.
    if app.cx.sheets.add.is_shown() {
        return None;
    }
    let host = view::selected_host(app)?;
    let record = view::record(app, &host.id)?.clone();
    Some((host, record))
}

/// Whether the host follows the SSH config and its fields are not yet edited here.
fn read_only(app: &App, record: &Record) -> bool {
    record.ssh_alias.is_some() && !app.cx.panel.unlocked.contains(&record.id)
}

fn tab_of(app: &App) -> usize {
    app.cx.panel.tab
}

/// The stops the panel has now, in Tab order.
pub(super) fn stops(app: &App) -> Vec<Stop> {
    let Some((_, record)) = shown(app) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if tab_of(app) == SETTINGS {
        let locked = read_only(app, &record);
        if record.ssh_alias.is_some() {
            out.push(Stop::CardOpen);
            if locked {
                out.push(Stop::CardEdit);
            }
            if unasked(app, &record) {
                out.push(Stop::CardRead);
            }
        }
        if !locked {
            if record.ssh_alias.is_none() {
                out.push(Stop::Field(Field::Address));
            }
            out.extend(
                [
                    Field::User,
                    Field::Port,
                    Field::Through,
                    Field::Key,
                    Field::Group,
                    Field::Environment,
                    Field::Tags,
                ]
                .map(Stop::Field),
            );
        }
        out.push(Stop::MoreOptions);
        if app.cx.panel.more && !locked {
            out.push(Stop::Field(Field::UploadDir));
            out.push(Stop::Field(Field::ForwardAgent));
            if record.identity_file.is_some() {
                out.push(Stop::Field(Field::IdentitiesOnly));
            }
        }
        out.extend([Stop::Test, Stop::Remove]);
    }
    out.extend([
        Stop::Star,
        Stop::Primary,
        Stop::Chevron,
        Stop::Upload,
        Stop::Download,
        Stop::Dots,
        Stop::Tabs,
    ]);
    if tab_of(app) == OVERVIEW {
        out.extend([Stop::NewPane, Stop::NewSplit, Stop::CopyFiles]);
    }
    if shown_tab(app).is_some_and(|(host, tab)| pages::host_tab_controls(app, &host, tab) > 0) {
        out.push(Stop::Content);
    }
    out
}

/// The host and the name of the tab that lists what a page does, when one shows.
pub(super) fn shown_tab(app: &App) -> Option<(String, &'static str)> {
    let (_, record) = shown(app)?;
    let tab = tab_of(app);
    (tab != OVERVIEW && tab != SETTINGS).then(|| (record.id, TABS[tab]))
}

/// Whether the keyboard is among a tab's controls, so its focus ring shows.
pub(super) fn in_tab(app: &App) -> bool {
    app.cx.panel.stop == Stop::Content && view::focus(app) == Column::Panel && view::ring(app)
}

/// The text field with the keyboard, when the panel has it.
fn typing(app: &App) -> Option<(String, Field)> {
    let up = app.overlay == Overlay::ConnectionsView || app.cx_is_under();
    if !up || view::focus(app) != Column::Panel {
        return None;
    }
    let (_, record) = shown(app)?;
    match app.cx.panel.stop {
        Stop::Field(field) if field.typed() && stops(app).contains(&app.cx.panel.stop) => {
            Some((record.id, field))
        }
        _ => None,
    }
}

/// What a text field holds: what is typed, else what is saved (nothing, for a field that adds).
fn text_of(app: &App, record: &Record, field: Field) -> String {
    match app.cx.panel.drafts.get(&record.id, field) {
        Some(draft) => draft.text.clone(),
        None => record.saved(field),
    }
}

// ---------------------------------------------------------------- after any input

impl State {
    fn reset_editor(&mut self, text: &str, chars: usize) {
        let mut text = text.to_owned();
        let byte = text
            .char_indices()
            .nth(chars)
            .map_or(text.len(), |(byte, _)| byte);
        self.edit = TextEditState::default();
        self.edit.apply(
            &mut text,
            EditCommand::SetCaret(byte),
            4 * fields::FIELD_MAX,
        );
    }
}

/// Called after everything the view handles: a field that was left saves, and a host that just
/// came up is read.
pub(super) fn sync(app: &mut App) {
    let now = typing(app);
    if app.cx.panel.active != now {
        if let Some((host, field)) = app.cx.panel.active.take() {
            commit(app, &host, field);
        }
        if let Some((host, field)) = &now {
            let text =
                view::record(app, host).map_or_else(String::new, |r| text_of(app, r, *field));
            app.cx.panel.reset_editor(&text, text.chars().count());
        }
        app.cx.panel.active = now;
    }
    let host = shown(app).map(|(_, record)| record);
    let id = host.as_ref().map(|r| r.id.clone());
    if app.cx.panel.shown != id {
        app.cx.panel.shown = id;
        app.cx.panel.scroll = 0.0;
        app.cx.panel.menu = None;
    }
    if let Some(record) = host {
        ask_settings(app, &record);
    }
}

/// Reads what an imported host's own block says, unless that is known or a read is out. `ssh`
/// is not run for it.
fn ask_settings(app: &mut App, record: &Record) {
    if let (Some(alias), Some(source)) = (&record.ssh_alias, &record.source)
        && !app.cx.panel.effective.contains_key(&record.id)
        && app.cx.panel.awaiting.is_none()
    {
        let n = super::requests::next();
        app.cx.panel.awaiting = Some((record.id.clone(), alias.clone(), n, false));
        super::config_pages::start(app, "panel", n, Some(source), Some(alias), true);
    }
}

/// Whether `ssh` has not been asked what it makes of an imported host's alias.
pub(super) fn unasked(app: &App, record: &Record) -> bool {
    let known = app.cx.panel.effective.get(&record.id);
    record.ssh_alias.is_some() && !known.is_some_and(|r| r.as_ref().is_some_and(|e| e.read))
}

/// What `ssh` makes of the alias, asked because the person pressed for it: it runs `ssh -G`,
/// and with it any `Match exec` line of the file.
fn read_settings(app: &mut App, record: &Record) {
    if !unasked(app, record) {
        return;
    }
    if let (Some(alias), Some(source)) = (&record.ssh_alias, &record.source) {
        let n = super::requests::next();
        app.cx.panel.awaiting = Some((record.id.clone(), alias.clone(), n, true));
        // The one alias, which Core answers whole, its key files included.
        let params = json!({"path": source, "select": [alias]});
        let asked = super::requests::tag("panel", n);
        view::panel_launch_asked(app, IMPORT_DRY_RUN, params, asked);
    }
}

/// The view was asked for: what `connections.show` named is taken. Drafts stay.
pub(super) fn opened(app: &mut App) {
    let request = app.cx.request.clone();
    let panel = &mut app.cx.panel;
    panel.menu = None;
    panel.effective.clear();
    panel.awaiting = None;
    panel.unlocked.clear();
    panel.scroll = 0.0;
    panel.tab = request
        .and_then(|show| show.tab)
        .and_then(|tab| {
            TABS.iter()
                .position(|t| *t == tab || (tab == "settings" && *t == "details"))
        })
        .unwrap_or(OVERVIEW);
    sync(app);
}

/// The view is closing: a field that was left this way saves too.
pub(super) fn closed(app: &mut App) {
    app.cx.panel.menu = None;
    if let Some((host, field)) = app.cx.panel.active.take() {
        commit(app, &host, field);
    }
}

/// Drops what belongs to hosts that are gone: a draft, the field being typed in, the menu.
pub(super) fn forget_gone(app: &mut App, gone: &[String]) {
    let panel = &mut app.cx.panel;
    panel.drafts.drop_hosts(gone);
    if panel.active.as_ref().is_some_and(|(h, _)| gone.contains(h)) {
        panel.active = None;
        panel.stop = Stop::None;
    }
    if panel.shown.as_ref().is_some_and(|h| gone.contains(h)) {
        panel.stop = Stop::None;
        panel.menu = None;
    }
}

/// Saves what is typed in `field`, or says why not and keeps it.
fn commit(app: &mut App, host: &str, field: Field) {
    let Some(draft) = app.cx.panel.drafts.get(host, field) else {
        return;
    };
    // A refused value is not sent again until it is typed differently.
    if draft.error.is_some() {
        return;
    }
    let text = draft.text.clone();
    // Tags typed with commas are each their own, however they got there.
    if field == Field::Tags && text.contains(',') {
        let parts: Vec<&str> = text.split(',').collect();
        let caret = text[..app.cx.panel.edit.caret(&text)].chars().count();
        add_tags(app, host, &parts, "", caret);
        return;
    }
    let Some(record) = view::record(app, host).cloned() else {
        return;
    };
    match fields::check(&record, field, &text) {
        Check::Unchanged => {
            app.cx.panel.drafts.drop(host, field);
        }
        Check::Invalid(rule) => refuse(app, host, field, rule.to_owned()),
        Check::Send(mut params) => {
            params["host_id"] = json!(host);
            match view::panel_call(app, "host.edit", params) {
                Ok(reply) => {
                    saved_edit(app, host, &reply);
                    app.cx.panel.drafts.drop(host, field);
                    changed(app, host, field);
                }
                // Nothing refused it: it stays typed, and the next save sends it.
                Err(e) if e.code == "busy" => app.force_dirty = true,
                Err(e) => refuse(app, host, field, fields::refusal(&e.message)),
            }
        }
    }
}

/// Before anything connects to a host, tests it or goes to it: saves all that is typed for it.
/// False when something is not saved; nothing is then started, and that field has the keyboard.
pub(in crate::app) fn settle(app: &mut App, host: &str) -> bool {
    let typed = app.cx.panel.drafts.fields_of(host);
    if typed.is_empty() {
        return true;
    }
    if view::record(app, host).is_none() {
        view::reload(app);
    }
    for field in typed {
        commit(app, host, field);
    }
    let Some(field) = app.cx.panel.drafts.fields_of(host).first().copied() else {
        return true;
    };
    if app.overlay != Overlay::ConnectionsView || app.cx_selected_host().as_deref() != Some(host) {
        // This window only goes to its own field: Core is not asked to show anything.
        if let Some(show) = Show::parse(&json!({"view": "manage", "host_id": host})) {
            app.cx_show(show);
        }
    }
    // Where what was typed can be seen and changed: a host that follows the SSH config is
    // edited here from now, and the upload folder is under More options.
    app.cx.panel.unlocked.insert(host.to_owned());
    if field == Field::UploadDir {
        app.cx.panel.more = true;
    }
    switch_tab(app, SETTINGS);
    view::set_focus(app, Column::Panel);
    go(app, Stop::Field(field));
    let why = app.cx.panel.drafts.get(host, field);
    let why = why.and_then(|draft| draft.error.clone());
    let why = why.unwrap_or_else(|| "It is not saved.".to_owned());
    app.announce(format!("{}, invalid. {why}", field.label()));
    app.force_dirty = true;
    false
}

/// What of a host's row actions runs something on it or goes to it.
pub(in crate::app) fn runs_on_host(action: &str) -> bool {
    matches!(
        action,
        "remote.open_session" | "host.check" | "host.copy_to" | "host.copy_from"
    )
}

fn refuse(app: &mut App, host: &str, field: Field, why: String) {
    app.announce(format!("{}, invalid. {why}", field.label()));
    app.cx.panel.drafts.refuse(host, field, why);
    app.force_dirty = true;
}

/// A value was saved: read it back.
fn changed(app: &mut App, host: &str, field: Field) {
    view::reload(app);
    if field.of_the_connection()
        && view::hosts(app)
            .iter()
            .any(|h| h.id == host && !h.panes.is_empty())
    {
        app.cx.panel.applies.insert(host.to_owned());
    }
    app.force_dirty = true;
}

/// This window saved a change to the host's settings.
///
/// Core's reply carries the revision that undoes exactly this save; without one (the save changed
/// nothing) no undo is offered, and an older one is no longer this window's last save.
pub(super) fn saved_edit(app: &mut App, host: &str, reply: &Value) {
    app.cx.panel.saved = reply["undo_revision"]
        .as_u64()
        .map(|revision| (host.to_owned(), revision));
}

/// Cmd-Z: Core's shared undo of this window's last save of the host, at the revision that very
/// save created. Core refuses when anything newer changed, here or in another window, so nothing
/// else is ever undone or overwritten. False when this window has no such save for the host, so
/// the usual undo runs.
fn undo_last(app: &mut App, host: &str) -> bool {
    let Some((_, revision)) = app.cx.panel.saved.take_if(|(h, _)| h == host) else {
        return false;
    };
    let asked = json!({"expected_revision": revision});
    match view::panel_call(app, "edit.undo", asked) {
        Ok(_) => {
            view::reload(app);
            app.announce("Undid the last change to this host.".to_owned());
        }
        Err(e) if e.code == "conflict" || e.code == "edit_conflict" => app.announce(
            "Something else changed since, so this was not undone; use the Edit menu to review."
                .to_owned(),
        ),
        Err(e) => app.announce(crate::app::panels::plain(&e.message, 200)),
    }
    true
}

/// Whether this window saved the host's last edit, which Cmd-Z can then undo.
fn can_undo(app: &App, host: &str) -> bool {
    app.cx.panel.saved.as_ref().is_some_and(|(h, _)| h == host)
}

/// `host.edit` of one value chosen or switched, not typed.
fn set(app: &mut App, host: &str, field: Field, mut params: Value) {
    params["host_id"] = json!(host);
    app.cx.panel.drafts.drop(host, field);
    match view::panel_call(app, "host.edit", params) {
        Ok(reply) => {
            // Undoing a switch of agent forwarding could turn it on without its question.
            if field == Field::ForwardAgent {
                app.cx.panel.saved = None;
            } else {
                saved_edit(app, host, &reply);
            }
            changed(app, host, field);
        }
        Err(e) => {
            let why = fields::refusal(&e.message);
            app.cx.panel.drafts.set(host, field, String::new());
            refuse(app, host, field, why);
        }
    }
}

// ---------------------------------------------------------------- what the controls do

/// Whether a pane of the host is open.
fn open_pane(host: &Host) -> Option<&str> {
    host.panes.first().map(|p| p.pane.as_str())
}

fn connect(app: &mut App, host: &str, how: How) {
    view::connect_host(app, host, how);
}

fn switch_tab(app: &mut App, tab: usize) {
    app.cx.panel.tab = tab.min(TABS.len() - 1);
    app.cx.panel.scroll = 0.0;
    app.force_dirty = true;
}

/// The Upload flow of the host's row menu: its form, over the view.
fn upload(app: &mut App, host: &Host) {
    if !settle(app, &host.id) {
        return;
    }
    if host.panes.is_empty() {
        app.announce(NEED_PANE.to_owned());
        return;
    }
    let menu = menu::core_menu(app, host);
    let Some(at) = menu.items.iter().position(|i| i.action == "host.copy_to") else {
        return;
    };
    app.cx_keep_under();
    app.query.clear();
    app.pick = None;
    app.set_overlay(Overlay::Palette);
    app.run_row_item(&menu, at);
    app.force_dirty = true;
}

fn download(app: &mut App, host: &Host) {
    if !settle(app, &host.id) {
        return;
    }
    let Some(pane) = open_pane(host).map(str::to_owned) else {
        app.announce(NEED_PANE.to_owned());
        return;
    };
    app.cx_keep_under();
    app.open_download(&pane);
}

/// A card over the view whose first button, the default, does nothing.
fn card(app: &mut App, title: String, detail: &str, action: &str, params: Value, label: &str) {
    app.cx_keep_under();
    app.confirm = Some(Confirm {
        title,
        subject: String::new(),
        detail: detail.to_owned(),
        agents: None,
        action: action.to_owned(),
        params,
        label: label.to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(Rich {
            lead: detail.to_owned(),
            rows: Vec::new(),
            note: None,
            typed: None,
            review: None,
        }),
    });
    app.set_overlay(Overlay::Confirm);
    app.force_dirty = true;
}

fn remove(app: &mut App, host: &Host) {
    if !host.panes.is_empty() {
        app.announce(CLOSE_FIRST.to_owned());
        return;
    }
    // Undo puts the saved host back whole. What a removal ends for good (a connection, a
    // running forward, a grant that names the host, the protection of a production server) is
    // not silent: the question stays, and says what ends.
    let ends = removal_ends(app, &host.id);
    if !ends.is_empty() {
        let mut detail =
            String::from("Its saved forwards are removed too. Nothing on the host changes.");
        for line in &ends {
            detail.push(' ');
            detail.push_str(line);
        }
        card(
            app,
            format!("Remove {}?", host.label),
            &detail,
            "host.remove",
            json!({"host_id": host.id}),
            "Remove Host",
        );
        return;
    }
    match view::panel_call(app, "host.remove", json!({"host_id": host.id})) {
        Ok(reply) => {
            if let Some(revision) = reply["undo_revision"].as_u64() {
                app.offer_layout_undo(&host.label, revision);
            }
            view::reload(app);
            app.force_dirty = true;
        }
        Err(e) => app.failed("Couldn\u{2019}t remove the host", e.message),
    }
}

/// What removing saved host `id` ends for good, read fresh at the press (never from the list the
/// window drew earlier, which another window, an agent or the command line may have changed).
/// When anything cannot be read, or is not what is expected, the removal asks.
pub(in crate::app) fn removal_ends(app: &mut App, id: &str) -> Vec<String> {
    let mut ends = Vec::new();
    let unknown = "Seyal could not check what the server is doing.";
    let row = match view::panel_call(app, "host.list", json!({})) {
        Ok(list) => list
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["host_id"] == id))
            .cloned(),
        Err(_) => None,
    };
    let Some(row) = row else {
        return vec![unknown.to_owned()];
    };
    if row["environment_label"]["protected"] == true {
        ends.push("This is a protected server.".to_owned());
    }
    match row["state"].as_str() {
        Some("connected") => ends.push("Its connection closes.".to_owned()),
        // Nothing is open. A failed one only has a record of failing.
        Some("disconnected" | "failed" | "auth_failed") => {}
        _ => ends.push(unknown.to_owned()),
    }
    // An attempt being made, by this window or by anybody, is cancelled by removal.
    if row["connecting"] != false || app.conn.connecting.contains(id) {
        ends.push("A connection being made is cancelled.".to_owned());
    }
    if row["forwards_open"].as_u64() != Some(0) {
        ends.push("Its open forwards stop.".to_owned());
    }
    if app
        .panels
        .rows
        .iter()
        .any(|pane| pane.saved_host.as_ref().is_some_and(|host| host.id == id))
    {
        ends.push("Its open panes lose their connection.".to_owned());
    }
    match view::panel_call(app, "token.list", json!({})) {
        Ok(grants) => match grants.as_array() {
            Some(grants) => {
                let named = grants.iter().any(|g| {
                    g["hosts"]
                        .as_array()
                        .is_some_and(|hosts| hosts.iter().any(|h| h == id))
                });
                if named {
                    ends.push(
                        "An agent\u{2019}s access that names it ends, and Undo does not give it back."
                            .to_owned(),
                    );
                }
            }
            None => ends.push(unknown.to_owned()),
        },
        Err(_) => ends.push(unknown.to_owned()),
    }
    // A service that keeps no edit history cannot bring it back.
    if !app.service_keeps_undo() {
        ends.push("Undo is not available, so it cannot be brought back.".to_owned());
    }
    ends
}

fn forward_agent(app: &mut App, host: &Host, record: &Record) {
    if record.forward_agent {
        set(
            app,
            &host.id,
            Field::ForwardAgent,
            json!({"forward_agent": false}),
        );
        return;
    }
    card(
        app,
        format!("Forward your ssh agent to {}?", host.label),
        "Programs on the host can use your keys while you are connected.",
        FORWARD_AGENT,
        json!({"host_id": host.id}),
        "Forward Agent",
    );
}

/// A form or card of the panel was submitted.
pub(super) fn action(app: &mut App, name: &str, params: &Value) -> bool {
    let host = params["host_id"].as_str().unwrap_or("").to_owned();
    match name {
        FORWARD_AGENT => set(
            app,
            &host,
            Field::ForwardAgent,
            json!({"forward_agent": true}),
        ),
        NEW_GROUP => {
            let group = params["group"].as_str().map(str::trim).unwrap_or("");
            if !group.is_empty() {
                view::set_group(app, &host, Some(group));
            }
        }
        _ => return false,
    }
    app.force_dirty = true;
    true
}

/// `New group…`: one name, asked over the view.
fn ask_group(app: &mut App, host: &str) {
    use crate::app::form::{Control, Field as Asked, Form};
    let mut asked = Asked::new("group", "Group", Control::Text);
    asked.hint = Some("string".to_owned());
    let mut form = Form::new(NEW_GROUP, "New Group", "Set Group", vec![asked]);
    form.preset.insert("host_id".into(), json!(host));
    app.cx_keep_under();
    app.query.clear();
    app.pick = None;
    app.set_overlay(Overlay::Palette);
    app.form = Some(form);
    app.force_dirty = true;
}

fn open_file(app: &mut App, path: &str) {
    let mut url = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    #[cfg(test)]
    view::record_sent(app, "open_file", json!({"url": url}));
    #[cfg(not(test))]
    app.activate_link(&url);
}

fn test(app: &mut App, host: &str) {
    if !settle(app, host) {
        return;
    }
    app.cx_card(Card::Test {
        host_id: host.to_owned(),
    });
}

/// How many keys `sshkey.list` found that the pickers do not offer.
pub(super) fn keys_left(app: &App) -> usize {
    app.cx.panel.keys_left
}

/// The keys `sshkey.list` last answered with.
pub(super) fn keys(app: &App) -> &[KeyRow] {
    &app.cx.panel.keys
}

pub(super) fn replace_keys(app: &mut App, value: &Value) {
    (app.cx.panel.keys, app.cx.panel.keys_left) = fields::keys(value);
}

/// The keyboard goes to the Key field (`Use Another Key…`).
pub(super) fn focus_key(app: &mut App) {
    switch_tab(app, SETTINGS);
    view::set_focus(app, Column::Panel);
    go(app, Stop::Field(Field::Key));
    view::need_keys(app);
}

/// A slow read answered. True when it was the panel's alone.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    match name {
        IMPORT_DRY_RUN => {
            // The view's own dry run (its menu) asks for no path.
            let Some((host, alias, n, full)) = app.cx.panel.awaiting.clone() else {
                return false;
            };
            if !super::requests::answers(value, "panel", n) {
                return false;
            }
            // A service that answers the whole file for it, too large to send, is read in pages.
            if full
                && value["error"]["code"] == "too_large"
                && !super::config_pages::reading(app, "panel", n)
                && let Some(record) = view::record(app, &host)
                && let Some(source) = record.source.clone()
            {
                super::config_pages::start(app, "panel", n, Some(&source), Some(&alias), false);
                return true;
            }
            // The next page, when the alias is not on this one.
            let Some(value) = super::config_pages::whole(app, "panel", n, value) else {
                return true;
            };
            app.cx.panel.awaiting = None;
            // `None`: the settings could not be read, and the panel says so. Names that could
            // not be read say nothing: the file is still what decides.
            let found =
                fields::effective(&value, &alias).or_else(|| (!full).then(Default::default));
            app.cx.panel.effective.insert(host, found);
            // Another host chosen meanwhile is asked for now.
            if let Some((_, record)) = shown(app) {
                ask_settings(app, &record);
            }
            app.force_dirty = true;
            !view::awaiting_config(app)
        }
        _ => false,
    }
}

/// Activates the stop that has the keyboard (Enter, Space or a press).
fn activate(app: &mut App, stop: Stop) {
    let Some((host, record)) = shown(app) else {
        return;
    };
    match stop {
        Stop::Star => view::toggle_favorite(app, &host.id),
        Stop::Primary => {
            // Go to Pane names one open pane and reads no settings; only Connect does.
            if !host.panes.is_empty() {
                view::go_to_host_pane(app, &host.id);
            } else {
                read_settings(app, &record);
                connect(app, &host.id, How::Return);
            }
        }
        Stop::NewPane => {
            read_settings(app, &record);
            connect(
                app,
                &host.id,
                if host.panes.is_empty() {
                    How::Return
                } else {
                    How::NewTab
                },
            );
        }
        Stop::NewSplit => connect(app, &host.id, How::SplitRight),
        Stop::CopyFiles => upload(app, &host),
        Stop::Chevron => menu::open_split(app, &host),
        Stop::Upload => upload(app, &host),
        Stop::Download => download(app, &host),
        Stop::Dots => menu::open_host_menu(app, &host.id, None),
        Stop::Tabs => switch_tab(app, (tab_of(app) + 1) % TABS.len()),
        Stop::CardOpen => {
            if let Some(source) = &record.source {
                open_file(app, source);
            }
        }
        Stop::CardRead => read_settings(app, &record),
        Stop::CardEdit => {
            read_settings(app, &record);
            app.cx.panel.unlocked.insert(record.id);
            app.cx.panel.stop = Stop::Field(Field::User);
        }
        Stop::MoreOptions => app.cx.panel.more = !app.cx.panel.more,
        Stop::Test => {
            read_settings(app, &record);
            test(app, &host.id);
        }
        Stop::Remove => remove(app, &host),
        Stop::Field(field) => match field {
            Field::ForwardAgent => forward_agent(app, &host, &record),
            Field::IdentitiesOnly => set(
                app,
                &host.id,
                field,
                json!({"identities_only": !record.identities_only}),
            ),
            Field::Key | Field::Group | Field::Environment | Field::Through => {
                menu::open_pick(app, field);
            }
            Field::Address | Field::User | Field::Port | Field::Tags | Field::UploadDir => {
                commit(app, &record.id, field);
            }
        },
        Stop::Content | Stop::None => {}
    }
    app.force_dirty = true;
}

// ---------------------------------------------------------------- keys and text

/// Gives the panel the keyboard at one of its stops.
fn go(app: &mut App, stop: Stop) {
    app.cx.panel.stop = stop;
    draw::reveal(app);
}

/// Tab moved onto a stop: into a tab's controls it starts at their first, or their last.
fn arrive(app: &mut App, stop: Stop, back: bool) {
    go(app, stop);
    if stop == Stop::Content
        && let Some((host, tab)) = shown_tab(app)
    {
        pages::host_tab_enter(app, &host, tab, back);
    }
}

/// Tab came to the panel from the view.
pub(super) fn entered(app: &mut App, back: bool) {
    let all = stops(app);
    let stop = if back { all.last() } else { all.first() };
    arrive(app, stop.copied().unwrap_or_default(), back);
}

/// The saved settings tab, for the tests that are about the fields.
#[cfg(test)]
pub(in crate::app) fn show_settings(app: &mut App) {
    switch_tab(app, SETTINGS);
}

/// ⌘I: the panel's Address (or the first thing that can be edited).
pub(super) fn focus_address(app: &mut App) {
    switch_tab(app, SETTINGS);
    let all = stops(app);
    let address = Stop::Field(Field::Address);
    let stop = if all.contains(&address) {
        Some(address)
    } else {
        all.first().copied()
    };
    go(app, stop.unwrap_or_default());
}

/// Whether one of the panel's menus is open; it then has the keyboard and the pointer.
pub(super) fn menu_open(app: &App) -> bool {
    app.cx.panel.menu.is_some()
}

/// A key while the panel has the keyboard, or its menu is open. False leaves it to the view.
pub(super) fn key(app: &mut App, key: &WinitKey) -> bool {
    if app.cx.panel.menu.is_some() && !menu::filters(app) {
        return menu::key(app, key);
    }
    let Some((host, record)) = shown(app) else {
        return false;
    };
    let mods = app.modifiers;
    let chorded = mods.control_key() || mods.super_key();
    let primary = if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.control_key()
    };
    let all = stops(app);
    let stop = app.cx.panel.stop;
    let at = all.iter().position(|s| *s == stop);
    let field = match stop {
        Stop::Field(field) if field.typed() && at.is_some() => Some(field),
        _ => None,
    };
    // The chord that undoes the last saved edit, when nothing is waiting to be saved in the
    // field that has the keyboard.
    if primary
        && !mods.shift_key()
        && !mods.alt_key()
        && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("z"))
        && app.cx.panel.menu.is_none()
        && field.is_none_or(|f| app.cx.panel.drafts.get(&record.id, f).is_none())
        && undo_last(app, &record.id)
    {
        app.force_dirty = true;
        return true;
    }
    // A tab's controls (and a menu one of them opened) take their keys first.
    if stop == Stop::Content
        && !chorded
        && let Some((id, tab)) = shown_tab(app)
        && pages::host_tab_key(app, &id, tab, key)
    {
        app.force_dirty = true;
        return true;
    }
    if let Some(field) = field {
        let mut value = text_of(app, &record, field);
        if value.is_empty() && field.adds() && *key == WinitKey::Named(NamedKey::Backspace) {
            if !app.cx.held_key {
                remove_last(app, &record, field);
            }
            app.force_dirty = true;
            return true;
        }
        let selected = Line {
            text: &value,
            edit: &app.cx.panel.edit,
            preedit: None,
        }
        .selected();
        if let Some(command) = app.line_key(key, selected) {
            match command {
                LineKey::Paste(text) => app.cx_text(&text),
                LineKey::Edit(command) => {
                    let before = value.clone();
                    let panel = &mut app.cx.panel;
                    panel.edit.apply(&mut value, command, 4 * fields::FIELD_MAX);
                    if before != value {
                        typed(app, &record, field, value);
                        if menu::filters(app) {
                            menu::open_suggestions(app);
                        }
                    }
                }
                LineKey::Consumed => {}
            }
            app.force_dirty = true;
            return true;
        }
    }
    if app.cx.panel.menu.is_some() {
        return menu::key(app, key);
    }
    let WinitKey::Named(named) = key else {
        return false;
    };
    match named {
        NamedKey::Tab => {
            let back = mods.shift_key();
            let next = match at {
                Some(at) if back => at.checked_sub(1),
                Some(at) => Some(at + 1).filter(|i| *i < all.len()),
                None => Some(0),
            };
            // Past either end the view's own columns take over.
            let Some(next) = next.and_then(|i| all.get(i)) else {
                return false;
            };
            arrive(app, *next, back);
        }
        NamedKey::Enter if primary => connect(app, &host.id, How::NewTab),
        NamedKey::Enter if mods.alt_key() => connect(app, &host.id, How::SplitRight),
        NamedKey::Enter => match field {
            Some(Field::Through) => {
                if app
                    .cx
                    .panel
                    .drafts
                    .get(&record.id, Field::Through)
                    .is_some()
                {
                    commit(app, &record.id, Field::Through);
                } else {
                    menu::open_pick(app, Field::Through);
                }
            }
            Some(field) => commit(app, &record.id, field),
            None => activate(app, stop),
        },
        NamedKey::Space if field.is_some() || chorded => return false,
        NamedKey::Space => activate(app, stop),
        NamedKey::Escape => {
            let dropped = matches!(stop, Stop::Field(f) if app.cx.panel.drafts.drop(&record.id, f));
            if !dropped {
                return false;
            }
            let saved = field.map_or_else(String::new, |f| record.saved(f));
            app.cx.panel.reset_editor(&saved, saved.chars().count());
        }
        NamedKey::ArrowLeft | NamedKey::ArrowRight if stop == Stop::Tabs => {
            let tab = tab_of(app);
            switch_tab(
                app,
                if *named == NamedKey::ArrowRight {
                    tab + 1
                } else {
                    tab.saturating_sub(1)
                },
            );
        }
        NamedKey::ArrowDown | NamedKey::ArrowUp => match stop {
            Stop::Field(f @ (Field::Key | Field::Group | Field::Environment | Field::Through)) => {
                menu::open_pick(app, f)
            }
            _ => draw::scroll_by(
                app,
                if *named == NamedKey::ArrowDown {
                    40.0
                } else {
                    -40.0
                },
            ),
        },
        _ => return false,
    }
    app.force_dirty = true;
    true
}

/// Backspace in an empty field that adds removes the last saved item.
fn remove_last(app: &mut App, record: &Record, field: Field) {
    let params = match field {
        Field::Tags if !record.tags.is_empty() => {
            json!({"tags": record.tags[..record.tags.len() - 1]})
        }
        Field::Through if !record.hops().is_empty() => {
            let hops = record.hops();
            let rest = hops[..hops.len() - 1].join(",");
            let value = (!rest.is_empty()).then_some(rest);
            json!({"proxy_jump": value})
        }
        _ => return,
    };
    set(app, &record.id, field, params);
}

/// What the field now holds. Back at the saved value there is no draft.
fn typed(app: &mut App, record: &Record, field: Field, text: String) {
    let same = if field.adds() {
        text.is_empty()
    } else {
        text == record.saved(field)
    };
    if same {
        app.cx.panel.drafts.drop(&record.id, field);
    } else {
        app.cx.panel.drafts.set(&record.id, field, text);
    }
}

/// Typed text, a commit of an input method, or a paste. False when no field of the panel takes
/// it.
pub(super) fn text(app: &mut App, line: &str) -> bool {
    if app.cx.panel.menu.is_some() && !menu::filters(app) {
        return true;
    }
    let Some((host, field)) = typing(app) else {
        // With the keyboard on another control, typing is not a search: that would take the
        // host, and this panel, away.
        return view::focus(app) == Column::Panel && shown(app).is_some();
    };
    let Some(record) = view::record(app, &host).cloned() else {
        return false;
    };
    if line.is_empty() {
        return true;
    }
    let mut whole = text_of(app, &record, field);
    let panel = &mut app.cx.panel;
    if !panel.edit.insert_chars(&mut whole, line, fields::FIELD_MAX) {
        view::report(app, fields::field_length());
        return true;
    }
    if field == Field::Tags && whole.contains(',') {
        // A comma adds what is before it, as Return does.
        let mut parts: Vec<&str> = whole.split(',').collect();
        let rest = parts.pop().unwrap_or("");
        let caret = whole[..panel.edit.caret(&whole)].chars().count();
        add_tags(app, &host, &parts, rest, caret);
    } else {
        typed(app, &record, field, whole);
        if field == Field::Through {
            menu::open_suggestions(app);
        }
    }
    app.force_dirty = true;
    true
}

/// Adds `parts` as tags one by one, then keeps `rest` as typed. At the first one that is not
/// added, it and all after it stay typed, with why.
fn add_tags(app: &mut App, host: &str, parts: &[&str], rest: &str, caret: usize) {
    let field = Field::Tags;
    // Where the caret was in the whole line: it stays on the same text.
    let before = |at: usize| -> usize { parts[..at].iter().map(|p| p.chars().count() + 1).sum() };
    for (at, part) in parts.iter().enumerate() {
        let Some(record) = view::record(app, host).cloned() else {
            return;
        };
        typed(app, &record, field, (*part).to_owned());
        commit(app, host, field);
        let Some(draft) = app.cx.panel.drafts.get(host, field) else {
            continue;
        };
        let why = draft.error.clone();
        let mut left = parts[at..].join(",");
        if !rest.is_empty() {
            left = format!("{left},{rest}");
        }
        app.cx
            .panel
            .reset_editor(&left, caret.saturating_sub(before(at)));
        app.cx.panel.drafts.set(host, field, left);
        if let Some(why) = why {
            app.cx.panel.drafts.refuse(host, field, why);
        }
        return;
    }
    if let Some(record) = view::record(app, host).cloned() {
        let kept = caret.saturating_sub(before(parts.len()));
        app.cx.panel.reset_editor(rest, kept);
        typed(app, &record, field, rest.to_owned());
    }
}

// ---------------------------------------------------------------- pointer

/// A press, before the view handles it: true when the panel's open menu took it.
pub(super) fn click_menu(app: &mut App, point: [f32; 2]) -> bool {
    if app.cx.panel.menu.is_none() {
        return false;
    }
    menu::click(app, point);
    true
}

/// A press inside the panel.
pub(super) fn click(app: &mut App, point: [f32; 2]) {
    if shown(app).is_none() {
        return;
    }
    if let Some((host, tab)) = shown_tab(app)
        && draw::in_body(app, &host, point)
        && pages::host_tab_click(app, &host, tab, point)
    {
        app.cx.panel.stop = Stop::Content;
        return;
    }
    let Some((stop, tab)) = draw::stop_at(app, point) else {
        app.cx.panel.stop = Stop::None;
        return;
    };
    app.cx.panel.stop = stop;
    if stop == Stop::Tabs {
        switch_tab(app, tab);
        return;
    }
    match stop {
        // A press in a typed field only places the keyboard there.
        Stop::Field(field) if field.typed() => {
            let through = field == Field::Through;
            if let Some((_, record)) = shown(app)
                && let Some((rect, face)) = draw::text_area(app, stop)
            {
                let mut value = text_of(app, &record, field);
                let active = app
                    .cx
                    .panel
                    .active
                    .as_ref()
                    .is_some_and(|(id, f)| *id == record.id && *f == field);
                if !active {
                    sync(app);
                }
                let panel = &mut app.cx.panel;
                let line = Line {
                    text: &value,
                    edit: &panel.edit,
                    preedit: active.then_some(&app.preedit),
                };
                let at = line.hit_face(rect, face, point[0]);
                let extend = active && app.modifiers.shift_key();
                panel
                    .edit
                    .with_editor(&mut value, false, 4 * fields::FIELD_MAX, |e| {
                        e.point(at, false, extend)
                    });
                app.force_dirty = true;
            }
            if through {
                activate(app, stop);
            }
        }
        _ => activate(app, stop),
    }
}

pub(super) fn hover(app: &mut App) {
    menu::hover(app);
}

/// The wheel over the panel. True when it was the panel's.
pub(super) fn wheel(app: &mut App, delta: MouseScrollDelta) -> bool {
    if app.cx.panel.menu.is_some() {
        menu::wheel(app, delta);
        return true;
    }
    let point = app.logical_pointer();
    if !view::panel_rect(app).is_some_and(|r| contains(r, point)) {
        return false;
    }
    let by = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale,
    };
    if shown_tab(app).is_none() {
        draw::scroll_by(app, by);
        draw::keep_stop_in_view(app);
    } else {
        pages::host_tab_wheel(app, delta);
    }
    true
}

/// Draws the panel into `rect`.
pub(super) fn draw(app: &App, scene: &mut UiScene, rect: UiRect) {
    draw::draw(app, scene, rect);
}

/// Draws the panel's open menu, over everything of the view.
pub(super) fn draw_menu(app: &App, scene: &mut UiScene, view: UiRect) {
    menu::paint(app, scene, view);
}

/// The wheel table's look at the panel and New Host: the control with the keyboard if it is out
/// of sight, and everything a press could have changed.
#[cfg(test)]
pub(in crate::app::cx) fn press_probe(app: &App) -> (Option<String>, String) {
    let hidden = if super::cards::new_host::shown(app) {
        super::cards::new_host::out_of_sight(app).map(|c| format!("{c:?}"))
    } else {
        draw::out_of_sight(app).map(|s| format!("{s:?}"))
    };
    let changed = format!(
        "{} {} {} {} {} {} {}",
        crate::app::cx::view::tests::sent(app).len(),
        app.overlay == Overlay::Confirm,
        app.cx.panel.menu.is_some(),
        app.cx.sheets.picker.is_some(),
        app.cx.panel.more,
        super::cards::new_host::unfolded(app),
        app.cx.panel.unlocked.len(),
    );
    (hidden, changed)
}

/// The control with the keyboard, for the wheel table.
#[cfg(test)]
pub(in crate::app::cx) fn control_name(app: &App) -> String {
    format!("{:?} {:?}", app.cx.sheets.focus, app.cx.panel.stop)
}

#[cfg(test)]
pub(in crate::app::cx) fn unfold_new_host(app: &mut App) {
    super::cards::new_host::unfold(app);
}
