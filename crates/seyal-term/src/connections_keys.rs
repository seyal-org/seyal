//! The Keys view of the Connections popover (CONN-010): the SSH keys in the key folder, which
//! of them an agent holds, and which saved hosts use them.
//!
//! Everything shown is what `sshkey.list` says; the view runs local tools only and keeps no key
//! state of its own beyond the last reply. The reply is read once when the person opens the view
//! (and again only when they open it again): nothing here polls or runs on a timer. Add to Agent
//! and Create SSH Key open a pane that runs the person's own `ssh-add` or `ssh-keygen`, where
//! they answer its prompts; Seyal never sees a passphrase. Esc goes back to the host list.

use serde_json::{Value, json};

use super::appearance::ChromeColors;
use super::chrome::Icon;
use super::connections::WIDTH;
use super::gpu::{UiRect, UiScene};
use super::kit::{self, Leading, RowSpec, RowState};
use super::process_tile::TileKind;
use super::{App, panels};

const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_TWO_LINE;
const LINE: f32 = kit::ROW_MENU;
const EMPTY: f32 = 150.0;
/// The row action; on macOS `ssh-add --apple-use-keychain` also keeps the passphrase there.
const ADD_HINT: &str = if cfg!(target_os = "macos") {
    "Add to Agent and Keychain"
} else {
    "Add to Agent"
};

// ---------------------------------------------------------------- what Core says

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Passphrase {
    Set,
    None,
    Unknown,
}

/// One key as `sshkey.list` reports it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeyRow {
    /// The private key's path, as Add to Agent takes it.
    pub file: String,
    pub name: String,
    pub kind: String,
    pub fingerprint: Option<String>,
    pub in_agent: bool,
    pub passphrase: Passphrase,
    /// Saved hosts that use the key.
    pub hosts: usize,
}

impl KeyRow {
    fn detail(&self) -> String {
        let mut parts = vec![
            self.fingerprint
                .clone()
                .unwrap_or_else(|| "unreadable".to_owned()),
            if self.in_agent {
                "in agent"
            } else {
                "not loaded"
            }
            .to_owned(),
            match self.passphrase {
                Passphrase::Set => "passphrase",
                Passphrase::None => "no passphrase",
                Passphrase::Unknown => "passphrase unknown",
            }
            .to_owned(),
        ];
        parts.push(match self.hosts {
            0 => "not used by a saved host".to_owned(),
            1 => "used by 1 host".to_owned(),
            n => format!("used by {n} hosts"),
        });
        parts.join(" \u{b7} ")
    }
}

/// One line of the agent summary.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentLine {
    pub text: String,
    /// An agent that is up and holds keys wears a filled dot.
    pub up: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct KeyList {
    pub dir: String,
    pub keys: Vec<KeyRow>,
    pub omitted: usize,
    pub agents: Vec<AgentLine>,
}

fn base_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// The hash without its `SHA256:` label, cut to eight characters: enough to tell keys apart in
/// a row that must also fit four other facts.
fn short_fingerprint(fingerprint: &str) -> String {
    let text = panels::plain(fingerprint, 80);
    let hash = text.split_once(':').map_or(text.as_str(), |(_, hash)| hash);
    if hash.chars().count() > 8 {
        let head: String = hash.chars().take(8).collect();
        format!("{head}\u{2026}")
    } else {
        hash.to_owned()
    }
}

/// The folder with the home directory written as `~`, as the person knows it.
fn home_relative(dir: &str) -> String {
    match std::env::var("HOME") {
        Ok(home)
            if !home.is_empty() && dir.strip_prefix(&home).is_some_and(|r| r.starts_with('/')) =>
        {
            format!("~{}", &dir[home.len()..])
        }
        _ => dir.to_owned(),
    }
}

