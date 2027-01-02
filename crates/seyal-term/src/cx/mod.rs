//! Connections: Quick Connect (a card over the window) and the Connections view (which covers
//! the pane area), and the hooks their parts fill. Both open only when Core agrees to
//! `connections.show`, whoever asked. While either is open, or a menu of a pane's host chip, nothing typed, pasted, dropped,
//! clicked or scrolled reaches a terminal pane. The window's files call into this module once
//! each; what a part does lives in its own file here.

use std::{path::Path, time::Instant};

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::{App, Overlay, keyboard::KeyInput, keys, panels};
use crate::app::gpu::{UiRect, UiScene};
use crate::app::scene::{Geometry, contains};

#[path = "a11y_ids.rs"]
mod a11y_ids;
#[path = "cards.rs"]
pub(super) mod cards;
#[path = "chip_menu.rs"]
pub(super) mod chip_menu;
#[path = "chip_rect.rs"]
mod chip_rect;
#[path = "config_pages.rs"]
mod config_pages;
#[path = "forward_form.rs"]
pub(super) mod forward_form;
#[path = "hosts.rs"]
pub(super) mod hosts;
#[path = "kube_page.rs"]
pub(super) mod kube_page;
#[path = "pages.rs"]
pub(super) mod pages;
#[path = "panel.rs"]
pub(super) mod panel;
pub(super) mod queued;
#[path = "quick.rs"]
pub(super) mod quick;
#[path = "recovery.rs"]
pub(super) mod recovery;
#[path = "requests.rs"]
pub(in crate::app) mod requests;
mod reuse;
#[path = "scopes.rs"]
pub(super) mod scopes;
#[path = "script.rs"]
#[cfg(feature = "embedded")]
mod script;
#[path = "view.rs"]
pub(super) mod view;

#[cfg(test)]
#[path = "guard_tests.rs"]
mod guard_tests;
#[cfg(test)]
#[path = "sweep_tests.rs"]
mod sweep_tests;

/// The accessibility ids of the two overlays and the chip menu; each takes its own block.
pub(super) const A11Y_CX: u64 = 0x7900_0000;
pub(super) const A11Y_QUICK: u64 = A11Y_CX;
pub(super) const A11Y_VIEW: u64 = A11Y_CX + 0x10_0000;
/// Ids from here to the end of the range belong to a chip menu and to recovery cards.
pub(super) const A11Y_CHIP_MENU: u64 = A11Y_CX + 0x20_0000;
pub(super) const A11Y_RECOVERY: u64 = A11Y_CX + 0x30_0000;

/// Core's check of a connection: a local `ssh -O check`, which opens none.
pub(super) const STATUS: &str = "host.status";

/// How soon a list that could not be read is read again.
pub(super) const READ_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// What a list says when Core did not answer it: never an empty list in its place.
pub(super) fn unread(what: &str, error: &seyal_protocol::ErrorBody) -> String {
    format!(
        "Could not read {what}: {}",
        panels::plain(&error.message, 200)
    )
}

/// The hosts that look connected, to be checked again when their list opens.
pub(super) fn connected(hosts: &[hosts::Host]) -> Vec<String> {
    hosts
        .iter()
        .filter(|h| h.state == super::connections::Link::Connected)
        .map(|h| h.id.clone())
        .collect()
}

/// Longest text taken from a `connections.show` event or typed into a field.
pub(super) const TEXT_MAX: usize = 256;
/// The most bytes of a line that can be run: Core's own limit (`ssh_text::MAX_TEXT`). Past it a
/// field says so, and nothing runs or saves until it is shortened.
pub(super) const RUN_MAX: usize = 4096;
/// The most a field of such a line takes in; an insert past it is refused whole, so that nothing
/// is ever cut to fit.
pub(super) const HOLD_MAX: usize = 16 * RUN_MAX;
pub(super) const TOO_LONG: &str = "Too long: shorten it to 4096 bytes or less to run or save it.";
/// An insert a field with a limit of its own refused.
const HOLD_LENGTH: &str = "This field takes at most 65,536 bytes. Nothing was added.";
pub(super) const NOT_ADDED: &str = "Too long for this field. Nothing was added.";

/// Whether `text` is too long to be run.
pub(super) fn over(text: &str) -> bool {
    text.len() > RUN_MAX
}

/// Whether an accessibility panel is one that holds the keyboard while it is up.
pub(super) fn owns(panel: u64) -> bool {
    (A11Y_CX..A11Y_CX + 0x30_0000).contains(&panel)
        || panels::review_view::view_owns(panel)
        || super::output_view::owns(panel)
}

