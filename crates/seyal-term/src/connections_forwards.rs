//! The Forwards view of the Connections popover (CONN-005): one saved host's forward rules and
//! the forwards open on it, each with its live state, and the explicit actions on them.
//!
//! Everything shown comes from Core: `forward.rule_list` (the host's saved rules with their
//! state: open, failed with the last error, or closed) and `forward.list` (what is open, including
//! forwards opened without a rule). Both read local records only. The actions are typed Core
//! actions the person chooses: `forward.open {rule_id}`, `forward.close`, `forward.rule_add`,
//! `forward.rule_edit` and `forward.rule_remove`; forwards ride the host's existing ssh
//! connection and run nothing on the host. "Browser" opens `http://127.0.0.1:<port>/` of a local
//! forward in the default browser, only when the person asks for it.

use serde_json::{Map, Value, json};

use super::App;
use super::appearance::{ChromeColors, Status};
use super::chrome::Icon;
use super::form::{Choice, Control, Field, Form};
use super::gpu::{UiRect, UiScene};
use super::kit::{self, Leading, RowSpec, RowState};
use super::process_tile::TileKind;
use super::tokens;

const WIDTH: f32 = 420.0;
const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_TWO_LINE;
const MENU: f32 = kit::ROW_MENU;
const EMPTY: f32 = 110.0;
const EMPTY_DETAIL: &str = "Save a port forward or SOCKS proxy for this host. Opening one uses its ssh connection and runs nothing on it.";

/// Where a forward or rule stands, as Core reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum State {
    Open,
    /// The last attempt failed; the reason is in the row's detail.
    Failed,
    #[default]
    Closed,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Open => "Open",
            State::Failed => "Failed",
            State::Closed => "Closed",
        }
    }
}

/// What a row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Open,
    Close,
    /// Open the local end in the default browser (explicit).
    Browser,
    Edit,
    Remove,
}

impl Act {
    pub(super) fn label(self) -> &'static str {
        match self {
            Act::Open => "Open",
            Act::Close => "Close",
            Act::Browser => "Browser",
            Act::Edit => "Edit",
            Act::Remove => "Remove",
        }
    }
    /// The name a screen reader announces.
    fn spoken(self) -> &'static str {
        match self {
            Act::Browser => "Open in Browser",
            Act::Remove => "Remove Rule",
            Act::Edit => "Edit Rule",
            other => other.label(),
        }
    }
}

/// One rule, or one forward open without a rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Row {
    pub rule_id: Option<String>,
    pub forward_id: Option<String>,
    /// `local`, `reverse`, `dynamic` or `socket`.
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub state: State,
    /// The local port of a forward that listens here.
    pub listen_port: Option<u16>,
    pub auto_start: bool,
    /// The rule as Core reported it, for Edit.
    pub rule: Value,
}

impl Row {
    pub(super) fn actions(&self, connected: bool) -> Vec<Act> {
        let mut out = Vec::new();
        match (self.state, &self.rule_id) {
            (State::Open, _) => {
                out.push(Act::Close);
                if self.kind == "local" && self.listen_port.is_some() {
                    out.push(Act::Browser);
                }
            }
            (_, Some(_)) => {
                if connected {
                    out.push(Act::Open);
                }
                out.push(Act::Edit);
                out.push(Act::Remove);
            }
            (_, None) => {}
        }
        out
    }
}

/// The Forwards view of one host, kept while it is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct View {
    pub host_id: String,
    pub label: String,
    pub connected: bool,
    pub rows: Vec<Row>,
    /// Rows, then Add Forward, then All Hosts.
    pub selected: usize,
    pub action: usize,
    pub first: usize,
}

fn port_of(listen: &str) -> Option<u16> {
    listen.rsplit_once(':')?.1.parse().ok()
}

fn text(v: &Value, key: &str, max: usize) -> String {
    super::panels::plain(v[key].as_str().unwrap_or(""), max)
}

/// The route of a forward in words: `127.0.0.1:8080 → 127.0.0.1:3000`.
fn route(kind: &str, listen: &str, target: &str) -> String {
    match kind {
        "dynamic" => format!("SOCKS proxy on {listen}"),
        "reverse" => format!("{listen} on the host \u{2192} {target} here"),
        "socket" => "Socket forward".to_owned(),
        _ => format!("{listen} \u{2192} {target}"),
    }
}

