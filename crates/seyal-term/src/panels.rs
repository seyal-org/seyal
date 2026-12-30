//! The information panels around the pane grid: the workspace navigator and activity on the left and the panel on the right (the focused pane's changed files
//! and diff, or its directory). This file is the pure part: what the data parses to, where
//! things sit, what a click means, and how it is drawn. The window's state changes live in
//! `panel_ctl.rs`.

use super::agent_ui::{Dot, Wait, WaitKind, state_text};
use super::appearance::Status;
use super::{
    chrome::{ChromeColors, label, shape},
    gpu::{UiColor, UiScene, UiText},
    scene::{Point, Rect, contains},
};
use serde_json::{Value, json};

#[path = "panels/draw.rs"]
pub(super) mod draw;
#[path = "panels/navigator.rs"]
mod navigator;
#[path = "panels/right.rs"]
mod right;
pub(super) use right::agent_changes::{AgentChanges, ChangedFile, Changes, parse_changes};
pub(super) use right::{
    ACT_ROW, ActItem, ActRow, DIFF_LINE, LIST_ROW, RightHit, RightLayout, act_agents, act_hit,
    act_keep_visible, panel_layout, right_hit, right_layout,
};
#[path = "panels/sidebar_layout.rs"]
mod sidebar_layout;
pub(super) use navigator::{NavigatorRow, TreeDepth, navigator_rows};
#[cfg(test)]
use sidebar_layout::sidebar_layout;
#[cfg(test)]
use sidebar_layout::sidebar_layout_with;
pub(super) use sidebar_layout::{SidebarHit, SidebarMetrics, sidebar_hit};
use sidebar_layout::{SidebarLayout, sidebar_layout_shaped};
#[path = "panels/activity.rs"]
mod activity;
pub(super) use activity::{order_run_tree, parse_runs};
#[path = "panels/agents.rs"]
pub(in crate::app) mod agents;
pub(in crate::app) use activity::*;

/// What separates the parts of a row's detail line.
pub(super) const SEPARATOR: &str = " \u{b7} ";
#[path = "panels/bell.rs"]
mod bell;
pub(super) use agents::{
    AGENTS_DEFAULT, AgentsLayout, Item as AgentItem, VIEW_ACTIVITY, draw_agents, rail_more_tile,
};
#[cfg(test)]
#[path = "panels/tests.rs"]
mod tests;
#[cfg(test)]
use self::bell::age_text;
pub(in crate::app) use self::bell::{
    Act, BELL_MAX_ROWS, InboxEntry, InboxView, draw_inbox, draw_popups, entries as inbox_entries,
    inbox_first, inbox_layout, inbox_wheel,
};
#[cfg(test)]
pub(in crate::app) use self::bell::{Group, Tile};
pub(super) use self::draw::{draw_sidebar_with, draw_workspace_menu};
pub(super) use self::right::draw_right;
const NONE: UiColor = [0; 4];

/// How far nested pane rows sit in from their tab row.
const SIDEBAR_CHILD_INSET: f32 = 24.0;
/// The rail's width, and the width below which dragging the sidebar snaps to it: the narrowest
/// full sidebar, where its rows (title, chip, footer) and the section header still fit.
pub(super) const RAIL_WIDTH: f32 = 80.0;
pub(super) const RAIL_SNAP: f32 = SIDEBAR_MIN_WIDTH;
const MAX_DIFF_LINES: usize = 4000;
const MAX_LINE_CHARS: usize = 400;
const MAX_ENTRIES: usize = 500;
const MAX_FILES: usize = 500;

/// Whether the right panel is shown, from `ui.right_panel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightPref {
    /// Shown while the focused pane has an agent or its repository has changes.
    Auto,
    Changes,
    Files,
    Activity,
    Hidden,
}

impl RightPref {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "changes" => Self::Changes,
            "files" => Self::Files,
            "activity" => Self::Activity,
            "hidden" => Self::Hidden,
            "auto" => Self::Auto,
            _ => Self::Hidden,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RightMode {
    Changes,
    Files,
    Activity,
}

/// Widths the panels take from the window (0 = not shown). `rail` is true when the sidebar is
/// the compact rail only because the window is too narrow for the full one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PanelPlan {
    pub left: f32,
    pub right: f32,
    pub rail: bool,
}

/// What the person wants shown, and which panel they asked for last.
#[derive(Clone, Copy, Debug)]
pub(super) struct PanelAsk {
    pub sidebar: bool,
    /// The sidebar is the rail by setting.
    pub rail: bool,
    pub sidebar_width: f32,
    pub right: bool,
    pub right_width: f32,
    pub right_min: f32,
    /// The right panel was the last one asked for; it wins a squeeze.
    pub right_first: bool,
    /// What the terminal card loses to gaps and margins (see [`CardPad`]).
    pub pad: CardPad,
}

/// The points between the window and the terminal card that the terminal minimum does not
/// count: the gap inside the grid, the margin at a window edge with no panel, and the gap and
/// margin beside the right panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CardPad {
    pub grid_gap: f32,
    pub edge: f32,
    pub right_gap: f32,
}

impl CardPad {
    fn total(self, left: bool, right: bool) -> f32 {
        self.grid_gap
            + if left { 0.0 } else { self.edge }
            + if right { self.right_gap } else { self.edge }
    }
}

/// The least room the terminal keeps, in points.
pub(super) const MIN_TERMINAL: f32 = 320.0;
/// The narrowest full sidebar (below it the sidebar is the rail): the "Agents"
/// header with its count and chevron, a tab row with its chip, and the host footer fit in it.
pub(super) const SIDEBAR_MIN_WIDTH: f32 = 210.0;

