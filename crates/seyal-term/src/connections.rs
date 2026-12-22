//! Connections (`docs/design/design-system.md`): the host chip in the sidebar footer, the
//! Connections popover and the location chip of a pane that runs on another machine.
//!
//! Everything here shows what Core says and asks Core to act; it keeps no connection state of
//! its own beyond "a connect I asked for is still running". The saved hosts and their states come
//! from `host.list` (no network access), a pane's host from `panel.state`. The actions are the
//! typed ones: `host.connect` (with `force` only when the person chose Retry), `host.status`,
//! `remote.open_session` for a saved profile, `remote.session` for Open SSH Pane Here, `pane.focus`
//! for Focus, `host.edit` to mark a favorite and `host.add` (through the palette form) for Add
//! Host. Nothing here trusts a host key: a rejected key is shown with its reason, and Retry asks
//! Core to try again, nothing more. The rows, their sections and the search live in
//! `connections_list.rs`; the Kubernetes section and a pane's context badge in
//! `connections_kube.rs`, and the Recent activity section in `connections_activity.rs`.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::appearance::{ChromeColors, Status};
use super::chrome::{self, Icon, LOCAL_HOST};
use super::gpu::{UiColor, UiRect, UiScene};
use super::kit::{self, Leading, RowSpec, RowState};
use super::process_tile::TileKind;
use super::tokens;
use super::{App, Overlay};

pub(super) use super::connections_list::{Action, HostEntry, Item, Kind, items, parse_hosts};

// ---------------------------------------------------------------- what Core says

/// Where a connection stands, in the words the interface uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Link {
    /// This machine.
    Local,
    Connected,
    /// A `host.connect` the person asked for is running.
    Connecting,
    /// The connection was up and its transport is gone (`connection_dropped`).
    Lost,
    /// The host key is unknown or changed (`host_key`); nothing was trusted.
    KeyRejected,
    /// Any other failure (sign-in, unreachable, timed out).
    Failed,
    /// Saved, not connected.
    #[default]
    Saved,
}

impl Link {
    pub(super) fn word(self) -> &'static str {
        match self {
            Link::Local => "Local",
            Link::Connected => "Connected",
            Link::Connecting => "Connecting",
            Link::Lost => "Lost",
            Link::KeyRejected => "Host key rejected",
            Link::Failed => "Failed",
            Link::Saved => "Saved",
        }
    }

    /// The status colour the state wears, `None` for a saved host (a hollow ring).
    fn status(self) -> Option<Status> {
        match self {
            Link::Local | Link::Connected => Some(Status::Succeeded),
            Link::Connecting => Some(Status::Working),
            Link::Lost => Some(Status::AwaitingInput),
            Link::KeyRejected | Link::Failed => Some(Status::Failed),
            Link::Saved => None,
        }
    }

    /// Hosts that are, or were a moment ago, up are listed as live.
    pub(super) fn live(self) -> bool {
        matches!(
            self,
            Link::Local | Link::Connected | Link::Connecting | Link::Lost
        )
    }
}

/// Stable saved-profile identity and launch endpoint retained on a pane for location history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedLocation {
    pub id: String,
    pub label: String,
}

/// What the window keeps for the popover.
#[derive(Default)]
pub(super) struct State {
    pub hosts: Vec<HostEntry>,
    /// Hosts with a `host.connect` the person asked for that has not answered.
    pub connecting: HashSet<String>,
    /// Which action of the selected row Enter runs.
    pub action: usize,
    /// The first row the list shows, and wheel travel not yet worth a whole row.
    pub first: usize,
    pub wheel: f32,
    /// The destination whose connection was last asked about because its pane took the focus.
    pub probed: Option<String>,
    /// "Import from SSH Config…" is showing in place of the host list.
    pub import: Option<import::ImportView>,
    /// The Forwards view of one host, when it replaces the list (`connections_forwards.rs`).
    pub forwards: Option<super::connections_forwards::View>,
    /// The Keys view (`connections_keys.rs`), shown in place of the host list while `open`.
    pub keys: super::connections_keys::State,
    pub kube: super::connections_kube::State,
    pub activity: super::connections_activity::State,
    /// Local reads this window asked for that have not answered (`ask_quietly`).
    pub quiet: Vec<(String, std::time::Instant)>,
}

/// What a click or Enter on `action` of `item` asks Core for: the action and its parameters.
/// `Focus` and `OpenPane` need more than one call, so they have their own paths.
pub(super) fn host_call(item: &Item, action: Action) -> Option<(&'static str, Value)> {
    let id = item.id.as_deref()?;
    match action {
        Action::Connect | Action::Reconnect => Some(("host.connect", json!({"host_id": id}))),
        // Only an explicit Retry says the person asked again after a failure.
        Action::Retry => Some(("host.connect", json!({"host_id": id, "force": true}))),
        Action::Focus | Action::OpenPane | Action::Forwards => None,
    }
}

fn open_saved_host_call(item: &Item, pane: &str) -> Option<(&'static str, Value)> {
    Some((
        "remote.open_session",
        json!({
            "host_id": item.id.as_deref()?,
            "pane": pane,
            "placement": "split",
            "dir": "right"
        }),
    ))
}

/// Opens the saved host in a new tab beside the focused pane's (⌘Enter).
pub(super) fn open_saved_host_tab_call(item: &Item, pane: &str) -> Option<(&'static str, Value)> {
    Some((
        "remote.open_session",
        json!({"host_id": item.id.as_deref()?, "pane": pane, "placement": "new_tab"}),
    ))
}

// ---------------------------------------------------------------- the chip
/// The chip of a pane whose location Core does not know: never this machine (#431).
pub(super) const UNKNOWN_LOCATION: &str = "Location unknown";

/// What the sidebar-footer chip and the rail tile show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chip {
    pub label: String,
    pub link: Option<Link>,
    /// The pane has been restored locally; this is its last saved-host location, not a live route.
    pub historical: bool,
    /// Forwards open on saved hosts (CONN-005): the chip shows the count while there are any.
    pub forwards: usize,
    /// A Kubernetes context badge, not a host: the label is the context and namespace.
    pub context: bool,
}

