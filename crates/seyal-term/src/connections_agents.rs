//! The Agents view of the Connections popover (#457): the agent grants that reach one saved
//! host, each with a one-click Revoke.
//!
//! Everything shown comes from Core's `token.list`, a read of local records (no network, no
//! polling): a grant is listed when it is active, not revoked and names the host in `hosts`.
//! Revoke is the typed Core action `token.revoke {token_id}`. A grant's text is untrusted and is
//! cleaned like every other row. Kubernetes contexts a grant names are not shown yet: Term has no
//! context section.

use serde_json::{Value, json};

use super::App;
use super::appearance::Status;
use super::chrome::Icon;
use super::gpu::{UiRect, UiScene};
use super::kit::{self, Leading, RowSpec, RowState};
use super::process_tile::TileKind;

const WIDTH: f32 = 420.0;
const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_TWO_LINE;
const MENU: f32 = kit::ROW_MENU;
const EMPTY: f32 = 110.0;
const EMPTY_DETAIL: &str =
    "No agent grant names this host. Grants issued with no host limit are not listed here.";
const REVOKE: &str = "Revoke";

/// One grant that reaches the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Row {
    pub token_id: String,
    pub title: String,
    pub detail: String,
}

/// The Agents view of one host, kept while it is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct View {
    pub host_id: String,
    pub label: String,
    pub rows: Vec<Row>,
    /// Rows, then All Hosts.
    pub selected: usize,
    pub first: usize,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `expires in 2h`, from the expiry and the current time (both Unix seconds).
pub(super) fn expiry_words(expires: u64, now: u64) -> String {
    let left = expires.saturating_sub(now);
    let (n, unit) = match left {
        0 => return "expired".to_owned(),
        1..=59 => return "expires in under a minute".to_owned(),
        60..=3599 => (left / 60, "m"),
        3600..=86_399 => (left / 3600, "h"),
        _ => (left / 86_400, "d"),
    };
    format!("expires in {n}{unit}")
}

fn live(grant: &Value) -> bool {
    grant["active"].as_bool().unwrap_or(false) && !grant["revoked"].as_bool().unwrap_or(false)
}

fn names(grant: &Value, host_id: &str) -> bool {
    grant["hosts"]
        .as_array()
        .is_some_and(|hosts| hosts.iter().any(|h| h.as_str() == Some(host_id)))
}

/// How many active grants name `host_id`, from a `token.list` answer.
pub(super) fn count_for(list: &Value, host_id: &str) -> usize {
    list.as_array().map_or(0, |all| {
        all.iter().filter(|g| live(g) && names(g, host_id)).count()
    })
}

/// The rows for `host_id` from a `token.list` answer, at `now` (Unix seconds).
pub(super) fn parse_rows(list: &Value, host_id: &str, now: u64) -> Vec<Row> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|g| live(g) && names(g, host_id))
        .take(64)
        .filter_map(|g| {
            let token_id = super::panels::plain(g["token_id"].as_str()?, 64);
            let label = super::panels::plain(g["label"].as_str().unwrap_or(""), 64);
            let families = match g["families"].as_array() {
                None => "every action family".to_owned(),
                Some(f) => {
                    let list: Vec<String> = f
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|s| super::panels::plain(s, 24))
                        .filter(|s| !s.is_empty())
                        .take(8)
                        .collect();
                    if list.is_empty() {
                        "no action family".to_owned()
                    } else {
                        list.join(", ")
                    }
                }
            };
            let mut detail = format!(
                "{families} \u{b7} {}",
                g["expires"]
                    .as_u64()
                    .map_or_else(|| "no expiry known".to_owned(), |e| expiry_words(e, now))
            );
            if g["protected"].as_bool().unwrap_or(false) {
                detail.push_str(" \u{b7} protected");
            }
            Some(Row {
                title: if label.is_empty() {
                    "Agent grant".to_owned()
                } else {
                    label
                },
                token_id,
                detail,
            })
        })
        .collect()
}

// ---------------------------------------------------------------- the page's words

/// `48 min left`, from the expiry and the current time (both Unix seconds).
pub(super) fn left_words(expires: u64, now: u64) -> String {
    let left = expires.saturating_sub(now);
    match left {
        0 => "expired".to_owned(),
        1..=59 => "under a minute left".to_owned(),
        60..=3599 => format!("{} min left", left / 60),
        3600..=86_399 => format!("{} h left", left / 3600),
        86_400..=172_799 => "1 day left".to_owned(),
        _ => format!("{} days left", left / 86_400),
    }
}