/// Lays the panels out in a window. The settings are wanted widths, never rewritten: the layout
/// shrinks the panels toward their minimums first, then turns the full sidebar into the rail,
/// then lets the panel asked for last keep its room and the other one yield. An asked-for panel
/// is never dropped for a fixed window width.
pub(super) fn plan(window_width: f32, ask: PanelAsk) -> PanelPlan {
    // The terminal card keeps MIN_TERMINAL after the gaps and margins its neighbours take.
    let room_for = |left: bool, right: bool| {
        (window_width - MIN_TERMINAL - ask.pad.total(left, right)).max(0.0)
    };
    let left_want = if !ask.sidebar {
        0.0
    } else if ask.rail {
        RAIL_WIDTH
    } else {
        ask.sidebar_width.min(window_width * 0.45)
    };
    let left_min = if ask.rail {
        RAIL_WIDTH
    } else {
        SIDEBAR_MIN_WIDTH.min(left_want)
    };
    let right_want = if ask.right { ask.right_width } else { 0.0 };
    let right_min = ask.right_min.min(right_want);
    let shrunk = |left_want: f32, left_min: f32| {
        let room = room_for(left_want > 0.0, right_want > 0.0);
        if left_want + right_want <= room {
            return Some((left_want, right_want));
        }
        if left_min + right_min > room {
            return None;
        }
        // The sidebar gives first, then the right panel.
        let left = (room - right_want).clamp(left_min, left_want);
        let right = (room - left).clamp(right_min, right_want);
        Some((left, right))
    };
    if let Some((left, right)) = shrunk(left_want, left_min) {
        return PanelPlan {
            left,
            right,
            rail: false,
        };
    }
    // The full sidebar steps down to the rail (agent tiles stay reachable) when the
    // rail, the right panel at its minimum and the terminal all fit.
    if ask.sidebar
        && !ask.rail
        && let Some((left, right)) = shrunk(RAIL_WIDTH, RAIL_WIDTH)
    {
        return PanelPlan {
            left,
            right,
            rail: true,
        };
    }
    // Still short: the panel asked for last keeps its room, the other one yields.
    if ask.right && (ask.right_first || !ask.sidebar) {
        let room = room_for(false, true);
        let right = right_want.min(room.max(right_min.min(window_width * 0.6)));
        return PanelPlan {
            left: 0.0,
            right,
            rail: false,
        };
    }
    if !ask.sidebar {
        return PanelPlan::default();
    }
    let room = room_for(true, false);
    if left_want <= room || ask.rail {
        return PanelPlan {
            left: left_want,
            right: 0.0,
            rail: false,
        };
    }
    let full = left_want.min(room);
    if full >= left_min && !ask.rail {
        PanelPlan {
            left: full,
            right: 0.0,
            rail: false,
        }
    } else {
        PanelPlan {
            left: RAIL_WIDTH,
            right: 0.0,
            rail: true,
        }
    }
}

/// Whether the right panel is shown for this preference and what the focused pane has.
pub(super) fn right_visible(pref: RightPref, has_agent: bool, has_changes: bool) -> bool {
    match pref {
        RightPref::Hidden => false,
        RightPref::Changes | RightPref::Files | RightPref::Activity => true,
        RightPref::Auto => has_agent || has_changes,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct AgentChip {
    pub name: String,
    /// The kind Core reports for the agent (`claude`, `codex`, a custom one), which picks its tile.
    pub kind: Option<String>,
    pub state: String,
    /// `observed` (read from the screen) or `claimed` (the agent said so).
    pub source: String,
    pub message: Option<String>,
    pub run_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub root_run_id: Option<String>,
    pub driver: Option<String>,
    pub task_id: Option<String>,
    pub task_status: Option<String>,
    pub task_parent: Option<String>,
    pub task_thread: Option<String>,
}

/// A foreground command line, kept out of every `Debug` print.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Argv(pub Vec<String>);

impl std::fmt::Debug for Argv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Argv({} words)", self.0.len())
    }
}

/// Most words and characters per word taken from a foreground command line.
const ARGV_WORDS: usize = 8;
const ARGV_WORD_CHARS: usize = 64;

#[path = "panels/identity.rs"]
mod identity;
#[path = "panels/remote.rs"]
mod remote;
pub(crate) use identity::{Attention, Connection, Identity};
pub(crate) use remote::{Ended, TypedSsh};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneRow {
    pub pane: String,
    pub tab: String,
    pub workspace: String,
    pub title: String,
    /// Whether the title is one somebody or something set (Core's `title_source` is not `none`),
    /// not the placeholder shown for a pane with no title.
    pub titled: bool,
    /// The title to use in an agent row when Core removed a terminal-title spinner.
    pub agent_title: Option<String>,
    pub folder: String,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    /// The project folder Core found above the pane's directory (its `ui.project_markers`).
    pub project: Option<String>,
    pub branch: Option<String>,
    pub focused: bool,
    pub agent: Option<AgentChip>,
    pub process: Option<String>,
    /// The first words of the foreground command line, only to see what a launcher runs. Core
    /// bounds and masks them; they are never drawn, spoken or logged.
    pub argv: Argv,
    /// What the tile stands for (a program name, or `:glyph` for the folder a shell is in), set
    /// by `App::retile` when rows arrive; `process` when unset.
    pub tile: Option<String>,
    pub status: Option<Status>,
    pub status_source: Option<String>,
    /// Why the agent waits, when Core said (approval, input or background work).
    pub wait: Option<Wait>,
    /// The ssh destination the pane's session runs on, when Core says it is not this machine.
    pub host: Option<String>,
    /// Saved profile identity retained as historical display metadata after a cold restore.
    /// This does not imply that the restored process is remote or connected.
    pub saved_host: Option<super::connections::SavedLocation>,
    /// Core does not know where the pane runs (a live handoff that could not say, #431): never
    /// shown, grouped or inspected as this machine.
    pub endpoint_unknown: bool,
    /// The pane's environment label as Core resolved it (CONN-004).
    pub environment: Option<super::environment_tag::EnvTag>,
    /// The Kubernetes context `kube.open_pane` started the pane on; `Some(None)` once the
    /// pane's kubeconfig was changed, so the context is not known.
    pub kube: Option<Option<super::connections_kube::Place>>,
    /// A Kubernetes tool is in front of the pane's shell (Core's `kube.tools`).
    pub kube_tool: bool,
    pub identity: Identity,
    pub attention: Attention,
    /// Where a typed `ssh` in this pane was told to go, in parts (`identity.typed`).
    #[allow(dead_code, reason = "the host chip's menu reads it")]
    pub typed_ssh: Option<TypedSsh>,
    /// The ssh of a saved-host pane has exited, with any status (`exited`).
    pub exited: bool,
    /// Why the saved host's ssh in this pane likely ended (`ended`).
    pub ended: Option<Ended>,
}