impl Chip {
    /// The location as a screen reader says it.
    pub(super) fn spoken(&self) -> String {
        match self.link {
            _ if self.context => format!("Kubernetes context {}", self.label),
            _ if self.historical => format!("Last saved location: {}", self.label),
            Some(link) => format!("Runs on {}, {}", self.label, link.word()),
            None => format!("Runs on {}", self.label),
        }
    }
}

impl Default for Chip {
    fn default() -> Self {
        Self {
            label: format!("{LOCAL_HOST} \u{b7} local"),
            link: Some(Link::Local),
            historical: false,
            forwards: 0,
            context: false,
        }
    }
}

impl App {
    /// The focused pane's host, else this machine.
    pub(super) fn host_chip(&self) -> Chip {
        let forwards = self.conn.hosts.iter().map(|h| h.forwards_open).sum();
        let chip = match self.pane_location(self.panels.focused_row()) {
            Some(mut chip) => {
                if let Some(link) = chip.link {
                    chip.label = format!("{} \u{b7} {}", chip.label, link.word().to_lowercase());
                } else if chip.historical {
                    chip.label.push_str(" \u{b7} last saved");
                }
                chip
            }
            None => Chip::default(),
        };
        Chip { forwards, ..chip }
    }

    /// When a pane on a saved, connected host takes the focus, asks Core whether that
    /// connection is still up (`host.status`, off the UI thread), so the chip does not keep
    /// saying Connected over a transport that is gone. Once per change of host.
    pub(super) fn probe_focused_host(&mut self) {
        let row = self.panels.focused_row();
        let destination = row.and_then(|row| row.host.clone());
        if destination == self.conn.probed {
            return;
        }
        self.conn.probed = destination.clone();
        let id = row.and_then(|row| {
            self.conn
                .hosts
                .iter()
                .find(|host| {
                    host.link == Link::Connected
                        && row.saved_host.as_ref().map_or_else(
                            || row.host.as_deref() == Some(host.destination.as_str()),
                            |saved| saved.id == host.id,
                        )
                })
                .map(|host| host.id.clone())
        });
        if let Some(id) = id {
            self.launch_action("host.status".to_owned(), json!({"host_id": id}));
        }
    }

    pub(super) fn refresh_hosts(&mut self) {
        let list = self.call("host.list", json!({}));
        self.conn.hosts = parse_hosts(&list);
        self.force_dirty = true;
    }

    /// A pane header's actual route, or its explicitly historical saved location after restore.
    pub(super) fn pane_location(&self, row: Option<&super::panels::PaneRow>) -> Option<Chip> {
        let row = row?;
        if let Some(destination) = row.host.as_deref() {
            let (label, link) = if let Some(saved) = &row.saved_host {
                // This is the state of the pane opened by the saved-profile action. A
                // separately managed host connection may exist, but it is not this pane's state.
                (saved.label.clone(), None)
            } else {
                // Preserve remote.session's existing destination badge, including a saved
                // destination whose independent managed connection has a known state.
                self.host_of(destination)
            };
            return Some(Chip {
                label,
                link,
                historical: false,
                forwards: 0,
                context: false,
            });
        }
        if row.endpoint_unknown {
            return Some(Chip {
                label: UNKNOWN_LOCATION.to_owned(),
                link: None,
                historical: false,
                forwards: 0,
                context: false,
            });
        }
        row.saved_host.as_ref().map(|saved| Chip {
            label: saved.label.clone(),
            link: None,
            historical: true,
            forwards: 0,
            context: false,
        })
    }

    /// Preserve the existing ad-hoc remote.session badge when its destination matches a profile.
    fn host_of(&self, destination: &str) -> (String, Option<Link>) {
        match self
            .conn
            .hosts
            .iter()
            .find(|host| host.destination == destination)
        {
            Some(host) => {
                let link = if self.conn.connecting.contains(&host.id) {
                    Link::Connecting
                } else {
                    host.link
                };
                (host.label.clone(), Some(link))
            }
            None => (super::panels::plain(destination, 120), None),
        }
    }
}

/// The dot colour of a state.
fn dot_color(link: Option<Link>, colors: ChromeColors) -> Option<UiColor> {
    link.and_then(Link::status)
        .map(|status| colors.status_color(status))
}

/// A state dot: filled in the state's colour with a soft halo, or a hollow ring for a saved host
/// or one Seyal knows nothing about.
pub(super) fn draw_dot(
    scene: &mut UiScene,
    center: [f32; 2],
    link: Option<Link>,
    colors: ChromeColors,
) {
    let [cx, cy] = center;
    match dot_color(link, colors) {
        Some(mut color) => {
            let solid = color;
            color[3] = 52;
            chrome::shape(scene, [cx - 5.0, cy - 5.0, 10.0, 10.0], 5.0, color, [0; 4]);
            chrome::shape(scene, [cx - 3.5, cy - 3.5, 7.0, 7.0], 3.5, solid, [0; 4]);
        }
        None => chrome::shape(
            scene,
            [cx - 3.5, cy - 3.5, 7.0, 7.0],
            3.5,
            [0; 4],
            colors.muted,
        ),
    }
}

/// The sidebar footer's chip (full sidebar) or tile (rail).
pub(super) fn draw_chip(
    scene: &mut UiScene,
    rect: UiRect,
    chip: &Chip,
    rail: bool,
    hot: bool,
    colors: ChromeColors,
) {
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return;
    }
    let [x, y, w, h] = rect;
    if hot {
        chrome::shape(scene, rect, 9.0, tokens::hover(colors.dark), [0; 4]);
    }
    if rail {
        let size = crate::app::icon_metrics::TILE_RAIL.min(w).min(h);
        kit::glyph_tile(
            scene,
            [x + (w - size) * 0.5, y + (h - size) * 0.5],
            size,
            TileKind::Host,
            chip.link
                .and_then(Link::status)
                .filter(|_| chip.link != Some(Link::Local)),
            colors.sidebar,
            colors,
        );
        return;
    }
    draw_dot(scene, [x + 16.0, y + h * 0.5], chip.link, colors);
    let badge = super::connections_forwards::draw_chip_badge(scene, rect, chip.forwards, colors);
    chrome::label(
        scene,
        [x + 30.0, y, (w - 30.0 - 26.0 - badge).max(0.0), h],
        &chip.label,
        12.0,
        colors.sidebar_text,
        false,
    );
    chrome::icon(
        scene,
        [x + w - 14.0, y + h * 0.5],
        Icon::ChevronDown,
        colors.sidebar_muted,
    );
}

