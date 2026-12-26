//! "Import from SSH Config…" in the Connections popover (#447): Core's `host.import_ssh_config`
//! dry run lists the config's hosts with their status, the person ticks the new ones, and the
//! confirmed import answers with a summary. Nothing is saved before Import is pressed, and the
//! window never reads the ssh config itself: every fact here comes from that one Core action.

use serde_json::{Value, json};

use super::super::cx::cards::{Ctl, IMPORT_ROW, Pen};
use super::super::gpu::{UiRect, UiScene};
use super::super::kit::{self, ButtonKind, RowSpec, RowState, Weight};
use super::super::process_tile::TileKind;
use super::{ADD_ROW, App, PAD, ROW, WIDTH};

const ACTION: &str = "host.import_ssh_config";
/// The height of the message that stands in for the list (reading, failure, summary).
const MESSAGE: f32 = 170.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) enum Phase {
    /// The dry run is running (`ssh -G` for each alias).
    #[default]
    Reading,
    /// The confirmed import is running.
    Importing,
    Failed(String),
    Choose,
    Done {
        imported: usize,
        not_imported: Vec<String>,
    },
}

/// One alias of the config as the dry run reported it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Row {
    pub alias: String,
    pub detail: String,
    /// `user@host[:port]` and the jump host, for the Connections view's page.
    pub place: String,
    /// Core's status word for the alias.
    pub status: String,
    pub reason: String,
    /// Only a `new` alias can be imported.
    pub can: bool,
    pub picked: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct ImportView {
    pub phase: Phase,
    /// The config file, once Core has named it.
    pub path: String,
    pub rows: Vec<Row>,
    /// `Host` patterns that name no single host (wildcards, negations).
    pub patterns: usize,
    /// The keyboard lens: a row, then Import (`rows.len()`), then Back.
    pub selected: usize,
    pub first: usize,
    pub wheel: f32,
}

impl ImportView {
    fn picked(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.can && r.picked)
            .map(|r| r.alias.clone())
            .collect()
    }

    /// The footer buttons of this phase, in order.
    fn buttons(&self) -> Vec<Button> {
        match self.phase {
            Phase::Choose => vec![Button::Import, Button::Back],
            Phase::Done { .. } => vec![Button::Done],
            _ => vec![Button::Back],
        }
    }

    /// Reads a dry run's reply into rows; every `new` alias starts ticked.
    fn read_candidates(&mut self, v: &Value) {
        self.path = v["path"].as_str().unwrap_or("").to_owned();
        self.patterns = v["skipped"].as_array().map_or(0, Vec::len);
        self.rows = v["candidates"]
            .as_array()
            .map(|cs| cs.iter().map(row_of).collect())
            .unwrap_or_default();
        self.selected = 0;
        self.first = 0;
        self.phase = Phase::Choose;
    }
}