impl PaneRow {
    pub(super) fn agent_status(&self) -> Option<Status> {
        self.agent.as_ref()?;
        match self.status_source.as_deref() {
            // The agent's process ended with code 0: over, not proof the work succeeded.
            Some("session_exit") if self.attention.class == "exited" => Some(Status::Exited),
            Some("agent_report" | "runtime_approval" | "session_exit") => self.status,
            // No stated status: only an ended process or a lapsed report is worth a word, and
            // neither claims the work went well. A guess at working or asking is not shown.
            _ => match self.attention.class.as_str() {
                "exited" => Some(Status::Exited),
                "stale" => Some(Status::Stale),
                _ => None,
            },
        }
    }

    /// What is inferred or unverified about this pane, in words (identity, then attention).
    pub(super) fn inference_note(&self) -> Option<String> {
        let notes: Vec<String> = [self.identity.note(), self.attention.note()]
            .into_iter()
            .flatten()
            .collect();
        (!notes.is_empty()).then(|| notes.join(". "))
    }

    /// The status word, with when the wait began when Core said (for a spoken name).
    fn status_words(&self, status: Status) -> String {
        let mut text = status.label();
        if let Some(clock) = self
            .wait
            .as_ref()
            .and_then(|w| w.since_unix)
            .map(super::agent_ui::clock_text)
        {
            text.push_str(&format!(" since {clock}"));
        }
        text
    }

    pub(super) fn process_description(
        &self,
        show_process: bool,
        show_status: bool,
    ) -> Option<String> {
        let process = self.process.as_deref().filter(|_| show_process);
        let status = self.agent_status().filter(|_| show_status).map(|status| {
            let source = match self.status_source.as_deref() {
                Some("agent_report") => "agent report",
                Some("runtime_approval") => "runtime approval request",
                Some("session_exit") => "session exit",
                _ => return self.status_words(status),
            };
            format!("{} ({source})", self.status_words(status))
        });
        // A pane with no agent: its header words, with how Core knows.
        let status = status.or_else(|| {
            let (_, words) = self.header_status().filter(|_| show_status)?;
            let source = match self.status_source.as_deref() {
                Some("shell_integration") => "shell integration",
                _ => "session exit",
            };
            Some(format!("{words} ({source})"))
        });
        let task = self.agent.as_ref().and_then(|agent| {
            agent.task_id.as_ref().map(|id| {
                let state = agent
                    .task_status
                    .as_ref()
                    .map_or_else(String::new, |status| format!(" · {status}"));
                let sender = agent
                    .task_parent
                    .as_ref()
                    .map_or_else(String::new, |parent| format!(" · from {parent}"));
                let thread = agent
                    .task_thread
                    .as_ref()
                    .map_or_else(String::new, |thread| format!(" · follows task {thread}"));
                format!("Task {id}{state}{sender}{thread}")
            })
        });
        let run = self.agent.as_ref().and_then(|agent| {
            agent.run_id.as_ref().map(|id| {
                let parent = agent
                    .parent_run_id
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · parent run {value}"));
                let root = agent
                    .root_run_id
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · root run {value}"));
                let driver = agent
                    .driver
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · driver {value}"));
                format!("Run {id}{parent}{root}{driver}")
            })
        });
        let mut details = Vec::new();
        if let Some(process) = process {
            details.push(format!("Process {process}"));
        }
        details.extend(status);
        details.extend(task);
        details.extend(run);
        (!details.is_empty()).then(|| details.join(" · "))
    }
}

/// Keeps printable text only: what a terminal wrote may not carry controls into a label.
pub(super) fn plain(text: &str, max: usize) -> String {
    crate::app::text_safe::clean(text)
        .chars()
        .take(max)
        .collect()
}

// Values that are later run, opened, saved, compared or sent back to Core are never cut or
// cleaned: one longer than anything Core allows, or holding what cannot be shown, is refused
// whole (empty), and its row is left out or said to be unusable ([`intact`]). What does not fit
// the screen is the drawing's business.

/// A name: a label, user, host, group, id, context or alias.
pub(super) fn name(text: &str) -> String {
    within(text, 255)
}

/// A path, or a value that can hold one: a jump list, an address as written.
pub(super) fn path(text: &str) -> String {
    within(text, 1024)
}

fn within(text: &str, most: usize) -> String {
    if text.chars().count() > most || crate::app::text_safe::clean(text) != text {
        return String::new();
    }
    text.to_owned()
}

/// Why a row with such a value cannot be used.
pub(super) const UNSHOWN: &str = "a name in it holds characters that cannot be shown";

/// Whether every value `row` has under `keys` can be used as it is written.
pub(super) fn intact(row: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| {
        row[*key]
            .as_str()
            .is_none_or(|text| text.is_empty() || !path(text).is_empty())
    })
}

fn opt(value: &Value, max: usize) -> Option<String> {
    value
        .as_str()
        .map(|s| plain(s, max))
        .filter(|s| !s.is_empty())
}

/// The label a pane row shows: the pane's own, unless only the destination of a typed `ssh`
/// protects it.
fn pane_environment(row: &Value) -> Option<super::environment_tag::EnvTag> {
    let own = super::environment_tag::parse(&row["environment"]);
    let typed = super::environment_tag::parse(&row["identity"]["typed"]["environment"]);
    match (own, typed) {
        (Some(own), Some(typed)) if typed.protected && !own.protected => Some(typed),
        (own, typed) => own.or(typed),
    }
}

