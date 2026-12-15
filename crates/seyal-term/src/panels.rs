//! The information panels around the pane grid: the workspace navigator and activity on the left and the panel on the right (the focused pane's changed files
//! and diff, or its directory). This file is the pure part: what the data parses to, where
//! things sit, what a click means, and how it is drawn. The window's state changes live in
//! `panel_ctl.rs`.

use super::agent_ui::Dot;
use super::appearance::Status;
use super::{
    chrome::{ChromeColors, label, shape},
    gpu::{UiColor, UiScene},
    scene::{Point, Rect, contains},
};
use serde_json::{Value, json};

/// Windows narrower than this have no sidebar; narrower than `RIGHT_MIN_WINDOW`, no right panel.
#[path = "panels/draw.rs"]
mod draw;
#[path = "panels/navigator.rs"]
mod navigator;
pub(super) use navigator::{NavigatorRow, TreeDepth, WorkspaceRow, navigator_rows};
#[cfg(test)]
#[path = "panels/tests.rs"]
mod tests;
use self::draw::*;
pub(super) use self::draw::{draw_right, draw_sidebar, draw_workspace_menu};
use super::agent_ui::draw_dot;
pub(super) const SIDEBAR_MIN_WINDOW: f32 = 700.0;
pub(super) const RIGHT_MIN_WINDOW: f32 = 980.0;
const NONE: UiColor = [0; 4];

const SIDEBAR_HEADING_HEIGHT: f32 = 28.0;
const SIDEBAR_TOP_PAD: f32 = 3.0;
const SIDEBAR_DEPTH_INSET: f32 = 12.0;
const SIDEBAR_CHEVRON: f32 = 10.0;
pub(super) const TAB_DISCLOSURE_END: f32 = 21.0 + SIDEBAR_DEPTH_INSET;
const LIST_ROW: f32 = 22.0;
const DIFF_LINE: f32 = 15.0;
const MAX_DIFF_LINES: usize = 4000;
const MAX_LINE_CHARS: usize = 400;
const MAX_ENTRIES: usize = 500;
const MAX_FILES: usize = 500;

#[derive(Clone, Copy)]
pub(super) struct SidebarMetrics {
    pub padding: f32,
    pub spacing: f32,
    pub text: f32,
}

impl Default for SidebarMetrics {
    fn default() -> Self {
        Self {
            padding: 7.0,
            spacing: 4.0,
            text: 12.0,
        }
    }
}

/// Whether the right panel is shown, from `ui.right_panel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightPref {
    /// Shown while the focused pane has an agent or its repository has changes.
    Auto,
    Changes,
    Files,
    Hidden,
}

impl RightPref {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "changes" => Self::Changes,
            "files" => Self::Files,
            "hidden" => Self::Hidden,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightMode {
    Changes,
    Files,
}

/// Widths the panels take from the window (0 = not shown).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PanelPlan {
    pub left: f32,
    pub right: f32,
}

pub(super) fn plan(window_width: f32, sidebar: bool, right: bool, sidebar_width: f32) -> PanelPlan {
    PanelPlan {
        left: if sidebar && window_width >= SIDEBAR_MIN_WINDOW {
            sidebar_width.min(window_width * 0.45)
        } else {
            0.0
        },
        right: if right && window_width >= RIGHT_MIN_WINDOW {
            (window_width * 0.30).clamp(280.0, 360.0)
        } else {
            0.0
        },
    }
}

/// Whether the right panel is shown for this preference and what the focused pane has.
pub(super) fn right_visible(pref: RightPref, has_agent: bool, has_changes: bool) -> bool {
    match pref {
        RightPref::Hidden => false,
        RightPref::Changes | RightPref::Files => true,
        RightPref::Auto => has_agent || has_changes,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentChip {
    pub name: String,
    pub state: String,
    /// `observed` (read from the screen) or `claimed` (the agent said so).
    pub source: String,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneRow {
    pub pane: String,
    pub tab: String,
    pub title: String,
    pub folder: String,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub focused: bool,
    pub agent: Option<AgentChip>,
    pub process: Option<String>,
    pub status: Option<Status>,
    pub status_source: Option<String>,
}

impl PaneRow {
    pub(super) fn process_description(
        &self,
        show_process: bool,
        show_status: bool,
    ) -> Option<String> {
        let process = self.process.as_deref().filter(|_| show_process);
        let status = self.status.filter(|_| show_status).map(|status| {
            let source = match self.status_source.as_deref() {
                Some("shell_integration") => "shell report",
                Some("agent_report") => "agent report",
                Some("runtime_approval") => "runtime approval request",
                Some("session_exit") => "session exit",
                _ => return status.label().to_owned(),
            };
            format!("{} ({source})", status.label())
        });
        match (process, status) {
            (Some(process), Some(status)) => Some(format!("Process {process} · {status}")),
            (Some(process), None) => Some(format!("Process {process}")),
            (None, status) => status,
        }
    }
}

/// Keeps printable text only: what a terminal wrote may not carry controls into a label.
pub(super) fn plain(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect()
}

fn opt(value: &Value, max: usize) -> Option<String> {
    value
        .as_str()
        .map(|s| plain(s, max))
        .filter(|s| !s.is_empty())
}

pub(super) fn pane_rows(state: &Value) -> Vec<PaneRow> {
    state["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let pane = opt(&row["pane"], 64)?;
            let title = opt(&row["title"], 120)
                .filter(|title| title != &pane)
                .unwrap_or_else(|| "Terminal".into());
            let folder = opt(&row["folder"], 120).unwrap_or_else(|| title.clone());
            let agent = row["agent"].is_object().then(|| AgentChip {
                name: opt(&row["agent"]["agent"], 48).unwrap_or_else(|| "agent".into()),
                state: opt(&row["agent"]["state"], 24).unwrap_or_else(|| "unknown".into()),
                source: opt(&row["agent"]["source"], 24).unwrap_or_else(|| "unknown".into()),
                message: opt(&row["agent"]["message"], 160),
            });
            Some(PaneRow {
                tab: opt(&row["tab"], 64).unwrap_or_default(),
                cwd: opt(&row["cwd"], 4096),
                repo: opt(&row["repo"], 4096),
                branch: opt(&row["branch"], 80),
                focused: row["focused"] == true,
                pane,
                title,
                folder,
                agent,
                process: opt(&row["process"], 128),
                status: row["process_status"].as_str().and_then(Status::parse),
                status_source: opt(&row["process_status_source"], 32),
            })
        })
        .collect()
}

/// Where something lives, so a click can take the person there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Place {
    pub workspace: String,
    pub tab: String,
    pub pane: String,
}

fn place(x: &Value) -> Option<Place> {
    Some(Place {
        pane: opt(&x["pane"], 64)?,
        tab: opt(&x["tab"], 64).unwrap_or_default(),
        workspace: opt(&x["workspace"], 64).unwrap_or_default(),
    })
}

/// One agent of the sidebar's activity list, subagents nested.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentNode {
    pub name: String,
    pub dot: Dot,
    pub parent: Option<String>,
    pub place: Option<Place>,
    pub subagents: Vec<String>,
    /// Finished and not looked at yet.
    pub unseen: bool,
}