fn default_title(kind: &str, port: Option<u16>) -> String {
    let port = port.map(|p| p.to_string()).unwrap_or_default();
    match kind {
        "dynamic" => format!("SOCKS {port}"),
        "reverse" => format!("Remote port {port}"),
        "socket" => "Socket".to_owned(),
        _ => format!("Port {port}"),
    }
}

/// The rows of `rules` (`forward.rule_list`) and the forwards in `open` (`forward.list` for the
/// host) that no rule opened, rules first.
pub(super) fn parse_rows(rules: &Value, open: &Value) -> Vec<Row> {
    let mut rows = Vec::new();
    // The port an open forward really listens on (a rule edited since keeps the old one).
    let open_port = |id: Option<&str>| {
        open.as_array()?
            .iter()
            .find(|f| id.is_some() && f["forward_id"].as_str() == id)
            .and_then(|f| port_of(f["listen"].as_str()?))
    };
    for r in rules.as_array().into_iter().flatten().take(64) {
        let kind = text(r, "kind", 16);
        let listen = text(r, "listen", 64);
        let target = match (r["target_host"].as_str(), r["target_port"].as_u64()) {
            (Some(h), Some(p)) => format!("{}:{p}", super::panels::plain(h, 255)),
            _ => String::new(),
        };
        let port = open_port(r["forward_id"].as_str()).or_else(|| {
            r["listen_port"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
        });
        let state = match r["state"].as_str() {
            Some("open") => State::Open,
            Some("failed") => State::Failed,
            _ => State::Closed,
        };
        let label = text(r, "label", 64);
        let auto_start = r["auto_start"].as_bool().unwrap_or(false);
        let mut detail = match state {
            State::Failed => format!(
                "Failed \u{b7} {}",
                super::panels::plain(r["last_error"].as_str().unwrap_or("did not open"), 160)
            ),
            _ => format!("{} \u{b7} {}", state.word(), route(&kind, &listen, &target)),
        };
        if auto_start {
            detail.push_str(" \u{b7} opens on connect");
        }
        if r["expose"].as_bool().unwrap_or(false) {
            detail.push_str(" \u{b7} all interfaces");
        }
        rows.push(Row {
            rule_id: r["rule_id"].as_str().map(|s| super::panels::plain(s, 16)),
            forward_id: r["forward_id"]
                .as_str()
                .map(|s| super::panels::plain(s, 16)),
            title: if label.is_empty() {
                default_title(&kind, port)
            } else {
                label
            },
            kind,
            detail,
            state,
            listen_port: port,
            auto_start,
            rule: r.clone(),
        });
    }
    for f in open.as_array().into_iter().flatten().take(64) {
        if f["rule_id"].as_str().is_some() || f["state"].as_str().is_some_and(|s| s != "open") {
            continue;
        }
        let kind = text(f, "kind", 16);
        let listen = text(f, "listen", 255);
        let port = (kind != "reverse" && kind != "socket")
            .then(|| port_of(&listen))
            .flatten();
        let by = text(f, "opened_by", 40);
        let mut detail = format!(
            "Open \u{b7} {}",
            route(&kind, &listen, &text(f, "target", 255))
        );
        if !by.is_empty() && by != "person" {
            detail.push_str(" \u{b7} opened by a grant");
        }
        if f["exposed"].as_bool().unwrap_or(false) {
            detail.push_str(" \u{b7} all interfaces");
        }
        rows.push(Row {
            rule_id: None,
            forward_id: f["forward_id"]
                .as_str()
                .map(|s| super::panels::plain(s, 16)),
            title: default_title(&kind, port),
            kind,
            detail,
            state: State::Open,
            listen_port: port,
            auto_start: false,
            rule: Value::Null,
        });
    }
    rows
}

/// What a press or Enter runs.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Run { index: usize, act: Act },
    Add,
    Back,
}

/// Where each action's word sits in a row.
pub(super) type Slots = Vec<(UiRect, Act)>;