/// Everything the two overlays and the pane hooks remember (`App::cx`).
#[derive(Default)]
pub(super) struct State {
    pub quick: quick::State,
    /// The launches not answered yet: one per action and target (`rules`).
    pub once: crate::app::rules::Once,
    /// The key being handled is a repeat of a held one: a held Backspace empties a field and
    /// removes nothing more.
    pub held_key: bool,
    /// The connects launched, so that a disconnect also stops one still queued.
    pub connects: queued::Connects,
    pub view: view::State,
    pub pages: pages::State,
    pub kube: kube_page::State,
    pub chip: chip_menu::State,
    pub recovery: recovery::State,
    /// The card last asked for with `cx_card`.
    pub card: Option<cards::Card>,
    /// The cards, the New Host form and the SSH config pages.
    pub sheets: cards::State,
    pub panel: panel::State,
    /// The dry runs of the SSH config still being read.
    config_reads: config_pages::Reads,
    /// What each node of these surfaces stands for.
    pub ids: a11y_ids::Book,
    /// What `connections.show` asked for, while the overlay it opened is up.
    pub request: Option<Show>,
    /// Shows this window already applied from Core's reply; their events are still to come.
    applied: Vec<(Show, Instant)>,
    /// A dialog the Connections view opened is up: the view stays under it and takes its place
    /// when the dialog closes.
    under: Option<Overlay>,
    /// The running service did not know `connections.show`.
    pub older: bool,
}

/// Said where the running service does not know something this window asks.
pub(in crate::app) const OLDER_SERVICE: &str = "The running Seyal service is older than this \
    window. Saved hosts work. Quit Seyal and its service to update it; that ends its shells.";
/// [`OLDER_SERVICE`] as it is drawn.
pub(super) const OLDER_LINES: [&str; 2] = [
    "The running Seyal service is older than this window. Saved hosts work.",
    "Quit Seyal and its service to update it; that ends its shells.",
];

/// What the window asks that a service older than it does not know.
const NEWER: [&str; 8] = [
    "connections.show",
    "host.known_hosts_path",
    "host.read_address",
    "host.rename_group",
    "host.typed_list",
    "host.typed_remove",
    "remote.open_typed",
    "remote.reopen_session",
];

/// The words for `code` from a service that lacks `action`.
pub(in crate::app) fn older_words(action: &str, code: &str) -> Option<&'static str> {
    (code == "unknown_method" && NEWER.contains(&action)).then_some(OLDER_SERVICE)
}

/// A reply as this window takes it: what an older service lacks is answered at once. It
/// remembers no typed hosts; anything else it cannot do says why.
pub(super) fn from_service(
    action: &str,
    reply: crate::app::backend::CallResult,
) -> crate::app::backend::CallResult {
    match reply {
        Err(e) if older_words(action, &e.code).is_some() => match action {
            "host.typed_list" => Ok(serde_json::json!({"hosts": []})),
            _ => Err(seyal_protocol::ErrorBody::new(&e.code, OLDER_SERVICE)),
        },
        reply => reply,
    }
}

/// How long an event may trail the reply it belongs to.
const EVENT_LAG: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Quick,
    Manage,
}

/// The payload of a `connections.show` event. It comes over the wire, so every string is bounded
/// and made printable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Show {
    pub view: View,
    pub host_id: Option<String>,
    pub page: Option<String>,
    pub tab: Option<String>,
    pub group: Option<String>,
    pub new_host: bool,
    pub text: Option<String>,
    /// Why the text for a field was not taken.
    pub refused: Option<&'static str>,
}

/// `text` as the one line a field takes, else why it is not taken.
fn exact_line(text: &str) -> Result<String, &'static str> {
    let line = super::form::connection_line(text)?;
    if line.len() > HOLD_MAX {
        return Err(HOLD_LENGTH);
    }
    Ok(line)
}

impl Show {
    pub(super) fn parse(data: &Value) -> Option<Show> {
        let view = match data["view"].as_str()? {
            "quick" => View::Quick,
            "manage" => View::Manage,
            _ => return None,
        };
        let text = |key: &str| {
            data[key]
                .as_str()
                .map(|value| panels::plain(value, TEXT_MAX))
                .filter(|value| !value.is_empty())
        };
        // Text that goes into a field, a search too, is taken as it is or not at all: Return
        // there can open or run something.
        let new_host = data["new_host"] == true;
        let given = data["text"].as_str().filter(|value| !value.is_empty());
        let (words, refused) = match given.map(exact_line) {
            None => (None, None),
            Some(Ok(line)) => (Some(line), None),
            Some(Err(why)) => (None, Some(why)),
        };
        Some(Show {
            refused,
            view,
            host_id: text("host_id"),
            page: text("page"),
            tab: text("tab"),
            group: text("group"),
            new_host,
            text: words.filter(|value| !value.is_empty()),
        })
    }
}