pub(super) fn pane_rows(state: &Value) -> Vec<PaneRow> {
    // The runtime accepts pane titles up to 256 bytes. Keep the supported title for hover
    // details and accessibility, and let narrow rows shorten it when drawn.
    const TITLE_CHARS: usize = 256;
    state["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let pane = opt(&row["pane"], 64)?;
            let real = opt(&row["title"], TITLE_CHARS).filter(|title| title != &pane);
            let titled = real.is_some() && row["title_source"].as_str() != Some("none");
            let title = real.unwrap_or_else(|| "Terminal".into());
            let agent_title = row["agent_title"]
                .as_str()
                .map(|title| plain(title, TITLE_CHARS));
            // The general row fallback is its title. For a cleaned agent title, that would
            // put the terminal's spinner or repeated location back during disambiguation.
            let folder = opt(&row["folder"], 120).unwrap_or_else(|| {
                if agent_title.is_some() {
                    String::new()
                } else {
                    title.clone()
                }
            });
            let wait = Wait::parse(&row["agent"]["wait"])
                .or_else(|| Wait::parse(&row["agent"]["current_task"]["needs_attention"]));
            let agent = row["agent"].is_object().then(|| AgentChip {
                name: opt(&row["agent"]["agent"], 48).unwrap_or_else(|| "agent".into()),
                kind: opt(&row["agent"]["kind"], 48),
                state: opt(&row["agent"]["state"], 24).unwrap_or_else(|| "unknown".into()),
                source: opt(&row["agent"]["source"], 24).unwrap_or_else(|| "unknown".into()),
                message: opt(&row["agent"]["message"], 160),
                run_id: opt(&row["agent"]["run_id"], 96),
                parent_run_id: opt(&row["agent"]["parent_run_id"], 96),
                root_run_id: opt(&row["agent"]["root_run_id"], 96),
                driver: opt(&row["agent"]["driver"], 64),
                task_id: opt(&row["agent"]["current_task"]["id"], 96),
                task_status: opt(&row["agent"]["current_task"]["status"], 32),
                task_parent: opt(&row["agent"]["current_task"]["parent"], 96),
                task_thread: opt(&row["agent"]["current_task"]["thread"], 96),
            });
            let id = &row["identity"];
            let identity = Identity {
                connection: match id["connection"].as_str() {
                    Some("local") => Connection::Local,
                    Some("remote") => Connection::Remote,
                    _ => Connection::Unknown,
                },
                basis: opt(&id["connection_basis"], 32),
                cwd_verified: id["cwd_source"].as_str().map(|s| s == "process"),
                stale: id["stale"] == true,
                typed: opt(&id["typed"]["saved_label"], 64)
                    .or_else(|| opt(&id["typed"]["destination"], 64)),
            };
            let a = &row["attention"];
            let attention = Attention {
                class: opt(&a["class"], 24).unwrap_or_default(),
                inferred: a["inferred"] == true,
                code: a["code"].as_i64(),
                key: opt(&a["key"], 256),
                hidden: a["hidden"]
                    .is_object()
                    .then(|| a["hidden"]["until_ms"].as_u64()),
            };
            Some(PaneRow {
                identity,
                attention,
                tab: opt(&row["tab"], 64).unwrap_or_default(),
                workspace: opt(&row["workspace"], 64).unwrap_or_default(),
                cwd: opt(&row["cwd"], 4096),
                repo: opt(&row["repo"], 4096),
                project: opt(&row["project"], 4096),
                branch: opt(&row["branch"], 80),
                focused: row["focused"] == true,
                pane,
                title,
                titled,
                agent_title,
                folder,
                agent,
                process: opt(&row["process"], 128),
                argv: Argv(
                    row["process_argv"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|word| opt(word, ARGV_WORD_CHARS))
                        .take(ARGV_WORDS)
                        .collect(),
                ),
                tile: None,
                status: {
                    // The count of tasks comes from the agent's wait, not the status word.
                    let count = wait
                        .as_ref()
                        .filter(|w| w.kind == WaitKind::Background)
                        .and_then(|w| w.background)
                        .filter(|n| *n >= 1);
                    match row["process_status"].as_str().and_then(Status::parse) {
                        Some(Status::Background(_)) => Some(Status::Background(count)),
                        // Core keeps `idle` for background work and says why only in the wait.
                        Some(Status::Idle)
                            if wait
                                .as_ref()
                                .is_some_and(|w| w.kind == WaitKind::Background) =>
                        {
                            Some(Status::Background(count))
                        }
                        Some(Status::Idle)
                            if wait
                                .as_ref()
                                .is_some_and(|w| w.kind != WaitKind::Background) =>
                        {
                            wait.as_ref().map(Wait::status)
                        }
                        None => wait.as_ref().map(Wait::status),
                        other => other,
                    }
                },
                status_source: opt(&row["process_status_source"], 32),
                wait,
                host: opt(&row["host"], 255),
                endpoint_unknown: row["endpoint"] == "unknown",
                environment: pane_environment(row),
                saved_host: row["saved_host"].as_object().and_then(|_| {
                    Some(super::connections::SavedLocation {
                        id: opt(&row["saved_host"]["id"], 32)?,
                        label: opt(&row["saved_host"]["label"], 64)?,
                    })
                }),
                kube: super::connections_kube::row_place(&row["kube"]),
                typed_ssh: TypedSsh::parse(&row["identity"]["typed"]),
                exited: row["exited"] == true,
                ended: Ended::parse(&row["ended"]),
                kube_tool: row["kube_tool"] == true,
            })
        })
        .collect()
}

pub(super) fn evidence_text(source: &str) -> &'static str {
    match source {
        "observed" => "Observed",
        "claimed" | "reported" => "Claimed",
        _ => "Unverified",
    }
}

// ---------------------------------------------------------------- changes