fn may(grant: &Value, user: &str) -> String {
    let has = |family: &str| {
        grant["families"]
            .as_array()
            .is_none_or(|all| all.iter().any(|f| f.as_str() == Some(family)))
    };
    let run = if user.is_empty() {
        "run any command".to_owned()
    } else {
        format!("run any command as {user}")
    };
    let parts: Vec<String> = [
        ("exec", run),
        ("open_pane", "open panes".to_owned()),
        ("forward", "use forwards".to_owned()),
        ("copy", "copy files".to_owned()),
    ]
    .into_iter()
    .filter(|(family, _)| has(family))
    .map(|(_, words)| words)
    .collect();
    match parts.as_slice() {
        [] => "Can look at its connection only".to_owned(),
        [one] => format!("Can {one}"),
        [first, last] => format!("Can {first}, and {last}"),
        [rest @ .., last] => format!("Can {}, and {last}", rest.join(", ")),
    }
}

/// The grants that reach `host_id` as `(token_id, label, what it may do)`.
pub(super) fn access_rows(
    list: &Value,
    host_id: &str,
    user: &str,
    now: u64,
) -> Vec<(String, String, String)> {
    let rows = parse_rows(list, host_id, now);
    let all = list.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.into_iter()
        .filter_map(|row| {
            let grant = all
                .iter()
                .find(|g| g["token_id"].as_str() == Some(row.token_id.as_str()))?;
            let mut detail = may(grant, user);
            if grant["protected"].as_bool().unwrap_or(false) {
                detail.push_str(" \u{b7} allowed on Protected");
            }
            if let Some(expires) = grant["expires"].as_u64() {
                detail.push_str(&format!(" \u{b7} {}", left_words(expires, now)));
            }
            Some((row.token_id, row.title, detail))
        })
        .collect()
}

/// What a press or Enter runs.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Revoke(usize),
    Back,
}

pub(super) struct Layout {
    pub panel: UiRect,
    pub header: UiRect,
    /// (row rect, row index, Revoke slot)
    pub rows: Vec<(UiRect, usize, UiRect)>,
    pub empty: Option<UiRect>,
    pub rule: f32,
    pub back: UiRect,
    pub first: usize,
}

/// The room the popover has: from under the title bar down to the host chip it hangs from.
pub(super) fn popover_area(app: &App, width: f32, height: f32) -> UiRect {
    let anchor = app.host_anchor();
    let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
    let bottom = (anchor[1] - 6.0).min(height - 8.0);
    let top_limit = super::scene::TITLE_HEIGHT + 8.0;
    [x, top_limit, WIDTH, bottom - top_limit]
}

pub(super) fn layout(app: &App, view: &View, width: f32, height: f32) -> Layout {
    layout_in(app, view, popover_area(app, width, height))
}

/// The same, hung from the bottom of `area`.
pub(super) fn layout_in(_app: &App, view: &View, area: UiRect) -> Layout {
    let [x, top_limit, wide, tall] = area;
    let bottom = top_limit + tall;
    let fixed = PAD * 2.0 + kit::CAPTION_HEIGHT + kit::RULE_HEIGHT + MENU;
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
    let inner = wide - 2.0 * PAD;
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
        let span = kit::text_width(REVOKE, 12.0) + 20.0;
        let slot = [
            rect[0] + rect[2] - 12.0 - span,
            rect[1],
            span + 12.0,
            rect[3],
        ];
        rows.push((rect, index, slot));
        top += ROW;
    }
    let rule = top;
    top += kit::RULE_HEIGHT;
    let back = [x + PAD, top, inner, MENU];
    top += MENU + PAD;
    Layout {
        panel: [x, y, wide, top - y],
        header,
        rows,
        empty,
        rule,
        back,
        first,
    }
}

impl Layout {
    /// The selectable index under `point`: a row, or `rows.len()` for All Hosts.
    pub(super) fn index_at(&self, view: &View, point: [f32; 2]) -> Option<usize> {
        if super::scene::contains(self.back, point) {
            return Some(view.rows.len());
        }
        self.rows
            .iter()
            .find(|(rect, _, _)| super::scene::contains(*rect, point))
            .map(|(_, index, _)| *index)
    }