impl Show {
    /// The same request. The text is left out: this window keeps it from Core ([`App::cx_ask`]),
    /// so the event that comes back has none.
    fn same(&self, other: &Show) -> bool {
        let blind = |s: &Show| Show {
            text: None,
            refused: None,
            ..s.clone()
        };
        blind(self) == blind(other)
    }
}

impl View {
    fn overlay(self) -> Overlay {
        match self {
            View::Quick => Overlay::QuickConnect,
            View::Manage => Overlay::ConnectionsView,
        }
    }
}

/// How much room the Connections view has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    Full,
    /// Under 1100 pt.
    Medium,
    /// Under 640 pt.
    Narrow,
}

pub(super) fn width_of(view: UiRect) -> Width {
    match view[2] {
        w if w < 640.0 => Width::Narrow,
        w if w < 1100.0 => Width::Medium,
        _ => Width::Full,
    }
}

/// The most room the Quick Connect card may take: 720 pt wide, hung where the palette hangs.
pub(super) fn quick_rect(width: f32, height: f32) -> UiRect {
    const MARGIN: f32 = 16.0;
    const TOP: f32 = 74.0;
    let w = (width - 2.0 * MARGIN).clamp(0.0, 720.0);
    let top = TOP.min((height * 0.1).max(12.0));
    [(width - w) * 0.5, top, w, (height - top - 12.0).max(0.0)]
}

/// Everything right of the sidebar, left of the right panel and as high as the panes reach:
/// under the title bar, or the whole height when the sidebar holds the window controls.
pub(super) fn pane_area(geometry: &Geometry, width: f32, height: f32) -> UiRect {
    let left = geometry.left_panel.map_or(0.0, |r| r[0] + r[2]);
    let right = geometry.right_panel.map_or(width, |r| r[0]);
    let top = geometry.workspace[1].min(height);
    [left, top, (right - left).max(0.0), height - top]
}

/// Where the Connections view sits.
pub(super) fn view_rect(app: &App, width: f32, height: f32) -> UiRect {
    const GAP: f32 = 8.0;
    let [x, y, w, h] = pane_area(&app.geometry(), width, height);
    // Without a title bar the panes' own gap is above them: the view starts level with them.
    let top = if y < GAP { GAP } else { y + GAP };
    [
        x + GAP,
        top,
        (w - 2.0 * GAP).max(0.0),
        (y + h - top - GAP).max(0.0),
    ]
}

fn closing(app: &App) -> bool {
    matches!(app.popover_transition, Some((_, false)))
}

impl App {
    /// Whether one of these overlays, or a chip menu, takes the input now.
    pub(super) fn cx_open(&self) -> bool {
        match self.overlay {
            Overlay::QuickConnect | Overlay::Workflows => !closing(self),
            Overlay::ConnectionsView | Overlay::ReviewView | Overlay::OutputView => true,
            Overlay::None => self.chip_menu_open(),
            _ => false,
        }
    }

    /// Whether this module draws the overlay layer (also while Quick Connect fades out).
    pub(super) fn cx_draws(&self) -> bool {
        matches!(
            self.overlay,
            Overlay::QuickConnect
                | Overlay::ConnectionsView
                | Overlay::ReviewView
                | Overlay::Workflows
                | Overlay::OutputView
        ) || self.cx_open()
    }

    /// The key or command for one of the two: asks Core to show it, or closes it when it is up.
    pub(super) fn cx_request(&mut self, view: View) {
        if self.overlay == view.overlay() && !closing(self) {
            self.cx_close();
            return;
        }
        let view = match view {
            View::Quick => "quick",
            View::Manage => "manage",
        };
        self.cx_ask(json!({"view": view}));
    }

    /// Asks Core to show something (`connections.show`) and shows it once Core agrees; a refusal
    /// is shown as any failed action is. It does not wait for the event: what is typed right
    /// after the chord would go to the pane until the event came.
    pub(super) fn cx_ask(&mut self, params: Value) {
        // What this window prefills stays in it: Core's event reaches every reader, and a pasted
        // line can hold more than a search or an address.
        let mut sent = params.clone();
        if let Some(sent) = sent.as_object_mut() {
            sent.remove("text");
        }
        let reply = self.rt.call("connections.show", sent);
        self.cx_asked(params, reply);
    }