#[path = "panels/run.rs"]
mod run;
pub(super) use run::{ReplyTurn, RunApproval, RunEvidence, RunTargetKey, RunTask, RunView};
#[path = "panels/mail.rs"]
mod mail;
pub(super) use mail::mail_summary;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiffKind {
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
            // The `diff --git`, `index`, `---` and `+++` lines say nothing the header does not.
            continue;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarMenuAction {
    RenameWorkspace,
    /// One orb of the colour row: the nth swatch of [`swatch_color`].
    Color(u8),
    /// The hex entry, for a colour the orbs do not offer.
    CustomColor,
    CloseWorkspace,
    CopyWorkspaceId,
    RevealDirectory,
    RenameTab,
    RenamePane,
    MovePaneToTab,
    SetObjective,
    ViewObjective,
    ClearObjective,
    HandoffAgent,
    /// Opens Changes for the agent: its home repository, then the others it entered.
    ShowAgentChanges,
    /// Copies a file from the pane's saved host (`host.copy_from`, CONN-013).
    DownloadFromHost,
    /// Clears the pane's failed, exited or finished status (`inbox.dismiss`).
    ClearStatus,
    /// Hides it for `ui.attention_snooze_minutes` (`inbox.snooze`).
    SnoozeStatus,
    /// Shows a cleared or snoozed status again (`inbox.restore`).
    RestoreStatus,
    MoveTabsToTitleBar,
    MoveTabsToSidebar,
    NewTab,
    CollapseToRail,
    ExpandSidebar,
}

/// How many orbs the workspace menu's colour row has.
pub(super) const SWATCHES: u8 = 6;

/// The nth workspace swatch: the four default workspace colours, then two more.
pub(super) fn swatch_color(index: u8, colors: ChromeColors) -> UiColor {
    match index {
        0..=3 => colors.workspace_color(usize::from(index)),
        4 => [217, 139, 31, 255],
        _ => [47, 158, 87, 255],
    }
}

/// `#rrggbb`, how a workspace colour is stored.
pub(super) fn color_hex(color: UiColor) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

impl SidebarMenuAction {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::RenameWorkspace => "Rename Workspace…",
            Self::Color(0) => "Color Blue",
            Self::Color(1) => "Color Teal",
            Self::Color(2) => "Color Red",
            Self::Color(3) => "Color Purple",
            Self::Color(4) => "Color Amber",
            Self::Color(_) => "Color Green",
            Self::CustomColor => "Custom Color…",
            Self::CloseWorkspace => "Close Workspace…",
            Self::CopyWorkspaceId => "Copy Workspace ID",
            Self::RevealDirectory if cfg!(target_os = "macos") => "Show in Finder",
            Self::RevealDirectory => "Show in File Manager",
            Self::RenameTab => "Rename Tab…",
            Self::RenamePane => "Rename Pane…",
            Self::MovePaneToTab => "Move Pane to Tab…",
            Self::SetObjective => "Set Objective…",
            Self::ViewObjective => "View Objective",
            Self::ClearObjective => "Clear Objective",
            Self::HandoffAgent => "Hand Off Work…",
            Self::ShowAgentChanges => "Show Changes",
            Self::DownloadFromHost => "Download from Host…",
            Self::ClearStatus => "Clear Status",
            Self::SnoozeStatus => "Snooze Status",
            Self::RestoreStatus => "Show Status Again",
            Self::MoveTabsToTitleBar => "Move Tabs to Title Bar",
            Self::MoveTabsToSidebar => "Move Tabs to Sidebar",
            Self::NewTab => "New Tab",
            Self::CollapseToRail => "Collapse to Rail",
            Self::ExpandSidebar => "Expand Sidebar",
        }
    }

    /// Items of one group sit together; a rule separates groups.
    pub(super) fn group(self) -> u8 {
        match self {
            Self::RenameWorkspace | Self::RevealDirectory | Self::CopyWorkspaceId => 0,
            Self::Color(_) | Self::CustomColor => 1,
            Self::CloseWorkspace => 2,
            Self::RenameTab
            | Self::RenamePane
            | Self::MovePaneToTab
            | Self::SetObjective
            | Self::ViewObjective
            | Self::HandoffAgent
            | Self::DownloadFromHost
            | Self::NewTab
            | Self::ShowAgentChanges => 0,
            Self::ClearStatus | Self::SnoozeStatus | Self::RestoreStatus | Self::ClearObjective => {
                2
            }
            Self::MoveTabsToTitleBar
            | Self::MoveTabsToSidebar
            | Self::CollapseToRail
            | Self::ExpandSidebar => 1,
        }
    }

    pub(super) fn destructive(self) -> bool {
        self == Self::CloseWorkspace
    }

    /// The default chord shown beside the item, as Core writes it.
    pub(super) fn chord(self) -> Option<&'static str> {
        let mac = cfg!(target_os = "macos");
        match self {
            Self::NewTab => Some(if mac { "cmd+t" } else { "ctrl+shift+t" }),
            Self::CollapseToRail | Self::ExpandSidebar => {
                Some(if mac { "cmd+\\" } else { "ctrl+shift+\\" })
            }
            _ => None,
        }
    }
}