/// A background job or process.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BgItem {
    pub label: String,
    pub owner: Option<String>,
    pub secs: u64,
    pub place: Option<Place>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Activity {
    pub agents: Vec<AgentNode>,
    pub subagent_total: usize,
    pub background: Vec<BgItem>,
    pub blocked: usize,
    pub active_workspace: String,
    pub active_tab: String,
}

impl Activity {
    /// The dot of an agent by its pane, if the list knows it.
    pub(crate) fn dot_of_pane(&self, pane: &str) -> Option<Dot> {
        self.agents
            .iter()
            .find(|a| a.place.as_ref().is_some_and(|p| p.pane == pane))
            .map(|a| a.dot)
    }

    /// Whether the agent on `pane` finished and has not been looked at.
    pub(crate) fn unseen_pane(&self, pane: &str) -> bool {
        self.agents
            .iter()
            .any(|a| a.unseen && a.place.as_ref().is_some_and(|p| p.pane == pane))
    }
}

pub(super) fn parse_activity(state: &Value) -> Activity {
    let a = &state["activity"];
    let agents: Vec<AgentNode> = a["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            Some(AgentNode {
                name: opt(&x["agent"], 48)?,
                dot: Dot::of(x["state"].as_str().unwrap_or(""), x["unseen"] == true),
                parent: opt(&x["parent"], 48),
                unseen: x["unseen"] == true,
                place: place(x),
                subagents: x["subagents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| opt(&s["kind"], 48).unwrap_or_else(|| "subagent".into()))
                    .collect(),
            })
        })
        .collect();
    let background = a["background"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| BgItem {
            label: plain(x["label"].as_str().unwrap_or(""), 160),
            owner: opt(&x["agent"], 48),
            secs: x["secs"].as_u64().unwrap_or(0),
            place: place(x),
        })
        .collect();
    Activity {
        subagent_total: agents.iter().map(|g| g.subagents.len()).sum(),
        blocked: agents.iter().filter(|g| g.dot == Dot::Blocked).count(),
        agents,
        background,
        active_workspace: opt(&a["active"]["workspace"], 64).unwrap_or_default(),
        active_tab: opt(&a["active"]["tab"], 64).unwrap_or_default(),
    }
}

/// A line of the activity block.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ActLine {
    /// `agents` picks the section; `alert` counts agents that need the person.
    Header {
        agents: bool,
        count: usize,
        open: bool,
        alert: usize,
    },
    Agent {
        name: String,
        dot: Dot,
        depth: u8,
        place: Option<Place>,
    },
    /// A subagent; a click goes to the agent that runs it.
    Sub { kind: String, place: Option<Place> },
    Bg {
        label: String,
        owner: Option<String>,
        secs: u64,
        place: Option<Place>,
    },
    /// The tail of a section that has more items than fit: `rest` are below the window, `page`
    /// is how far a click scrolls.
    More {
        agents: bool,
        rest: usize,
        page: usize,
    },
}

/// What a click on a line does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ActClick {
    /// Open or close a section (true = Agents).
    Toggle(bool),
    Goto(Place),
    /// Scroll a section's window by a page (`wrap`: back to its top).
    Scroll {
        agents: bool,
        page: usize,
        wrap: bool,
    },
}

impl ActLine {
    pub(crate) fn click(&self) -> Option<ActClick> {
        match self {
            ActLine::Header { agents, .. } => Some(ActClick::Toggle(*agents)),
            ActLine::Agent { place, .. }
            | ActLine::Sub { place, .. }
            | ActLine::Bg { place, .. } => place.clone().map(ActClick::Goto),
            ActLine::More { agents, rest, page } => Some(ActClick::Scroll {
                agents: *agents,
                page: *page,
                wrap: *rest == 0,
            }),
        }
    }
}