    /// Core's reply to `connections.show`. A service older than this window does not know it:
    /// the view then opens all the same, for what that service can do.
    pub(super) fn cx_asked(&mut self, params: Value, reply: crate::app::backend::CallResult) {
        let older = matches!(&reply, Err(e) if e.code == "unknown_method");
        match reply
            .map(drop)
            .or_else(|e| if older { Ok(()) } else { Err(e) })
        {
            Ok(()) => {
                self.cx.older = older;
                self.result = None;
                if let Some(show) = Show::parse(&params) {
                    self.cx.applied.retain(|(_, at)| at.elapsed() < EVENT_LAG);
                    self.cx.applied.push((show.clone(), Instant::now()));
                    self.cx_show(show);
                }
            }
            Err(e) => self.fail("connections.show", &e.code, &e.message),
        }
        self.force_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Lets a dialog the Connections or review view is about to open (a confirmation, a form)
    /// sit over the view instead of replacing it. Call it right before the dialog opens.
    pub(super) fn cx_keep_under(&mut self) {
        self.cx.under = matches!(self.overlay, Overlay::ConnectionsView | Overlay::ReviewView)
            .then_some(self.overlay);
    }

    /// The Connections view shows under the dialog that is up.
    pub(super) fn cx_is_under(&self) -> bool {
        self.cx.under == Some(Overlay::ConnectionsView)
            && !matches!(self.overlay, Overlay::None | Overlay::ConnectionsView)
    }

    /// The review view shows under the dialog that is up.
    pub(super) fn cx_review_is_under(&self) -> bool {
        self.cx.under == Some(Overlay::ReviewView)
            && !matches!(self.overlay, Overlay::None | Overlay::ReviewView)
    }

    /// Draws the view that shows under the dialog that is up, if any.
    pub(super) fn cx_draw_under(&self, scene: &mut UiScene, width: f32, height: f32) {
        if self.cx_is_under() {
            view::draw(self, scene, width, height);
        } else if self.cx_review_is_under() {
            self.review_view_draw(scene, width, height);
        }
    }

    /// The overlay is changing to `next`: the one to show instead, when the view was kept.
    pub(super) fn cx_leaving(&mut self, next: Overlay) -> Overlay {
        if self.overlay == Overlay::OutputView {
            self.commands.output = None;
        }
        if self.overlay == Overlay::Workflows && next != Overlay::Workflows {
            self.workflows_left();
        }
        if matches!(self.overlay, Overlay::ConnectionsView | Overlay::ReviewView) {
            let dialog = matches!(next, Overlay::Confirm | Overlay::Palette | Overlay::Paste);
            if !(self.cx.under == Some(self.overlay) && dialog) {
                self.cx.under = None;
                if self.overlay == Overlay::ConnectionsView {
                    self.cx_closed();
                }
            }
        } else if self.overlay == Overlay::QuickConnect {
            self.cx_closed();
        } else if let Some(view) = self.cx.under {
            if next == Overlay::None {
                self.cx.under = None;
                return view;
            }
            if !matches!(next, Overlay::Confirm | Overlay::Palette) {
                self.cx.under = None;
                if view == Overlay::ConnectionsView {
                    self.cx_closed();
                }
            }
        }
        next
    }

    /// The wheel over the palette moves the selection by whole rows, which scrolls its list.
    fn palette_wheel(&mut self, delta: MouseScrollDelta) {
        let travel = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * super::kit::ROW_TWO_LINE,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.scale,
        };
        if !travel.is_finite() {
            return;
        }
        self.scopes.wheel += travel;
        let steps = (self.scopes.wheel / super::kit::ROW_TWO_LINE).trunc();
        self.scopes.wheel -= steps * super::kit::ROW_TWO_LINE;
        for _ in 0..(steps.abs() as usize).min(self.filtered.len()) {
            self.selected = super::palette_rows::step_selection(
                &self.filtered,
                self.selected,
                steps.signum() as isize,
            );
        }
        self.force_dirty = true;
    }