pub(super) struct SidebarMenu {
    pub target: super::accessibility::NavigationTarget,
    pub anchor: Point,
    pub actions: Vec<SidebarMenuAction>,
    /// The workspace the menu is about: its colour and name, for the caption.
    pub caption: Option<(UiColor, String)>,
    /// Which swatch is the workspace's colour now (it gets the ring).
    pub current_color: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuLayout {
    pub frame: Rect,
    pub caption: Option<Rect>,
    /// The "Change Color" caption above the swatch row.
    pub color_caption: Option<Rect>,
    /// One rect per action. The orbs of the colour row are small and share one row.
    pub items: Vec<Rect>,
    /// The tops of the rules (each [`kit::RULE_HEIGHT`] tall).
    pub rules: Vec<f32>,
}

const MENU_WIDTH: f32 = 236.0;
const ORB: f32 = crate::app::icon_metrics::ORB_SWATCH_HIT;
const ORB_PITCH: f32 = 31.0;

pub(super) fn workspace_menu_layout(
    anchor: Point,
    width: f32,
    height: f32,
    menu: &SidebarMenu,
) -> MenuLayout {
    use crate::app::kit;
    let pad = kit::SURFACE_PADDING;
    let w = MENU_WIDTH.min(width);
    let mut top = pad;
    let caption_top = top;
    if menu.caption.is_some() {
        top += kit::CAPTION_HEIGHT;
    }
    let mut rules = Vec::new();
    let mut offsets: Vec<f32> = Vec::new();
    let mut previous: Option<SidebarMenuAction> = None;
    let mut row_top = top;
    let mut color_caption_top = None;
    for &action in &menu.actions {
        let same_row = matches!(
            (previous, action),
            (
                Some(SidebarMenuAction::Color(_)),
                SidebarMenuAction::Color(_)
            )
        );
        if !same_row {
            if previous.is_some_and(|p| p.group() != action.group()) {
                rules.push(top);
                top += kit::RULE_HEIGHT;
            }
            if action == SidebarMenuAction::Color(0) {
                color_caption_top = Some(top);
                top += kit::CAPTION_HEIGHT;
            }
            row_top = top;
            top += kit::ROW_MENU;
        }
        offsets.push(row_top);
        previous = Some(action);
    }
    let h = (top + pad).min(height);
    let x = anchor[0].clamp(0.0, (width - w).max(0.0));
    let y = anchor[1].clamp(0.0, (height - h).max(0.0));
    let items = menu
        .actions
        .iter()
        .zip(&offsets)
        .map(|(action, &offset)| match action {
            SidebarMenuAction::Color(n) => [
                x + pad + 12.0 + f32::from(*n) * ORB_PITCH,
                y + offset + (kit::ROW_MENU - ORB) * 0.5,
                ORB,
                ORB,
            ],
            _ => [x + pad, y + offset, w - 2.0 * pad, kit::ROW_MENU],
        })
        .collect();
    MenuLayout {
        frame: [x, y, w, h],
        caption: menu
            .caption
            .as_ref()
            .map(|_| [x + pad, y + caption_top, w - 2.0 * pad, kit::CAPTION_HEIGHT]),
        color_caption: color_caption_top
            .map(|top| [x + pad, y + top, w - 2.0 * pad, kit::CAPTION_HEIGHT]),
        items,
        rules: rules.into_iter().map(|r| y + r).collect(),
    }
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
    /// `ui.sidebar` is `collapsed`: the narrow rail of tab tiles.
    pub rail: bool,
    /// The window is too narrow for the full sidebar, so the rail is shown (the setting is kept).
    pub rail_fit: std::cell::Cell<bool>,
    /// Where the title-bar tab capsules and the sidebar's rows were drawn in the scene last
    /// frame (`start..end`), so a workspace switch can slide them.
    pub slide_spans: [std::cell::Cell<(usize, usize)>; 2],
    /// The right panel was the last panel the person asked for; it wins a squeeze.
    pub right_first: bool,
    /// `ui.tabs` is `titlebar`.
    pub tabs_titlebar: bool,
    /// The Agents section is folded to its header.
    pub agents_collapsed: bool,
    /// The open section's height; the person drags it with the divider.
    pub agents_height: f32,
    /// The first entry of the section that is scrolled into view.
    pub agents_first: usize,
    /// A divider drag: where the pointer pressed and the section's height then.
    pub agents_drag: Option<(f32, f32)>,
    pub tree_depth: TreeDepth,
    pub sidebar_width: f32,
    pub sidebar_metrics: SidebarMetrics,
    pub tab_disclosure: std::collections::HashMap<String, bool>,
    pub workspace_menu: Option<SidebarMenu>,
    pub pref: RightPref,
    /// The right panel's wanted width in points (`ui.right_panel_width`).
    pub right_width: f32,
    pub mode: RightMode,
    pub rows: Vec<PaneRow>,
    pane_indices: std::collections::HashMap<String, usize>,
    tab_statuses: std::collections::HashMap<String, Status>,
    /// The tile token of each tab's focused pane, for the tab tiles.
    tab_processes: std::collections::HashMap<String, String>,
    /// The program each tab's focused pane runs, for subtitles and search.
    tab_programs: std::collections::HashMap<String, String>,
    /// Workspace names by id, for naming where an agent runs.
    pub workspace_names: std::collections::HashMap<String, String>,
    pub navigator: Vec<NavigatorRow>,
    pub activity: Activity,
    /// Recent history loaded while the existing Activity panel is in use.
    pub activity_run_at: Option<std::time::Instant>,
    /// Whether this service connection advertises retained run history.
    pub activity_runs_supported: Option<bool>,
    pub activity_runs_ticket: u64,
    pub activity_runs_epoch: u64,
    /// Monotone view and request identities for run-detail replies.
    pub run_view_generation: u64,
    pub run_io_next_ticket: u64,
    pub run_io_tickets: std::collections::HashSet<u64>,
    pub run_update_inflight: bool,
    pub run_update_pending: Option<String>,
    /// The agents of `agent.list` as Activity rows (the right panel's Activity segment).
    pub act_agents: Vec<ActRow>,
    /// First item of the Activity list shown, and the selected row (agents, then background).
    pub act_first: usize,
    pub act_sel: usize,
    /// Live state of the agent on each pane (the activity list lags behind it).
    pub live: std::collections::HashMap<String, String>,
    /// Why the live agent on a pane waits, when Core said.
    pub live_wait: std::collections::HashMap<String, Wait>,
    /// The pane last reported as looked at.
    pub seen_pane: Option<String>,
    pub sidebar_sel: usize,
    pub sidebar_first: usize,
    pub changes: Changes,
    /// Comments on the diff of the Changes view.
    pub review: ReviewState,
    /// Changes of one agent's repositories, while the person asked for an agent's (else the
    /// focused pane's `changes` show).
    pub agent_changes: Option<AgentChanges>,
    /// Evidence from a retained orchestration run, shown in the existing Changes panel.
    pub run_evidence: Option<RunEvidence>,
    pub selected: usize,
    pub first: usize,
    pub diff_first: usize,
    /// The selected changed file fills the panel (the list shows otherwise).
    pub file_open: bool,
    pub files: FilesView,
    pub focus: Option<PanelFocus>,
    /// The keyboard has moved the selection since the panel took focus: only then is a focus
    /// ring drawn on the selected row (a click or a shortcut that opens a panel shows none).
    pub keyboard_focus: bool,
    /// A changes request is on its way for this repository.
    pub loading: Option<String>,
    /// Monotone ticket and selected pane for the in-flight Changes request. A response is applied
    /// only while both still name the current view, including when worktree paths repeat.
    pub changes_request_id: u64,
    pub changes_request_pane: Option<String>,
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
            rail: false,
            rail_fit: std::cell::Cell::new(false),
            slide_spans: Default::default(),
            right_first: false,
            tabs_titlebar: false,
            agents_collapsed: false,
            agents_height: AGENTS_DEFAULT,
            agents_first: 0,
            agents_drag: None,
            tree_depth: TreeDepth::Panes,
            sidebar_width: 255.0,
            sidebar_metrics: SidebarMetrics::default(),
            tab_disclosure: Default::default(),
            workspace_menu: None,
            pref: RightPref::Hidden,
            right_width: 310.0,
            mode: RightMode::Changes,
            rows: Vec::new(),
            pane_indices: Default::default(),
            tab_statuses: Default::default(),
            tab_processes: Default::default(),
            tab_programs: Default::default(),
            workspace_names: Default::default(),
            navigator: Vec::new(),
            activity: Activity::default(),
            activity_run_at: None,
            activity_runs_supported: None,
            activity_runs_ticket: 0,
            activity_runs_epoch: 0,
            run_view_generation: 0,
            run_io_next_ticket: 0,
            run_io_tickets: Default::default(),
            run_update_inflight: false,
            run_update_pending: None,
            act_agents: Vec::new(),
            act_first: 0,
            act_sel: 0,
            live: Default::default(),
            live_wait: Default::default(),
            seen_pane: None,
            sidebar_sel: 0,
            sidebar_first: 0,
            changes: Changes::default(),
            review: ReviewState::default(),
            agent_changes: None,
            run_evidence: None,
            selected: 0,
            first: 0,
            diff_first: 0,
            file_open: false,
            files: FilesView::default(),
            focus: None,
            keyboard_focus: false,
            loading: None,
            changes_request_id: 0,
            changes_request_pane: None,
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

    pub(super) fn navigator_len(&self) -> usize {
        self.navigator.len()
    }

    pub(super) fn replace_pane_rows(&mut self, rows: Vec<PaneRow>) {
        self.pane_indices.clear();
        self.tab_statuses.clear();
        self.tab_processes.clear();
        self.tab_programs.clear();
        for (index, row) in rows.iter().enumerate() {
            self.pane_indices.insert(row.pane.clone(), index);
            if let Some(tile) = row.tile.as_ref().or(row.process.as_ref())
                && (row.focused || !self.tab_processes.contains_key(&row.tab))
            {
                self.tab_processes.insert(row.tab.clone(), tile.clone());
            }
            if let Some(process) = row.process.as_ref()
                && (row.focused || !self.tab_programs.contains_key(&row.tab))
            {
                self.tab_programs.insert(row.tab.clone(), process.clone());
            }
            if let Some(status) = row.agent_status() {
                let current = self.tab_statuses.entry(row.tab.clone()).or_insert(status);
                if current.priority() <= status.priority() {
                    *current = status;
                }
            }
        }
        self.rows = rows;
    }

    pub(super) fn pane_metadata(&self, pane: &str) -> Option<&PaneRow> {
        self.pane_indices
            .get(pane)
            .and_then(|&index| self.rows.get(index))
    }

    /// The tile token of a pane, as its sidebar row resolves it: the retiled token, else the
    /// foreground program. An agent in the inbox or a toast shows the same glyph and hue.
    pub(super) fn pane_tile(&self, pane: &str) -> Option<&str> {
        let row = self.pane_metadata(pane)?;
        row.tile.as_deref().or(row.process.as_deref())
    }

    /// The name of workspace `id`, when it is known and not empty.
    pub(super) fn workspace_name(&self, id: &str) -> Option<&str> {
        self.workspace_names
            .get(id)
            .map(String::as_str)
            .filter(|name| !name.is_empty())
    }

    pub(super) fn tab_status(&self, tab: &str) -> Option<Status> {
        self.tab_statuses.get(tab).copied()
    }

    pub(super) fn tab_tile(&self, tab: &str) -> Option<&str> {
        self.tab_processes.get(tab).map(String::as_str)
    }

    /// The program the tab's focused pane is running, as Core names it (not the resolved tile).
    pub(super) fn tab_process(&self, tab: &str) -> Option<&str> {
        self.tab_programs.get(tab).map(String::as_str)
    }

    pub(super) fn navigator_focus(&self) -> usize {
        self.navigator
            .iter()
            .rposition(|row| match row {
                NavigatorRow::Workspace(_) => false,
                NavigatorRow::Tab(tab) => tab.active,
                NavigatorRow::Pane(pane) => pane.focused,
            })
            .unwrap_or(0)
    }

    pub(super) fn pane_directory_at(&self, rect: Rect, pointer: Point) -> Option<(Rect, &str)> {
        let layout = self.sidebar_view(rect);
        let &(row, index) = layout
            .rows
            .iter()
            .find(|(row, _)| contains(*row, pointer))?;
        match self.navigator.get(index)? {
            NavigatorRow::Pane(pane) => Some((row, pane.cwd.as_deref()?)),
            _ => None,
        }
    }

    /// Scrolls the tab list, if it must, so row `selected` shows. A pane row that has to scroll
    /// into view from above brings its tab row with it when both fit, so the tab's panes are
    /// never shown without their tab.
    pub(super) fn keep_sidebar_visible(&mut self, selected: usize, visible: usize) {
        let len = self.navigator_len();
        let mut first = keep_visible(self.sidebar_first, selected, visible, len);
        if first > 0
            && selected >= first
            && let Some(owner) = self.owning_row(selected)
            && owner < first
            && selected < owner + visible
        {
            first = owner;
        }
        self.sidebar_first = first;
    }

    /// The row that navigator row `index` is nested under: a pane's tab, or a tab's workspace
    /// header when the list has them.
    pub(super) fn owning_row(&self, index: usize) -> Option<usize> {
        let parent = |row: &NavigatorRow| match self.navigator.get(index) {
            Some(NavigatorRow::Pane(_)) => matches!(row, NavigatorRow::Tab(_)),
            Some(NavigatorRow::Tab(_)) => matches!(row, NavigatorRow::Workspace(_)),
            _ => false,
        };
        if matches!(self.navigator.get(index)?, NavigatorRow::Workspace(_)) {
            return None;
        }
        self.navigator[..index].iter().rposition(parent)
    }

    /// Whether navigator row `index` is a workspace group header.
    pub(super) fn is_group(&self, index: usize) -> bool {
        matches!(self.navigator.get(index), Some(NavigatorRow::Workspace(_)))
    }

    /// The sidebar's layout: the tab list on top and the Agents section pinned
    /// under it. With the tabs in the title bar the section is the whole sidebar.
    pub(crate) fn sidebar_view(&self, rect: Rect) -> SidebarLayout {
        let metrics = SidebarMetrics {
            rail: self.rail_shown(),
            ..self.sidebar_metrics
        };
        // The host chip is the footer: the rest of the sidebar is the tab list and the section.
        let (rect, host) = sidebar_layout::split_footer(rect, self.rail_shown());
        let (tabs, section) = self.agents_split(rect);
        let titlebar = self.tabs_titlebar;
        let mut layout = sidebar_layout_shaped(
            tabs,
            if titlebar { 0 } else { self.navigator_len() },
            self.sidebar_first,
            metrics,
            &sidebar_layout::RowShape {
                owner: &|index| self.owning_row(index),
                group: &|index| self.is_group(index),
            },
        );
        if titlebar {
            // No tab list: no "+" and no heading.
            layout.add = [0.0; 4];
            layout.header = [0.0; 4];
        }
        layout.agents = self.agents_layout(section);
        layout.host = host;
        layout
    }

    pub(crate) fn focused_row(&self) -> Option<&PaneRow> {
        self.rows.iter().find(|r| r.focused)
    }

    pub(crate) fn selected_file(&self) -> Option<&ChangedFile> {
        match self.agent_changes {
            Some(_) => None,
            None if self
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view != RunView::Changes) =>
            {
                None
            }
            None => self.changes.files.get(self.selected),
        }
    }