pub(super) struct Layout {
    pub panel: UiRect,
    pub header: UiRect,
    /// (row rect, row index, action slots)
    pub rows: Vec<(UiRect, usize, Slots)>,
    pub empty: Option<UiRect>,
    pub rule: f32,
    pub add: UiRect,
    pub back: UiRect,
    pub first: usize,
}

/// Where each action's word sits at the right end of `row`.
fn slots(row: UiRect, acts: &[Act]) -> Slots {
    let words = words(acts);
    let span = (kit::text_width(&words, 12.0) + 10.0).min(row[2] * 0.45);
    let right = row[0] + row[2] - 12.0;
    let weights: Vec<f32> = acts
        .iter()
        .map(|a| kit::text_width(a.label(), 12.0) + 9.0)
        .collect();
    let total: f32 = weights.iter().sum();
    let mut x = right - span;
    acts.iter()
        .zip(weights)
        .map(|(a, weight)| {
            let w = span * weight / total.max(1.0);
            let slot = [x, row[1], w, row[3]];
            x += w;
            (slot, *a)
        })
        .collect()
}

fn words(acts: &[Act]) -> String {
    acts.iter()
        .map(|a| a.label())
        .collect::<Vec<_>>()
        .join("   ")
}

pub(super) fn layout(app: &App, view: &View, width: f32, height: f32) -> Layout {
    let anchor = app.host_anchor();
    let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
    let bottom = (anchor[1] - 6.0).min(height - 8.0);
    let top_limit = super::scene::TITLE_HEIGHT + 8.0;
    let fixed = PAD * 2.0 + kit::CAPTION_HEIGHT + kit::RULE_HEIGHT + 2.0 * MENU;
    let room = (bottom - top_limit - fixed).max(ROW);
    let capacity = ((room / ROW).floor() as usize).max(1);
    let total = view.rows.len();
    let selected = view.selected.min(total.saturating_sub(1));
    let first = kit::keep_in_view(view.first, selected, total, capacity);
    let shown = total.saturating_sub(first).min(capacity);
    let body = if total == 0 {
        EMPTY
    } else {
        shown as f32 * ROW
    };
    let panel_h = fixed + body;
    let y = (bottom - panel_h).max(top_limit);
    let inner = WIDTH - 2.0 * PAD;
    let mut top = y + PAD;
    let header = [x + PAD, top, inner, kit::CAPTION_HEIGHT];
    top += kit::CAPTION_HEIGHT;
    let mut rows = Vec::new();
    let mut empty = None;
    if total == 0 {
        empty = Some([x + PAD, top, inner, EMPTY]);
        top += EMPTY;
    }
    for index in first..first + shown {
        let rect = [x + PAD, top, inner, ROW];
        rows.push((
            rect,
            index,
            slots(rect, &view.rows[index].actions(view.connected)),
        ));
        top += ROW;
    }
    let rule = top;
    top += kit::RULE_HEIGHT;
    let add = [x + PAD, top, inner, MENU];
    top += MENU;
    let back = [x + PAD, top, inner, MENU];
    top += MENU + PAD;
    Layout {
        panel: [x, y, WIDTH, top - y],
        header,
        rows,
        empty,
        rule,
        add,
        back,
        first,
    }
}

impl Layout {
    /// The selectable index under `point`: a row, `rows.len()` for Add Forward, `+1` for All
    /// Hosts.
    pub(super) fn index_at(&self, view: &View, point: [f32; 2]) -> Option<usize> {
        if super::scene::contains(self.add, point) {
            return Some(view.rows.len());
        }
        if super::scene::contains(self.back, point) {
            return Some(view.rows.len() + 1);
        }
        self.rows
            .iter()
            .find(|(rect, _, _)| super::scene::contains(*rect, point))
            .map(|(_, index, _)| *index)
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Target> {
        if super::scene::contains(self.add, point) {
            return Some(Target::Add);
        }
        if super::scene::contains(self.back, point) {
            return Some(Target::Back);
        }
        for (rect, index, acts) in &self.rows {
            if super::scene::contains(*rect, point) {
                let act = acts
                    .iter()
                    .find(|(r, _)| super::scene::contains(*r, point))
                    .or_else(|| acts.first())
                    .map(|(_, a)| *a)?;
                return Some(Target::Run { index: *index, act });
            }
        }
        None
    }
}

fn dot(state: State, colors: ChromeColors) -> Leading<'static> {
    match state {
        State::Open => Leading::Dot {
            color: colors.status_color(Status::Succeeded),
            hollow: false,
        },
        State::Failed => Leading::Dot {
            color: colors.status_color(Status::Failed),
            hollow: false,
        },
        State::Closed => Leading::Dot {
            color: tokens::text_tertiary(colors.dark),
            hollow: true,
        },
    }
}