/// The width the location chip wants: its name and state word.
pub(super) fn location_width(chip: &Chip) -> f32 {
    let word_w = chip.link.map_or_else(
        || {
            if chip.historical {
                kit::text_width("Last saved", 11.0) + 8.0
            } else {
                0.0
            }
        },
        |link| kit::text_width(link.word(), 11.0) + 8.0,
    );
    8.0 + 14.0 + kit::text_width(&chip.label, 11.0) + word_w + 8.0
}

/// The pane header's location chip: the host's name and its state. Returns the width used.
pub(super) fn draw_location(
    scene: &mut UiScene,
    rect: UiRect,
    chip: &Chip,
    colors: ChromeColors,
) -> f32 {
    let [x, y, w, h] = rect;
    let height = 20.0_f32.min(h);
    let name_w = kit::text_width(&chip.label, 11.0);
    let word = chip
        .link
        .map(Link::word)
        .or(chip.historical.then_some("Last saved"));
    let word_w = word.map_or(0.0, |word| kit::text_width(word, 11.0) + 8.0);
    let full = 8.0 + 14.0 + name_w + word_w + 8.0;
    // The state word goes first when the room is short; the name keeps what is left.
    let used = if full <= w {
        full
    } else {
        (8.0 + 14.0 + name_w + 8.0).min(w)
    };
    if used < 40.0 {
        return 0.0;
    }
    let top = y + (h - height) * 0.5;
    chrome::shape(
        scene,
        [x, top, used, height],
        height * 0.5,
        tokens::tray(colors.dark),
        [0; 4],
    );
    let mark = [x + 11.0, top + height * 0.5];
    if chip.context {
        // The wheel says what the name is; a context has no connection state to colour.
        let ink = tokens::text_secondary(colors.dark);
        super::process_glyph::draw(scene, mark, 12.0, "k8s", ink);
    } else {
        draw_dot(scene, mark, chip.link, colors);
    }
    let text_w = (used - 22.0 - 8.0).max(0.0);
    let (name, rest) = if full <= w {
        (name_w.min(text_w), word)
    } else {
        (text_w, None)
    };
    chrome::label(
        scene,
        [x + 22.0, top, name, height],
        &chip.label,
        11.0,
        tokens::text_secondary(colors.dark),
        false,
    );
    if let Some(word) = rest {
        chrome::label(
            scene,
            [x + 22.0 + name + 6.0, top, word_w, height],
            &format!("\u{b7} {word}"),
            11.0,
            tokens::text_secondary(colors.dark),
            false,
        );
    }
    used
}

// ---------------------------------------------------------------- the popover

pub(super) const WIDTH: f32 = 420.0;
const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_TWO_LINE;
const ADD_ROW: f32 = kit::ROW_MENU;
const EMPTY: f32 = 150.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Run {
        id: Option<String>,
        action: Action,
    },
    AddHost,
    /// Ask for a destination and open an ssh pane on it.
    SshPane,
    /// List the hosts of the ssh config and import the chosen ones.
    ImportSshConfig,
    /// Switch to the Keys view.
    Keys,
}

pub(super) enum Entry {
    Caption(UiRect, String),
    Row {
        rect: UiRect,
        /// Index into [`items`].
        index: usize,
        actions: Vec<(UiRect, Action)>,
    },
    /// What fills the list when there is nothing to show: with a button when nothing is saved.
    Empty(UiRect, bool),
}

pub(super) struct Popover {
    pub panel: UiRect,
    pub field: UiRect,
    pub entries: Vec<Entry>,
    pub rule: f32,
    pub add: UiRect,
    pub ssh: UiRect,
    pub import: UiRect,
    pub keys: UiRect,
    pub items: Vec<Item>,
    pub first: usize,
    pub capacity: usize,
}