fn agent_line(agent: &Value) -> AgentLine {
    let count = agent["keys"].as_array().map_or(0, Vec::len);
    let external = agent["source"].as_str() == Some("ssh_config");
    let prefix = match agent["socket"].as_str().filter(|_| external) {
        Some(socket) => format!(
            "Agent {} (ssh config)",
            panels::plain(&base_name(socket), 40)
        ),
        None => "Agent".to_owned(),
    };
    let (text, up) = match agent["state"].as_str() {
        Some("running") => (
            format!(
                "{prefix}: {count} key{} loaded",
                if count == 1 { "" } else { "s" }
            ),
            true,
        ),
        Some("empty") => (format!("{prefix}: no keys loaded"), false),
        Some("not_configured") if !external => ("No agent configured".to_owned(), false),
        Some("not_configured") => (format!("{prefix}: not configured"), false),
        Some("not_checked") => (
            format!("{prefix}: not checked (listing took too long)"),
            false,
        ),
        _ => (format!("{prefix}: not running"), false),
    };
    AgentLine { text, up }
}

pub(super) fn parse_list(reply: &Value) -> KeyList {
    let keys = reply["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|key| {
            let file = panels::plain(key["file"].as_str()?, 512);
            let kind = key["type"].as_str().map(|k| panels::plain(k, 24));
            let bits = key["bits"].as_u64();
            let kind = match (kind, bits) {
                (Some(kind), Some(bits)) if !kind.to_ascii_lowercase().starts_with("ed25519") => {
                    format!("{kind} {bits}")
                }
                (Some(kind), _) => kind,
                (None, _) => "unknown type".to_owned(),
            };
            Some(KeyRow {
                name: panels::plain(&base_name(&file), 80),
                file,
                kind,
                fingerprint: key["fingerprint"].as_str().map(short_fingerprint),
                in_agent: key["in_agent"].as_bool().unwrap_or(false),
                passphrase: match key["passphrase"].as_str() {
                    Some("set") => Passphrase::Set,
                    Some("none") => Passphrase::None,
                    _ => Passphrase::Unknown,
                },
                hosts: key["hosts"].as_array().map_or(0, Vec::len),
            })
        })
        .collect();
    KeyList {
        dir: home_relative(&panels::plain(reply["dir"].as_str().unwrap_or(""), 200)),
        keys,
        omitted: reply["omitted"].as_u64().unwrap_or(0) as usize,
        agents: reply["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .map(agent_line)
            .collect(),
    }
}

/// The calls a row's action and Create SSH Key make. `keychain` is macOS only.
pub(super) fn add_to_agent_call(file: &str, pane: &str, keychain: bool) -> (&'static str, Value) {
    let mut params = json!({"file": file, "pane": pane, "placement": "split", "dir": "right"});
    if keychain {
        params["keychain"] = json!(true);
    }
    ("sshkey.add_to_agent", params)
}

pub(super) fn generate_call(pane: &str) -> (&'static str, Value) {
    (
        "sshkey.generate",
        json!({"pane": pane, "placement": "split", "dir": "right"}),
    )
}

/// The short reason a failed call is shown with.
fn problem(code: &str, message: &str) -> String {
    match code {
        "conflict" => "That key file already exists".to_owned(),
        _ => {
            let text = panels::plain(message, 100);
            if text.is_empty() {
                "The request failed".to_owned()
            } else {
                text
            }
        }
    }
}

// ---------------------------------------------------------------- the page's words

/// The word beside a key's name on the SSH Keys page.
pub(super) fn state_word(key: &KeyRow) -> &'static str {
    match (key.in_agent, key.passphrase) {
        (true, _) => "Loaded",
        (false, Passphrase::None) => "No passphrase",
        (false, _) => "Not loaded",
    }
}

/// `Used by 8 hosts \u{b7} has a passphrase`; the second part only when there is one.
pub(super) fn used_by(key: &KeyRow) -> String {
    let used = match key.hosts {
        0 => "Used by no host".to_owned(),
        1 => "Used by 1 host".to_owned(),
        n => format!("Used by {n} hosts"),
    };
    match key.passphrase {
        Passphrase::Set => format!("{used} \u{b7} has a passphrase"),
        _ => used,
    }
}

// ---------------------------------------------------------------- state

