//! What the window shows of connections outside Quick Connect and the Connections view: the host
//! chip in the sidebar footer (and the rail's tile) and the location chip of a pane that runs on
//! another machine.
//!
//! Everything here shows what Core says and asks Core to act; it keeps no connection state of its
//! own beyond "a connect the person asked for is still running". The saved hosts and their states
//! come from `host.list` (no network access), a pane's host from `panel.state`. A press on the
//! chip asks for the Connections view (`connections.show`); the only other action sent from here
//! is `host.status`, when a pane on a connected host takes the focus. A pane's context badge is
//! `connections_kube.rs`'s.

use std::collections::HashSet;

use serde_json::json;

use super::appearance::{ChromeColors, Status};
use super::chrome::{self, Icon, LOCAL_HOST};
use super::gpu::{UiColor, UiRect, UiScene};
use super::kit;
use super::process_tile::TileKind;
use super::tokens;
use super::{App, Overlay};

pub(super) use super::cx::hosts::{HostEntry, parse_hosts};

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
}

/// Stable saved-profile identity and launch endpoint retained on a pane for location history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedLocation {
    pub id: String,
    pub label: String,
}

/// What the window keeps about connections.
#[derive(Default)]
pub(super) struct State {
    pub hosts: Vec<HostEntry>,
    /// Hosts with a `host.connect` the person asked for that has not answered.
    pub connecting: HashSet<String>,
    /// The destination whose connection was last asked about because its pane took the focus.
    pub probed: Option<String>,
    /// The ssh config's hosts, while the Connections view's import page lists them.
    pub import: Option<import::ImportView>,
    pub kube: super::connections_kube::State,
    /// Local reads this window asked for that have not answered (`ask_quietly`).
    pub quiet: Vec<String>,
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
        // A read that failed keeps what was known: the next event reads again.
        let Ok(list) = self.rt.call("host.list", json!({})) else {
            return;
        };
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
        if let Some(name) = row.identity.typed.as_deref() {
            return Some(Chip {
                label: format!("{name} (likely)"),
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
    trail: f32,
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
    let full = 8.0 + 14.0 + name_w + word_w + trail + 8.0;
    // The state word goes first when the room is short; the name keeps what is left.
    let used = if full <= w {
        full
    } else {
        (8.0 + 14.0 + name_w + trail + 8.0).min(w)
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
    let text_w = (used - 22.0 - trail - 8.0).max(0.0);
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

// ---------------------------------------------------------------- the app side

impl App {
    /// A press on the host chip or the rail's tile: the Connections view at the focused pane's
    /// saved host, or closed when it is up.
    pub(super) fn open_connections_at_focus(&mut self) {
        if self.overlay == Overlay::ConnectionsView {
            self.cx_close();
            return;
        }
        let mut params = json!({"view": "manage"});
        let row = self.panels.focused_row();
        let id = row.and_then(|row| match &row.saved_host {
            Some(saved) => Some(saved.id.clone()),
            None => {
                let destination = row.host.as_deref()?;
                let mut on = self
                    .conn
                    .hosts
                    .iter()
                    .filter(|h| h.destination == destination);
                // Two profiles on one destination: neither is the pane's.
                on.next()
                    .filter(|_| on.next().is_none())
                    .map(|h| h.id.clone())
            }
        });
        if let Some(id) = id {
            params["host_id"] = json!(id);
        }
        self.cx_ask(params);
    }

    /// An answer from a `host.*` action: the connect is over, and the hosts changed.
    pub(super) fn hosts_answered(&mut self, name: &str) {
        if name == "host.connect" {
            // The id is not in the reply of a failure; nothing is connecting any more.
            self.conn.connecting.clear();
        }
        self.refresh_hosts();
    }

    /// The host chip as one accessibility row.
    pub(super) fn accessible_host_chip(&self) -> super::panels::AccessiblePanel {
        let chip = self.host_chip();
        super::panels::AccessiblePanel {
            id: A11Y_HOST_CHIP - 1,
            label: "Host".into(),
            rows: vec![(
                A11Y_HOST_CHIP,
                match chip.forwards {
                    0 => format!("Host {}. Opens Connections", chip.label),
                    1 => format!(
                        "Host {}. 1 forward open on saved hosts. Opens Connections",
                        chip.label
                    ),
                    n => format!(
                        "Host {}. {n} forwards open on saved hosts. Opens Connections",
                        chip.label
                    ),
                },
                self.overlay == Overlay::ConnectionsView,
            )],
        }
    }

    /// A screen reader's press on the host chip. True when it was the chip.
    pub(super) fn accessible_chip_click(&mut self, node: accesskit::NodeId) -> bool {
        if node.0 != A11Y_HOST_CHIP {
            return false;
        }
        self.open_connections_at_focus();
        self.sync();
        true
    }
}

pub(super) const A11Y_HOST_CHIP: u64 = 0x7801_0001;

#[path = "connections_import.rs"]
mod import;

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