/// All the lines of a section's items (headers excluded), agents nested under their parent and
/// subagents under their agent.
fn agent_items(act: &Activity) -> Vec<ActLine> {
    let mut out = vec![];
    let mut order: Vec<(&AgentNode, u8)> = vec![];
    let known = |n: &str| act.agents.iter().any(|g| g.name == n);
    let mut stack: Vec<(&AgentNode, u8)> = act
        .agents
        .iter()
        .filter(|g| g.parent.as_deref().is_none_or(|p| !known(p)))
        .rev()
        .map(|g| (g, 0))
        .collect();
    while let Some((g, d)) = stack.pop() {
        if order.iter().any(|(o, _)| o.name == g.name) {
            continue;
        }
        order.push((g, d));
        for c in act
            .agents
            .iter()
            .filter(|c| c.parent.as_deref() == Some(g.name.as_str()))
            .rev()
        {
            stack.push((c, (d + 1).min(3)));
        }
    }
    for (g, d) in order {
        out.push(ActLine::Agent {
            name: g.name.clone(),
            dot: g.dot,
            depth: d,
            place: g.place.clone(),
        });
        out.extend(g.subagents.iter().map(|s| ActLine::Sub {
            kind: s.clone(),
            place: g.place.clone(),
        }));
    }
    out
}

/// One section cut to `budget` lines: its items from `first`, then a "+N more" line when the
/// rest does not fit. Returns the lines and the largest useful `first`.
fn section_window(
    mut items: Vec<ActLine>,
    agents: bool,
    budget: usize,
    first: usize,
) -> (Vec<ActLine>, usize) {
    if items.len() <= budget {
        return (items, 0);
    }
    if budget == 0 {
        return (vec![], 0);
    }
    if budget == 1 {
        let max = items.len() - 1;
        return (vec![items.swap_remove(first.min(max))], max);
    }
    let page = budget - 1;
    let max = items.len() - page;
    let start = first.min(max);
    let mut shown: Vec<ActLine> = items.drain(start..start + page).collect();
    shown.push(ActLine::More {
        agents,
        rest: max - start,
        page: page.max(1),
    });
    (shown, max)
}

/// Agents then background work in `fit` lines. When everything fits, all of it; otherwise both
/// headers stay and each section shows a window of its items (from `first[section]`) ending in a
/// "+N more" line that scrolls it. Also returns the largest `first` of each section.
pub(super) fn activity_window(
    act: &Activity,
    agents_open: bool,
    bg_open: bool,
    fit: usize,
    first: [usize; 2],
) -> (Vec<ActLine>, [usize; 2]) {
    let head_a = ActLine::Header {
        agents: true,
        count: act.agents.len(),
        open: agents_open,
        alert: act.blocked,
    };
    let head_b = ActLine::Header {
        agents: false,
        count: act.background.len(),
        open: bg_open,
        alert: 0,
    };
    let items_a = if agents_open {
        agent_items(act)
    } else {
        vec![]
    };
    let items_b: Vec<ActLine> = if bg_open {
        act.background
            .iter()
            .map(|b| ActLine::Bg {
                label: b.label.clone(),
                owner: b.owner.clone(),
                secs: b.secs,
                place: b.place.clone(),
            })
            .collect()
    } else {
        vec![]
    };
    let (na, nb) = (items_a.len(), items_b.len());
    if 2 + na + nb <= fit {
        let mut out = vec![head_a];
        out.extend(items_a);
        out.push(head_b);
        out.extend(items_b);
        return (out, [0, 0]);
    }
    if fit < 2 {
        return (vec![head_a, head_b].into_iter().take(fit).collect(), [0, 0]);
    }
    let avail = fit - 2;
    let a = na.min(avail.saturating_sub(nb.min(avail / 2)));
    let b = nb.min(avail - a);
    let (lines_a, max_a) = section_window(items_a, true, a, first[0]);
    let (lines_b, max_b) = section_window(items_b, false, b, first[1]);
    let mut out = vec![head_a];
    out.extend(lines_a);
    out.push(head_b);
    out.extend(lines_b);
    (out, [max_a, max_b])
}

/// The section (0 agents, 1 background) the line at `index` belongs to.
pub(super) fn section_of(lines: &[ActLine], index: usize) -> usize {
    let headers = lines
        .iter()
        .take(index + 1)
        .filter(|l| matches!(l, ActLine::Header { .. }))
        .count();
    usize::from(headers > 1)
}

/// What the state label of an agent says.
pub(super) fn state_text(state: &str) -> &'static str {
    match state {
        "blocked" => "Needs input",
        "working" => "Working",
        "done" => "Done",
        "idle" => "Idle",
        _ => "Unknown",
    }
}

pub(super) fn evidence_text(source: &str) -> &'static str {
    match source {
        "observed" => "Observed",
        "claimed" | "reported" => "Claimed",
        _ => "Unverified",
    }
}