#[derive(Default)]
pub(super) struct State {
    pub open: bool,
    pub list: Option<KeyList>,
    /// Why the last read or action failed.
    pub error: Option<String>,
    pub first: usize,
    pub wheel: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    /// A key row: Add to Agent when it is not loaded.
    Key(usize),
    Create,
    Back,
}

// ---------------------------------------------------------------- layout

pub(super) struct Layout {
    pub panel: UiRect,
    pub header: UiRect,
    pub agents: Vec<UiRect>,
    pub error: Option<UiRect>,
    pub rows: Vec<(UiRect, usize)>,
    pub empty: Option<UiRect>,
    pub rule: f32,
    pub create: UiRect,
    pub back: UiRect,
    pub first: usize,
    pub capacity: usize,
}

/// The room the popover has: from under the title bar down to the host chip it hangs from.
pub(super) fn popover_area(app: &App, width: f32, height: f32) -> UiRect {
    let anchor = app.host_anchor();
    let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
    let bottom = (anchor[1] - 6.0).min(height - 8.0);
    let top_limit = super::scene::TITLE_HEIGHT + 8.0;
    [x, top_limit, WIDTH, bottom - top_limit]
}

impl Layout {
    pub(super) fn new(app: &App, width: f32, height: f32) -> Self {
        Self::new_in(app, popover_area(app, width, height))
    }

    /// The same, hung from the bottom of `area`.
    pub(super) fn new_in(app: &App, area: UiRect) -> Self {
        let state = &app.conn.keys;
        let keys = state.list.as_ref().map_or(0, |list| list.keys.len());
        let agents = state.list.as_ref().map_or(0, |list| list.agents.len());
        let [x, top_limit, wide, tall] = area;
        let bottom = top_limit + tall;
        let error_h = if state.error.is_some() { ROW } else { 0.0 };
        let show_empty = keys == 0 && state.list.is_some() && state.error.is_none();
        let fixed = PAD * 2.0
            + kit::CAPTION_HEIGHT
            + agents as f32 * LINE
            + error_h
            + kit::RULE_HEIGHT
            + 2.0 * LINE;
        let room = (bottom - top_limit - fixed).max(ROW);
        let capacity = ((room / ROW).floor() as usize).max(1);
        let selected = app.selected.min(keys.saturating_sub(1));
        let first = kit::keep_in_view(state.first, selected, keys, capacity);
        let shown = keys.saturating_sub(first).min(capacity);
        let body = shown as f32 * ROW + if show_empty { EMPTY } else { 0.0 };
        let panel_h = fixed + body;
        let y = (bottom - panel_h).max(top_limit);
        let inner = wide - 2.0 * PAD;
        let mut top = y + PAD;
        let header = [x + PAD, top, inner, kit::CAPTION_HEIGHT];
        top += kit::CAPTION_HEIGHT;
        let mut lines = Vec::new();
        for _ in 0..agents {
            lines.push([x + PAD, top, inner, LINE]);
            top += LINE;
        }
        let error = (error_h > 0.0).then_some([x + PAD, top, inner, ROW]);
        top += error_h;
        let mut rows = Vec::new();
        for index in first..first + shown {
            rows.push(([x + PAD, top, inner, ROW], index));
            top += ROW;
        }
        let empty = show_empty.then_some([x + PAD, top, inner, EMPTY]);
        if show_empty {
            top += EMPTY;
        }
        let rule = top;
        top += kit::RULE_HEIGHT;
        let create = [x + PAD, top, inner, LINE];
        top += LINE;
        let back = [x + PAD, top, inner, LINE];
        top += LINE + PAD;
        Self {
            panel: [x, y, wide, top - y],
            header,
            agents: lines,
            error,
            rows,
            empty,
            rule,
            create,
            back,
            first,
            capacity,
        }
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        let inside = |rect: UiRect| super::scene::contains(rect, point);
        if inside(self.create) {
            return Some(Hit::Create);
        }
        if inside(self.back) {
            return Some(Hit::Back);
        }
        if let Some(rect) = self.empty
            && inside(kit::empty_state_button(rect, EMPTY_DETAIL, CREATE))
        {
            return Some(Hit::Create);
        }
        self.rows
            .iter()
            .find(|(rect, _)| inside(*rect))
            .map(|(_, index)| Hit::Key(*index))
    }
}