    /// How many lines the Changes list has.
    pub(crate) fn changes_rows(&self) -> usize {
        if let Some(run) = &self.run_evidence {
            return match run.view {
                RunView::Now => run.now_rows(),
                RunView::Timeline => run.timeline.len(),
                RunView::Reply => run.reply_rows((self.right_width - 40.0).max(60.0)).len(),
                RunView::Changes if run.git_loaded => self.changes.files.len(),
                RunView::Changes => 0,
                RunView::Tasks => run.tasks.len() + run.approvals.len(),
            };
        }
        self.agent_changes
            .as_ref()
            .map_or(self.changes.files.len(), AgentChanges::row_count)
    }

    /// How many rows the right panel's list wants.
    pub(crate) fn list_len(&self) -> usize {
        if self.run_evidence.is_some() {
            return self.changes_rows();
        }
        match self.content_mode() {
            RightMode::Changes => self.changes_rows(),
            RightMode::Files => self.files.row_count(),
            RightMode::Activity => self.act_rows().len(),
        }
    }

    /// Run detail occupies the Activity tab; only its explicit Git Changes view uses the
    /// two-column Changes geometry while the tab itself remains Activity.
    pub(super) fn segment_mode(&self) -> RightMode {
        if self.run_evidence.is_some() {
            RightMode::Activity
        } else {
            self.mode
        }
    }