impl Popover {
    pub(super) fn new(app: &App, width: f32, height: f32) -> Self {
        let items = items(app);
        // The anchor: the footer chip, else the window's lower left corner.
        let anchor = app.host_anchor();
        let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
        let bottom = (anchor[1] - 6.0).min(height - 8.0);
        let top_limit = super::scene::TITLE_HEIGHT + 8.0;
        let fixed = PAD * 2.0 + kit::FIELD_HEIGHT + 8.0 + kit::RULE_HEIGHT + 4.0 * ADD_ROW;
        let room = (bottom - top_limit - fixed).max(kit::CAPTION_HEIGHT + ROW);
        let no_hosts = !items.iter().any(|item| item.id.is_some());
        let empty = no_hosts && app.conn.hosts.is_empty() || items.is_empty();
        let selected = app.selected.min(items.len().saturating_sub(1));
        // How many rows from `first` fit, with the caption over each section they start.
        let fits = |first: usize| {
            let mut used = 0.0;
            let mut count = 0;
            for index in first..items.len() {
                let caption = (index == first || items[index].section != items[index - 1].section)
                    && !items[index].section.title.is_empty();
                used += ROW + if caption { kit::CAPTION_HEIGHT } else { 0.0 };
                if used > room && count > 0 {
                    break;
                }
                count += 1;
            }
            count.max(1)
        };
        let mut first = app.conn.first.min(selected);
        while selected >= first + fits(first) {
            first += 1;
        }
        let capacity = fits(first);
        let shown: Vec<usize> = (first..items.len().min(first + capacity)).collect();
        // Heights first, so the panel can be anchored by its bottom edge.
        let mut body = 0.0;
        let mut section = None;
        for &index in &shown {
            let here = &items[index].section;
            if section != Some(here) {
                if !here.title.is_empty() {
                    body += kit::CAPTION_HEIGHT;
                }
                section = Some(here);
            }
            body += ROW;
        }
        // A list with no saved host says so under the live rows.
        let show_empty = empty && app.query.trim().is_empty() || items.is_empty();
        if show_empty {
            body += if items.is_empty() {
                0.0
            } else {
                kit::CAPTION_HEIGHT
            } + EMPTY;
        }
        let panel_h = fixed + body;
        let y = (bottom - panel_h).max(top_limit);
        let mut top = y + PAD;
        let field = [
            x + PAD + 2.0,
            top + 2.0,
            WIDTH - 2.0 * PAD - 4.0,
            kit::FIELD_HEIGHT,
        ];
        top += kit::FIELD_HEIGHT + 8.0;
        let inner = WIDTH - 2.0 * PAD;
        let mut entries = Vec::new();
        let mut section = None;
        for &index in &shown {
            let here = &items[index].section;
            if section != Some(here) {
                if !here.title.is_empty() {
                    entries.push(Entry::Caption(
                        [x + PAD, top, inner, kit::CAPTION_HEIGHT],
                        here.title.clone(),
                    ));
                    top += kit::CAPTION_HEIGHT;
                }
                section = Some(here);
            }
            let rect = [x + PAD, top, inner, ROW];
            // The row's trailing words are its actions: each has its own slot there, and a
            // press anywhere else on the row runs the first.
            let actions = action_slots(rect, &items[index].actions());
            entries.push(Entry::Row {
                rect,
                index,
                actions,
            });
            top += ROW;
        }
        if show_empty {
            if !items.is_empty() {
                entries.push(Entry::Caption(
                    [x + PAD, top, inner, kit::CAPTION_HEIGHT],
                    super::connections_list::SAVED.to_owned(),
                ));
                top += kit::CAPTION_HEIGHT;
            }
            entries.push(Entry::Empty([x + PAD, top, inner, EMPTY], true));
            top += EMPTY;
        } else if items.is_empty() {
            // Unreachable: `show_empty` is true for an empty list. Kept explicit for the reader.
        }
        let rule = top;
        top += kit::RULE_HEIGHT;
        let add = [x + PAD, top, inner, ADD_ROW];
        top += ADD_ROW;
        let ssh = [x + PAD, top, inner, ADD_ROW];
        top += ADD_ROW;
        let import = [x + PAD, top, inner, ADD_ROW];
        top += ADD_ROW;
        let keys = [x + PAD, top, inner, ADD_ROW];
        top += ADD_ROW + PAD;
        Self {
            panel: [x, y, WIDTH, top - y],
            field,
            entries,
            rule,
            add,
            ssh,
            import,
            keys,
            items,
            first,
            capacity,
        }
    }

    /// The index of the row under `point` (the Add Host row is `items.len()`).
    pub(super) fn row_at(&self, point: [f32; 2]) -> Option<usize> {
        if super::scene::contains(self.add, point) {
            return Some(self.items.len());
        }
        if super::scene::contains(self.ssh, point) {
            return Some(self.items.len() + 1);
        }
        if super::scene::contains(self.import, point) {
            return Some(self.items.len() + 2);
        }
        if super::scene::contains(self.keys, point) {
            return Some(self.items.len() + 3);
        }
        self.entries.iter().find_map(|entry| match entry {
            Entry::Row { rect, index, .. } if super::scene::contains(*rect, point) => Some(*index),
            _ => None,
        })
    }

