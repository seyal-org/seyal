//! The menu of a pane header's host chip: a short one for a host a person typed `ssh` to, the
//! saved host's own for a pane opened on one. The same small menu picks a key for a recovery
//! card. While it is open `App::cx_open` is true, so keys, presses, wheel, paste and drops come
//! here and reach no pane.
//!
//! Opening it reads only local records. Nothing is contacted until an item that connects is
//! pressed.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::hosts::hosts_from;
use super::quick::Route;
use super::{A11Y_CHIP_MENU, App, Overlay, UiRect, UiScene, a11y_ids, contains, panels};
use crate::app::gpu::{UiShape, UiText};
use crate::app::{chrome, kit, menu_glyphs, tokens};

#[cfg(test)]
#[path = "chip_menu_tests.rs"]
mod tests;

const UNCONFIRMED: &str = "likely: read from the command, not confirmed";
const TYPED_NOTE: &str = "Forwards and files need a saved host.";

/// What kind of menu a pane's chip has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    Typed,
    Saved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Does {
    SaveAsHost,
    NewPaneTyped,
    CopyAddress,
    NewPane,
    Tab(&'static str),
    Upload,
    Download,
    InstallKey,
    CopyKey(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Plus,
    Prompt,
    Copy,
    Forwards,
    Upload,
    Download,
    Pen,
    Key,
    Clock,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    label: String,
    right: String,
    does: Does,
    mark: Mark,
    enabled: bool,
    /// A separator sits above it.
    ruled: bool,
}

fn item(label: &str, does: Does, mark: Mark) -> Item {
    Item {
        label: label.to_owned(),
        right: String::new(),
        does,
        mark,
        enabled: true,
        ruled: false,
    }
}

/// The parts of a typed destination.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Typed {
    user: Option<String>,
    host: String,
    /// The port typed; none typed is not the same as 22 typed.
    port: Option<u16>,
    /// The pane's own remembered route, when it can be run again as it was.
    route: Option<String>,
    jump: Option<String>,
    identity_file: Option<String>,
    config_file: Option<String>,
    hostname: Option<String>,
    /// The line held more than a saved host can.
    lost: bool,
    /// The line was nothing but user, host and port.
    plain: bool,
}

impl Typed {
    /// `[user@]host`.
    fn address(&self) -> String {
        match &self.user {
            Some(user) => format!("{user}@{}", self.host),
            None => self.host.clone(),
        }
    }

    /// Every field of where it goes; the port as typed.
    fn fields(&self) -> Route<'_> {
        Route {
            user: self.user.as_deref(),
            host: &self.host,
            port: self.port,
            jump: self.jump.as_deref(),
            identity_file: self.identity_file.as_deref(),
            config_file: self.config_file.as_deref(),
            hostname: self.hostname.as_deref(),
        }
    }

    /// `[user@]host[:port]`, the port only when one was typed.
    fn with_port(&self) -> String {
        let Some(port) = self.port else {
            return self.address();
        };
        let user = self.user.as_ref().map(|u| format!("{u}@"));
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{}{host}:{port}", user.unwrap_or_default())
    }
}

struct Menu {
    pane: String,
    /// What it hangs from, in window points.
    anchor: UiRect,
    caption: String,
    items: Vec<Item>,
    footer: Option<&'static str>,
    selected: usize,
    typed: Option<Typed>,
    host_id: Option<String>,
}

#[derive(Default)]
pub(in crate::app) struct State {
    open: Option<Menu>,
}

// ---------------------------------------------------------------- layout

const WIDTH: f32 = 336.0;
/// The height of the chip's pill in a pane header.
const PILL: f32 = 20.0;
const PAD: f32 = kit::SURFACE_PADDING;
const CAPTION: f32 = 28.0;
const ROW: f32 = kit::ROW_MENU;
const FOOTER: f32 = 30.0;

struct Placed {
    panel: UiRect,
    /// Item index and its row.
    rows: Vec<(usize, UiRect)>,
}