fn row_of(c: &Value) -> Row {
    let e = &c["effective"];
    let mut place = String::new();
    if let Some(host) = e["hostname"].as_str() {
        if let Some(user) = e["user"].as_str().filter(|u| !u.is_empty()) {
            place = format!("{user}@");
        }
        place.push_str(host);
        if let Some(port) = e["port"].as_u64().filter(|p| *p != 22) {
            place.push_str(&format!(":{port}"));
        }
        if e["proxy_jump"].is_string() {
            place.push_str(" \u{b7} via jump host");
        }
    }
    let reason = c["reason"].as_str().unwrap_or("");
    let status = c["status"].as_str().unwrap_or("");
    let detail = match status {
        "new" => format!("New \u{b7} {place}"),
        "already_saved" => format!("Already saved \u{b7} {place}"),
        "conflict" => format!("Not imported: {reason}"),
        _ => format!("Skipped: {reason}"),
    };
    let mut at = place
        .strip_suffix(" \u{b7} via jump host")
        .unwrap_or(&place)
        .to_owned();
    if let Some(jump) = e["proxy_jump"].as_str() {
        at.push_str(&format!(" \u{b7} through {jump}"));
    }
    Row {
        alias: c["alias"].as_str().unwrap_or("").to_owned(),
        detail,
        place: super::super::panels::plain(&at, 300),
        status: status.to_owned(),
        reason: super::super::panels::plain(reason, 300),
        can: status == "new",
        picked: status == "new",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Button {
    Import,
    Back,
    Done,
}

impl Button {
    fn title(self, count: usize) -> String {
        match self {
            Button::Import if count == 1 => "Import 1 Host".to_owned(),
            Button::Import => format!("Import {count} Hosts"),
            Button::Back => "Back".to_owned(),
            Button::Done => "Done".to_owned(),
        }
    }
}

/// What a press or Enter reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Hit {
    Row(usize),
    Button(Button),
}

/// Where everything is, anchored like the host list.
pub(in crate::app) struct Sheet {
    pub panel: UiRect,
    pub header: UiRect,
    /// Shown rows: index into `ImportView::rows` and rect; or the message area.
    pub rows: Vec<(usize, UiRect)>,
    pub message: Option<UiRect>,
    pub rule: f32,
    pub buttons: Vec<(Button, UiRect)>,
    pub capacity: usize,
}

impl Sheet {
    pub(in crate::app) fn new(app: &App, view: &ImportView, width: f32, height: f32) -> Self {
        let anchor = app.host_anchor();
        let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
        let bottom = (anchor[1] - 6.0).min(height - 8.0);
        let top_limit = super::super::scene::TITLE_HEIGHT + 8.0;
        let buttons = view.buttons();
        let fixed =
            PAD * 2.0 + kit::GROUP_HEIGHT + kit::RULE_HEIGHT + buttons.len() as f32 * ADD_ROW;
        let room = (bottom - top_limit - fixed).max(ROW);
        let capacity = (room / ROW).floor().max(1.0) as usize;
        let list = view.phase == Phase::Choose && !view.rows.is_empty();
        let first = if list {
            view.first.min(view.rows.len().saturating_sub(capacity))
        } else {
            0
        };
        let shown = if list {
            view.rows.len().min(capacity)
        } else {
            0
        };
        let body = if list {
            shown as f32 * ROW
        } else {
            MESSAGE.min(room)
        };
        let y = (bottom - fixed - body).max(top_limit);
        let inner = WIDTH - 2.0 * PAD;
        let mut top = y + PAD;
        let header = [x + PAD, top, inner, kit::GROUP_HEIGHT];
        top += kit::GROUP_HEIGHT;
        let mut rows = Vec::new();
        let mut message = None;
        if list {
            for index in first..first + shown {
                rows.push((index, [x + PAD, top, inner, ROW]));
                top += ROW;
            }
        } else {
            message = Some([x + PAD, top, inner, body]);
            top += body;
        }
        let rule = top;
        top += kit::RULE_HEIGHT;
        let mut placed = Vec::new();
        for b in buttons {
            placed.push((b, [x + PAD, top, inner, ADD_ROW]));
            top += ADD_ROW;
        }
        top += PAD;
        Self {
            panel: [x, y, WIDTH, top - y],
            header,
            rows,
            message,
            rule,
            buttons: placed,
            capacity,
        }
    }

    pub(in crate::app) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        let inside = |r: UiRect| super::super::scene::contains(r, point);
        if let Some((index, _)) = self.rows.iter().find(|(_, r)| inside(*r)) {
            return Some(Hit::Row(*index));
        }
        self.buttons
            .iter()
            .find(|(_, r)| inside(*r))
            .map(|(b, _)| Hit::Button(*b))
    }
}