pub(super) fn draw(app: &App, view: &View, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let lay = layout(app, view, width, height);
    kit::popover_surface(scene, lay.panel, kit::Radius::Popover, colors);
    kit::section_header(
        scene,
        lay.header,
        &format!("Forwards \u{b7} {}", view.label),
        None,
        None,
        kit::HeaderStyle::Caption(None),
        colors,
    );
    let pointer = app.logical_pointer();
    let on_footer =
        super::scene::contains(lay.add, pointer) || super::scene::contains(lay.back, pointer);
    if let Some(rect) = lay.empty {
        kit::empty_state(
            scene,
            rect,
            TileKind::Host,
            "No forwards",
            EMPTY_DETAIL,
            // The footer's Add Forward row is the one way in; no second button.
            None,
            colors,
        );
    }
    for (rect, index, acts) in &lay.rows {
        let row = &view.rows[*index];
        let lens = *index == view.selected && !on_footer;
        let all: Vec<Act> = acts.iter().map(|(_, a)| *a).collect();
        let under = acts
            .iter()
            .find(|(r, _)| super::scene::contains(*r, pointer))
            .map(|(_, a)| *a);
        let joined = words(&all);
        let hint = if lens && all.len() > 1 {
            Some(joined.clone())
        } else {
            under
                .or_else(|| {
                    lens.then(|| {
                        all.get(view.action.min(all.len().saturating_sub(1)))
                            .copied()
                    })
                    .flatten()
                })
                .or_else(|| all.first().copied())
                .map(|a| a.label().to_owned())
        };
        let text_w = rect[2] - 34.0 - 100.0;
        let title = kit::fit_end(&row.title, 13.0, kit::Weight::Medium, text_w);
        let detail = kit::fit_end(&row.detail, 11.0, kit::Weight::Regular, text_w);
        kit::menu_row(
            scene,
            *rect,
            &RowSpec {
                leading: dot(row.state, colors),
                detail: Some(&detail),
                hint: hint.as_deref(),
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
    kit::menu_rule(scene, lay.panel[0], lay.rule, WIDTH, colors);
    let n = view.rows.len();
    for (rect, title, icon, index) in [
        (lay.add, "Add Forward\u{2026}", Icon::Add, n),
        (lay.back, "All Hosts", Icon::Remote, n + 1),
    ] {
        let hot = super::scene::contains(rect, pointer);
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                leading: Leading::Icon(icon),
                hint: (index == n + 1).then_some("Esc"),
                ..RowSpec::new(title)
            },
            if view.selected == index || hot {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
    if let (Some(first), Some(last)) = (lay.rows.first(), lay.rows.last()) {
        let list = [
            first.0[0],
            first.0[1],
            first.0[2],
            last.0[1] + last.0[3] - first.0[1],
        ];
        kit::scroll_affordance(
            scene,
            list,
            lay.first,
            lay.rows.len(),
            n,
            kit::surface_fill(colors),
            colors,
        );
    }
}

/// The count badge the host chip wears while forwards are open: the number in a small capsule
/// at the right end of `rect` (before the chevron). Returns the width it took.
pub(super) fn draw_chip_badge(
    scene: &mut UiScene,
    rect: UiRect,
    count: usize,
    colors: ChromeColors,
) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let text = count.min(99).to_string();
    let w = (kit::text_width(&text, 10.5) + 12.0).max(18.0);
    let h = 16.0_f32.min(rect[3]);
    let x = rect[0] + rect[2] - 26.0 - w;
    let y = rect[1] + (rect[3] - h) * 0.5;
    super::chrome::shape(
        scene,
        [x, y, w, h],
        h * 0.5,
        tokens::tray(colors.dark),
        [0; 4],
    );
    super::chrome::label(
        scene,
        [x + 6.0, y, w - 12.0, h],
        &text,
        10.5,
        colors.sidebar_text,
        true,
    );
    w + 6.0
}

// ---------------------------------------------------------------- forms

fn number(key: &str, label: &str, value: Option<u64>, optional: bool) -> Field {
    let mut f = Field::new(
        key,
        label,
        Control::Number {
            min: Some(1.0),
            max: Some(65535.0),
            integer: true,
        },
    );
    f.text = value.map(|v| v.to_string()).unwrap_or_default();
    f.optional = optional;
    f
}

fn text_field(key: &str, label: &str, value: &str, placeholder: &str) -> Field {
    let mut f = Field::new(key, label, Control::Text);
    f.text = value.to_owned();
    f.optional = true;
    f.placeholder = (!placeholder.is_empty()).then(|| placeholder.to_owned());
    f
}

fn toggle(key: &str, label: &str, on: bool) -> Field {
    let mut f = Field::new(key, label, Control::Toggle);
    f.on = on;
    // Always sent, so an edit can turn it off.
    f.optional = false;
    f
}

/// The Add Forward form: a `forward.rule_add` for `host_id`.
pub(super) fn add_form(host_id: &str) -> Form {
    let mut kind = Field::new(
        "kind",
        "Kind",
        Control::Choice(vec![
            Choice::new("local", "Local"),
            Choice::new("dynamic", "SOCKS"),
            Choice::new("reverse", "Remote"),
        ]),
    );
    kind.optional = false;
    kind.help = Some(
        "Local reaches a port on the host from here. SOCKS proxies connections through the host. Remote reaches a port here from the host."
            .into(),
    );
    let mut target = text_field("target_host", "Target host", "", "127.0.0.1");
    target.help = Some("Not used for SOCKS.".into());
    let fields = vec![
        kind,
        number("listen_port", "Listen port", None, false),
        target,
        number("target_port", "Target port", None, true),
        text_field("label", "Name", "", "web"),
        toggle("auto_start", "Open when connected", false),
    ];
    let mut form = Form::new("forward.rule_add", "Add Forward", "Save", fields);
    form.description = Some(
        "Saved with the host. Local and SOCKS listen on this machine's loopback, Remote on the host's. Opening it uses the host's ssh connection and runs nothing on the host."
            .into(),
    );
    form.preset = Map::from_iter([("host_id".to_owned(), json!(host_id))]);
    form
}

/// The Edit form of a saved rule (`forward.rule_edit`), filled with what it holds now. The kind
/// stays: a different kind is a new rule.
pub(super) fn edit_form(host_id: &str, row: &Row) -> Option<Form> {
    let rule_id = row.rule_id.as_deref()?;
    let r = &row.rule;
    let mut fields = vec![number(
        "listen_port",
        "Listen port",
        r["listen_port"].as_u64(),
        false,
    )];
    if row.kind != "dynamic" {
        fields.push(text_field(
            "target_host",
            "Target host",
            r["target_host"].as_str().unwrap_or(""),
            "127.0.0.1",
        ));
        fields.push(number(
            "target_port",
            "Target port",
            r["target_port"].as_u64(),
            false,
        ));
    }
    fields.push(text_field(
        "label",
        "Name",
        r["label"].as_str().unwrap_or(""),
        "web",
    ));
    fields.push(toggle("auto_start", "Open when connected", row.auto_start));
    let mut form = Form::new(
        "forward.rule_edit",
        &format!("Edit {}", row.title),
        "Save",
        fields,
    );
    form.description = Some("An open forward keeps its settings until it is opened again.".into());
    form.preset = Map::from_iter([
        ("host_id".to_owned(), json!(host_id)),
        ("rule_id".to_owned(), json!(rule_id)),
    ]);
    Some(form)
}

// ---------------------------------------------------------------- the app side

impl App {
    /// Shows the Forwards view of a saved host inside the Connections popover.
    pub(super) fn open_forwards(&mut self, host_id: &str) {
        let label = self
            .conn
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| h.label.clone())
            .unwrap_or_else(|| host_id.to_owned());
        self.conn.forwards = Some(View {
            host_id: host_id.to_owned(),
            label,
            ..View::default()
        });
        self.refresh_forwards();
    }

    /// Reads the shown host's rules and forwards again (local records, no network).
    pub(super) fn refresh_forwards(&mut self) {
        let Some(host_id) = self.conn.forwards.as_ref().map(|v| v.host_id.clone()) else {
            return;
        };
        let rules = self.call("forward.rule_list", json!({"host_id": host_id}));
        let open = self.call("forward.list", json!({"host_id": host_id}));
        let connected = self
            .conn
            .hosts
            .iter()
            .any(|h| h.id == host_id && h.link == super::connections::Link::Connected);
        if let Some(view) = self.conn.forwards.as_mut() {
            view.rows = parse_rows(&rules, &open);
            view.connected = connected;
            view.selected = view.selected.min(view.rows.len() + 1);
        }
        self.force_dirty = true;
    }

    /// An answer from a `forward.*` action: the forwards and the host counts changed.
    pub(super) fn forwards_answered(&mut self) {
        self.refresh_hosts();
        self.refresh_forwards();
    }

    fn forwards_launch(&mut self, name: &str, params: Value) {
        self.launch_action(name.to_owned(), params);
        // Without an event loop (scripted captures, tests) the answer is already in.
        if self.proxy.is_none() {
            self.forwards_answered();
        }
    }

    pub(super) fn run_forwards_target(&mut self, target: Target) {
        let Some(view) = self.conn.forwards.clone() else {
            return;
        };
        match target {
            Target::Back => self.conn.forwards = None,
            Target::Add => {
                self.form = Some(add_form(&view.host_id));
                self.set_overlay(super::Overlay::Palette);
            }
            Target::Run { index, act } => {
                let Some(row) = view.rows.get(index) else {
                    return;
                };
                if !row.actions(view.connected).contains(&act) {
                    return;
                }
                match act {
                    Act::Open => {
                        if let Some(rule) = &row.rule_id {
                            self.forwards_launch(
                                "forward.open",
                                json!({"host_id": view.host_id, "rule_id": rule}),
                            );
                        }
                    }
                    Act::Close => {
                        if let Some(id) = &row.forward_id {
                            self.forwards_launch("forward.close", json!({"forward_id": id}));
                        }
                    }
                    Act::Browser => {
                        if let Some(port) = row.listen_port
                            && let Err(e) =
                                super::links::open_web(&format!("http://127.0.0.1:{port}/"))
                        {
                            self.failed("Couldn\u{2019}t open the browser", e);
                        }
                    }
                    Act::Edit => {
                        if let Some(form) = edit_form(&view.host_id, row) {
                            self.form = Some(form);
                            self.set_overlay(super::Overlay::Palette);
                        }
                    }
                    Act::Remove => {
                        if let Some(rule) = &row.rule_id {
                            self.forwards_launch(
                                "forward.rule_remove",
                                json!({"host_id": view.host_id, "rule_id": rule}),
                            );
                        }
                    }
                }
            }
        }
        self.force_dirty = true;
    }

    fn forwards_target(&self, view: &View) -> Option<Target> {
        let n = view.rows.len();
        match view.selected {
            i if i == n => Some(Target::Add),
            i if i == n + 1 => Some(Target::Back),
            i => {
                let acts = view.rows.get(i)?.actions(view.connected);
                let act = *acts.get(view.action.min(acts.len().saturating_sub(1)))?;
                Some(Target::Run { index: i, act })
            }
        }
    }

    /// Keys while the Forwards view is shown. Always consumes the key.
    pub(super) fn forwards_key(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        let Some(mut view) = self.conn.forwards.clone() else {
            return;
        };
        let count = view.rows.len() + 2;
        match key {
            WinitKey::Named(NamedKey::Escape | NamedKey::Backspace) => {
                self.conn.forwards = None;
                self.force_dirty = true;
                return;
            }
            WinitKey::Named(NamedKey::ArrowDown) => {
                view.selected = (view.selected + 1).min(count - 1);
                view.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                view.selected = view.selected.saturating_sub(1);
                view.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowRight | NamedKey::ArrowLeft) => {
                let n = view
                    .rows
                    .get(view.selected)
                    .map_or(0, |r| r.actions(view.connected).len());
                if n > 1 {
                    let forward = matches!(key, WinitKey::Named(NamedKey::ArrowRight));
                    let at = view.action.min(n - 1);
                    view.action = if forward {
                        (at + 1).min(n - 1)
                    } else {
                        at.saturating_sub(1)
                    };
                }
            }
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(target) = self.forwards_target(&view) {
                    self.run_forwards_target(target);
                }
                return;
            }
            _ => return,
        }
        let [_, _, width, height] = self.geometry().viewport;
        view.first = layout(self, &view, width, height).first;
        self.conn.forwards = Some(view);
        self.force_dirty = true;
    }

    /// A press while the Forwards view is shown. True when it took the press.
    pub(super) fn forwards_click(&mut self) -> bool {
        let Some(view) = self.conn.forwards.clone() else {
            return false;
        };
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        let lay = layout(self, &view, width, height);
        if let Some(target) = lay.hit(point) {
            self.run_forwards_target(target);
            return true;
        }
        if super::scene::contains(lay.panel, point) {
            return true;
        }
        self.conn.forwards = None;
        self.set_overlay(super::Overlay::None);
        true
    }

    /// Hovering a row moves the lens there.
    pub(super) fn forwards_hover(&mut self) {
        let Some(view) = self.conn.forwards.as_ref() else {
            return;
        };
        let [_, _, width, height] = self.geometry().viewport;
        let picked = layout(self, view, width, height).index_at(view, self.logical_pointer());
        if let Some(index) = picked
            && let Some(view) = self.conn.forwards.as_mut()
            && view.selected != index
        {
            view.selected = index;
            view.action = 0;
            self.force_dirty = true;
        }
    }

    /// The accessibility rows of the Forwards view: each row, then each of its actions, then
    /// Add Forward and All Hosts.
    pub(super) fn accessible_forwards(&self, view: &View) -> super::panels::AccessiblePanel {
        let mut rows = Vec::new();
        for (i, row) in view.rows.iter().enumerate() {
            let base = A11Y_FORWARDS + 1 + (i as u64) * STRIDE;
            rows.push((
                base,
                format!("{}, {}", row.title, row.detail),
                i == view.selected,
            ));
            for (k, act) in row.actions(view.connected).into_iter().enumerate() {
                rows.push((
                    base + 1 + k as u64,
                    format!("{}: {}", act.spoken(), row.title),
                    false,
                ));
            }
        }
        rows.push((
            A11Y_FORWARDS_ADD,
            "Add Forward".into(),
            view.selected == view.rows.len(),
        ));
        rows.push((
            A11Y_FORWARDS_BACK,
            "All Hosts".into(),
            view.selected == view.rows.len() + 1,
        ));
        super::panels::AccessiblePanel {
            id: super::connections::A11Y_CONNECTIONS,
            label: format!("Forwards on {}", view.label),
            rows,
        }
    }

    /// A screen reader's press in the Forwards view. True when it was one of ours.
    pub(super) fn accessible_forwards_click(&mut self, node: accesskit::NodeId) -> bool {
        let Some(view) = self.conn.forwards.clone() else {
            return false;
        };
        let target = match node.0 {
            A11Y_FORWARDS_ADD => Target::Add,
            A11Y_FORWARDS_BACK => Target::Back,
            id => {
                let Some(slot) = id.checked_sub(A11Y_FORWARDS + 1) else {
                    return false;
                };
                let index = (slot / STRIDE) as usize;
                let Some(row) = view.rows.get(index) else {
                    return false;
                };
                let acts = row.actions(view.connected);
                let k = (slot % STRIDE) as usize;
                let Some(act) = (if k == 0 {
                    acts.first()
                } else {
                    acts.get(k - 1)
                })
                .copied() else {
                    return true;
                };
                Target::Run { index, act }
            }
        };
        self.run_forwards_target(target);
        true
    }
}

const STRIDE: u64 = 4;
const A11Y_FORWARDS: u64 = 0x7802_0000;
const A11Y_FORWARDS_ADD: u64 = A11Y_FORWARDS + 0x1000;
const A11Y_FORWARDS_BACK: u64 = A11Y_FORWARDS + 0x1001;

#[cfg(test)]
#[path = "connections_forwards_tests.rs"]
mod tests;