fn place(menu: &Menu, width: f32, height: f32) -> Placed {
    let w = WIDTH.min(width - 16.0).max(0.0);
    let fixed = 2.0 * PAD + CAPTION + menu.footer.map_or(0.0, |_| FOOTER);
    let rule = |i: &Item| if i.ruled { kit::RULE_HEIGHT } else { 0.0 };
    // A long key list shows a window of it that holds the selection.
    let room = ((height - 16.0 - fixed) / ROW).floor().max(1.0) as usize;
    let shown = menu.items.len().min(room);
    let first = kit::keep_in_view(0, menu.selected, menu.items.len(), shown);
    let items = &menu.items[first..first + shown];
    let h = fixed + items.iter().map(|i| ROW + rule(i)).sum::<f32>();
    let [ax, ay, _, ah] = menu.anchor;
    let x = ax.min(width - w - 8.0).max(8.0);
    let below = ay + ah + 4.0;
    let y = if below + h <= height - 8.0 {
        below
    } else {
        (ay - 4.0 - h).max(8.0)
    };
    let mut top = y + PAD + CAPTION;
    let rows = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            top += rule(item);
            let rect = [x + PAD, top, w - 2.0 * PAD, ROW];
            top += ROW;
            (first + i, rect)
        })
        .collect();
    Placed {
        panel: [x, y, w, h],
        rows,
    }
}

fn mark_shape(scene: &mut UiScene, [x, y]: [f32; 2], mark: Mark, color: [u8; 4]) {
    let line = |scene: &mut UiScene, a: [f32; 2], b: [f32; 2]| {
        scene.shape(UiShape::stroke(
            [x + a[0], y + a[1]],
            [x + b[0], y + b[1]],
            1.5,
            color,
        ));
    };
    let ring = |scene: &mut UiScene, rect: UiRect, radius: f32| {
        scene.shape(UiShape {
            rect: [x + rect[0], y + rect[1], rect[2], rect[3]],
            border: color,
            border_width: Some(1.4),
            radii: [radius; 4],
            ..UiShape::default()
        });
    };
    let lines: &[([f32; 2], [f32; 2])] = match mark {
        Mark::Pen => return menu_glyphs::draw(scene, [x, y], menu_glyphs::Glyph::Pen, color),
        Mark::Copy => return menu_glyphs::draw(scene, [x, y], menu_glyphs::Glyph::Copy, color),
        Mark::Plus => &[([-5.0, 0.0], [5.0, 0.0]), ([0.0, -5.0], [0.0, 5.0])],
        Mark::Prompt => &[
            ([-5.0, -4.0], [-1.0, 0.0]),
            ([-1.0, 0.0], [-5.0, 4.0]),
            ([1.0, 4.5], [6.0, 4.5]),
        ],
        Mark::Forwards => &[
            ([-5.0, -3.0], [5.0, -3.0]),
            ([2.0, -6.0], [5.0, -3.0]),
            ([2.0, 0.0], [5.0, -3.0]),
            ([-5.0, 3.0], [5.0, 3.0]),
            ([-2.0, 0.0], [-5.0, 3.0]),
            ([-2.0, 6.0], [-5.0, 3.0]),
        ],
        Mark::Upload => &[
            ([0.0, -5.0], [0.0, 3.0]),
            ([-3.5, -1.5], [0.0, -5.0]),
            ([3.5, -1.5], [0.0, -5.0]),
            ([-5.0, 6.0], [5.0, 6.0]),
        ],
        Mark::Download => &[
            ([0.0, -5.0], [0.0, 3.0]),
            ([-3.5, -0.5], [0.0, 3.0]),
            ([3.5, -0.5], [0.0, 3.0]),
            ([-5.0, 6.0], [5.0, 6.0]),
        ],
        Mark::Key => {
            ring(scene, [-6.0, -3.0, 6.0, 6.0], 3.0);
            &[([0.0, 0.0], [6.0, 0.0]), ([5.0, 0.0], [5.0, 3.0])]
        }
        Mark::Clock => {
            ring(scene, [-6.0, -6.0, 12.0, 12.0], 6.0);
            &[([0.0, -3.0], [0.0, 0.0]), ([0.0, 0.0], [2.5, 1.5])]
        }
        Mark::Agent => {
            ring(scene, [-6.0, -3.0, 12.0, 9.0], 2.5);
            &[
                ([0.0, -6.0], [0.0, -3.0]),
                ([-2.5, 1.0], [-2.5, 1.6]),
                ([2.5, 1.0], [2.5, 1.6]),
            ]
        }
    };
    for (a, b) in lines {
        line(scene, *a, *b);
    }
}

// ---------------------------------------------------------------- opening