const CREATE: &str = "Create SSH Key\u{2026}";
const EMPTY_DETAIL: &str =
    "Create one here with ssh-keygen. Seyal never sees the passphrase you type.";

fn fit(text: &str, size: f32, weight: kit::Weight, width: f32) -> String {
    kit::fit_end(text, size, weight, width)
}

// ---------------------------------------------------------------- drawing

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    draw_in(app, scene, popover_area(app, width, height));
}

pub(super) fn draw_in(app: &App, scene: &mut UiScene, area: UiRect) {
    let colors: ChromeColors = app.chrome_colors();
    let layout = Layout::new_in(app, area);
    let state = &app.conn.keys;
    let pointer = app.logical_pointer();
    let keys = state.list.as_ref().map_or(0, |list| list.keys.len());
    kit::popover_surface(scene, layout.panel, kit::Radius::Popover, colors);
    let dir = state.list.as_ref().map(|list| list.dir.as_str());
    kit::section_header(
        scene,
        layout.header,
        "SSH Keys",
        None,
        dir.filter(|dir| !dir.is_empty()).or_else(|| {
            (state.list.is_none() && state.error.is_none()).then_some("Loading\u{2026}")
        }),
        kit::HeaderStyle::Group,
        colors,
    );
    if let Some(list) = &state.list {
        for (rect, line) in layout.agents.iter().zip(&list.agents) {
            let title = fit(&line.text, 13.0, kit::Weight::Medium, rect[2] - 40.0);
            kit::menu_row(
                scene,
                *rect,
                &RowSpec {
                    leading: Leading::Dot {
                        color: colors.status_color(super::appearance::Status::Succeeded),
                        hollow: !line.up,
                    },
                    ..RowSpec::new(&title)
                },
                RowState::Normal,
                colors,
            );
        }
    }
    if let (Some(rect), Some(message)) = (layout.error, &state.error) {
        let detail = fit(message, 11.0, kit::Weight::Regular, rect[2] - 40.0);
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                leading: Leading::Dot {
                    color: colors.danger,
                    hollow: false,
                },
                detail: Some(&detail),
                ..RowSpec::new("Something went wrong")
            },
            RowState::Normal,
            colors,
        );
    }
    let selected = app.selected;
    if let Some(list) = &state.list {
        for (rect, index) in &layout.rows {
            let key = &list.keys[*index];
            let hot = super::scene::contains(*rect, pointer);
            let lens = *index == selected || hot;
            let title = fit(
                &format!("{} \u{b7} {}", key.name, key.kind),
                13.0,
                kit::Weight::Medium,
                rect[2] - 34.0 - 110.0,
            );
            let detail = fit(
                &key.detail(),
                11.0,
                kit::Weight::Regular,
                rect[2] - 34.0 - 16.0,
            );
            kit::menu_row(
                scene,
                *rect,
                &RowSpec {
                    leading: Leading::Dot {
                        color: colors.status_color(super::appearance::Status::Succeeded),
                        hollow: !key.in_agent,
                    },
                    detail: Some(&detail),
                    hint: (lens && !key.in_agent).then_some(ADD_HINT),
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
        kit::scroll_affordance(
            scene,
            [
                layout.panel[0] + PAD,
                layout.rows.first().map_or(0.0, |(rect, _)| rect[1]),
                layout.panel[2] - 2.0 * PAD,
                layout.rows.len() as f32 * ROW,
            ],
            layout.first,
            layout.rows.len(),
            keys,
            kit::surface_fill(colors),
            colors,
        );
    }
    if let Some(rect) = layout.empty {
        let title = format!(
            "No SSH keys in {}",
            state
                .list
                .as_ref()
                .map_or("the key folder", |list| list.dir.as_str())
        );
        kit::empty_state(
            scene,
            rect,
            TileKind::Host,
            &fit(&title, 13.0, kit::Weight::Semibold, rect[2] - 32.0),
            EMPTY_DETAIL,
            Some((CREATE, kit::ButtonKind::Secondary)),
            colors,
        );
    }
    kit::menu_rule(scene, layout.panel[0], layout.rule, layout.panel[2], colors);
    for (rect, title, icon, hint, index) in [
        (layout.create, CREATE, Some(Icon::Add), None, keys),
        (layout.back, "Back to Hosts", None, Some("Esc"), keys + 1),
    ] {
        let hot = super::scene::contains(rect, pointer);
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                leading: icon.map_or(Leading::None, Leading::Icon),
                hint,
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
}

// ---------------------------------------------------------------- the app side

impl App {
    /// Switches the popover to the Keys view and reads `sshkey.list` once, off the window's
    /// thread (it runs local tools that can take a moment): local tools only, no remote command,
    /// and not again until the person opens the view again. The answer arrives in `keys_listed`.
    pub(super) fn open_keys(&mut self) {
        self.conn.keys = State {
            open: true,
            ..State::default()
        };
        self.selected = 0;
        self.force_dirty = true;
        self.launch_action("sshkey.list".to_owned(), json!({}));
    }

    /// The `sshkey.list` answer; ignored when the view was closed meanwhile.
    pub(super) fn keys_listed(&mut self, reply: &Value) {
        if !self.conn.keys.open {
            return;
        }
        match reply.get("error") {
            Some(error) => {
                self.conn.keys.list = None;
                self.conn.keys.error = Some(problem(
                    error["code"].as_str().unwrap_or("failed"),
                    error["message"].as_str().unwrap_or(""),
                ));
            }
            None => {
                self.conn.keys.error = None;
                self.conn.keys.list = Some(parse_list(reply));
            }
        }
        self.force_dirty = true;
    }

    fn keys_back(&mut self) {
        self.conn.keys = State::default();
        self.selected = 0;
        self.conn.first = 0;
        self.conn.action = 0;
    }

    fn keys_count(&self) -> usize {
        self.conn
            .keys
            .list
            .as_ref()
            .map_or(0, |list| list.keys.len())
            + 2
    }

    /// Runs a call that opens a pane: the popover closes so the person can answer in it, or the
    /// reason shows in the view.
    fn keys_start(&mut self, call: (&'static str, Value)) {
        match self.rt.call(call.0, call.1) {
            Ok(_) => {
                self.conn.keys.error = None;
                self.set_overlay(super::Overlay::None);
                self.refresh_layout();
            }
            Err(error) => self.conn.keys.error = Some(problem(&error.code, &error.message)),
        }
        self.force_dirty = true;
    }

    fn keys_run(&mut self, hit: Hit) {
        match hit {
            Hit::Back => self.keys_back(),
            Hit::Create => {
                let call = generate_call(&self.focused);
                self.keys_start(call);
            }
            Hit::Key(index) => {
                let Some(row) = self
                    .conn
                    .keys
                    .list
                    .as_ref()
                    .and_then(|list| list.keys.get(index))
                    .filter(|row| !row.in_agent)
                else {
                    return;
                };
                let call = add_to_agent_call(&row.file, &self.focused, cfg!(target_os = "macos"));
                self.keys_start(call);
            }
        }
    }

    fn keys_selected(&self) -> Hit {
        let keys = self.keys_count() - 2;
        match self.selected.min(keys + 1) {
            at if at < keys => Hit::Key(at),
            at if at == keys => Hit::Create,
            _ => Hit::Back,
        }
    }

    /// Keys while the Keys view is shown. Always consumes the key.
    pub(super) fn keys_key(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        let count = self.keys_count();
        match key {
            WinitKey::Named(NamedKey::Escape) => self.keys_back(),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(count - 1);
            }
            WinitKey::Named(NamedKey::ArrowUp) => self.selected = self.selected.saturating_sub(1),
            WinitKey::Named(NamedKey::Enter) => {
                let hit = self.keys_selected();
                self.keys_run(hit);
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// A press while the Keys view is shown. True when it took the press.
    pub(super) fn keys_click(&mut self) -> bool {
        let [_, _, width, height] = self.geometry().viewport;
        let layout = Layout::new(self, width, height);
        let point = self.logical_pointer();
        if let Some(hit) = layout.hit(point) {
            if let Hit::Key(index) = hit {
                self.selected = index;
            }
            self.keys_run(hit);
        } else if !super::scene::contains(layout.panel, point) {
            self.set_overlay(super::Overlay::None);
        }
        self.sync();
        true
    }

    /// Wheel over the key rows scrolls by whole rows; true when the pointer was over the view.
    pub(super) fn keys_wheel(&mut self, delta: winit::event::MouseScrollDelta) -> bool {
        use winit::event::MouseScrollDelta;
        let [_, _, width, height] = self.geometry().viewport;
        let layout = Layout::new(self, width, height);
        if !super::scene::contains(layout.panel, self.logical_pointer()) {
            return false;
        }
        let travel = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * ROW,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.scale,
        };
        let total = self.keys_count() - 2;
        if !travel.is_finite() || total <= layout.capacity {
            return true;
        }
        self.conn.keys.wheel += travel;
        let steps = (self.conn.keys.wheel / ROW).trunc();
        if steps != 0.0 {
            self.conn.keys.wheel -= steps * ROW;
            let first = kit::wheel_window(layout.first, total, layout.capacity, steps as isize);
            if first != layout.first {
                self.conn.keys.first = first;
                self.selected = self.selected.clamp(first, first + layout.capacity - 1);
                self.force_dirty = true;
                self.sync();
            }
        }
        true
    }

    /// The accessibility rows of the Keys view: each key and its action, Create and Back.
    pub(super) fn accessible_keys(&self) -> panels::AccessiblePanel {
        let mut rows = Vec::new();
        if let Some(list) = &self.conn.keys.list {
            for (index, line) in list.agents.iter().enumerate() {
                rows.push((A11Y_KEYS_AGENT + index as u64, line.text.clone(), false));
            }
            for (index, key) in list.keys.iter().enumerate() {
                let base = A11Y_KEYS_ROW + index as u64 * 2;
                rows.push((
                    base,
                    format!("{}, {}, {}", key.name, key.kind, key.detail()),
                    index == self.selected,
                ));
                if !key.in_agent {
                    rows.push((base + 1, format!("{ADD_HINT}: {}", key.name), false));
                }
            }
        }
        if let Some(message) = &self.conn.keys.error {
            rows.insert(0, (A11Y_KEYS_ERROR, message.clone(), false));
        }
        let keys = self.keys_count() - 2;
        rows.push((
            A11Y_KEYS_CREATE,
            "Create SSH Key".to_owned(),
            self.selected == keys,
        ));
        rows.push((
            A11Y_KEYS_BACK,
            "Back to Hosts".to_owned(),
            self.selected == keys + 1,
        ));
        panels::AccessiblePanel {
            id: super::connections::A11Y_CONNECTIONS,
            label: "SSH Keys".into(),
            rows,
        }
    }

    /// A screen reader's press in the Keys view. True when it was one of ours.
    pub(super) fn accessible_keys_click(&mut self, node: accesskit::NodeId) -> bool {
        let hit = match node.0 {
            A11Y_KEYS_CREATE => Hit::Create,
            A11Y_KEYS_BACK => Hit::Back,
            id if id >= A11Y_KEYS_ROW => Hit::Key(((id - A11Y_KEYS_ROW) / 2) as usize),
            _ => return false,
        };
        self.keys_run(hit);
        self.sync();
        true
    }
}

const A11Y_KEYS_ERROR: u64 = super::connections::A11Y_CONNECTIONS + 0x1010;
const A11Y_KEYS_CREATE: u64 = super::connections::A11Y_CONNECTIONS + 0x1011;
const A11Y_KEYS_BACK: u64 = super::connections::A11Y_CONNECTIONS + 0x1012;
const A11Y_KEYS_AGENT: u64 = super::connections::A11Y_CONNECTIONS + 0x1100;
const A11Y_KEYS_ROW: u64 = super::connections::A11Y_CONNECTIONS + 0x2000;

#[cfg(test)]
#[path = "connections_keys_tests.rs"]
mod tests;