// ---------------------------------------------------------------- changes

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChangedFile {
    pub path: String,
    pub status: char,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Changes {
    pub repo: String,
    pub files: Vec<ChangedFile>,
    pub diff: String,
    pub truncated: bool,
    pub error: Option<String>,
}

pub(super) fn parse_changes(repo: &str, value: &Value) -> Changes {
    let error = value["error"]
        .as_str()
        .or_else(|| value["error"]["message"].as_str())
        .map(|m| plain(m, 160));
    Changes {
        repo: repo.to_owned(),
        files: value["files"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_FILES)
            .filter_map(|f| {
                Some(ChangedFile {
                    path: plain(f["path"].as_str()?, 1024),
                    status: f["status"]
                        .as_str()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('?'),
                })
            })
            .collect(),
        diff: value["diff"].as_str().unwrap_or("").to_owned(),
        truncated: value["truncated"] == true,
        error,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiffKind {
    Meta,
    Add,
    Del,
    Hunk,
    Context,
}

/// The lines of the diff that concern `file`, each classified. Text is made printable and
/// bounded, so a hostile file cannot reach the screen as anything but text.
pub(super) fn diff_lines(diff: &str, file: &str) -> Vec<(DiffKind, String)> {
    let mut out = Vec::new();
    let mut keep = false;
    let mut in_hunk = false;
    let wanted = format!(" b/{file}");
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            keep = line.ends_with(&wanted);
            in_hunk = false;
        }
        if !keep {
            continue;
        }
        if out.len() >= MAX_DIFF_LINES {
            break;
        }
        let kind = if line.starts_with("@@") {
            in_hunk = true;
            DiffKind::Hunk
        } else if !in_hunk {
            DiffKind::Meta
        } else if line.starts_with('+') {
            DiffKind::Add
        } else if line.starts_with('-') {
            DiffKind::Del
        } else {
            DiffKind::Context
        };
        out.push((kind, plain(line, MAX_LINE_CHARS)));
    }
    out
}

// ------------------------------------------------------------------ files

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: Option<u64>,
}