impl App {
    /// The menu `pane`'s chip has: none for a local pane, a location nobody knows, or a route
    /// that is neither typed nor a saved host.
    pub(in crate::app) fn chip_kind(&self, pane: &str) -> Option<Kind> {
        let row = self.panels.pane_metadata(pane)?;
        // The order `pane_location` picks the chip's words in.
        if row.host.is_some() {
            return row.saved_host.as_ref().map(|_| Kind::Saved);
        }
        if row.endpoint_unknown {
            return None;
        }
        if row.identity.typed.is_some() {
            return row.typed_ssh.as_ref().map(|_| Kind::Typed);
        }
        row.saved_host.as_ref().map(|_| Kind::Saved)
    }

    /// The pill of a chip whose room is `rect`: the menu hangs from it and it wears the ring.
    fn chip_pill([x, y, w, h]: UiRect) -> UiRect {
        let height = PILL.min(h);
        [x, y + (h - height) * 0.5, w, height]
    }

    /// Where `pane`'s chip is, in window points.
    fn chip_anchor(&self, pane: &str) -> Option<UiRect> {
        self.pane_location_rect(pane)
    }

    fn typed_menu(&self, pane: &str, anchor: UiRect) -> Option<Menu> {
        let row = self.panels.pane_metadata(pane)?;
        let typed = row.typed_ssh.as_ref()?;
        let name = panels::plain(row.identity.typed.as_deref()?, 64);
        let mut items = vec![
            item("Save as Host\u{2026}", Does::SaveAsHost, Mark::Plus),
            item("New Pane Here", Does::NewPaneTyped, Mark::Prompt),
            item("Copy Address", Does::CopyAddress, Mark::Copy),
        ];
        // A cleaned value is shown and copied as text, never opened or saved.
        let own_route = typed.typed_id.is_some() && typed.replay;
        if typed.altered {
            items.retain(|i| match i.does {
                Does::SaveAsHost => false,
                Does::NewPaneTyped => own_route,
                _ => true,
            });
        }
        Some(Menu {
            pane: pane.to_owned(),
            anchor,
            caption: format!("{name} (likely)"),
            items,
            footer: Some(TYPED_NOTE),
            selected: 0,
            typed: Some(Typed {
                user: typed.user.as_deref().map(|u| u.trim().to_owned()),
                host: typed.destination.trim().to_owned(),
                port: typed.port,
                jump: typed.jump.clone(),
                identity_file: typed.identity_file.clone(),
                config_file: typed.config_file.clone(),
                hostname: typed.hostname.clone(),
                lost: typed.other_options || !typed.replay,
                route: typed.typed_id.clone().filter(|_| typed.replay),
                plain: typed.plain && typed.typed_id.is_none(),
            }),
            host_id: None,
        })
    }

    fn saved_menu(&mut self, pane: &str, anchor: UiRect) -> Option<Menu> {
        let saved = self.panels.pane_metadata(pane)?.saved_host.clone()?;
        // Local records only: the profiles, and the grants that name them.
        self.refresh_hosts();
        let hosts = self.call("host.list", json!({}));
        let host = hosts_from(&hosts).into_iter().find(|h| h.id == saved.id);
        let tokens = self.call("token.list", json!({}));
        let agents = crate::app::connections_agents::count_for(&tokens, &saved.id).min(999);
        let label = panels::plain(&saved.label, 64);
        let caption = match &host {
            Some(host) => format!("{label} \u{b7} {}", host.address),
            None => label,
        };
        let open = host.as_ref().map_or(0, |h| h.forwards_open);
        // Files are copied to and from a pane that is on the host, not a restored one.
        let live = self.transfer_host(pane).is_some();
        let mut items = vec![
            item("New Pane Here", Does::NewPane, Mark::Plus),
            item("Forwards\u{2026}", Does::Tab("forwards"), Mark::Forwards),
            item("Upload File\u{2026}", Does::Upload, Mark::Upload),
            item("Download File\u{2026}", Does::Download, Mark::Download),
            item("Host Details", Does::Tab("details"), Mark::Pen),
            item("Install Key\u{2026}", Does::InstallKey, Mark::Key),
            item("Activity", Does::Tab("activity"), Mark::Clock),
            item("Agent Access", Does::Tab("agents"), Mark::Agent),
        ];
        for entry in &mut items {
            match entry.does {
                Does::Tab("forwards") if open > 0 => entry.right = format!("{open} open"),
                Does::Tab("agents") if agents > 0 => entry.right = agents.to_string(),
                Does::Upload | Does::Download => entry.enabled = live,
                Does::Tab("details") => entry.ruled = true,
                _ => {}
            }
        }
        Some(Menu {
            pane: pane.to_owned(),
            anchor,
            caption,
            items,
            footer: None,
            selected: 0,
            typed: None,
            host_id: Some(saved.id),
        })
    }