    /// Only the Revoke word revokes; the rest of a row just selects it.
    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Target> {
        if super::scene::contains(self.back, point) {
            return Some(Target::Back);
        }
        self.rows
            .iter()
            .find(|(_, _, slot)| super::scene::contains(*slot, point))
            .map(|(_, index, _)| Target::Revoke(*index))
    }
}

pub(super) fn draw(app: &App, view: &View, scene: &mut UiScene, width: f32, height: f32) {
    draw_in(app, view, scene, popover_area(app, width, height));
}

pub(super) fn draw_in(app: &App, view: &View, scene: &mut UiScene, area: UiRect) {
    let colors = app.chrome_colors();
    let lay = layout_in(app, view, area);
    kit::popover_surface(scene, lay.panel, kit::Radius::Popover, colors);
    kit::section_header(
        scene,
        lay.header,
        &format!("Agents \u{b7} {}", view.label),
        None,
        None,
        kit::HeaderStyle::Caption(None),
        colors,
    );
    let pointer = app.logical_pointer();
    let on_footer = super::scene::contains(lay.back, pointer);
    if let Some(rect) = lay.empty {
        kit::empty_state(
            scene,
            rect,
            TileKind::Host,
            "No agent grants",
            EMPTY_DETAIL,
            None,
            colors,
        );
    }
    for (rect, index, _) in &lay.rows {
        let row = &view.rows[*index];
        let lens = *index == view.selected && !on_footer;
        let text_w = rect[2] - 34.0 - 100.0;
        let title = kit::fit_end(&row.title, 13.0, kit::Weight::Medium, text_w);
        let detail = kit::fit_end(&row.detail, 11.0, kit::Weight::Regular, text_w);
        kit::menu_row(
            scene,
            *rect,
            &RowSpec {
                leading: Leading::Dot {
                    color: colors.status_color(Status::Succeeded),
                    hollow: false,
                },
                detail: Some(&detail),
                hint: Some(REVOKE),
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
    kit::menu_rule(scene, lay.panel[0], lay.rule, lay.panel[2], colors);
    let n = view.rows.len();
    let hot = super::scene::contains(lay.back, pointer);
    kit::menu_row(
        scene,
        lay.back,
        &RowSpec {
            leading: Leading::Icon(Icon::Remote),
            hint: Some("Esc"),
            ..RowSpec::new("All Hosts")
        },
        if view.selected == n || hot {
            RowState::Selected
        } else {
            RowState::Normal
        },
        colors,
    );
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

// ---------------------------------------------------------------- the app side

impl App {
    /// Fills each saved host's count of agent grants from one `token.list` read.
    pub(super) fn count_agent_grants(&mut self) {
        let list = self.call("token.list", json!({}));
        for host in &mut self.conn.hosts {
            host.agents = count_for(&list, &host.id).min(999);
        }
    }

    /// Shows the Agents view of a saved host inside the Connections popover.
    pub(super) fn open_agents(&mut self, host_id: &str) {
        let label = self
            .conn
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| h.label.clone())
            .unwrap_or_else(|| host_id.to_owned());
        self.conn.agents = Some(View {
            host_id: host_id.to_owned(),
            label,
            ..View::default()
        });
        self.refresh_agents();
    }

    /// Reads the shown host's grants again (a local record read).
    pub(super) fn refresh_agents(&mut self) {
        let Some(host_id) = self.conn.agents.as_ref().map(|v| v.host_id.clone()) else {
            return;
        };
        let list = self.call("token.list", json!({}));
        if let Some(view) = self.conn.agents.as_mut() {
            view.rows = parse_rows(&list, &host_id, unix_now());
            view.selected = view.selected.min(view.rows.len());
        }
        self.force_dirty = true;
    }

    /// An answer from `token.revoke`: the grants and the host counts changed.
    pub(super) fn agents_answered(&mut self) {
        self.refresh_hosts();
        self.refresh_agents();
    }

    pub(super) fn run_agents_target(&mut self, target: Target) {
        let Some(view) = self.conn.agents.clone() else {
            return;
        };
        match target {
            Target::Back => self.conn.agents = None,
            Target::Revoke(index) => {
                let Some(row) = view.rows.get(index) else {
                    return;
                };
                self.launch_action("token.revoke".to_owned(), json!({"token_id": row.token_id}));
                // Without an event loop (scripted captures, tests) the answer is already in.
                if self.proxy.is_none() {
                    self.agents_answered();
                }
            }
        }
        self.force_dirty = true;
    }

    fn agents_target(view: &View) -> Option<Target> {
        let n = view.rows.len();
        match view.selected {
            i if i == n => Some(Target::Back),
            i => view.rows.get(i).map(|_| Target::Revoke(i)),
        }
    }

    /// Keys while the Agents view is shown. Always consumes the key.
    pub(super) fn agents_key(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        let Some(mut view) = self.conn.agents.clone() else {
            return;
        };
        let count = view.rows.len() + 1;
        match key {
            WinitKey::Named(NamedKey::Escape | NamedKey::Backspace) => {
                self.conn.agents = None;
                self.force_dirty = true;
                return;
            }
            WinitKey::Named(NamedKey::ArrowDown) => {
                view.selected = (view.selected + 1).min(count - 1);
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                view.selected = view.selected.saturating_sub(1);
            }
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(target) = Self::agents_target(&view) {
                    self.run_agents_target(target);
                }
                return;
            }
            _ => return,
        }
        let [_, _, width, height] = self.geometry().viewport;
        view.first = layout(self, &view, width, height).first;
        self.conn.agents = Some(view);
        self.force_dirty = true;
    }

    /// A press while the Agents view is shown. True when it took the press.
    pub(super) fn agents_click(&mut self) -> bool {
        let Some(view) = self.conn.agents.clone() else {
            return false;
        };
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        let lay = layout(self, &view, width, height);
        if let Some(target) = lay.hit(point) {
            self.run_agents_target(target);
            return true;
        }
        if super::scene::contains(lay.panel, point) {
            return true;
        }
        self.conn.agents = None;
        self.set_overlay(super::Overlay::None);
        true
    }

    /// Hovering a row moves the lens there.
    pub(super) fn agents_hover(&mut self) {
        let Some(view) = self.conn.agents.as_ref() else {
            return;
        };
        let [_, _, width, height] = self.geometry().viewport;
        let picked = layout(self, view, width, height).index_at(view, self.logical_pointer());
        if let Some(index) = picked
            && let Some(view) = self.conn.agents.as_mut()
            && view.selected != index
        {
            view.selected = index;
            self.force_dirty = true;
        }
    }

    /// The accessibility rows of the Agents view: each grant, its Revoke, then All Hosts.
    pub(super) fn accessible_agents(&self, view: &View) -> super::panels::AccessiblePanel {
        let mut rows = Vec::new();
        for (i, row) in view.rows.iter().enumerate() {
            let base = A11Y_AGENTS + 1 + (i as u64) * STRIDE;
            rows.push((
                base,
                format!("{}, {}", row.title, row.detail),
                i == view.selected,
            ));
            rows.push((base + 1, format!("Revoke: {}", row.title), false));
        }
        rows.push((
            A11Y_AGENTS_BACK,
            "All Hosts".into(),
            view.selected == view.rows.len(),
        ));
        super::panels::AccessiblePanel {
            id: super::connections::A11Y_CONNECTIONS,
            label: format!("Agents on {}", view.label),
            rows,
        }
    }

    /// A screen reader's press in the Agents view. True when it was one of ours.
    pub(super) fn accessible_agents_click(&mut self, node: accesskit::NodeId) -> bool {
        let Some(view) = self.conn.agents.clone() else {
            return false;
        };
        let target = match node.0 {
            A11Y_AGENTS_BACK => Target::Back,
            id => {
                let Some(slot) = id.checked_sub(A11Y_AGENTS + 1) else {
                    return false;
                };
                let index = (slot / STRIDE) as usize;
                if view.rows.get(index).is_none() {
                    return false;
                }
                // The row itself (k == 0) selects nothing destructive; only its Revoke runs.
                if slot % STRIDE != 1 {
                    return true;
                }
                Target::Revoke(index)
            }
        };
        self.run_agents_target(target);
        true
    }
}

const STRIDE: u64 = 4;
const A11Y_AGENTS: u64 = 0x7803_0000;
const A11Y_AGENTS_BACK: u64 = A11Y_AGENTS + 0x1000;

#[cfg(test)]
#[path = "connections_agents_tests.rs"]
mod tests;