/// Directories first, then files; each group by name. `.git` is left out.
pub(super) fn parse_entries(value: &Value) -> Vec<Entry> {
    let mut entries: Vec<Entry> = value["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_ENTRIES)
        .filter_map(|e| {
            let name = plain(e["name"].as_str()?, 255);
            (name != ".git").then(|| Entry {
                dir: e["kind"] == "dir",
                size: e["size"].as_u64(),
                name,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

pub(super) fn parent_of(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let cut = trimmed.rfind('/')?;
    Some(if cut == 0 {
        "/".into()
    } else {
        trimmed[..cut].to_owned()
    })
}

pub(super) fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// `path` cut from the left to fit `max` characters, keeping the end that matters.
pub(super) fn shorten_path(path: &str, max: usize) -> String {
    let count = path.chars().count();
    if count <= max || max < 4 {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(count - (max - 1)).collect();
    format!("…{tail}")
}

/// The sidebar's name for a directory: its last component.
pub(super) fn folder_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("/")
        .to_owned()
}

// ------------------------------------------------------------ list helpers

/// The first visible row of a list of `len` rows, `visible` at a time, that shows `selected`.
pub(super) fn keep_visible(first: usize, selected: usize, visible: usize, len: usize) -> usize {
    if visible == 0 || len == 0 {
        return 0;
    }
    let mut first = first.min(len.saturating_sub(visible));
    if selected < first {
        first = selected;
    } else if selected >= first + visible {
        first = selected + 1 - visible;
    }
    first.min(len.saturating_sub(visible))
}

// ----------------------------------------------------------------- layout

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SidebarLayout {
    pub header: Rect,
    pub add: Rect,
    pub label: Rect,
    /// (rect, index into the rows) of the rows that are visible.
    pub rows: Vec<(Rect, usize)>,
    pub visible: usize,
    /// Where the activity lines go; `lines` of them fit.
    pub activity: Rect,
}

/// Height of one activity line.
pub(super) const ACT_LINE: f32 = 32.0;

#[cfg(test)]
pub(super) fn sidebar_layout(rect: Rect, row_count: usize, first: usize) -> SidebarLayout {
    sidebar_layout_with(rect, row_count, first, false, SidebarMetrics::default())
}

/// Reserve the activity viewport based on window height so the divider stays in place as
/// workspaces and agents are added, removed, or collapsed.
pub(super) fn sidebar_layout_with(
    rect: Rect,
    row_count: usize,
    first: usize,
    show_activity: bool,
    metrics: SidebarMetrics,
) -> SidebarLayout {
    let [x, y, w, h] = rect;
    let pad = metrics.padding;
    let row_height = metrics.text * 2.0 + 4.0;
    let pitch = row_height + metrics.spacing;
    let heading_height = SIDEBAR_HEADING_HEIGHT.max(metrics.text + 8.0);
    let rows_top = y + heading_height + 5.0;
    let inner = (w - 2.0 * pad).max(0.0);
    let header = [
        x + pad,
        y + SIDEBAR_TOP_PAD,
        (inner - 28.0).max(0.0),
        heading_height,
    ];
    let add = [
        x + w - pad - 25.0,
        y + SIDEBAR_TOP_PAD,
        25.0,
        heading_height,
    ];
    let label = [x + pad, rows_top, inner, 12.0];
    let bottom = y + h - 8.0;
    let gap = 14.0;
    let room = (bottom - rows_top - gap).max(0.0);
    let activity_lines = if show_activity {
        let preferred = ((room * 0.4) / ACT_LINE).floor().max(3.0);
        let available = ((room - pitch) / ACT_LINE).floor().max(0.0);
        preferred.min(available)
    } else {
        0.0
    };
    let act_h = activity_lines * ACT_LINE;
    let act_top = bottom - act_h;
    let visible = ((act_top - gap - rows_top) / pitch).floor().max(0.0) as usize;
    let first = first.min(row_count.saturating_sub(visible));
    let rows = (first..row_count)
        .take(visible)
        .enumerate()
        .map(|(i, index)| {
            (
                [x + pad, rows_top + i as f32 * pitch, inner, row_height],
                index,
            )
        })
        .collect();
    SidebarLayout {
        header,
        add,
        label,
        rows,
        visible,
        activity: [x + pad, act_top, inner, act_h],
    }
}

pub(super) struct WorkspaceRowLayout {
    pub(super) title: Rect,
    pub(super) count: Rect,
    pub(super) disclosure: Rect,
}

pub(super) fn workspace_row_layout(
    [x, y, width, height]: Rect,
    tabs: usize,
    text_size: f32,
    expandable: bool,
) -> WorkspaceRowLayout {
    let title_x = x + 32.0;
    let right = (x + width - 7.0).max(title_x);
    let disclosure_width = if expandable { 20.0 } else { 0.0 };
    let digits = tabs.checked_ilog10().unwrap_or(0) + 1;
    let count_width = digits as f32 * (text_size - 2.0) * 0.66;
    let count_width = if right - title_x >= count_width + disclosure_width + 12.0 {
        count_width
    } else {
        0.0
    };
    let count_x = right - count_width;
    let disclosure_x = (count_x - disclosure_width).max(title_x);
    WorkspaceRowLayout {
        title: [title_x, y, (disclosure_x - title_x - 3.0).max(0.0), height],
        count: [count_x, y, count_width, height],
        disclosure: [disclosure_x, y, count_x - disclosure_x, height],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarHit {
    Row(usize),
    NewWorkspace,
}

pub(super) fn sidebar_hit(layout: &SidebarLayout, point: Point) -> Option<SidebarHit> {
    layout
        .rows
        .iter()
        .find(|(r, _)| contains(*r, point))
        .map(|(_, i)| SidebarHit::Row(*i))
        .or_else(|| contains(layout.add, point).then_some(SidebarHit::NewWorkspace))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarMenuAction {
    RenameWorkspace,
    CloseWorkspace,
    CopyWorkspaceId,
    RevealDirectory,
    RenameTab,
    RenamePane,
}

impl SidebarMenuAction {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::RenameWorkspace => "Rename Workspace…",
            Self::CloseWorkspace => "Close Workspace…",
            Self::CopyWorkspaceId => "Copy Workspace ID",
            Self::RevealDirectory if cfg!(target_os = "macos") => "Show in Finder",
            Self::RevealDirectory => "Show in File Manager",
            Self::RenameTab => "Rename Tab…",
            Self::RenamePane => "Rename Pane…",
        }
    }
}

pub(super) struct SidebarMenu {
    pub target: super::accessibility::NavigationTarget,
    pub anchor: Point,
    pub actions: Vec<SidebarMenuAction>,
}

pub(super) fn workspace_menu_layout(
    anchor: Point,
    width: f32,
    height: f32,
    actions: &[SidebarMenuAction],
) -> (Rect, Vec<Rect>) {
    let w = 210.0_f32.min(width);
    let mut top = 5.0_f32;
    let offsets: Vec<_> = actions
        .iter()
        .map(|action| {
            if matches!(
                action,
                SidebarMenuAction::CloseWorkspace | SidebarMenuAction::CopyWorkspaceId
            ) {
                top += 8.0;
            }
            let y = top;
            top += 30.0;
            y
        })
        .collect();
    let h = (top + 5.0).min(height);
    let scale = h / (top + 5.0);
    let x = anchor[0].clamp(0.0, (width - w).max(0.0));
    let y = anchor[1].clamp(0.0, (height - h).max(0.0));
    (
        [x, y, w, h],
        offsets
            .into_iter()
            .map(|offset| [x + 5.0, y + offset * scale, w - 10.0, 30.0 * scale])
            .collect(),
    )
}

/// Rectangle of line `i` of the activity block.
pub(super) fn act_line_rect(layout: &SidebarLayout, i: usize) -> Rect {
    let [x, y, w, _] = layout.activity;
    [x, y + i as f32 * ACT_LINE, w, ACT_LINE - 2.0]
}

/// The lines of the block that are really on screen with their rectangles: what is drawn and
/// what can be hit are the same set (a block without height has none).
pub(super) fn visible_act_lines(
    layout: &SidebarLayout,
    count: usize,
) -> impl Iterator<Item = (usize, Rect)> + '_ {
    let bottom = layout.activity[1] + layout.activity[3] + 0.5;
    (0..count)
        .map(|i| (i, act_line_rect(layout, i)))
        .filter(move |(_, r)| r[1] + r[3] <= bottom)
}

/// The line under `point` and what clicking it does.
pub(super) fn activity_hit(
    layout: &SidebarLayout,
    lines: &[ActLine],
    point: Point,
) -> Option<ActClick> {
    visible_act_lines(layout, lines.len())
        .find(|(_, r)| contains(*r, point))
        .and_then(|(i, _)| lines[i].click())
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RightLayout {
    pub tabs: [(Rect, RightMode); 2],
    pub close: Rect,
    pub title: Rect,
    /// Where the rows of the list go (changed files, or directory entries).
    pub list: Rect,
    /// Where the diff of the selected file goes (empty in the files view).
    pub body: Rect,
}

impl RightLayout {
    pub(crate) fn list_rows(&self) -> usize {
        (self.list[3] / LIST_ROW).floor().max(0.0) as usize
    }

    pub(crate) fn diff_rows(&self) -> usize {
        ((self.body[3] - 24.0) / DIFF_LINE).floor().max(0.0) as usize
    }
}

pub(super) fn right_layout(rect: Rect, mode: RightMode, wanted: usize) -> RightLayout {
    let [x, y, w, h] = rect;
    let pad = 8.0;
    let inner = (w - 2.0 * pad).max(0.0);
    let tab_w = 74.0_f32.min(inner * 0.4);
    let tabs = [
        ([x + pad, y + 8.0, tab_w, 26.0], RightMode::Changes),
        (
            [x + pad + tab_w + 4.0, y + 8.0, tab_w, 26.0],
            RightMode::Files,
        ),
    ];
    let close = [x + w - pad - 24.0, y + 8.0, 24.0, 26.0];
    let title = [x + pad, y + 40.0, inner, 20.0];
    let area_top = y + 64.0;
    let area_h = (h - 64.0 - 8.0).max(0.0);
    let (list_h, body_h) = match mode {
        RightMode::Files => (area_h, 0.0),
        RightMode::Changes => {
            let most = ((area_h * 0.38) / LIST_ROW).floor().max(2.0);
            let rows = (wanted as f32).clamp(2.0, most);
            let list = (rows * LIST_ROW).min(area_h);
            (list, (area_h - list - 6.0).max(0.0))
        }
    };
    RightLayout {
        tabs,
        close,
        title,
        list: [x + pad, area_top, inner, list_h],
        body: [x + pad, area_top + list_h + 6.0, inner, body_h],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightHit {
    Tab(RightMode),
    Close,
    /// Row `n` of the visible list (not yet offset by scrolling).
    Row(usize),
    Body,
}

pub(super) fn right_hit(layout: &RightLayout, point: Point) -> Option<RightHit> {
    if let Some((_, mode)) = layout.tabs.iter().find(|(r, _)| contains(*r, point)) {
        return Some(RightHit::Tab(*mode));
    }
    if contains(layout.close, point) {
        return Some(RightHit::Close);
    }
    if contains(layout.list, point) {
        let row = ((point[1] - layout.list[1]) / LIST_ROW) as usize;
        return Some(RightHit::Row(row));
    }
    contains(layout.body, point).then_some(RightHit::Body)
}

// ------------------------------------------------------------------ state

/// Which panel has the keyboard (only while the person put it there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelFocus {
    Sidebar,
    Right,
}

#[derive(Default)]
pub(super) struct FilesView {
    pub dir: String,
    /// The pane folder this view was last opened for.
    pub origin: String,
    pub entries: Vec<Entry>,
    /// Row 0 is the parent directory when `dir` has one.
    pub selected: usize,
    pub first: usize,
    pub error: Option<String>,
    /// The folder is not authorized for browsing (offer to allow it).
    pub denied: bool,
}

impl FilesView {
    pub(crate) fn has_parent(&self) -> bool {
        parent_of(&self.dir).is_some()
    }

    pub(crate) fn row_count(&self) -> usize {
        self.entries.len() + usize::from(self.has_parent())
    }
}

pub(super) struct PanelsState {
    pub sidebar_on: bool,
    pub tree_depth: TreeDepth,
    pub sidebar_width: f32,
    pub sidebar_metrics: SidebarMetrics,
    pub tab_disclosure: std::collections::HashMap<String, bool>,
    pub workspace_menu: Option<SidebarMenu>,
    pub pref: RightPref,
    pub mode: RightMode,
    pub rows: Vec<PaneRow>,
    pub navigator: Vec<NavigatorRow>,
    pub activity: Activity,
    pub agents_open: bool,
    pub bg_open: bool,
    /// First shown item of the Agents and of the Background section.
    pub act_first: [usize; 2],
    /// Live state of the agent on each pane (the activity list lags behind it).
    pub live: std::collections::HashMap<String, String>,
    /// The pane last reported as looked at.
    pub seen_pane: Option<String>,
    pub sidebar_sel: usize,
    pub sidebar_first: usize,
    pub changes: Changes,
    pub selected: usize,
    pub first: usize,
    pub diff_first: usize,
    pub files: FilesView,
    pub focus: Option<PanelFocus>,
    /// A changes request is on its way for this repository.
    pub loading: Option<String>,
    pub refreshed: Option<std::time::Instant>,
    pub refreshing: bool,
    pub refresh_again: bool,
    pub files_loading: bool,
    pub files_requested: Option<(String, Vec<Value>)>,
    pub changes_at: Option<std::time::Instant>,
    /// The focused terminal's screen generation when the changes were last read.
    pub changes_gen: Option<u64>,
    /// Agents the bell listed when it was opened.
    pub bell: Vec<Value>,
}

impl PanelsState {
    pub(crate) fn new() -> Self {
        Self {
            sidebar_on: true,
            tree_depth: TreeDepth::Panes,
            sidebar_width: 174.0,
            sidebar_metrics: SidebarMetrics::default(),
            tab_disclosure: Default::default(),
            workspace_menu: None,
            pref: RightPref::Auto,
            mode: RightMode::Changes,
            rows: Vec::new(),
            navigator: Vec::new(),
            activity: Activity::default(),
            agents_open: true,
            bg_open: true,
            act_first: [0, 0],
            live: Default::default(),
            seen_pane: None,
            sidebar_sel: 0,
            sidebar_first: 0,
            changes: Changes::default(),
            selected: 0,
            first: 0,
            diff_first: 0,
            files: FilesView::default(),
            focus: None,
            loading: None,
            refreshed: None,
            refreshing: false,
            refresh_again: false,
            files_loading: false,
            files_requested: None,
            changes_at: None,
            changes_gen: None,
            bell: Vec::new(),
        }
    }

    /// The dot of the agent on `pane`: its live state with the unseen flag of the activity list.
    pub(crate) fn dot_for(&self, pane: &str) -> Option<Dot> {
        match self.live.get(pane) {
            Some(state) => Some(Dot::of(state, self.activity.unseen_pane(pane))),
            None => self.activity.dot_of_pane(pane),
        }
    }

    pub(super) fn navigator_len(&self) -> usize {
        self.navigator.len()
    }

    pub(super) fn tab_status(&self, tab: &str) -> Option<Status> {
        self.rows
            .iter()
            .filter(|row| row.tab == tab)
            .filter_map(|row| row.status)
            .max_by_key(|status| status.priority())
    }

    pub(super) fn navigator_focus(&self) -> usize {
        self.navigator
            .iter()
            .rposition(|row| match row {
                NavigatorRow::Workspace(workspace) => workspace.active,
                NavigatorRow::Tab(tab) => tab.active,
                NavigatorRow::Pane(pane) => pane.focused,
            })
            .unwrap_or(0)
    }

    pub(super) fn pane_directory_at(&self, rect: Rect, pointer: Point) -> Option<(Rect, &str)> {
        let layout = self.activity_view(rect).0;
        let &(row, index) = layout
            .rows
            .iter()
            .find(|(row, _)| contains(*row, pointer))?;
        match self.navigator.get(index)? {
            NavigatorRow::Pane(pane) => Some((row, pane.cwd.as_deref()?)),
            _ => None,
        }
    }

    pub(super) fn workspace_detail(&self, workspace: &WorkspaceRow) -> Option<String> {
        if workspace.active
            && let Some(row) = self.focused_row()
            && let Some(branch) = &row.branch
        {
            return Some(format!("{} · {branch}", row.folder));
        }
        workspace.directory.as_ref().map(|path| {
            if super::tabstrip::is_home_path(path) {
                "Home".into()
            } else {
                shorten_path(path, 36)
            }
        })
    }

    /// The sidebar layout and the activity lines that fit in it.
    pub(crate) fn activity_view(&self, rect: Rect) -> (SidebarLayout, Vec<ActLine>) {
        let (layout, lines, _) = self.activity_view_full(rect);
        (layout, lines)
    }

    /// As `activity_view`, with the largest scroll offset of each section.
    pub(crate) fn activity_view_full(
        &self,
        rect: Rect,
    ) -> (SidebarLayout, Vec<ActLine>, [usize; 2]) {
        let (agents, bg) = (self.agents_open, self.bg_open);
        let hide_background = self.activity.background.is_empty();
        let show_activity = !self.activity.agents.is_empty() || !hide_background;
        let layout = sidebar_layout_with(
            rect,
            self.navigator_len(),
            self.sidebar_first,
            show_activity,
            self.sidebar_metrics,
        );
        let fit = (layout.activity[3] / ACT_LINE).floor() as usize;
        if fit == 0 {
            return (layout, Vec::new(), [0, 0]);
        }
        let (mut lines, max) = activity_window(
            &self.activity,
            agents,
            bg,
            fit + usize::from(hide_background),
            self.act_first,
        );
        if hide_background {
            lines.retain(|line| !matches!(line, ActLine::Header { agents: false, .. }));
        }
        for line in &mut lines {
            if let ActLine::Agent {
                dot,
                place: Some(p),
                ..
            } = line
                && let Some(live) = self.dot_for(&p.pane)
            {
                *dot = live;
            }
        }
        (layout, lines, max)
    }

    pub(crate) fn focused_row(&self) -> Option<&PaneRow> {
        self.rows.iter().find(|r| r.focused)
    }

    pub(crate) fn selected_file(&self) -> Option<&ChangedFile> {
        self.changes.files.get(self.selected)
    }

    /// How many rows the right panel's list wants.
    pub(crate) fn list_len(&self) -> usize {
        match self.mode {
            RightMode::Changes => self.changes.files.len(),
            RightMode::Files => self.files.row_count(),
        }
    }

    pub(crate) fn right_shown(&self) -> bool {
        let agent = self.focused_row().is_some_and(|r| r.agent.is_some());
        right_visible(self.pref, agent, !self.changes.files.is_empty())
    }
}

// ------------------------------------------------------------------- bell

const BELL_ROW: f32 = 46.0;
const BELL_MAX_ROWS: usize = 8;

/// The dropdown under the bell: its frame and one rect per listed agent.
pub(super) fn bell_layout(window_width: f32, count: usize) -> (Rect, Vec<Rect>) {
    let w = 340.0_f32.min((window_width - 16.0).max(0.0));
    let rows = count.min(BELL_MAX_ROWS);
    let h = 44.0 + rows.max(1) as f32 * BELL_ROW + 6.0;
    let x = (window_width - w - 8.0).max(0.0);
    let y = 46.0;
    let rects = (0..rows)
        .map(|i| {
            [
                x + 8.0,
                y + 38.0 + i as f32 * BELL_ROW,
                w - 16.0,
                BELL_ROW - 2.0,
            ]
        })
        .collect();
    ([x, y, w, h], rects)
}

pub(super) fn draw_bell(
    scene: &mut UiScene,
    window_width: f32,
    items: &[Value],
    selected: usize,
    pointer: Point,
    colors: ChromeColors,
) {
    let (frame, rows) = bell_layout(window_width, items.len());
    shape(scene, frame, 12.0, colors.bar, colors.border);
    label(
        scene,
        [frame[0] + 14.0, frame[1] + 8.0, frame[2] - 28.0, 22.0],
        "Needs you · every workspace",
        12.5,
        colors.text,
        true,
    );
    if items.is_empty() {
        label(
            scene,
            [frame[0] + 14.0, frame[1] + 40.0, frame[2] - 28.0, 22.0],
            "No agent is waiting or finished",
            12.0,
            colors.muted,
            false,
        );
        return;
    }
    for (i, (r, item)) in rows.iter().zip(items).enumerate() {
        if i == selected || contains(*r, pointer) {
            shape(
                scene,
                *r,
                8.0,
                colors.surface,
                if i == selected { colors.accent } else { NONE },
            );
        }
        let state = item["state"].as_str().unwrap_or("unknown");
        let source = item["source"].as_str().unwrap_or("unknown");
        shape(
            scene,
            [r[0] + 8.0, r[1] + 11.0, 7.0, 7.0],
            3.5,
            state_color(state, colors),
            NONE,
        );
        label(
            scene,
            [r[0] + 22.0, r[1] + 3.0, r[2] - 100.0, 18.0],
            &plain(item["agent"].as_str().unwrap_or("agent"), 48),
            12.5,
            colors.text,
            true,
        );
        label(
            scene,
            [r[0] + 22.0, r[1] + 22.0, r[2] - 30.0, 16.0],
            &format!(
                "{} · {}",
                state_text(state),
                evidence_text(source).to_lowercase()
            ),
            11.0,
            state_color(state, colors),
            false,
        );
        let age = item["state_secs"].as_u64().map_or(String::new(), age_text);
        label(
            scene,
            [r[0] + r[2] - 70.0, r[1] + 3.0, 62.0, 18.0],
            &age,
            10.5,
            colors.muted,
            false,
        );
    }
}

/// How long something has been running: "42s", "5m", "2h".
fn run_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h", secs / 3600),
    }
}

fn age_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

// ------------------------------------------------------------ accessibility

const A11Y_ACTIVITY: u64 = 0x7000_4000;
const A11Y_RIGHT: u64 = 0x7000_8000;

/// A panel as a screen reader sees it: a named list of rows, one of them selected.
pub(super) struct AccessiblePanel {
    pub id: u64,
    pub label: String,
    pub rows: Vec<(u64, String, bool)>,
}

fn status_word(status: char) -> &'static str {
    match status {
        'A' => "Added",
        'M' => "Modified",
        'D' => "Deleted",
        'R' => "Renamed",
        'C' => "Copied",
        'T' => "Type changed",
        _ => "Changed",
    }
}

/// How long, said in words for a screen reader.
fn spoken_duration(secs: u64) -> String {
    let (n, unit) = match secs {
        0..=59 => (secs, "second"),
        60..=3599 => (secs / 60, "minute"),
        _ => (secs / 3600, "hour"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Every activity row (not only the ones that fit on screen) with its spoken name and where a
/// click on it goes.
pub(super) fn accessible_activity(act: &Activity) -> Vec<(String, Option<Place>)> {
    let mut out = vec![];
    for g in &act.agents {
        out.push((
            format!("Agents: {}, {}", g.name, g.dot.word()),
            g.place.clone(),
        ));
        for kind in &g.subagents {
            out.push((
                format!("Agents: {}, subagent {kind}", g.name),
                g.place.clone(),
            ));
        }
    }
    for b in &act.background {
        out.push((
            format!(
                "Background: {}, running {}",
                b.label,
                spoken_duration(b.secs)
            ),
            b.place.clone(),
        ));
    }
    out
}

/// The activity row a node id names, if it is one.
pub(super) fn activity_row_of(id: u64) -> Option<usize> {
    id.checked_sub(A11Y_ACTIVITY + 1)
        .filter(|n| *n < 0x3fff)
        .map(|n| n as usize)
}

/// The actions that take the person to `place`, in order: its workspace (when not the active
/// one), its tab (when not the shown one), then the pane itself, made visible even when another
/// pane is zoomed over it.
pub(super) fn goto_actions(
    place: &Place,
    active_workspace: &str,
    shown_tab: &str,
) -> Vec<(&'static str, Value)> {
    let mut out = vec![];
    if !place.workspace.is_empty() && place.workspace != active_workspace {
        out.push(("workspace.activate", json!({"workspace": place.workspace})));
    }
    if !place.tab.is_empty() && place.tab != shown_tab {
        out.push(("tab.activate", json!({"tab": place.tab})));
    }
    out.push(("pane.reveal", json!({"pane": place.pane})));
    out
}

pub(super) fn accessible_panels(
    state: &PanelsState,
    left: bool,
    right: bool,
) -> Vec<AccessiblePanel> {
    let mut out = Vec::new();
    if left {
        let activity: Vec<_> = accessible_activity(&state.activity)
            .into_iter()
            .enumerate()
            .take(0x3fff)
            .map(|(i, (text, _))| (A11Y_ACTIVITY + 1 + i as u64, text, false))
            .collect();
        if !activity.is_empty() {
            out.push(AccessiblePanel {
                id: A11Y_ACTIVITY,
                label: "Activity".into(),
                rows: activity,
            });
        }
    }
    if right {
        let (label, rows) = match state.mode {
            RightMode::Changes => (
                "Changed files",
                state
                    .changes
                    .files
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        (
                            A11Y_RIGHT + 1 + i as u64,
                            format!("{} {}", status_word(f.status), f.path),
                            i == state.selected,
                        )
                    })
                    .collect(),
            ),
            RightMode::Files => {
                let parent = usize::from(state.files.has_parent());
                let mut rows = Vec::new();
                if parent == 1 {
                    rows.push((
                        A11Y_RIGHT + 1,
                        "Parent folder".to_owned(),
                        state.files.selected == 0,
                    ));
                }
                rows.extend(state.files.entries.iter().enumerate().map(|(i, e)| {
                    (
                        A11Y_RIGHT + 1 + (i + parent) as u64,
                        format!("{} {}", if e.dir { "Folder" } else { "File" }, e.name),
                        state.files.selected == i + parent,
                    )
                }));
                ("Files", rows)
            }
        };
        out.push(AccessiblePanel {
            id: A11Y_RIGHT,
            label: label.into(),
            rows,
        });
    }
    out
}

// ---------------------------------------------------------------- drawing