    fn open_chip_menu(&mut self, pane: &str, anchor: UiRect) -> bool {
        let anchor = Self::chip_pill(anchor);
        let menu = match self.chip_kind(pane) {
            Some(Kind::Typed) => self.typed_menu(pane, anchor),
            Some(Kind::Saved) => self.saved_menu(pane, anchor),
            None => None,
        };
        let Some(menu) = menu else {
            return false;
        };
        self.cx_show_menu(menu);
        true
    }

    /// The pane whose chip the open menu hangs from.
    #[cfg(test)]
    pub(in crate::app) fn chip_menu_pane(&self) -> Option<&str> {
        self.cx.chip.open.as_ref().map(|menu| menu.pane.as_str())
    }

    fn cx_show_menu(&mut self, menu: Menu) {
        self.cancel_recovery_key_picker();
        self.preedit.clear();
        self.clear_hover_link();
        self.cx.chip.open = Some(menu);
        self.force_dirty = true;
    }

    /// The keys `sshkey.list` answered with, to copy one's public part.
    pub(in crate::app) fn chip_keys_menu(&mut self, pane: &str, anchor: UiRect, list: &Value) {
        let items: Vec<Item> = list["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|key| {
                let file = key["file"].as_str()?;
                let name = std::path::Path::new(file).file_name()?.to_string_lossy();
                let mut entry = item(
                    &panels::plain(&name, 64),
                    Does::CopyKey(file.to_owned()),
                    Mark::Key,
                );
                entry.right = panels::plain(key["type"].as_str().unwrap_or(""), 16);
                Some(entry)
            })
            .take(64)
            .collect();
        if items.is_empty() {
            self.failed(
                "Couldn\u{2019}t copy a public key",
                "There is no key in your key folder.",
            );
            return;
        }
        // An answer that arrives under a dialog opens nothing.
        if self.overlay != Overlay::None {
            return;
        }
        self.cx_show_menu(Menu {
            pane: pane.to_owned(),
            anchor,
            caption: "Copy Public Key".into(),
            items,
            footer: None,
            selected: 0,
            typed: None,
            host_id: None,
        });
    }

    /// A press on `pane`'s header, before its buttons; `point` is in the pane's coordinates.
    pub(in crate::app) fn chip_menu_click(&mut self, pane: &str, point: (f32, f32)) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let Some(anchor) = self
            .chip_anchor(pane)
            .filter(|rect| contains(*rect, [point.0, point.1]))
        else {
            return false;
        };
        let opened = self.open_chip_menu(pane, anchor);
        self.sync();
        opened
    }

    pub(in crate::app) fn chip_menu_open(&self) -> bool {
        self.overlay == Overlay::None
            && self
                .cx
                .chip
                .open
                .as_ref()
                .is_some_and(|menu| self.views.iter().any(|view| view.pane == menu.pane))
    }

    pub(in crate::app) fn chip_menu_close(&mut self) {
        if self.cx.chip.open.take().is_some() {
            self.force_dirty = true;
        }
    }

    // ------------------------------------------------------------ input

    pub(in crate::app) fn chip_menu_key(&mut self, key: &WinitKey) {
        let Some(menu) = self.cx.chip.open.as_mut() else {
            return;
        };
        let count = menu.items.len();
        let step = |from: usize, by: usize| {
            (1..=count)
                .map(|n| (from + n * by) % count)
                .find(|i| menu.items[*i].enabled)
                .unwrap_or(from)
        };
        match key {
            WinitKey::Named(NamedKey::ArrowDown) => menu.selected = step(menu.selected, 1),
            WinitKey::Named(NamedKey::ArrowUp) => menu.selected = step(menu.selected, count - 1),
            WinitKey::Named(NamedKey::Enter) => {
                let at = menu.selected;
                self.chip_menu_run(at);
            }
            WinitKey::Named(NamedKey::Escape) => self.chip_menu_close(),
            _ => {}
        }
    }

    /// The item under a window point, and whether the point is on the menu at all.
    fn chip_menu_at(&self, point: [f32; 2]) -> (bool, Option<usize>) {
        let Some(menu) = self.cx.chip.open.as_ref() else {
            return (false, None);
        };
        let [_, _, width, height] = self.geometry().viewport;
        let placed = place(menu, width, height);
        let item = placed
            .rows
            .iter()
            .find(|(i, rect)| menu.items[*i].enabled && contains(*rect, point))
            .map(|(i, _)| *i);
        (contains(placed.panel, point), item)
    }

    /// A press while the menu is open, at a window point.
    pub(in crate::app) fn chip_menu_pick(&mut self, point: (f32, f32)) -> bool {
        match self.chip_menu_at([point.0, point.1]) {
            (_, Some(at)) => self.chip_menu_run(at),
            (false, None) => self.chip_menu_close(),
            (true, None) => {}
        }
        true
    }

    pub(in crate::app) fn chip_menu_hover(&mut self) {
        let (_, item) = self.chip_menu_at(self.logical_pointer());
        if let (Some(at), Some(menu)) = (item, self.cx.chip.open.as_mut())
            && menu.selected != at
        {
            menu.selected = at;
            self.force_dirty = true;
            self.sync();
        }
    }

    // ------------------------------------------------------------ acting

    fn chip_menu_run(&mut self, at: usize) {
        let Some(item) = self.cx.chip.open.as_ref().and_then(|m| m.items.get(at)) else {
            return;
        };
        if !item.enabled {
            return;
        }
        let does = item.does.clone();
        let Some(menu) = self.cx.chip.open.take() else {
            return;
        };
        let pane = menu.pane.clone();
        let host_id = menu.host_id.clone().unwrap_or_default();
        self.force_dirty = true;
        match does {
            Does::SaveAsHost => {
                if let Some(typed) = &menu.typed {
                    super::quick::save_route(self, &typed.fields(), typed.lost);
                }
            }
            Does::NewPaneTyped => {
                if let Some(typed) = &menu.typed {
                    self.new_pane_typed(&pane, typed);
                }
            }
            Does::CopyAddress => {
                if let Some(typed) = &menu.typed {
                    self.copy_hint(&typed.with_port());
                }
            }
            Does::NewPane | Does::Upload | Does::Download
                if !super::panel::settle(self, &host_id) => {}
            Does::NewPane => self.hook_action(
                "remote.open_session",
                json!({"host_id": host_id, "pane": pane, "placement": "split", "dir": "right"}),
            ),
            Does::Tab(tab) => {
                self.cx_ask(json!({"view": "manage", "host_id": host_id, "tab": tab}));
            }
            Does::Upload => self.upload_from_chip(&pane),
            Does::Download => self.open_download(&pane),
            Does::InstallKey => self.cx_card(super::cards::Card::InstallKey { host_id, key: None }),
            Does::CopyKey(file) => self.copy_public_key(&file),
        }
    }

    /// The pane's own route again, beside `pane`: by its remembered entry, or written again
    /// when the line was nothing but an address. Else nothing is guessed: the line may have said
    /// more (a key, a jump host), so Quick Connect opens with the address and the person chooses.
    fn new_pane_typed(&mut self, pane: &str, typed: &Typed) {
        let mut params = json!({"pane": pane, "placement": "split", "dir": "right"});
        match &typed.route {
            Some(id) => params["typed_id"] = json!(id),
            // `host:port` is not something ssh reads: the port goes as its option.
            None if typed.plain => {
                params["text"] = json!(match typed.port {
                    Some(port) => format!("ssh -p {port} {}", typed.address()),
                    None => typed.address(),
                });
            }
            None => return self.cx_ask(json!({"view": "quick", "text": typed.with_port()})),
        }
        self.hook_action("remote.open_typed", params);
    }

    /// With a file chooser the pick goes to the same card a dropped file does.
    #[cfg(all(target_os = "macos", not(test)))]
    fn upload_from_chip(&mut self, pane: &str) {
        let session = self
            .views
            .iter()
            .find(|view| view.pane == pane)
            .map(|view| view.session.clone());
        if let (Some(session), Some(path)) = (session, crate::app::folder_picker::choose_file("")) {
            self.drop_upload(&session, std::path::Path::new(&path));
        }
    }

    /// Without one the person types the paths, in the form the Download entry also uses.
    #[cfg(any(not(target_os = "macos"), test))]
    fn upload_from_chip(&mut self, pane: &str) {
        let Some(saved) = self.transfer_host(pane) else {
            return;
        };
        let label = panels::plain(&saved.label, 64);
        let mut row = crate::app::palette_rows::local_row(
            &format!("Upload to {label}\u{2026}"),
            "Copy a file from this computer to the host, with its checksum checked.",
            "Connections",
            Value::Null,
        );
        row.as_object_mut().map(|o| o.remove("run"));
        row["name"] = json!("host.copy_to");
        row["key"] = json!(format!("host.copy_to:{}", saved.id));
        row["args"] = json!([
            {"name": "host_id", "type": "string", "required": true},
            {"name": "local_path", "type": "string", "required": true},
            {"name": "remote_path", "type": "string", "required": true},
        ]);
        row["preset"] = json!({"host_id": saved.id});
        row["labels"] = json!({"local_path": "File on this computer",
            "remote_path": "Save on the host as"});
        row["submit"] = json!("Upload");
        self.set_overlay(Overlay::Palette);
        self.start_palette_action("host.copy_to".to_owned(), &row, false);
    }

    // ------------------------------------------------------------ drawing

    pub(in crate::app) fn chip_menu_draw(&self, scene: &mut UiScene, width: f32, height: f32) {
        let Some(menu) = self.cx.chip.open.as_ref() else {
            return;
        };
        let colors = self.chrome_colors();
        scene.start_overlay();
        scene.start_popover();
        // A host's menu marks the chip it came from.
        if menu.typed.is_some() || menu.host_id.is_some() {
            kit::focus_ring(scene, menu.anchor, colors);
        }
        let placed = place(menu, width, height);
        kit::popover_surface(scene, placed.panel, kit::Radius::Popover, colors);
        let [x, y, w, h] = placed.panel;
        scene.text(UiText {
            rect: [x + PAD + 12.0, y + PAD + 4.0, w - 2.0 * PAD - 24.0, 18.0],
            text: menu.caption.clone(),
            color: tokens::text_secondary(colors.dark),
            size: 11.5,
            weight: true,
            ..UiText::default()
        });
        for (i, rect) in placed.rows {
            let item = &menu.items[i];
            let [rx, ry, rw, rh] = rect;
            if item.ruled {
                kit::menu_rule(scene, x + PAD, ry - kit::RULE_HEIGHT, w - 2.0 * PAD, colors);
            }
            let lit = i == menu.selected && item.enabled;
            if lit {
                scene.shape(tokens::menu_lens_shape(
                    rect,
                    tokens::RADIUS_MENU_ROW,
                    colors.accent,
                ));
            }
            let (ink, icon, hint) = if lit {
                (
                    tokens::ON_LENS,
                    tokens::ON_LENS_MUTED,
                    tokens::ON_LENS_MUTED,
                )
            } else if item.enabled {
                let second = tokens::text_secondary(colors.dark);
                (colors.text, second, tokens::text_tertiary(colors.dark))
            } else {
                let faint = tokens::text_tertiary(colors.dark);
                (faint, faint, faint)
            };
            mark_shape(scene, [rx + 19.0, ry + rh * 0.5], item.mark, icon);
            let right = if item.right.is_empty() {
                0.0
            } else {
                kit::text_width(&item.right, 12.0) + 4.0
            };
            chrome::label(
                scene,
                [rx + 36.0, ry, (rw - 36.0 - 12.0 - right).max(0.0), rh],
                &item.label,
                13.0,
                ink,
                false,
            );
            chrome::label(
                scene,
                [rx + rw - 12.0 - right, ry, right, rh],
                &item.right,
                12.0,
                hint,
                false,
            );
        }
        if let Some(footer) = menu.footer {
            chrome::label(
                scene,
                [
                    x + PAD + 12.0,
                    y + h - PAD - FOOTER,
                    w - 2.0 * PAD - 24.0,
                    FOOTER,
                ],
                footer,
                12.0,
                tokens::text_secondary(colors.dark),
                false,
            );
        }
    }

    /// The words under the pointer on a typed host's chip: the chip, in window points, and why
    /// it says "likely".
    pub(in crate::app) fn chip_tooltip(&self) -> Option<(UiRect, String)> {
        if self.overlay != Overlay::None || self.cx_open() {
            return None;
        }
        let (view, _, point) = self.pane_at(self.logical_pointer())?;
        if self.chip_kind(&view.pane) != Some(Kind::Typed) {
            return None;
        }
        let rect = self
            .chip_anchor(&view.pane)
            .filter(|rect| contains(*rect, point))?;
        let name = self
            .panels
            .pane_metadata(&view.pane)?
            .identity
            .typed
            .as_deref()?;
        Some((rect, format!("{}, {UNCONFIRMED}", panels::plain(name, 64))))
    }

    // ------------------------------------------------------------ screen reader

    /// The open menu.
    pub(in crate::app) fn chip_menu_accessible(&self) -> Option<panels::AccessiblePanel> {
        let menu = self
            .cx
            .chip
            .open
            .as_ref()
            .filter(|_| self.chip_menu_open())?;
        let mut rows: Vec<(u64, String, bool)> = menu
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let mut said = item.label.clone();
                if !item.right.is_empty() {
                    said = format!("{said}, {}", item.right);
                }
                if !item.enabled {
                    said.push_str(", unavailable");
                }
                (A11Y_CHIP_MENU + 1 + i as u64, said, i == menu.selected)
            })
            .collect();
        if let Some(footer) = menu.footer {
            rows.push((A11Y_CHIP_MENU + 0x800, footer.to_owned(), false));
        }
        self.cx.ids.bind(&mut rows, self.chip_menu_keys());
        Some(panels::AccessiblePanel {
            id: A11Y_CHIP_MENU,
            label: menu.caption.clone(),
            rows,
        })
    }

    /// The open menu's items by the pane, the host and what each does.
    pub(in crate::app) fn chip_menu_keys(&self) -> Vec<(u64, String)> {
        let Some(menu) = self.cx.chip.open.as_ref() else {
            return Vec::new();
        };
        let items = menu.items.iter().enumerate();
        items
            .map(|(i, item)| {
                let at = A11Y_CHIP_MENU + 1 + i as u64;
                let host = menu.host_id.as_deref().unwrap_or("");
                (at, format!("chip {} {host} {:?}", menu.pane, item.does))
            })
            .collect()
    }

    pub(in crate::app) fn chip_menu_accessible_click(&mut self, node: accesskit::NodeId) {
        let at = self.cx.ids.place(node.0, self.chip_menu_keys());
        if let Some(at) = at.and_then(|at| at.checked_sub(A11Y_CHIP_MENU + 1)) {
            self.chip_menu_run(at as usize);
        }
    }

    /// The chips of the shown panes as a screen reader's buttons, menu closed.
    pub(in crate::app) fn chip_rows(&self) -> Vec<(u64, String, bool)> {
        self.views
            .iter()
            .enumerate()
            .filter_map(|(i, view)| {
                let kind = self.chip_kind(&view.pane)?;
                let row = self.panels.pane_metadata(&view.pane)?;
                let said = match kind {
                    Kind::Typed => format!(
                        "{}, {UNCONFIRMED}, host menu",
                        panels::plain(row.identity.typed.as_deref()?, 64)
                    ),
                    Kind::Saved => format!(
                        "{}, host menu",
                        panels::plain(&row.saved_host.as_ref()?.label, 64)
                    ),
                };
                Some((A11Y_CHIP_MENU + 0x1000 + i as u64, said, false))
            })
            .collect()
    }

    /// What each of [`Self::chip_rows`] stands for: the chip of its pane.
    pub(in crate::app) fn chip_keys(&self) -> a11y_ids::Keys {
        self.views
            .iter()
            .enumerate()
            .filter(|(_, view)| self.chip_kind(&view.pane).is_some())
            .map(|(i, view)| {
                let at = A11Y_CHIP_MENU + 0x1000 + i as u64;
                (at, format!("chip {}", view.pane))
            })
            .collect()
    }

    pub(in crate::app) fn chip_row_click(&mut self, node: accesskit::NodeId) -> bool {
        let Some(at) = node.0.checked_sub(A11Y_CHIP_MENU + 0x1000) else {
            return false;
        };
        let Some(pane) = self.views.get(at as usize).map(|view| view.pane.clone()) else {
            return false;
        };
        let anchor = self.chip_anchor(&pane).unwrap_or_default();
        let opened = self.open_chip_menu(&pane, anchor);
        self.sync();
        opened
    }
}