    /// What a press at `point` runs: an action's own button, else the row's first action.
    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Target> {
        if super::scene::contains(self.add, point) {
            return Some(Target::AddHost);
        }
        if super::scene::contains(self.ssh, point) {
            return Some(Target::SshPane);
        }
        if super::scene::contains(self.import, point) {
            return Some(Target::ImportSshConfig);
        }
        if super::scene::contains(self.keys, point) {
            return Some(Target::Keys);
        }
        for entry in &self.entries {
            match entry {
                Entry::Row {
                    rect,
                    index,
                    actions,
                } if super::scene::contains(*rect, point) => {
                    let item = &self.items[*index];
                    let action = actions
                        .iter()
                        .find(|(r, _)| super::scene::contains(*r, point))
                        .map(|(_, action)| *action)
                        .or_else(|| actions.first().map(|(_, action)| *action))?;
                    return Some(Target::Run {
                        id: item.id.clone(),
                        action,
                    });
                }
                Entry::Empty(rect, true) => {
                    let button = kit::empty_state_button(*rect, EMPTY_DETAIL, "Add Host\u{2026}");
                    if super::scene::contains(button, point) {
                        return Some(Target::AddHost);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

const EMPTY_DETAIL: &str =
    "Save a machine you reach over ssh. Saving connects to nothing and trusts nothing.";

/// The chosen action of a selected row: the pointer's, else the keyboard's.
fn chosen(item: &Item, keyboard: usize, pointer_over: Option<Action>) -> Option<Action> {
    let actions = item.actions();
    pointer_over.or_else(|| {
        actions
            .get(keyboard.min(actions.len().saturating_sub(1)))
            .copied()
    })
}

/// Cuts `text` with an ellipsis so it fits `width` at `size`, measured as drawn.
fn fit(text: &str, size: f32, weight: kit::Weight, width: f32) -> String {
    kit::fit_end(text, size, weight, width)
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    if app.conn.keys.open {
        return super::connections_keys::draw(app, scene, width, height);
    }
    if let Some(view) = &app.conn.import {
        return import::draw(app, view, scene, width, height);
    }
    if let Some(view) = &app.conn.forwards {
        return super::connections_forwards::draw(app, view, scene, width, height);
    }
    let colors = app.chrome_colors();
    let pop = Popover::new(app, width, height);
    kit::popover_surface(scene, pop.panel, kit::Radius::Popover, colors);
    kit::filter_field(
        scene,
        pop.field,
        &app.query,
        &app.preedit,
        "Search hosts, groups and tags\u{2026}",
        colors,
    );
    let pointer = app.logical_pointer();
    let selected = app.selected.min(pop.items.len() + 3);
    let on_add = super::scene::contains(pop.add, pointer);
    for entry in &pop.entries {
        match entry {
            Entry::Caption(rect, title) => {
                kit::section_header(
                    scene,
                    *rect,
                    title,
                    None,
                    None,
                    kit::HeaderStyle::Caption(None),
                    colors,
                );
            }
            Entry::Row {
                rect,
                index,
                actions,
            } => {
                let item = &pop.items[*index];
                let lens = *index == selected && !(on_add && pop.items.len() != selected);
                let under_pointer = actions
                    .iter()
                    .find(|(r, _)| super::scene::contains(*r, pointer))
                    .map(|(_, action)| *action);
                let picked = lens
                    .then(|| chosen(item, app.conn.action, under_pointer))
                    .flatten();
                draw_row(scene, *rect, item, lens, picked, actions, colors);
            }
            Entry::Empty(rect, with_button) => {
                let none = pop.items.is_empty();
                let _ = with_button;
                kit::empty_state(
                    scene,
                    *rect,
                    TileKind::Host,
                    if none {
                        "No matching hosts"
                    } else {
                        "No saved hosts"
                    },
                    if none { "" } else { EMPTY_DETAIL },
                    (!none).then_some(("Add Host\u{2026}", kit::ButtonKind::Secondary)),
                    colors,
                );
            }
        }
    }
    if pop.items.is_empty() {
        let [x, y, w, _] = pop.field;
        let top = y + kit::FIELD_HEIGHT + 8.0;
        let _ = (x, w, top);
    }
    kit::menu_rule(scene, pop.panel[0], pop.rule, WIDTH, colors);
    let on_ssh = super::scene::contains(pop.ssh, pointer);
    let on_import = super::scene::contains(pop.import, pointer);
    let on_keys = super::scene::contains(pop.keys, pointer);
    for (rect, title, icon, index, hot) in [
        (
            pop.add,
            "Add Host\u{2026}",
            Icon::Add,
            pop.items.len(),
            on_add,
        ),
        (
            pop.ssh,
            "Open SSH Pane Here\u{2026}",
            Icon::Remote,
            pop.items.len() + 1,
            on_ssh,
        ),
        (
            pop.import,
            "Import from SSH Config\u{2026}",
            Icon::Remote,
            pop.items.len() + 2,
            on_import,
        ),
        (
            pop.keys,
            "SSH Keys\u{2026}",
            Icon::ChevronRight,
            pop.items.len() + 3,
            on_keys,
        ),
    ] {
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                leading: Leading::Icon(icon),
                ..RowSpec::new(title)
            },
            if selected == index || hot {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
    // The scroll cues, over the rows.
    if let (Some(first), Some(last)) = (
        pop.entries.iter().find_map(|e| match e {
            Entry::Row { rect, .. } => Some(*rect),
            _ => None,
        }),
        pop.entries.iter().rev().find_map(|e| match e {
            Entry::Row { rect, .. } => Some(*rect),
            _ => None,
        }),
    ) {
        let list = [first[0], first[1], first[2], last[1] + last[3] - first[1]];
        let shown = pop
            .entries
            .iter()
            .filter(|e| matches!(e, Entry::Row { .. }))
            .count();
        kit::scroll_affordance(
            scene,
            list,
            pop.first,
            shown,
            pop.items.len(),
            kit::surface_fill(colors),
            colors,
        );
    }
}

/// The dot a row wears: a host's link in its status colour (hollow for a saved host that is not
/// connected), how a recorded call ended, and a hollow ring for a row with no state to show.
fn dot_of(item: &Item, colors: ChromeColors) -> Leading<'static> {
    use super::connections_list::Outcome;
    let status = match item.kind {
        Kind::Host => item.link.status(),
        Kind::Record(Outcome::Done) => Some(Status::Succeeded),
        Kind::Record(Outcome::Failed) => Some(Status::Failed),
        Kind::Record(Outcome::Uncertain) => Some(Status::AwaitingInput),
        Kind::Context | Kind::Note => None,
    };
    match status {
        Some(status) => Leading::Dot {
            color: colors.status_color(status),
            hollow: false,
        },
        None => Leading::Dot {
            color: tokens::text_tertiary(colors.dark),
            hollow: true,
        },
    }
}

/// One host: a status dot, its name over a detail line, and the one word of what Enter does.
/// The words a row offers at its right end, joined as the row draws them.
fn action_words(actions: &[Action]) -> String {
    actions
        .iter()
        .map(|action| action.label())
        .collect::<Vec<_>>()
        .join("   ")
}

/// Where each action's word sits at the right end of `row`: the same right-aligned span
/// [`kit::menu_row`] gives its hint, shared out by the width of each word.
fn action_slots(row: UiRect, actions: &[Action]) -> Vec<(UiRect, Action)> {
    let words = action_words(actions);
    let span = (kit::text_width(&words, 12.0) + 10.0).min(row[2] * 0.4);
    let right = row[0] + row[2] - 12.0;
    let weights: Vec<f32> = actions
        .iter()
        .map(|action| kit::text_width(action.label(), 12.0) + 9.0)
        .collect();
    let total: f32 = weights.iter().sum();
    let mut x = right - span;
    actions
        .iter()
        .zip(weights)
        .map(|(action, weight)| {
            let w = span * weight / total.max(1.0);
            let slot = [x, row[1], w, row[3]];
            x += w;
            (slot, *action)
        })
        .collect()
}

fn draw_row(
    scene: &mut UiScene,
    rect: UiRect,
    item: &Item,
    lens: bool,
    picked: Option<Action>,
    actions: &[(UiRect, Action)],
    colors: ChromeColors,
) {
    // A row on the lens shows every action it offers, so each can be pressed; at rest it shows
    // the one a press runs.
    let all = action_words(&actions.iter().map(|(_, a)| *a).collect::<Vec<_>>());
    let word = if lens && actions.len() > 1 {
        Some(all.as_str())
    } else {
        picked
            .or_else(|| actions.first().map(|(_, action)| *action))
            .map(Action::label)
    };
    // Connection rows lead with an 8 pt status dot in the 22 pt slot `menu_row` reserves. A row
    // with no action keeps the room its words would take.
    let text_left = rect[0] + 12.0 + 22.0;
    let room = rect[2] - (text_left - rect[0]) - if actions.is_empty() { 12.0 } else { 100.0 };
    let title = fit(&item.label, 13.0, kit::Weight::Medium, room);
    let detail = fit(&item.subtitle, 11.0, kit::Weight::Regular, room);
    kit::menu_row(
        scene,
        rect,
        &RowSpec {
            leading: dot_of(item, colors),
            detail: Some(&detail),
            hint: word,
            ..RowSpec::new(&title)
        },
        if lens {
            RowState::Selected
        } else {
            RowState::Normal
        },
        colors,
    );
}

// ---------------------------------------------------------------- the app side

impl App {
    /// Where the popover hangs from: the footer chip (or the rail's tile), else the lower left.
    pub(super) fn host_anchor(&self) -> [f32; 2] {
        if let Some(rect) = self.geometry().left_panel {
            let layout = self.panels.sidebar_view(rect);
            let host = layout.host;
            if host[2] > 0.0 {
                // The rail is narrow: the popover opens beside it.
                let x = if self.panels.rail_shown() {
                    rect[0] + rect[2] + 6.0
                } else {
                    host[0]
                };
                return [x, host[1]];
            }
        }
        let [_, _, _, height] = self.geometry().viewport;
        [8.0, height - 8.0]
    }

    /// Opens the popover, or closes it when it is open.
    pub(super) fn toggle_connections(&mut self) {
        let closing = matches!(self.popover_transition, Some((_, false)));
        if self.overlay == Overlay::Connections && !closing {
            self.set_overlay(Overlay::None);
            return;
        }
        if closing && self.overlay == Overlay::Connections {
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
        self.query.clear();
        self.preedit.clear();
        self.conn.first = 0;
        self.conn.action = 0;
        self.conn.keys = Default::default();
        self.conn.import = None;
        self.conn.forwards = None;
        self.refresh_hosts();
        self.ask_contexts();
        self.ask_recent_activity();
        // The palette's favorite chord also marks a host here; read the live setting.
        if let Some(chord) =
            self.call("settings.get", json!({"key": "palette.favorite_key"}))["value"]
                .as_str()
                .filter(|chord| !chord.is_empty())
        {
            self.palette_favorite_key = chord.to_owned();
        }
        // A connection that looks up may have died since: ask, off the UI thread.
        let ids: Vec<String> = self
            .conn
            .hosts
            .iter()
            .filter(|host| host.link == Link::Connected)
            .map(|host| host.id.clone())
            .collect();
        for id in ids {
            self.launch_action("host.status".to_owned(), json!({"host_id": id}));
        }
        let focused = self.panels.focused_row().and_then(|row| row.host.clone());
        let all = items(self);
        self.selected = all
            .iter()
            .position(|item| match (&item.id, &focused) {
                (None, None) => true,
                (Some(_), Some(destination)) => &item.destination == destination,
                _ => false,
            })
            .unwrap_or(0);
        self.set_overlay(Overlay::Connections);
    }

    pub(super) fn connection_row_count(&self) -> usize {
        // The Add Host, Open SSH Pane, Import and SSH Keys rows are selectable too.
        items(self).len() + 4
    }

    /// Runs a row's action. Focus, Open Pane and Add Host close the popover; the connect actions
    /// leave it open so the answer is seen.
    pub(super) fn run_connection_target(&mut self, target: Target) {
        match target {
            Target::AddHost => {
                self.set_overlay(Overlay::None);
                self.query.clear();
                self.open_palette_for("host.add");
            }
            Target::SshPane => {
                // `remote.session` is the typed Core action; its form asks for the host. The
                // session it returns is attached to a new pane when it answers
                // (`ssh_session_opened`).
                self.set_overlay(Overlay::None);
                self.query.clear();
                self.open_palette_for("remote.session");
            }
            Target::ImportSshConfig => self.start_ssh_import(None),
            Target::Keys => self.open_keys(),
            Target::Run { id, action } => {
                let Some(item) = items(self).into_iter().find(|item| item.id == id) else {
                    return;
                };
                if !item.actions().contains(&action) {
                    return;
                }
                match action {
                    Action::Focus => {
                        self.set_overlay(Overlay::None);
                        if let Some(pane) = item.panes.first() {
                            self.action("pane.focus", json!({"pane": pane}));
                        }
                    }
                    Action::OpenPane if item.kind == Kind::Context => {
                        self.set_overlay(Overlay::None);
                        self.open_context_pane(&item, false);
                    }
                    Action::OpenPane => {
                        self.set_overlay(Overlay::None);
                        let pane = self.focused.clone();
                        if let Some((name, params)) = open_saved_host_call(&item, &pane) {
                            self.action(name, params);
                        }
                    }
                    Action::Forwards => {
                        if let Some(id) = &item.id {
                            self.open_forwards(id);
                        }
                    }
                    Action::Connect | Action::Reconnect | Action::Retry => {
                        if let (Some((name, params)), Some(id)) =
                            (host_call(&item, action), item.id.as_ref())
                        {
                            self.conn.connecting.insert(id.clone());
                            self.launch_action(name.to_owned(), params);
                        }
                    }
                }
            }
        }
        self.force_dirty = true;
    }

    /// `remote.session` answered from the palette form: put the session in a new pane beside the
    /// focused one, as Open Pane does for a saved host.
    pub(super) fn ssh_session_opened(&mut self, value: &Value) {
        if let Some(session) = value["session"].as_str() {
            let pane = self.focused.clone();
            self.action(
                "pane.attach",
                json!({"session": session, "pane": pane, "dir": "right"}),
            );
        }
    }

    /// A new pane that runs an ssh session on `destination` beside the focused pane.
    pub(super) fn open_host_pane(&mut self, destination: &str) {
        if destination.is_empty() {
            return;
        }
        match self.rt.call("remote.session", json!({"host": destination})) {
            Ok(made) => {
                let session = made["session"].as_str().unwrap_or("").to_owned();
                let pane = self.focused.clone();
                self.action(
                    "pane.attach",
                    json!({"session": session, "pane": pane, "dir": "right"}),
                );
            }
            Err(error) => self.fail(&error.code, &error.message),
        }
    }

    /// The row Enter runs.
    pub(super) fn selected_connection_target(&self) -> Option<Target> {
        let all = items(self);
        let index = self.selected.min(all.len() + 3);
        if index == all.len() + 3 {
            return Some(Target::Keys);
        }
        if index == all.len() + 2 {
            return Some(Target::ImportSshConfig);
        }
        if index == all.len() + 1 {
            return Some(Target::SshPane);
        }
        let Some(item) = all.get(index) else {
            return Some(Target::AddHost);
        };
        let actions = item.actions();
        let action = *actions.get(self.conn.action.min(actions.len().saturating_sub(1)))?;
        Some(Target::Run {
            id: item.id.clone(),
            action,
        })
    }

    /// An answer from a `host.*` action: the connect is over, and the hosts changed.
    pub(super) fn hosts_answered(&mut self, name: &str, value: &Value) {
        if name == "host.connect" {
            // The id is not in the reply of a failure; nothing is connecting any more.
            self.conn.connecting.clear();
        }
        if name == "host.import_ssh_config" {
            self.ssh_import_answered(value);
        }
        let _ = value;
        self.refresh_hosts();
    }

    /// Left and right choose among a row's actions.
    pub(super) fn connection_action_step(&mut self, forward: bool) {
        let all = items(self);
        let count = all
            .get(self.selected)
            .map_or(0, |item| item.actions().len());
        if count < 2 {
            return;
        }
        let at = self.conn.action.min(count - 1);
        self.conn.action = if forward {
            (at + 1).min(count - 1)
        } else {
            at.saturating_sub(1)
        };
    }

    /// Wheel over the list scrolls by whole rows; true when the pointer was over the popover.
    pub(super) fn connections_wheel(&mut self, delta: winit::event::MouseScrollDelta) -> bool {
        use winit::event::MouseScrollDelta;
        if self.overlay != Overlay::Connections {
            return false;
        }
        if self.conn.keys.open {
            return self.keys_wheel(delta);
        }
        if self.conn.forwards.is_some() {
            return true;
        }
        let [_, _, width, height] = self.geometry().viewport;
        let pop = Popover::new(self, width, height);
        let travel = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * ROW,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.scale,
        };
        if self.conn.import.is_some() {
            if travel.is_finite() {
                self.ssh_import_wheel(travel / ROW);
                self.sync();
            }
            return true;
        }
        if !super::scene::contains(pop.panel, self.logical_pointer()) {
            return false;
        }
        let total = pop.items.len();
        if !travel.is_finite() || total <= pop.capacity {
            return true;
        }
        self.conn.wheel += travel;
        let steps = (self.conn.wheel / ROW).trunc();
        if steps != 0.0 {
            self.conn.wheel -= steps * ROW;
            let first = kit::wheel_window(pop.first, total, pop.capacity, steps as isize);
            if first != pop.first {
                self.conn.first = first;
                self.selected = self.selected.clamp(first, first + pop.capacity - 1);
                self.force_dirty = true;
                self.sync();
            }
        }
        true
    }

    /// Opens the selected saved host in a new tab (⌘Enter, Ctrl+Enter elsewhere).
    pub(super) fn open_selected_connection_in_tab(&mut self) {
        let all = items(self);
        let openable =
            |item: &&Item| item.id.is_some() && item.actions().contains(&Action::OpenPane);
        let Some(item) = all.get(self.selected).filter(openable) else {
            return;
        };
        self.set_overlay(Overlay::None);
        if item.kind == Kind::Context {
            return self.open_context_pane(item, true);
        }
        let pane = self.focused.clone();
        if let Some((name, params)) = open_saved_host_tab_call(item, &pane) {
            self.action(name, params);
        }
    }

    /// Marks the host a favorite, or unmarks it (`host.edit`, local data only), and keeps the
    /// selection on it as it moves between sections.
    pub(super) fn toggle_connection_favorite(&mut self, id: &str) {
        let Some(host) = self.conn.hosts.iter().find(|host| host.id == id) else {
            return;
        };
        let favorite = !host.favorite;
        self.action("host.edit", json!({"host_id": id, "favorite": favorite}));
        self.refresh_hosts();
        if let Some(at) = items(self)
            .iter()
            .position(|item| item.id.as_deref() == Some(id))
        {
            self.selected = at;
            self.conn.action = 0;
        }
    }

    /// Keys while the popover is open. Always consumes the key.
    pub(super) fn connections_key(&mut self, key: &winit::keyboard::Key, text: Option<&str>) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        if self.conn.keys.open {
            return self.keys_key(key);
        }
        if self.conn.import.is_some() {
            self.ssh_import_key(key);
            self.sync();
            return;
        }
        if self.conn.forwards.is_some() {
            self.forwards_key(key);
            return self.sync();
        }
        let count = self.connection_row_count();
        // ⌘ on macOS, Ctrl elsewhere: the popover's own chords.
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        // The favorite chord is the palette's (`palette.favorite_key`), so one setting marks a
        // favorite everywhere.
        if super::keyboard::key_chord(key, self.modifiers).as_deref()
            == Some(self.palette_favorite_key.as_str())
        {
            if let Some(id) = items(self).get(self.selected).and_then(|i| i.id.clone()) {
                self.toggle_connection_favorite(&id);
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        match key {
            WinitKey::Named(NamedKey::Enter) if primary => self.open_selected_connection_in_tab(),
            WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1));
                self.conn.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                self.selected = self.selected.saturating_sub(1);
                self.conn.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowRight) => self.connection_action_step(true),
            WinitKey::Named(NamedKey::ArrowLeft) => self.connection_action_step(false),
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(target) = self.selected_connection_target() {
                    self.run_connection_target(target);
                }
            }
            WinitKey::Named(NamedKey::Backspace) => {
                self.query.pop();
                self.selected = 0;
                self.conn.action = 0;
                self.conn.first = 0;
            }
            WinitKey::Named(NamedKey::Space) if text.is_some() => {
                self.query.push(' ');
                self.selected = 0;
            }
            WinitKey::Character(_)
                if !self.modifiers.control_key()
                    && !self.modifiers.super_key()
                    && !self.modifiers.alt_key() =>
            {
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    self.query.push_str(text);
                    self.selected = 0;
                    self.conn.action = 0;
                    self.conn.first = 0;
                }
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// A press while the popover is open. True when it took the press.
    pub(super) fn connections_click(&mut self) -> bool {
        if self.conn.keys.open {
            return self.keys_click();
        }
        if self.conn.import.is_some() {
            let took = self.ssh_import_click();
            self.sync();
            return took;
        }
        if self.conn.forwards.is_some() {
            let took = self.forwards_click();
            self.sync();
            return took;
        }
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        let pop = Popover::new(self, width, height);
        if let Some(target) = pop.hit(point) {
            self.run_connection_target(target);
            self.sync();
            return true;
        }
        if super::scene::contains(pop.panel, point) {
            return true;
        }
        // The chip toggles it; any other press closes it.
        self.set_overlay(Overlay::None);
        self.sync();
        true
    }

    /// The accessibility rows: each row, then each of its actions, then Add Host.
    pub(super) fn accessible_connections(&self) -> super::panels::AccessiblePanel {
        let all = items(self);
        let mut rows = Vec::new();
        for (index, item) in all.iter().enumerate() {
            let place = match item.panes.len() {
                0 => String::new(),
                1 => ", 1 pane".to_owned(),
                n => format!(", {n} panes"),
            };
            let mut name = if item.kind != Kind::Host {
                // A context or a record: its words say what it is.
                let what = match item.kind {
                    Kind::Context => "Kubernetes context ",
                    _ => "",
                };
                format!("{what}{}, {}", item.label, item.subtitle)
            } else if item.id.is_none() {
                format!("{}, local, {}{place}", item.label, item.link.word())
            } else {
                format!(
                    "{}, {}, {}, {}{place}",
                    item.label,
                    item.destination,
                    item.link.word(),
                    item.subtitle.split(" \u{b7} ").next().unwrap_or("")
                )
            };
            if item.favorite {
                name.push_str(", favorite");
            }
            if let Some(group) = &item.group {
                name.push_str(&format!(", group {group}"));
            }
            if !item.section.title.is_empty() {
                name.push_str(&format!(", in {}", item.section.title));
            }
            let base = A11Y_CONNECTIONS + 1 + (index as u64) * 4;
            rows.push((base, name, index == self.selected));
            for (k, action) in item.actions().into_iter().enumerate() {
                rows.push((
                    base + 1 + k as u64,
                    format!("{}: {}", action.label(), item.label),
                    false,
                ));
            }
            // The fourth slot of a saved host's row is its favorite toggle (rows offer at most
            // two actions).
            if item.id.is_some() && item.kind == Kind::Host {
                let verb = if item.favorite {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                };
                rows.push((base + 3, format!("{verb}: {}", item.label), false));
            }
        }
        rows.push((
            A11Y_CONNECTIONS_ADD,
            "Add Host".to_owned(),
            self.selected == all.len(),
        ));
        rows.push((
            A11Y_CONNECTIONS_SSH,
            "Open SSH Pane Here".to_owned(),
            self.selected == all.len() + 1,
        ));
        rows.insert(
            0,
            (
                A11Y_CONNECTIONS_SEARCH,
                format!("Search hosts, groups and tags: {}", self.query),
                false,
            ),
        );
        super::panels::AccessiblePanel {
            id: A11Y_CONNECTIONS,
            label: "Connections".into(),
            rows,
        }
    }

    /// The host chip as one accessibility row.
    pub(super) fn accessible_host_chip(&self) -> super::panels::AccessiblePanel {
        let chip = self.host_chip();
        super::panels::AccessiblePanel {
            id: A11Y_HOST_CHIP - 1,
            label: "Host".into(),
            rows: vec![(
                A11Y_HOST_CHIP,
                format!("Host {}. Opens Connections", chip.label),
                self.overlay == Overlay::Connections,
            )],
        }
    }

    /// A screen reader's press on a row, an action or Add Host. True when it was one of ours.
    pub(super) fn accessible_connections_click(&mut self, node: accesskit::NodeId) -> bool {
        if node.0 == A11Y_HOST_CHIP {
            self.toggle_connections();
            self.sync();
            return true;
        }
        if self.overlay != Overlay::Connections {
            return false;
        }
        if node.0 == A11Y_CONNECTIONS_ADD {
            self.run_connection_target(Target::AddHost);
            self.sync();
            return true;
        }
        if node.0 == A11Y_CONNECTIONS_SEARCH {
            return true;
        }
        if node.0 == A11Y_CONNECTIONS_SSH {
            self.run_connection_target(Target::SshPane);
            self.sync();
            return true;
        }
        let Some(slot) = node.0.checked_sub(A11Y_CONNECTIONS + 1) else {
            return false;
        };
        let all = items(self);
        let Some(item) = all.get((slot / 4) as usize) else {
            return false;
        };
        let actions = item.actions();
        let k = (slot % 4) as usize;
        if k == 3 {
            if let Some(id) = item.id.clone() {
                self.toggle_connection_favorite(&id);
                self.sync();
            }
            return true;
        }
        let action = if k == 0 {
            actions.first().copied()
        } else {
            actions.get(k - 1).copied()
        };
        if let Some(action) = action {
            self.run_connection_target(Target::Run {
                id: item.id.clone(),
                action,
            });
            self.sync();
        }
        true
    }
}

pub(super) const A11Y_CONNECTIONS: u64 = 0x7800_0000;
pub(super) const A11Y_CONNECTIONS_ADD: u64 = A11Y_CONNECTIONS + 0x1000;
pub(super) const A11Y_CONNECTIONS_SSH: u64 = A11Y_CONNECTIONS + 0x1001;
pub(super) const A11Y_CONNECTIONS_IMPORT: u64 = A11Y_CONNECTIONS + 0x1002;
/// The import view's rows and buttons (`connections_import.rs`).
pub(super) const A11Y_CONNECTIONS_IMPORT_VIEW: u64 = A11Y_CONNECTIONS + 0x2000;
pub(super) const A11Y_CONNECTIONS_SEARCH: u64 = A11Y_CONNECTIONS + 0x1003;
pub(super) const A11Y_CONNECTIONS_KEYS: u64 = A11Y_CONNECTIONS + 0x1004;
pub(super) const A11Y_HOST_CHIP: u64 = 0x7801_0001;
/// Accessibility ids per row: the row, up to three actions, the favorite toggle.
pub(super) const A11Y_STRIDE: u64 = 5;
pub(super) const FAVORITE_SLOT: u64 = 4;

#[path = "connections_a11y.rs"]
mod a11y;
#[path = "connections_import.rs"]
mod import;

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