    /// Work that waits for a moment: an address to read again, a list that could not be read.
    /// Returns when to be woken next.
    pub(super) fn cx_tick(&mut self, now: Instant) -> Option<Instant> {
        [
            quick::tick(self, now),
            pages::tick(self, now),
            view::tick(self, now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// One Core event.
    pub(super) fn cx_event(&mut self, event: &Value) {
        self.workflows_event(event);
        if event["replayed"] == true {
            return;
        }
        if event["kind"] == "config.reloaded" {
            self.scopes_config_reloaded();
        }
        // The config file the alias rows come from: set here, elsewhere, or possibly missed.
        let data = &event["data"];
        let named = |key: &Value| key == "remote.ssh_config_path";
        if event["kind"] == crate::app::backend::GAP_KIND
            || event["kind"] == "config.reloaded"
            || event["kind"] == "settings.changed"
                && (named(&data["key"])
                    || data["keys"].as_array().is_some_and(|k| k.iter().any(named)))
        {
            quick::config_moved(self);
        }
        if event["kind"]
            .as_str()
            .is_some_and(|k| k.starts_with("host."))
        {
            quick::hosts_changed(self, event);
        }
        view::core_event(self, event);
        pages::core_event(self, event);
        if event["kind"] != "connections.show" {
            return;
        }
        let show = Show::parse(&event["data"]);
        if let Some(at) = self.cx.applied.iter().position(|(done, at)| {
            show.as_ref().is_some_and(|s| done.same(s)) && at.elapsed() < EVENT_LAG
        }) {
            self.cx.applied.remove(at);
            return;
        }
        // Only the window in front; a capture has no focus to give.
        if !(self.window_focused || self.snapshot_mode) {
            return;
        }
        if let Some(show) = show {
            self.cx_show(show);
        }
    }

    pub(super) fn cx_show(&mut self, show: Show) {
        // A dialog that waits for an answer is not replaced from outside.
        if matches!(
            self.overlay,
            Overlay::Quit | Overlay::Confirm | Overlay::Paste | Overlay::Settings
        ) {
            return;
        }
        self.cx_let_go();
        let target = show.view.overlay();
        if closing(self) {
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
        let view = show.view;
        let refused = show.refused;
        // Leaving the other overlay forgets its request, so the new one is stored after.
        self.set_overlay(target);
        self.cx.request = Some(show);
        match view {
            View::Quick => quick::opened(self),
            View::Manage => view::opened(self),
        }
        if let Some(why) = refused {
            match view {
                View::Quick => quick::refuse(self, why),
                View::Manage => cards::refuse(self, why),
            }
            self.announce(why.to_owned());
            if self
                .cx
                .request
                .as_ref()
                .is_some_and(|r| r.page.as_deref() == Some("kubernetes"))
            {
                // No context is chosen in its place: say why it is empty.
                self.confirm(format!("No context chosen: {why}"));
            }
        }
        self.force_dirty = true;
    }

    /// Ends what the pointer and the keyboard were doing in the panes before an overlay covers
    /// them. A program that was told of a press is told of its release.
    pub(super) fn cx_let_go(&mut self) {
        self.review_drag_cancel();
        self.composer_release();
        if let Some((session, button)) = self.mouse_drag.take()
            && let Some((x, y)) = self.pointer_cell_for_session(&session)
        {
            let event =
                json!({"action":"Release","button":button,"x":x,"y":y,"mods":self.mouse_mods()});
            self.terminal_input("session.mouse", json!({"session":session,"event":event}));
        }
        self.selecting = None;
        if let Some(session) = self.selection_to_finish.take() {
            let _ = self
                .rt
                .call("session.select_end", json!({"session":session}));
        }
        self.click_to_move = None;
        self.pane_drag = None;
        self.drop_preview = None;
        self.content_drag = false;
        self.pending_link = None;
        self.resize_drag = None;
        self.resize_preview = None;
        self.float_drag = None;
        self.tab_drag = None;
        if self.overlay == Overlay::Find {
            self.close_find();
        }
        if self.renaming_sidebar_item() {
            self.finish_workspace_rename(false);
        }
        self.chip_menu_close();
        self.clear_hover_link();
        self.preedit.clear();
        self.pending_key_sequence = None;
        self.window_mode = false;
        self.drop_hover_ended();
    }

    /// Closes whichever is up; the pane that had the keyboard keeps it.
    pub(super) fn cx_close(&mut self) {
        self.chip_menu_close();
        self.cx.under = None;
        if matches!(
            self.overlay,
            Overlay::QuickConnect
                | Overlay::ConnectionsView
                | Overlay::ReviewView
                | Overlay::Workflows
                | Overlay::OutputView
        ) {
            self.commands.output = None;
            self.set_overlay(Overlay::None);
        }
        self.force_dirty = true;
    }

    /// The overlay is being left, by whatever way (`set_overlay`).
    pub(super) fn cx_closed(&mut self) {
        // What the view changed shows in the host chip and pane headers.
        if self.overlay == Overlay::ConnectionsView {
            self.refresh_hosts();
        }
        panel::closed(self);
        cards::closed(self);
        self.cx.request = None;
        self.preedit.clear();
        pages::closed(self);
        kube_page::reset(self);
    }

    /// A key while one of these is up: the toggles first, everything else to the open one. No
    /// pane binding runs.
    pub(super) fn cx_input(&mut self, input: &KeyInput, base: Option<keys::Key>) {
        if !self.cx_toggle(input, base) {
            self.cx_key(&input.logical, input.text.as_deref());
        }
        self.force_dirty = true;
        self.sync();
    }

    fn cx_toggle(&mut self, input: &KeyInput, base: Option<keys::Key>) -> bool {
        // A chord the person bound to the action works as the default ones do.
        let bound = super::keyboard::key_chord(&input.logical, self.modifiers).and_then(|chord| {
            self.user_bindings
                .iter()
                .find(|b| b["chord"] == chord.as_str() && b["action"] == "connections.show")
                .map(|b| b["params"].clone())
        });
        if let Some(params) = bound {
            let view = if params["view"] == "manage" {
                View::Manage
            } else {
                View::Quick
            };
            if self.overlay == view.overlay() {
                self.cx_close();
            } else if params.is_object() {
                self.cx_ask(params);
            } else {
                self.cx_request(view);
            }
            return true;
        }
        let mods = super::commands::mods_of(self.modifiers);
        let command = base.and_then(|base| keys::command(cfg!(target_os = "macos"), mods, base));
        if let Some(command @ (keys::Command::ToggleConnections | keys::Command::OpenConnections)) =
            command
            && !self.user_binding_claims(&input.logical)
        {
            self.run_command(command);
            return true;
        }
        false
    }

    pub(super) fn cx_key(&mut self, key: &WinitKey, text: Option<&str>) {
        if self.chip_menu_open() {
            self.chip_menu_key(key);
            return;
        }
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        if primary && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v")) {
            self.cx_paste();
            return;
        }
        let taken = match self.overlay {
            Overlay::QuickConnect => quick::key(self, key, text),
            Overlay::ConnectionsView => view::key(self, key, text),
            Overlay::ReviewView => self.review_view_key(key),
            Overlay::Workflows => self.workflows_key(key, text),
            Overlay::OutputView => self.output_view_key(key, text),
            _ => false,
        };
        if !taken && *key == WinitKey::Named(NamedKey::Escape) {
            self.cx_close();
        }
    }

    /// Typed text, an input method's commit, or a paste, to the open field: as it is or not at
    /// all. Every field here, the searches too, can open or connect on Return.
    pub(super) fn cx_text(&mut self, text: &str) {
        // The review view takes no text: an input method or a paste goes nowhere.
        if self.overlay == Overlay::OutputView {
            return self.output_view_text(text);
        }
        if self.chip_menu_open() || self.overlay == Overlay::ReviewView {
            return;
        }
        if self.overlay == Overlay::Workflows {
            // Its field takes one line, and refuses nothing here: the list decides.
            self.workflows_text(text);
            self.force_dirty = true;
            return self.sync();
        }
        let line = match super::form::connection_line(text) {
            Ok(line) => line,
            Err(why) => {
                match self.overlay {
                    Overlay::QuickConnect => quick::refuse(self, why),
                    Overlay::ConnectionsView => cards::refuse(self, why),
                    _ => {}
                }
                self.announce(why.to_owned());
                self.force_dirty = true;
                return self.sync();
            }
        };
        // One past what a field takes, so that a field can tell and refuse it whole.
        let line: String = line.chars().take(HOLD_MAX + 1).collect();
        match self.overlay {
            Overlay::QuickConnect => quick::text(self, &line),
            Overlay::ConnectionsView => view::typed(self, &line),
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Paste while one of these is up goes into its field, never to a session.
    pub(super) fn cx_paste(&mut self) {
        use crate::clipboard::Clipboard;
        if let Ok(text) = crate::clipboard::RealClipboard.get_text() {
            self.cx_text(&text);
        }
    }

    /// The window's own paste answered. With an overlay up it is dropped: no prompt takes the
    /// overlay's place, and nothing held back for the pane is sent.
    pub(super) fn paste_answered(
        &mut self,
        session: String,
        text: Option<String>,
        result: super::backend::CallResult,
    ) -> bool {
        !self.cx_open() && self.finish_paste(session, text, result)
    }

    /// A press while one of these is up. False when the press is for what stays outside the view
    /// (the sidebar, the title bar), which closes it and goes on as usual.
    pub(super) fn cx_click(&mut self) -> bool {
        let point = self.logical_pointer();
        if self.chip_menu_open() {
            self.chip_menu_pick((point[0], point[1]));
        } else if self.overlay == Overlay::QuickConnect {
            quick::click(self);
        } else if self.overlay == Overlay::Workflows {
            self.workflows_click();
        } else if self.overlay == Overlay::OutputView {
            return self.output_view_press();
        } else if self.overlay == Overlay::ReviewView {
            if !contains(self.review_region(), point) {
                // The sidebar and title bar close the view, and the press goes on.
                self.cx_close();
                return false;
            }
            self.review_view_click();
        } else {
            let geometry = self.geometry();
            let [_, _, width, height] = geometry.viewport;
            if !contains(pane_area(&geometry, width, height), point) {
                // A sidebar that gave the view room moves back as it closes: the press would
                // land on another row than the one pressed, so it only closes.
                let moved = self.cx_sidebar_yields(width).is_some()
                    && geometry.left_panel.is_some_and(|r| contains(r, point));
                // The host chip closes the view it opened, and nothing opens it again.
                let chip = geometry
                    .left_panel
                    .is_some_and(|r| contains(self.panels.sidebar_view(r).host, point));
                self.cx_close();
                return moved || chip;
            }
            view::click(self);
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The press hook of the window: true when the press went here.
    pub(super) fn cx_press(&mut self) -> bool {
        // A press while Quick Connect fades out finds the window without it.
        if matches!(self.overlay, Overlay::QuickConnect | Overlay::Workflows) && closing(self) {
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
        self.cx_open() && self.cx_click()
    }

    /// The right button. True: it went to the overlay.
    pub(super) fn cx_right_press(&mut self) -> bool {
        if !self.cx_open() {
            return false;
        }
        if self.overlay == Overlay::ConnectionsView {
            view::right_click(self);
        }
        true
    }

    pub(super) fn cx_hover(&mut self) {
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        self.clear_hover_link();
        match self.overlay {
            Overlay::QuickConnect => quick::hover(self),
            Overlay::Workflows => self.workflows_hover(),
            Overlay::ConnectionsView => view::hover(self),
            Overlay::OutputView => self.output_view_hover(),
            Overlay::ReviewView => {
                self.review_view_hover();
                if let Some(window) = &self.window
                    && self.over_composer_text(self.logical_pointer())
                {
                    window.set_cursor(winit::window::CursorIcon::Text);
                }
            }
            _ => self.chip_menu_hover(),
        }
    }

    /// True when the wheel is the overlay's: no pane, sidebar or tab strip scrolls.
    pub(super) fn cx_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        if self.overlay == Overlay::Palette {
            self.palette_wheel(delta);
            return true;
        }
        if !self.cx_open() {
            return false;
        }
        match self.overlay {
            Overlay::QuickConnect => quick::wheel(self, delta),
            Overlay::ConnectionsView => view::wheel(self, delta),
            Overlay::ReviewView => self.review_view_wheel(delta),
            Overlay::Workflows => self.workflows_wheel(delta),
            Overlay::OutputView => self.output_view_wheel(delta),
            _ => {}
        }
        self.force_dirty = true;
        true
    }

    /// Files hovering (`None`) or dropped. True: the overlay has them, no pane is a target.
    pub(super) fn cx_drop(&mut self, path: Option<&Path>) -> bool {
        // Nothing reaches a pane while the palette is up.
        if self.overlay == Overlay::Palette {
            self.drop_hover_ended();
            return true;
        }
        if !self.cx_open() {
            return false;
        }
        self.drop_hover_ended();
        if let (Some(path), Overlay::ConnectionsView) = (path, self.overlay) {
            view::drop_file(self, path);
        }
        self.force_dirty = true;
        true
    }

    /// An action launched by these parts answered. True when it was theirs alone.
    pub(super) fn cx_answered(&mut self, name: &str, value: &Value) -> bool {
        self.cx.once.end(requests::asked(value));
        if self.workflows_answered(name, value) {
            return true;
        }
        if name == "kube.contexts" {
            // Each surface consumes only the reply to its own current request.
            match requests::asked(value)["owner"].as_str() {
                Some(quick::CONTEXTS_OWNER) => {
                    quick::answered(self, name, value);
                    return true;
                }
                Some(view::CONTEXTS_OWNER) => {
                    view::answered(self, name, value);
                    return true;
                }
                _ => {}
            }
        }
        if name == view::KEYS_ACTION {
            match requests::asked(value)["owner"].as_str() {
                Some(view::KEYS_OWNER) => {
                    view::answered(self, name, value);
                    return true;
                }
                Some(recovery::KEYS_OWNER) => {
                    self.recovery_answered(name, value);
                    return true;
                }
                #[cfg(test)]
                None if view::answered(self, name, value) => return true,
                _ => {}
            }
        }
        // A connect the person cancelled is not a failure: nothing is shown for it. What went
        // with its launch says which one it was.
        if name == "host.connect" && value["error"]["code"] == "cancelled" {
            self.refresh_hosts();
            pages::answered(self, name, value);
            self.force_dirty = true;
            return true;
        }
        if pages::answered(self, name, value) {
            return true;
        }
        if kube_page::answered(self, name, value) {
            return true;
        }
        let listed = quick::answered(self, name, value);
        if name != "kube.contexts" {
            self.scopes_answered(name, value);
        }
        listed
            || cards::answered(self, name, value)
            || panel::answered(self, name, value)
            || view::answered(self, name, value)
            || self.recovery_answered(name, value)
    }

    pub(super) fn cx_draw(&self, scene: &mut UiScene, width: f32, height: f32) {
        if self.chip_menu_open() {
            self.chip_menu_draw(scene, width, height);
            return;
        }
        match self.overlay {
            Overlay::QuickConnect => quick::draw(self, scene, width, height),
            Overlay::ConnectionsView => view::draw(self, scene, width, height),
            Overlay::ReviewView => self.review_view_draw(scene, width, height),
            Overlay::Workflows => self.workflows_draw(scene, width, height),
            Overlay::OutputView => self.output_view_draw(scene, width, height),
            _ => {}
        }
    }

    pub(super) fn cx_accessible(&self) -> panels::AccessiblePanel {
        if let Some(menu) = self
            .chip_menu_accessible()
            .filter(|_| self.chip_menu_open())
        {
            return menu;
        }
        match self.overlay {
            Overlay::ConnectionsView => view::accessible(self),
            Overlay::ReviewView => self.review_view_accessible(),
            Overlay::Workflows => self.workflows_accessible(),
            Overlay::OutputView => self.output_view_accessible(),
            _ => quick::accessible(self),
        }
    }

    /// The one accessibility panel of these parts.
    pub(super) fn cx_or_recovery_accessible(&self) -> Option<panels::AccessiblePanel> {
        if self.cx_open() {
            Some(self.cx_accessible())
        } else {
            self.recovery_accessible()
        }
    }

    /// A screen reader's press. True when it ends here; under an overlay a press on a pane does.
    pub(super) fn cx_accessible_click(&mut self, node: accesskit::NodeId) -> bool {
        if !self.cx_open() {
            return self.overlay == Overlay::None && self.recovery_accessible_click(node);
        }
        // The sidebar, the tabs and the window controls stay pressable under the output view.
        if self.overlay == Overlay::OutputView
            && !super::output_view::owns(node.0)
            && self.outside_the_view(node)
        {
            self.cx_close();
            return false;
        }
        if self.chip_menu_open() {
            self.chip_menu_accessible_click(node);
        } else if owns(node.0) || node.0 >= a11y_ids::BOUND {
            match self.overlay {
                Overlay::QuickConnect => quick::accessible_click(self, node),
                Overlay::ReviewView => self.review_view_accessible_click(node.0),
                Overlay::Workflows => self.workflows_accessible_click(node.0),
                Overlay::OutputView => self.output_view_accessible_click(node.0),
                _ => {
                    if !view::page_accessible_click(self, node) {
                        view::accessible_click(self, node);
                    }
                }
            }
        } else if node.0 == super::connections::A11Y_HOST_CHIP {
            self.cx_close();
        } else if matches!(
            self.overlay,
            Overlay::ConnectionsView | Overlay::ReviewView | Overlay::OutputView
        ) && self.outside_the_view(node)
        {
            self.cx_close();
            return false;
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A node of the sidebar or the title bar.
    fn outside_the_view(&self, node: accesskit::NodeId) -> bool {
        self.accessibility_ids.navigation_target(node).is_some()
            || self.accessibility_ids.tab_of_node(node).is_some()
            || node == super::accessibility::A11Y_NEW_TAB
            || super::chrome::is_window_control(node)
    }

    /// The panes' rows were read again: what a list holds may move with them.
    pub(super) fn pane_rows_replaced(&mut self, rows: Vec<panels::PaneRow>) {
        quick::refreshed(self, |app| app.panels.replace_pane_rows(rows));
    }

    /// A key on a pane whose saved-host ssh has ended, before it would be sent to the session.
    pub(super) fn recovery_takes(&mut self, key: &WinitKey, repeat: bool) -> bool {
        // Core writes `ended` only after the program's exit is recorded. Its `identity.stale`
        // stays false for a pane on another machine, so it says nothing here.
        let ended = self
            .panels
            .pane_metadata(&self.focused)
            .is_some_and(|row| row.ended.is_some());
        // A held key does nothing on an ended pane, and reaches no program.
        if repeat && ended && self.input_sessions().len() <= 1 {
            return self.recovery_card(&self.focused).is_some();
        }
        ended && self.recovery_key(key)
    }

    /// A press inside a pane, before a selection starts there.
    pub(super) fn recovery_press(&mut self) -> bool {
        let pointer = self.logical_pointer();
        let Some((pane, point)) = self.pane_at(pointer).and_then(|(view, geometry, point)| {
            contains(geometry.content, point).then(|| (view.pane.clone(), point))
        }) else {
            return false;
        };
        self.recovery_click(&pane, (point[0], point[1]))
    }

    /// Each visible pane's card, over its text; `recovery_shown` says which.
    pub(super) fn recovery_draw_all(&self, scene: &mut UiScene, geometry: &Geometry) {
        for view in &self.views {
            self.recovery_draw(scene, &view.pane, geometry.view(view).content);
        }
    }
}