pub(in crate::app) fn draw(
    app: &App,
    view: &ImportView,
    scene: &mut UiScene,
    width: f32,
    height: f32,
) {
    let colors = app.chrome_colors();
    let sheet = Sheet::new(app, view, width, height);
    kit::popover_surface(scene, sheet.panel, kit::Radius::Popover, colors);
    let trailing = (view.patterns > 0).then(|| match view.patterns {
        1 => "1 pattern skipped".to_owned(),
        n => format!("{n} patterns skipped"),
    });
    kit::section_header(
        scene,
        sheet.header,
        "Import from SSH Config",
        (view.phase == Phase::Choose).then_some(view.rows.len()),
        trailing.as_deref(),
        kit::HeaderStyle::Group,
        colors,
    );
    let pointer = app.logical_pointer();
    let hover = sheet.hit(pointer);
    for (index, rect) in &sheet.rows {
        let row = &view.rows[*index];
        let detail = kit::fit_end(&row.detail, 11.0, Weight::Regular, rect[2] - 60.0);
        let state = if !row.can {
            RowState::Disabled
        } else if view.selected == *index || hover == Some(Hit::Row(*index)) {
            RowState::Selected
        } else {
            RowState::Normal
        };
        kit::menu_row(
            scene,
            *rect,
            &RowSpec {
                detail: Some(&detail),
                checked: row.can && row.picked,
                ..RowSpec::new(&row.alias)
            },
            state,
            colors,
        );
        if state == RowState::Disabled && view.selected == *index {
            kit::row_focus_ring(scene, *rect, colors);
        }
    }
    if let Some(rect) = sheet.message {
        let path = if view.path.is_empty() {
            "your ssh config".to_owned()
        } else {
            view.path.clone()
        };
        let (title, detail) = match &view.phase {
            Phase::Reading => (
                "Reading SSH config\u{2026}".to_owned(),
                format!("Asking ssh -G about each host in {path}. No connection is made."),
            ),
            Phase::Importing => ("Importing\u{2026}".to_owned(), String::new()),
            Phase::Failed(message) => ("Could not read the SSH config".to_owned(), message.clone()),
            Phase::Choose => (
                "No hosts to import".to_owned(),
                format!("{path} names no single host."),
            ),
            Phase::Done {
                imported,
                not_imported,
            } => (
                match imported {
                    1 => "Imported 1 host".to_owned(),
                    n => format!("Imported {n} hosts"),
                },
                if not_imported.is_empty() {
                    "They connect by their ssh config alias, so your config keeps applying."
                        .to_owned()
                } else {
                    format!("Not imported: {}", not_imported.join(", "))
                },
            ),
        };
        kit::empty_state(scene, rect, TileKind::Host, &title, &detail, None, colors);
    }
    kit::menu_rule(scene, sheet.panel[0], sheet.rule, WIDTH, colors);
    let count = view.picked().len();
    for (i, (button, rect)) in sheet.buttons.iter().enumerate() {
        let disabled = *button == Button::Import && count == 0;
        let lens = view.selected == view.rows.len() + i || hover == Some(Hit::Button(*button));
        kit::menu_row(
            scene,
            *rect,
            &RowSpec::new(&button.title(count)),
            if disabled {
                RowState::Disabled
            } else if lens {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
    if view.phase == Phase::Choose {
        kit::scroll_affordance(
            scene,
            [
                sheet.panel[0] + PAD,
                sheet.header[1] + sheet.header[3],
                WIDTH - 2.0 * PAD,
                sheet.rows.len() as f32 * ROW,
            ],
            sheet.rows.first().map_or(0, |(i, _)| *i),
            sheet.rows.len(),
            view.rows.len(),
            kit::surface_fill(colors),
            colors,
        );
    }
}

impl App {
    /// Opens the import view in the popover and asks Core for the dry run.
    pub(in crate::app) fn start_ssh_import(&mut self, path: Option<String>) {
        self.conn.import = Some(ImportView::default());
        let mut params = json!({});
        if let Some(path) = path {
            params["path"] = json!(path);
        }
        self.ssh_import_call(params);
        self.force_dirty = true;
    }

    /// Without an event loop (snapshots, tests) the answer comes back here at once.
    fn ssh_import_call(&mut self, params: Value) {
        if self.proxy.is_some() {
            self.launch_action(ACTION.to_owned(), params);
        } else {
            let reply = self
                .rt
                .call(ACTION, params)
                .unwrap_or_else(|e| json!({"error": {"code": e.code, "message": e.message}}));
            self.ssh_import_answered(&reply);
        }
    }

    /// Core answered the dry run or the import. An answer for a view that was closed is dropped.
    pub(in crate::app) fn ssh_import_answered(&mut self, value: &Value) {
        let Some(view) = self.conn.import.as_mut() else {
            return;
        };
        // A reply must be the one this phase waits for: a late import answer from a view that was
        // closed and opened again must not turn a fresh reading into a summary, nor the reverse.
        let confirmed = value["dry_run"] == json!(false);
        let wanted = match view.phase {
            Phase::Reading => value.get("error").is_some() || !confirmed,
            Phase::Importing => value.get("error").is_some() || confirmed,
            _ => false,
        };
        if !wanted {
            return;
        }
        if let Some(error) = value.get("error") {
            view.phase = Phase::Failed(
                error["message"]
                    .as_str()
                    .unwrap_or("Core did not answer")
                    .to_owned(),
            );
        } else if confirmed {
            let not_imported = value["not_imported"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|x| x["alias"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            view.phase = Phase::Done {
                imported: value["imported"].as_array().map_or(0, Vec::len),
                not_imported,
            };
            view.selected = 0;
            self.refresh_hosts();
        } else {
            view.read_candidates(value);
        }
        self.force_dirty = true;
    }

    fn ssh_import_close(&mut self) {
        self.conn.import = None;
        self.refresh_hosts();
    }

    fn ssh_import_run(&mut self, hit: Hit) {
        let Some(view) = self.conn.import.as_mut() else {
            return;
        };
        match hit {
            Hit::Row(index) => {
                if let Some(row) = view.rows.get_mut(index).filter(|r| r.can) {
                    row.picked = !row.picked;
                }
                view.selected = index;
            }
            Hit::Button(Button::Import) => {
                let select = view.picked();
                if select.is_empty() || view.phase != Phase::Choose {
                    return;
                }
                let path = view.path.clone();
                view.phase = Phase::Importing;
                self.ssh_import_call(json!({"path": path, "confirm": true, "select": select}));
            }
            Hit::Button(Button::Back | Button::Done) => self.ssh_import_close(),
        }
        self.force_dirty = true;
    }

    /// Keys while the import view is up: Up and Down move, Space or Enter ticks a row, Enter runs
    /// a button, Escape goes back to the host list.
    pub(in crate::app) fn ssh_import_key(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        let Some(view) = self.conn.import.as_mut() else {
            return;
        };
        let buttons = view.buttons();
        let count = view.rows.len() * usize::from(view.phase == Phase::Choose) + buttons.len();
        let list_len = if view.phase == Phase::Choose {
            view.rows.len()
        } else {
            0
        };
        match key {
            WinitKey::Named(NamedKey::Escape) => self.ssh_import_close(),
            WinitKey::Named(NamedKey::ArrowDown) => {
                view.selected = (view.selected + 1).min(count.saturating_sub(1));
            }
            WinitKey::Named(NamedKey::ArrowUp) => view.selected = view.selected.saturating_sub(1),
            WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
                let at = view.selected.min(count.saturating_sub(1));
                let hit = if at < list_len {
                    Some(Hit::Row(at))
                } else if matches!(key, WinitKey::Named(NamedKey::Enter)) {
                    buttons.get(at - list_len).map(|b| Hit::Button(*b))
                } else {
                    None
                };
                if let Some(hit) = hit {
                    self.ssh_import_run(hit);
                }
            }
            _ => {}
        }
        // Keep the lens in the list's window.
        if let Some(view) = self.conn.import.clone()
            && view.selected < view.rows.len()
        {
            let [_, _, width, height] = self.geometry().viewport;
            let capacity = Sheet::new(self, &view, width, height).capacity;
            if let Some(view) = self.conn.import.as_mut() {
                view.first =
                    kit::keep_in_view(view.first, view.selected, view.rows.len(), capacity);
            }
        }
        self.force_dirty = true;
    }

    /// A press while the import view is up. True when it took the press.
    pub(in crate::app) fn ssh_import_click(&mut self) -> bool {
        let Some(view) = self.conn.import.clone() else {
            return false;
        };
        let [_, _, width, height] = self.geometry().viewport;
        let sheet = Sheet::new(self, &view, width, height);
        let point = self.logical_pointer();
        if let Some(hit) = sheet.hit(point) {
            let disabled = matches!(hit, Hit::Button(Button::Import)) && view.picked().is_empty();
            if !disabled {
                self.ssh_import_run(hit);
            }
            return true;
        }
        if super::super::scene::contains(sheet.panel, point) {
            return true;
        }
        // Like the host list: a press outside closes the popover.
        self.conn.import = None;
        self.set_overlay(super::Overlay::None);
        true
    }

    /// Wheel over the list scrolls by whole rows.
    pub(in crate::app) fn ssh_import_wheel(&mut self, rows: f32) {
        let [_, _, width, height] = self.geometry().viewport;
        let Some(view) = self.conn.import.clone() else {
            return;
        };
        let capacity = Sheet::new(self, &view, width, height).capacity;
        if let Some(view) = self.conn.import.as_mut() {
            view.wheel += rows;
            let steps = view.wheel.trunc();
            if steps != 0.0 {
                view.wheel -= steps;
                view.first =
                    kit::wheel_window(view.first, view.rows.len(), capacity, steps as isize);
            }
        }
        self.force_dirty = true;
    }

    /// The screen reader's rows for the import view: each alias, then the buttons.
    pub(in crate::app) fn accessible_ssh_import(
        &self,
        view: &ImportView,
        base: u64,
    ) -> Vec<(u64, String, bool)> {
        let mut out: Vec<(u64, String, bool)> = view
            .rows
            .iter()
            .enumerate()
            .filter(|_| view.phase == Phase::Choose)
            .map(|(i, r)| {
                let tick = match (r.can, r.picked) {
                    (true, true) => ", selected for import",
                    (true, false) => ", not selected",
                    _ => "",
                };
                (
                    base + i as u64,
                    format!("{}, {}{tick}", r.alias, r.detail),
                    view.selected == i,
                )
            })
            .collect();
        let count = view.picked().len();
        let rows = out.len();
        for (i, b) in view.buttons().into_iter().enumerate() {
            out.push((
                base + IMPORT_BUTTONS + i as u64,
                b.title(count),
                view.selected == rows + i,
            ));
        }
        out
    }

    /// A screen reader's press on one of [`accessible_ssh_import`]'s rows.
    pub(in crate::app) fn accessible_ssh_import_click(&mut self, slot: u64) {
        let Some(view) = self.conn.import.as_ref() else {
            return;
        };
        let hit = if slot >= IMPORT_BUTTONS {
            view.buttons()
                .get((slot - IMPORT_BUTTONS) as usize)
                .map(|b| Hit::Button(*b))
        } else {
            Some(Hit::Row(slot as usize))
        };
        if let Some(hit) = hit {
            self.ssh_import_run(hit);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The same model as a page of the Connections view ("Save These Hosts…").
// ---------------------------------------------------------------------------------------------

pub(in crate::app) const PAGE_TITLE: &str = "Save hosts from your SSH config";
const PAGE_GROUP: &str = "Put them in group";
const UNREADABLE: &str = "ssh could not read this entry";

/// `They keep following ~/.ssh/config, …` with the file Core read.
fn follows(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let shown = match path.strip_prefix(&home).filter(|_| !home.is_empty()) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ if path.is_empty() => "~/.ssh/config".to_owned(),
        _ => super::super::panels::plain(path, 300),
    };
    format!(
        "They keep following {shown}, so a change there applies here too. Seyal never writes to \
         that file."
    )
}

fn wildcards(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 wildcard entry (Host *) is not a machine, so it is left out.".to_owned()),
        n => Some(format!(
            "{n} wildcard entries (Host *) are not machines, so they are left out."
        )),
    }
}

/// The second line of a row, and the word at its right.
fn page_row(row: &Row) -> (String, Option<&'static str>) {
    match row.status.as_str() {
        "new" => (row.place.clone(), None),
        "already_saved" => (row.place.clone(), Some("Saved")),
        "conflict" => (row.place.clone(), Some("Name in use")),
        _ if row.reason.starts_with("cannot be saved") => (row.reason.clone(), Some("Skipped")),
        _ => (UNREADABLE.to_owned(), Some("Skipped")),
    }
}

fn save_label(count: usize) -> String {
    match count {
        1 => "Save 1 Host".to_owned(),
        n => format!("Save {n} Hosts"),
    }
}

/// The height under the list: the wildcard sentence, the group and the buttons.
const PAGE_FOOT: f32 = 118.0;

fn page_list(area: UiRect) -> UiRect {
    let [x, y, w, h] = area;
    let inner = (w - 48.0).clamp(0.0, 520.0);
    [
        x + 24.0,
        y + 96.0,
        inner,
        (h - 96.0 - PAGE_FOOT).max(IMPORT_ROW),
    ]
}

/// The page in `area`: the hosts with a tick on the new ones, the group and the buttons.
fn draw_in(
    view: &ImportView,
    pen: &mut Pen<'_>,
    area: UiRect,
    (group, naming, scroll): (&str, bool, f32),
) {
    let [_, y, _, h] = area;
    let colors = pen.colors;
    let second = pen.second();
    let [left, top, inner, room] = page_list(area);
    pen.cut(
        [left, y + 18.0, inner, 20.0],
        PAGE_TITLE,
        16.0,
        colors.text,
        Weight::Semibold,
    );
    pen.para([left, y + 46.0, inner], &follows(&view.path), 12.5, second);
    let message = match &view.phase {
        Phase::Reading => Some(("Reading your SSH config\u{2026}".to_owned(), String::new())),
        Phase::Importing => Some(("Saving\u{2026}".to_owned(), String::new())),
        Phase::Failed(why) => Some((
            "Could not read the SSH config".to_owned(),
            super::super::panels::plain(why, 300),
        )),
        Phase::Done {
            imported,
            not_imported,
        } => Some((
            format!("Saved {imported} of {}", imported + not_imported.len()),
            format!(
                "Not saved: {}",
                super::super::panels::plain(&not_imported.join(", "), 300)
            ),
        )),
        Phase::Choose if view.rows.is_empty() => Some((
            "No hosts to save".to_owned(),
            "The file names no single host.".to_owned(),
        )),
        Phase::Choose => None,
    };
    let lowest = y + h - 46.0;
    if let Some((title, detail)) = message {
        pen.cut(
            [left, top, inner, 18.0],
            &title,
            13.0,
            colors.text,
            Weight::Medium,
        );
        pen.para([left, top + 20.0, inner], &detail, 12.0, second);
        let (ctl, label) = if matches!(view.phase, Phase::Done { .. }) {
            (Ctl::Done, "Done")
        } else {
            (Ctl::Cancel, "Cancel")
        };
        let wide = kit::button_width(label, None, false);
        pen.button(
            ctl,
            [left + inner - wide, lowest, wide, 32.0],
            label,
            ButtonKind::Secondary,
            false,
        );
        return;
    }
    let capacity = ((room / IMPORT_ROW).floor() as usize).max(1);
    let first = ((scroll / IMPORT_ROW) as usize).min(view.rows.len().saturating_sub(capacity));
    let mut at = top;
    for (i, row) in view.rows.iter().enumerate().skip(first).take(capacity) {
        let (detail, chip) = page_row(row);
        let rect = [left - 10.0, at, inner + 20.0, IMPORT_ROW];
        if row.can {
            pen.hits.push((rect, Ctl::Row(i)));
            if super::super::scene::contains(rect, pen.pointer) {
                pen.fill(rect, 10.0, super::super::tokens::row_hover(colors.dark));
            }
            let tick = [left, at + 15.0, 16.0, 16.0];
            if row.picked {
                pen.fill(tick, 5.0, colors.accent);
                pen.check([left + 8.0, at + 23.0], super::super::tokens::ON_LENS);
            } else {
                pen.outline(tick, 5.0, second, 1.5);
            }
            if pen.ring == Some(Ctl::Row(i))
                && let Some(scene) = pen.scene.as_deref_mut()
            {
                kit::row_focus_ring(scene, rect, colors);
            }
        }
        let width = chip.map_or(0.0, |c| kit::text_width(c, 12.0) + 8.0);
        let text = inner - 28.0 - width;
        pen.cut(
            [left + 28.0, at + 6.0, text, 18.0],
            &row.alias,
            13.0,
            colors.text,
            Weight::Medium,
        );
        pen.cut(
            [left + 28.0, at + 24.0, text, 17.0],
            &detail,
            12.0,
            second,
            Weight::Regular,
        );
        if let Some(chip) = chip {
            pen.text(
                [left + inner - width + 8.0, at + 15.0, width, 17.0],
                chip,
                12.0,
                second,
                Weight::Regular,
            );
        }
        at += IMPORT_ROW;
    }
    at += 6.0;
    if let Some(sentence) = wildcards(view.patterns) {
        at += pen.para([left, at, inner], &sentence, 12.0, second);
    }
    // The group and the buttons follow the list, and stay in the page when it is long.
    let buttons = (at + 36.0).min(lowest);
    pen.text(
        [left, buttons - 23.0, 190.0, 17.0],
        PAGE_GROUP,
        12.0,
        second,
        Weight::Semibold,
    );
    let pick = [left, buttons - 1.0, 190.0_f32.min(inner * 0.4), 34.0];
    let chosen = if naming {
        "New group\u{2026}"
    } else if group.is_empty() {
        "None"
    } else {
        group
    };
    pen.ground(Ctl::Group, pick, pen.ring == Some(Ctl::Group), false);
    pen.cut(
        [pick[0] + 11.0, pick[1] + 8.0, pick[2] - 34.0, 18.0],
        chosen,
        13.0,
        colors.text,
        Weight::Regular,
    );
    pen.icon(
        [pick[0] + pick[2] - 16.0, pick[1] + 17.0],
        super::super::chrome::Icon::ChevronDown,
        second,
    );
    if naming {
        let field = [
            left + pick[2] + 8.0,
            pick[1],
            (inner * 0.3).min(160.0),
            34.0,
        ];
        let here = pen.ring == Some(Ctl::Name);
        pen.ground(Ctl::Name, field, here, false);
        pen.cut(
            [field[0] + 11.0, field[1] + 8.0, field[2] - 16.0, 18.0],
            if group.is_empty() {
                "Group name"
            } else {
                group
            },
            13.0,
            if group.is_empty() {
                second
            } else {
                colors.text
            },
            Weight::Regular,
        );
    }
    let count = view.picked().len();
    let label = save_label(count);
    let wide = kit::button_width(&label, None, false);
    let save = [left + inner - wide, buttons, wide, 32.0];
    pen.button(
        Ctl::SaveHosts,
        save,
        &label,
        ButtonKind::Primary,
        count == 0,
    );
    let cancel = kit::button_width("Cancel", None, false);
    let at = if naming && save[0] - cancel - 8.0 < left + pick[2] + 176.0 {
        // No room beside the name: above the buttons.
        [left + inner - cancel, buttons - 40.0, cancel, 32.0]
    } else {
        [save[0] - 8.0 - cancel, buttons, cancel, 32.0]
    };
    pen.button(Ctl::Cancel, at, "Cancel", ButtonKind::Secondary, false);
}

impl App {
    /// The page starts its dry run; the caller asks Core.
    pub(in crate::app) fn ssh_import_page_begin(&mut self) {
        self.conn.import = Some(ImportView::default());
    }

    pub(in crate::app) fn ssh_import_page_end(&mut self) {
        self.conn.import = None;
    }

    pub(in crate::app) fn ssh_import_draw_in(
        &self,
        pen: &mut Pen<'_>,
        area: UiRect,
        group: &str,
        naming: bool,
        scroll: f32,
    ) {
        if let Some(view) = &self.conn.import {
            draw_in(view, pen, area, (group, naming, scroll));
        }
    }

    pub(in crate::app) fn ssh_import_page_capacity(&self, area: UiRect) -> usize {
        ((page_list(area)[3] / IMPORT_ROW).floor() as usize).max(1)
    }

    pub(in crate::app) fn ssh_import_page_choosing(&self) -> bool {
        self.conn
            .import
            .as_ref()
            .is_some_and(|v| v.phase == Phase::Choose && !v.rows.is_empty())
    }

    /// Each alias: its name and whether it can be saved.
    pub(in crate::app) fn ssh_import_page_rows(&self) -> Vec<(String, bool)> {
        self.conn
            .import
            .as_ref()
            .filter(|v| v.phase == Phase::Choose)
            .map(|v| v.rows.iter().map(|r| (r.alias.clone(), r.can)).collect())
            .unwrap_or_default()
    }

    pub(in crate::app) fn ssh_import_page_picked(&self) -> usize {
        self.conn
            .import
            .as_ref()
            .filter(|v| v.phase == Phase::Choose)
            .map_or(0, |v| v.picked().len())
    }

    pub(in crate::app) fn ssh_import_page_save_label(&self) -> String {
        save_label(self.ssh_import_page_picked())
    }

    pub(in crate::app) fn ssh_import_page_toggle(&mut self, at: usize) {
        let row = self
            .conn
            .import
            .as_mut()
            .and_then(|v| v.rows.get_mut(at))
            .filter(|r| r.can);
        if let Some(row) = row {
            row.picked = !row.picked;
        }
    }

    /// The confirmed import of the ticked aliases; the page shows it is running.
    pub(in crate::app) fn ssh_import_page_request(&mut self, group: &str) -> Option<Value> {
        let view = self.conn.import.as_mut()?;
        let select = view.picked();
        if select.is_empty() || view.phase != Phase::Choose {
            return None;
        }
        let mut params = json!({"path": view.path, "confirm": true, "select": select});
        if !group.is_empty() {
            params["group"] = json!(group);
        }
        view.phase = Phase::Importing;
        Some(params)
    }

    /// Once saved: how many, and how many were left out.
    pub(in crate::app) fn ssh_import_saved(&self) -> Option<(usize, usize)> {
        match &self.conn.import.as_ref()?.phase {
            Phase::Done {
                imported,
                not_imported,
            } => Some((*imported, not_imported.len())),
            _ => None,
        }
    }

    /// The page as a screen reader hears it.
    pub(in crate::app) fn ssh_import_page_lines(&self) -> Vec<(Option<Ctl>, String)> {
        let Some(view) = &self.conn.import else {
            return Vec::new();
        };
        let mut out = vec![
            (None, format!("{PAGE_TITLE}, heading")),
            (None, follows(&view.path)),
        ];
        match &view.phase {
            Phase::Reading => out.push((None, "Reading your SSH config".to_owned())),
            Phase::Importing => out.push((None, "Saving".to_owned())),
            Phase::Failed(why) => out.push((None, super::super::panels::plain(why, 300))),
            Phase::Done {
                imported,
                not_imported,
            } => out.push((
                None,
                format!("Saved {imported}. Not saved: {}", not_imported.join(", ")),
            )),
            Phase::Choose => {
                for (i, row) in view.rows.iter().enumerate() {
                    let (detail, chip) = page_row(row);
                    let mut said = format!("{}, {detail}", row.alias);
                    if let Some(chip) = chip {
                        said = format!("{said}, {chip}");
                    }
                    if row.can {
                        let ticked = if row.picked { "checked" } else { "unchecked" };
                        said = format!("{said}, checkbox, {ticked}");
                    }
                    out.push((row.can.then_some(Ctl::Row(i)), said));
                }
                out.extend(wildcards(view.patterns).map(|s| (None, s)));
            }
        }
        out
    }
}

/// Accessibility ids of the buttons, after room for every possible row.
const IMPORT_BUTTONS: u64 = 0x800;

#[cfg(test)]
#[path = "connections_import_tests.rs"]
mod tests;