    pub(super) fn content_mode(&self) -> RightMode {
        match self.run_evidence.as_ref() {
            Some(run) if run.view == RunView::Changes && run.git_loaded => RightMode::Changes,
            Some(_) => RightMode::Activity,
            None => self.mode,
        }
    }

    /// The rail is what is drawn: by setting, or because the window is too narrow.
    pub(crate) fn rail_shown(&self) -> bool {
        self.rail || self.rail_fit.get()
    }

    pub(crate) fn right_shown(&self) -> bool {
        let agent = self.focused_row().is_some_and(|r| r.agent.is_some());
        // An empty since view keeps the panel, but only in its own repository.
        let repo = self.focused_row().and_then(|r| r.repo.as_deref());
        let since = self.review.show_since && repo == Some(self.review.repo.as_str());
        let changed = !self.changes.files.is_empty() || since;
        right_visible(self.pref, agent, changed)
    }
}

#[path = "panels/changes_split.rs"]
mod changes_split;
#[path = "panels/strip.rs"]
mod strip;
pub(super) use changes_split::{
    ChangesHit, accessible_hit as changes_node, changes_hit, items as changes_items,
    keep_file as changes_keep_file, order as changes_order, strip as changes_strip,
};
pub(super) use strip::Strip;

#[path = "panels/review.rs"]
mod review;
pub(super) use review::PANEL_INSET as REVIEW_PANEL_INSET;
pub(super) use review::card::{self as review_card, CardHit};
pub(super) use review::composer::{self as review_composer};
#[cfg(test)]
pub(super) use review::hunk_undo_button;
pub(super) use review::rows as review_model;
pub(super) use review::{
    Anchor as ReviewAnchor, Comment, Drag as ReviewDrag, DragBefore as ReviewDragBefore,
    DragContext as ReviewDragContext, DragOrigin as ReviewDragOrigin, MAX_COMMENT_BYTES,
    Mode as ReviewMode, OFF_NOTE as REVIEW_OFF_NOTE, ReviewHit, ReviewState, SCROLL_EVERY,
    Target as ReviewTarget, accessible_hit as review_node, accessible_review, commentable,
    hunk_range, hunk_rows as review_hunk_rows, hunk_undoable, line_numbers,
    list_area as review_list_area, list_rows as review_list_rows, marks as review_marks,
    parse_comments, parse_since, review_hit, row_of as review_row_of, row_words,
    target as review_target, target_side as review_target_side, view as review_view, within_hunk,
};
#[path = "panels/accessibility.rs"]
mod accessible;
pub(super) use accessible::{AccessiblePanel, accessible_panels, goto_actions, needs_you_count};
