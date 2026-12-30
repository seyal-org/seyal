//! The window's side of the panels: what refreshes their data, and what a click or a key in them
//! does. Every effect is a Core action (`panel.toggle`, `tab.activate`, `pane.focus`,
//! `diff.view`, `files.list`, `session.insert_path`); the panels hold no behaviour of their own.

use super::palette_rows;
use super::{
    App, Overlay, UserEvent,
    accessibility::NavigationTarget,
    appearance, chrome, links, panels,
    panels::{
        ActItem, NavigatorRow, PanelAsk, PanelFocus, PanelPlan, Place, RAIL_SNAP, RAIL_WIDTH,
        RightHit, RightLayout, RightMode, RightPref, SidebarHit, TreeDepth, act_hit,
        act_keep_visible, goto_actions, join_path, keep_visible, navigator_rows, pane_rows,
        panel_layout, parent_of, parse_activity, parse_changes, parse_entries, plan, right_hit,
        right_layout, sidebar_hit,
    },
    scene::contains,
    workspaces,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use winit::keyboard::{Key as WinitKey, NamedKey};

#[derive(Clone, Debug)]
pub(super) struct ActivityRunsReply {
    ticket: u64,
    connection_epoch: u64,
    tab: String,
    pane: String,
    cursor: Option<Value>,
    as_of: Option<Value>,
    result: Value,
}

/// How often the panels look again while the window is in use (a hidden right panel waits
/// longer: it only needs to notice that there is something to show).
const REFRESH_SHOWN: Duration = Duration::from_secs(3);
const REFRESH_HIDDEN: Duration = Duration::from_secs(10);
/// Without any terminal output the changes are read again this rarely.
const REFRESH_IDLE: Duration = Duration::from_secs(60);

// Keep the width setting in cells for compatibility with saved preferences.
/// Points one stored sidebar width step takes; Core's settings presentation carries the same
/// number for display (a test in the settings window keeps them equal).
pub(crate) const SIDEBAR_CELL_WIDTH: f32 = 174.0 / 28.0;
#[path = "panel_ctl/dimensions.rs"]
mod dimensions;

use dimensions::*;

pub(super) struct SidebarDrag {
    origin: f32,
    start_width: f32,
    preview_width: f32,
    /// The drag started on the rail.
    from_rail: bool,
    /// The pointer left where it pressed: this was a drag, not a click.
    moved: bool,
}

#[path = "panel_ctl/agent_changes.rs"]
mod agent_changes;
#[path = "panel_ctl/outcomes.rs"]
mod outcomes;
#[path = "panel_ctl/run_io.rs"]
mod run_io;
#[path = "panel_ctl/run_reply.rs"]
mod run_reply;
#[path = "panel_ctl/run_tasks.rs"]
mod run_tasks;
#[path = "panel_ctl/run_updates.rs"]
mod run_updates;
pub(super) use run_io::{RunIoOperation, RunIoReply, RunIoTicket};
#[path = "panel_ctl/changes_split.rs"]
mod changes_split;
#[path = "panel_ctl/preferences.rs"]
mod preferences;
#[path = "panel_ctl/review.rs"]
pub(in crate::app) mod review;
#[path = "panel_ctl/right_resize.rs"]
mod right_resize;
#[path = "panel_ctl/sidebar_menu.rs"]
mod sidebar_menu;
pub(super) use right_resize::RightDrag;
#[path = "panel_ctl/tree_click.rs"]
mod tree_click;
#[path = "panel_ctl/wheel_unit.rs"]
mod wheel_unit;
use preferences::{appearance_palette_entries, appearance_setting_params};

impl App {
    pub(super) fn saves_portable_preferences(&self, method: &str) -> bool {
        !self.snapshot_mode && self.action_accepts_param(method, "config")
    }

    /// What gaps and margins take from the terminal card beside the panels.
    fn card_pad(&self) -> super::panels::CardPad {
        super::panels::CardPad {
            grid_gap: self.appearance.metrics.pane_gap,
            edge: self.window_inset(),
            right_gap: super::scene::right_panel_overhead(self.appearance.metrics.pane_gap),
        }
    }

    pub(super) fn panel_plan(&self) -> PanelPlan {
        let window_width = self.viewport_size.0 as f32 / self.scale;
        // The Connections view takes room from the sidebar in a smaller window.
        let yields = self.cx_sidebar_yields(window_width);
        let planned = plan(
            window_width,
            PanelAsk {
                sidebar: self.panels.sidebar_on && yields != Some(true),
                // Dragging the rail out previews the full sidebar at the dragged width.
                rail: (self.panels.rail || yields.is_some())
                    && self
                        .sidebar_drag
                        .as_ref()
                        .is_none_or(|drag| drag.preview_width <= RAIL_WIDTH),
                sidebar_width: self
                    .sidebar_drag
                    .as_ref()
                    .map_or(self.panels.sidebar_width, |drag| drag.preview_width),
                right: self.panels.right_shown(),
                right_width: right_resize::right_width(self.panels.right_width, window_width),
                right_min: right_resize::RIGHT_MIN_WIDTH,
                right_first: self.panels.right_first,
                pad: self.card_pad(),
            },
        );
        self.panels.rail_fit.set(planned.rail || yields.is_some());
        planned
    }

    pub(super) fn sidebar_resize_at_pointer(&self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let geometry = self.geometry();
        let Some([x, _, width, _]) = geometry.left_panel else {
            return false;
        };
        let [px, py] = self.logical_pointer();
        py >= geometry.workspace[1]
            && py < geometry.viewport[3]
            && (px - x - width).abs() <= SIDEBAR_RESIZE_TARGET
    }

    pub(super) fn begin_sidebar_drag(&mut self) -> bool {
        if !self.sidebar_resize_at_pointer() {
            return false;
        }
        let now = Instant::now();
        if self
            .last_sidebar_edge_click
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) <= Duration::from_millis(450))
        {
            self.reset_sidebar_width();
            return true;
        }
        self.last_sidebar_edge_click = Some(now);
        let width = self.panel_plan().left;
        self.sidebar_drag = Some(SidebarDrag {
            origin: self.logical_pointer()[0],
            start_width: width,
            preview_width: width,
            from_rail: self.panels.rail,
            moved: false,
        });
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::ColResize);
        }
        true
    }

    /// Double click on the edge: the default width, expanding the rail if that is what is shown.
    fn reset_sidebar_width(&mut self) {
        let before = self.panel_plan();
        if self.panels.rail {
            self.set_sidebar_state("expanded");
        }
        self.save_sidebar_cells(SIDEBAR_DEFAULT_CELLS as u32);
        self.panels_resized(before);
        self.sync();
    }

    /// Full sidebar and compact rail, one after the other; a hidden sidebar comes back in full.
    pub(super) fn compact_sidebar(&mut self) {
        let full = self.panels.sidebar_on && !self.panels.rail;
        self.set_panel("compact", full, false);
    }

    pub(super) fn set_sidebar_state(&mut self, value: &str) {
        let params = appearance_setting_params(
            "ui.sidebar",
            json!(value),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => {
                self.read_panel_settings();
            }
            Err(error) => self.failed("Couldn\u{2019}t save the setting", error.message),
        }
    }

    fn save_sidebar_cells(&mut self, cells: u32) {
        let params = appearance_setting_params(
            "ui.sidebar_width",
            json!(cells),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => self.panels.sidebar_width = sidebar_width(cells as f32),
            Err(error) => self.failed("Couldn\u{2019}t save the sidebar width", error.message),
        }
    }

    pub(super) fn update_sidebar_drag(&mut self) {
        let before = self.panel_plan();
        let pointer = self.logical_pointer()[0];
        let Some(drag) = &mut self.sidebar_drag else {
            return;
        };
        drag.moved |= pointer != drag.origin;
        let wanted = (drag.start_width + pointer - drag.origin)
            .clamp(RAIL_WIDTH, sidebar_width(SIDEBAR_MAX_CELLS));
        // Below the snap width the sidebar shows what it will become: the rail.
        drag.preview_width = if wanted < RAIL_SNAP {
            RAIL_WIDTH
        } else {
            wanted
        };
        if self.panels_resized(before) {
            self.sync();
        }
    }

    pub(super) fn end_sidebar_drag(&mut self, save: bool) {
        let before = self.panel_plan();
        let Some(drag) = self.sidebar_drag.take() else {
            return;
        };
        if drag.moved {
            // A drag is not the first click of a double click.
            self.last_sidebar_edge_click = None;
        }
        let to_rail = before.left <= RAIL_WIDTH;
        if save && before.left > 0.0 {
            if to_rail && !drag.from_rail {
                self.set_sidebar_state("collapsed");
            } else if !to_rail {
                let cells = (before.left / SIDEBAR_CELL_WIDTH)
                    .round()
                    .clamp(SIDEBAR_MIN_CELLS, SIDEBAR_MAX_CELLS) as u32;
                if drag.from_rail {
                    self.set_sidebar_state("expanded");
                }
                if before.left != drag.start_width {
                    self.save_sidebar_cells(cells);
                }
            }
        }
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::Default);
        }
        self.panels_resized(before);
        self.sync();
    }

    /// Reads `ui.sidebar` and `ui.right_panel`; true when what is shown changed.
    pub(super) fn read_panel_settings(&mut self) -> bool {
        let before = self.panel_plan();
        let setting = |app: &Self, key: &str| {
            app.call("settings.get", json!({"key":key}))["value"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        };
        let sidebar = setting(self, "ui.sidebar");
        let titlebar = setting(self, "ui.tabs") == "titlebar";
        if titlebar && !self.panels.tabs_titlebar {
            self.tray_at = Some(Instant::now());
        }
        self.panels.tabs_titlebar = titlebar;
        // Tabs in the title bar replace the sidebar's tab list; the sidebar stays for the agents
        // and processes it always lists.
        let was_sidebar = self.panels.sidebar_on;
        self.panels.sidebar_on = sidebar != "hidden";
        // Whichever panel was asked for last wins a squeeze, however it was asked for.
        if self.panels.sidebar_on && !was_sidebar {
            self.panels.right_first = false;
        }
        let old_rail = self.panels.rail;
        self.panels.rail = sidebar == "collapsed";
        let old_depth = self.panels.tree_depth;
        self.panels.tree_depth = TreeDepth::parse(&setting(self, "ui.sidebar_mode"));
        let number = |app: &Self, key: &str, default: f32| {
            app.call("settings.get", json!({"key":key}))["value"]
                .as_f64()
                .map_or(default, |n| n as f32)
        };
        let cells = number(self, "ui.sidebar_width", SIDEBAR_DEFAULT_CELLS);
        self.panels.sidebar_width = sidebar_width(cells);
        self.panels.sidebar_metrics = super::panels::SidebarMetrics {
            padding: number(self, "ui.sidebar_padding", 14.0),
            spacing: number(self, "ui.sidebar_spacing", 2.0),
            text: self.appearance.metrics.sidebar_title_size(),
            rail: self.panels.rail,
        };
        if self.panels.agents_drag.is_none() {
            self.panels.agents_height =
                number(self, "ui.agents_height", super::panels::AGENTS_DEFAULT);
            self.panels.agents_collapsed = self
                .call("settings.get", json!({"key":"ui.agents_collapsed"}))["value"]
                .as_bool()
                .unwrap_or(false);
        }
        self.panels.right_width = number(
            self,
            "ui.right_panel_width",
            right_resize::RIGHT_DEFAULT_WIDTH,
        );
        let was_pref = self.panels.pref;
        self.panels.pref = RightPref::parse(&setting(self, "ui.right_panel"));
        if self.panels.pref != was_pref && self.panels.pref != RightPref::Hidden {
            self.panels.right_first = true;
        }
        self.panels.mode = match self.panels.pref {
            RightPref::Files => RightMode::Files,
            RightPref::Activity => RightMode::Activity,
            _ => RightMode::Changes,
        };
        if self.panels.tree_depth != old_depth || self.panels.rail != old_rail {
            self.refresh_navigator();
        }
        self.panels_resized(before)
    }

    /// The grid has to be laid out again when the room the panels take changes.
    fn panels_resized(&mut self, before: PanelPlan) -> bool {
        let after = self.panel_plan();
        let changed = before != after;
        if before.rail != after.rail {
            self.refresh_navigator();
        }
        if changed {
            self.cell_offsets.clear();
            self.pane_sizes.clear();
            self.generation.clear();
            self.force_dirty = true;
        }
        changed
    }

    /// Looks at the panes, the focused pane's repository and folder again.
    pub(super) fn refresh_panels(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            let state = self.call("panel.state", json!({}));
            self.apply_panel_state(state);
            return;
        };
        if self.panels.refreshing {
            self.panels.refresh_again = true;
            return;
        }
        self.panels.refreshing = true;
        let rt = self.rt.clone();
        let activity_epoch = rt.restarts();
        if self.panels.activity_runs_epoch != activity_epoch {
            self.panels.activity_runs_epoch = activity_epoch;
            self.panels.activity_runs_supported = None;
            self.panels.activity_runs_ticket = self.panels.activity_runs_ticket.wrapping_add(1);
            self.panels.activity.runs_loading = false;
            self.panels.activity.runs_notice =
                Some("Run history refreshing after reconnect".into());
        }
        let load_runs = self.panels.mode == RightMode::Activity
            && self.panels.right_shown()
            && self.panels.activity_runs_supported != Some(false);
        let runs_ticket = if load_runs {
            self.panels.activity_runs_ticket = self.panels.activity_runs_ticket.wrapping_add(1);
            self.panels.activity.runs_loading = false;
            self.panels.activity_runs_ticket
        } else {
            0
        };
        std::thread::spawn(move || {
            let mut conn = None;
            let mut state = rt
                .call_background_with(&mut conn, "panel.state", json!({}))
                .unwrap_or_default();
            if load_runs {
                let runs = rt.call_background_with(&mut conn, "run.list", json!({"limit":20}));
                state["_activity_runs"] = match runs {
                    Ok(value) => json!({"ok":value}),
                    Err(error) => json!({"error":{"code":error.code,"message":error.message}}),
                };
                state["_activity_ticket"] = json!(runs_ticket);
                state["_activity_epoch"] = json!(activity_epoch);
            }
            let _ = proxy.send_event(UserEvent::PanelState(state));
        });
    }

    pub(super) fn panel_state_finished(&mut self, state: Value) {
        self.panels.refreshing = false;
        if std::mem::take(&mut self.panels.refresh_again) {
            self.refresh_panels();
            return;
        }
        // The service can switch tabs or panes before its corresponding layout event gets here.
        // Wait for that refresh before using these rows for focus or file operations.
        self.panels.refreshed = Some(Instant::now());
        let focused = state["focused"]["pane"].as_str();
        if state["tab"].as_str().unwrap_or("") == self.tab
            && focused.is_none_or(|pane| pane == self.focused)
            && state["rows"].is_array()
        {
            self.apply_panel_state(state);
        }
    }

    pub(super) fn load_more_activity_runs(&mut self) {
        if self.panels.mode != RightMode::Activity || self.panels.activity.runs_loading {
            return;
        }
        let Some(cursor) = self.panels.activity.runs_cursor.clone() else {
            return;
        };
        let Some(as_of) = self.panels.activity.runs_as_of.clone() else {
            return;
        };
        self.panels.activity.runs_loading = true;
        self.panels.activity_runs_ticket = self.panels.activity_runs_ticket.wrapping_add(1);
        let ticket = self.panels.activity_runs_ticket;
        let connection_epoch = self.rt.restarts();
        let tab = self.tab.clone();
        let pane = self.focused.clone();
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let mut conn = None;
                let result = rt
                    .call_background_with(
                        &mut conn,
                        "run.list",
                        json!({"limit":20,"cursor":cursor,"as_of":as_of}),
                    )
                    .unwrap_or_else(
                        |error| json!({"error":{"code":error.code,"message":error.message}}),
                    );
                let _ = proxy.send_event(UserEvent::ActivityRuns(ActivityRunsReply {
                    ticket,
                    connection_epoch,
                    tab,
                    pane,
                    cursor: Some(cursor),
                    as_of: Some(as_of),
                    result,
                }));
            });
        } else {
            let result = self.call(
                "run.list",
                json!({"limit":20,"cursor":cursor,"as_of":as_of}),
            );
            self.activity_runs_finished(ActivityRunsReply {
                ticket,
                connection_epoch,
                tab,
                pane,
                cursor: Some(cursor),
                as_of: Some(as_of),
                result,
            });
        }
        self.force_dirty = true;
    }

    pub(in crate::app) fn activity_runs_finished(&mut self, reply: ActivityRunsReply) {
        if reply.ticket != self.panels.activity_runs_ticket
            || reply.connection_epoch != self.rt.restarts()
            || reply.tab != self.tab
            || reply.pane != self.focused
            || self.panels.mode != RightMode::Activity
            || self.panels.activity.runs_cursor != reply.cursor
            || self.panels.activity.runs_as_of != reply.as_of
        {
            return;
        }
        self.panels.activity.runs_loading = false;
        if reply.result.get("error").is_some() {
            let code = reply.result["error"]["code"].as_str().unwrap_or("");
            self.panels.activity_runs_supported = (code == "unknown_method").then_some(false);
            self.panels.activity.runs_notice = Some(if code == "unknown_method" {
                "Run history is unavailable on this service".into()
            } else {
                "Run history unavailable · select More run history to retry".into()
            });
            self.force_dirty = true;
            return;
        }
        let selected_run = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.run_id.clone());
        let existing = self
            .panels
            .activity
            .runs
            .iter()
            .map(|run| run.run_id.clone())
            .collect::<std::collections::HashSet<_>>();
        let mut page = super::panels::parse_runs(&reply.result);
        page.retain(|run| !existing.contains(&run.run_id));
        self.panels.activity.runs.extend(page);
        super::panels::order_run_tree(&mut self.panels.activity.runs);
        self.panels.activity.runs_cursor = reply
            .result
            .get("cursor")
            .filter(|value| !value.is_null())
            .cloned();
        self.panels.activity.runs_as_of = reply
            .result
            .get("as_of")
            .filter(|value| !value.is_null())
            .cloned()
            .or(reply.as_of);
        self.panels.activity.runs_more = reply.result["more"] == true;
        self.panels.activity.runs_notice = None;
        if let Some(run_id) = selected_run.as_deref()
            && let Some(index) = self
                .panels
                .act_rows()
                .iter()
                .position(|row| row.run_id.as_deref() == Some(run_id))
        {
            self.panels.act_sel = index;
        }
        self.force_dirty = true;
    }

    pub(super) fn apply_panel_state(&mut self, state: Value) {
        let before = self.panel_plan();
        let selected_run = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.run_id.clone());
        if state["rows"].is_array() {
            let mut rows = pane_rows(&state);
            self.retile(&mut rows);
            let mut activity = parse_activity(&state);
            activity.track_icon_changes(&self.panels.activity, Instant::now());
            activity.runs.clone_from(&self.panels.activity.runs);
            activity
                .runs_cursor
                .clone_from(&self.panels.activity.runs_cursor);
            activity
                .runs_as_of
                .clone_from(&self.panels.activity.runs_as_of);
            activity.runs_more = self.panels.activity.runs_more;
            activity
                .runs_notice
                .clone_from(&self.panels.activity.runs_notice);
            if let Some(reply) = state.get("_activity_runs")
                && self.panels.mode == RightMode::Activity
                && state["_activity_ticket"].as_u64() == Some(self.panels.activity_runs_ticket)
                && state["_activity_epoch"].as_u64() == Some(self.rt.restarts())
            {
                if let Some(value) = reply.get("ok") {
                    activity.runs = super::panels::parse_runs(value);
                    activity.runs_cursor = value
                        .get("cursor")
                        .filter(|cursor| !cursor.is_null())
                        .cloned();
                    activity.runs_as_of =
                        value.get("as_of").filter(|as_of| !as_of.is_null()).cloned();
                    activity.runs_more = value["more"] == true;
                    activity.runs_loading = false;
                    activity.runs_notice = None;
                    self.panels.activity_runs_supported = Some(true);
                } else {
                    let code = reply["error"]["code"].as_str().unwrap_or("");
                    self.panels.activity_runs_supported =
                        (code == "unknown_method").then_some(false);
                    activity.runs_notice = Some(if code == "unknown_method" {
                        "Run history is unavailable on this service".into()
                    } else {
                        "Run history unavailable · retry by reopening Activity".into()
                    });
                }
                self.panels.activity_run_at = Some(Instant::now());
            } else if state.get("_activity_runs").is_none()
                && self.proxy.is_none()
                && self.panels.mode == RightMode::Activity
            {
                // Deterministic in-process scenes have no event loop worker. Keep their local
                // fallback while real windows always use the asynchronous panel worker above.
                let value = self.call("run.list", json!({"limit":20}));
                activity.runs = super::panels::parse_runs(&value);
            }
            if activity != self.panels.activity {
                self.panels.activity = activity;
                if let Some(run_id) = selected_run.as_deref()
                    && let Some(index) = self
                        .panels
                        .act_rows()
                        .iter()
                        .position(|row| row.run_id.as_deref() == Some(run_id))
                {
                    self.panels.act_sel = index;
                }
                self.force_dirty = true;
            }
            if rows != self.panels.rows {
                self.pane_rows_replaced(rows);
                self.force_dirty = true;
            }
        }
        self.refresh_navigator();
        self.panels.refreshed = Some(Instant::now());
        self.probe_focused_host();
        self.kube_rows_changed();
        self.mark_focused_seen();
        let focus = self.panels.focused_row().cloned();
        if self.refresh_agent_changes() {
            self.panels_resized(before);
            self.clamp_panel_scroll();
            return;
        }
        let repo = focus
            .as_ref()
            .and_then(|r| r.repo.clone())
            .unwrap_or_default();
        let focused_pane = self.panels.focused_row().map(|row| row.pane.as_str());
        if self.panels.loading.is_some()
            && self.panels.changes_request_pane.as_deref() != focused_pane
        {
            // Let the newly focused pane start its own request immediately. Any response from
            // the previous selection carries the old ticket and cannot replace this view.
            self.panels.changes_request_id = self.panels.changes_request_id.wrapping_add(1);
            self.panels.loading = None;
            self.panels.changes_request_pane = None;
        }
        if repo.is_empty() {
            if !self.panels.changes.repo.is_empty() || !self.panels.changes.files.is_empty() {
                self.panels.changes = Default::default();
                self.force_dirty = true;
            }
        } else if self.panels.loading.is_none() {
            let every = if self.panels.right_shown() || self.review_view_up() {
                REFRESH_SHOWN
            } else {
                REFRESH_HIDDEN
            };
            // Files change while a terminal prints; without output, look again only rarely.
            let generation = self
                .active_session()
                .and_then(|session| self.rt.generation(session));
            let waited = self.panels.changes_at.map(|at| at.elapsed());
            let due = match waited {
                None => true,
                Some(w) => {
                    w >= REFRESH_IDLE || (w >= every && generation != self.panels.changes_gen)
                }
            };
            if self.panels.changes.repo != repo || due {
                self.panels.changes_at = Some(Instant::now());
                self.panels.changes_gen = generation;
                self.request_changes(repo);
            }
        }
        if self.panels.mode == RightMode::Files
            && let Some(cwd) = focus.and_then(|r| r.cwd)
            && cwd != self.panels.files.origin
        {
            self.panels.files.origin = cwd.clone();
            self.load_files(cwd);
        }
        self.panels_resized(before);
        self.clamp_panel_scroll();
    }

    /// Sets what each row's tile stands for: the program a launcher runs, or for a shell at its
    /// prompt the project its folder is in (`ui.process_icons_context`). A folder not looked up
    /// yet keeps the shell tile until its worker answers; nothing here waits on the disk.
    /// Returns whether a tile changed.
    pub(super) fn retile(&mut self, rows: &mut [super::panels::PaneRow]) -> bool {
        let manifest = super::process_manifest::installed();
        let context = self.appearance.process_icons_context;
        let mut changed = false;
        for row in rows {
            let tile = row
                .process
                .as_deref()
                .map(|process| {
                    let program = super::process_tile::program_name(process);
                    let program = manifest.resolve_launcher(&program, &row.argv.0);
                    let program = manifest.resolve_subcommand(&program, &row.argv.0);
                    let cwd = row.cwd.as_deref().filter(|cwd| cwd.starts_with('/'));
                    match cwd {
                        Some(cwd) if context && manifest.is_shell(&program) => {
                            let project = row.project.clone();
                            self.folder_tile(cwd, project, &manifest).unwrap_or(program)
                        }
                        _ => program,
                    }
                })
                .or_else(|| {
                    // Core supplies the SSH destination for managed remote sessions.
                    row.host.as_ref().map(|_| "ssh".to_owned())
                });
            // An agent's pane takes its kind's tile, whatever program the pane runs; with no kind
            // reported, a program the icon list does not know still gets the agent glyph.
            let tile = match (&row.agent, tile) {
                (Some(chip), _) if chip.kind.as_deref().is_some_and(|k| !k.is_empty()) => chip
                    .kind
                    .as_deref()
                    .map(|kind| super::panels::agents::kind_tile(&manifest, kind)),
                (Some(_), Some(token)) => Some(super::process_tile::agent_token(&token)),
                (_, other) => other,
            };
            if row.tile != tile {
                row.tile = tile;
                changed = true;
            }
        }
        changed
    }

    /// The `:glyph` token of the project `cwd` is in, from the cache; a lookup is started when the
    /// answer is missing or stale. The search stops at `project`, the top folder Core found.
    fn folder_tile(
        &mut self,
        cwd: &str,
        project: Option<String>,
        manifest: &super::process_manifest::Manifest,
    ) -> Option<String> {
        let token = |glyph: &str| format!("{}{glyph}", super::process_manifest::GLYPH_TOKEN);
        // The answer depends on where the search stops, so the project is part of the key.
        let slot = super::tile_context::key(cwd, project.as_deref());
        let (known, lookup) = self.tile_context.get(&slot);
        let answer = known.cloned().flatten().map(|glyph| token(&glyph));
        if !lookup {
            return answer;
        }
        let markers = manifest.markers().to_vec();
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let key = cwd.to_owned();
        let search = move || {
            super::tile_context::find(
                std::path::Path::new(&key),
                home.as_deref(),
                project.as_deref().map(std::path::Path::new),
                &markers,
            )
        };
        let Some(proxy) = self.proxy.clone() else {
            // No event loop (a headless run): ask here; the lookup reads a few folders.
            let glyph = search();
            let fresh = glyph.as_deref().map(token);
            self.tile_context.store(slot, glyph);
            return fresh;
        };
        let key = slot.clone();
        let spawned = std::thread::Builder::new()
            .name("seyal-tile-context".into())
            .spawn(move || {
                let _ = proxy.send_event(UserEvent::TileContext(key, search()));
            });
        if spawned.is_err() {
            self.tile_context.abandon(&slot);
        }
        answer
    }

    /// Tiles again after a lookup or a setting changed.
    pub(super) fn retile_panels(&mut self) {
        let mut rows = self.panels.rows.clone();
        if self.retile(&mut rows) {
            self.pane_rows_replaced(rows);
            self.refresh_navigator();
            self.force_dirty = true;
        }
    }

    /// Projects the current layout using the pane metadata already available to the window.
    pub(super) fn refresh_navigator(&mut self) {
        // The rail lists tabs only.
        let depth = if self.panels.rail_shown() {
            TreeDepth::Tabs
        } else {
            self.panels.tree_depth
        };
        let navigator = navigator_rows(
            &self.last_layout,
            &self.panels.rows,
            depth,
            &mut self.panels.tab_disclosure,
        );
        self.panels.workspace_names = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|workspace| {
                Some((
                    workspace["id"].as_str()?.to_owned(),
                    super::panels::plain(workspace["name"].as_str()?, 120),
                ))
            })
            .collect();
        let changed = navigator != self.panels.navigator;
        let mut following_focus = false;
        if changed {
            let old_focus = self
                .panels
                .navigator
                .get(self.panels.navigator_focus())
                .map(NavigatorRow::target);
            let selection = if self.panels.focus == Some(PanelFocus::Sidebar) {
                let index = self.panels.sidebar_sel;
                if let Some(row) = self.panels.navigator.get(index) {
                    navigator.iter().position(|next| next.same_target(row))
                } else {
                    Some(navigator.len() + index - self.panels.navigator.len())
                }
            } else {
                None
            };
            self.panels.navigator = navigator;
            self.panels.sidebar_sel = selection.unwrap_or_else(|| self.panels.navigator_focus());
            following_focus = old_focus
                != self
                    .panels
                    .navigator
                    .get(self.panels.sidebar_sel)
                    .map(NavigatorRow::target);
            self.force_dirty = true;
        } else if self.panels.focus != Some(PanelFocus::Sidebar) {
            self.panels.sidebar_sel = self.panels.navigator_focus();
        }
        if (following_focus || changed && self.panels.focus == Some(PanelFocus::Sidebar))
            && self.panels.sidebar_sel < self.panels.navigator_len()
            && let Some(rect) = self.geometry().left_panel
        {
            let visible = self.panels.sidebar_view(rect).visible;
            self.panels
                .keep_sidebar_visible(self.panels.sidebar_sel, visible);
        }
    }

    pub(super) fn request_changes(&mut self, repo: String) {
        if self.panels.changes.repo != repo {
            // The panel belongs to the selected worktree. Clear the previous checkout as soon
            // as the selection changes; the new repository name and its files land together.
            self.panels.changes = Default::default();
            self.panels.selected = 0;
            self.panels.first = 0;
            self.force_dirty = true;
        }
        self.panels.loading = Some(repo.clone());
        let params = self.changes_params(&repo);
        self.request_changes_with(repo, params);
    }

    /// Asks Core for changes (`params`); the answer comes back under `repo`.
    fn request_changes_with(&mut self, repo: String, params: Value) {
        self.panels.changes_request_id = self.panels.changes_request_id.wrapping_add(1);
        let ticket = self.panels.changes_request_id;
        self.panels.changes_request_pane = self.panels.focused_row().map(|row| row.pane.clone());
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let value = rt
                    .call_background("changes.get", params)
                    .unwrap_or_else(|e| json!({"error":{"message":e.message}}));
                let _ = proxy.send_event(UserEvent::PanelChanges(ticket, repo, value));
            });
        } else {
            let value = self.call("changes.get", params);
            self.apply_changes_response(ticket, repo, value);
        }
    }

    /// A reading of the repository's changes arrived.
    pub(super) fn apply_changes_response(&mut self, ticket: u64, repo: String, value: Value) {
        if ticket != self.panels.changes_request_id {
            return;
        }
        self.panels.loading = None;
        if self.panels.changes_request_pane.as_deref()
            != self.panels.focused_row().map(|row| row.pane.as_str())
        {
            return;
        }
        if self.panels.agent_changes.is_some() {
            self.apply_agent_changes(&repo, &value);
            return;
        }
        let current = self.panels.focused_row().and_then(|r| r.repo.as_deref());
        if current != Some(repo.as_str()) {
            return;
        }
        self.show_reading(&repo, &value);
    }

    /// A reading of the checkout on screen: the comments follow it, then the list and the diff.
    pub(in crate::app) fn show_reading(&mut self, repo: &str, value: &Value) {
        let reading = parse_changes(repo, value);
        // A read that fails in passing changes nothing under what is being written.
        if reading.error.is_some()
            && self.composer_owns()
            && reading.repo == self.panels.changes.repo
        {
            return;
        }
        self.review_reading(repo, value);
        self.take_changes(reading);
    }

    /// Shows a new reading, keeping the selected and the open file by path.
    pub(in crate::app) fn take_changes(&mut self, changes: super::panels::Changes) {
        let before = self.panel_plan();
        let same = self.panels.changes.repo == changes.repo;
        let kept = self.panels.selected_file().map(|f| f.path.clone());
        if changes == self.panels.changes {
            return;
        }
        // The file on screen stays the one on screen when others arrive beside it, and comes
        // back after a reading that failed in passing.
        let open = self.panels.file_open || self.panels.shown_file().is_some();
        if changes.error.is_some()
            && same
            && let Some(path) = &kept
        {
            self.panels.lost_file = Some((path.clone(), open, self.panels.diff_first));
        }
        let lost = (same && changes.error.is_none())
            .then(|| self.panels.lost_file.take())
            .flatten();
        let (kept, open) = match &lost {
            Some((path, open, _)) => (Some(path.clone()), *open),
            None => (kept, open),
        };
        // The box being written in holds its file on screen.
        let written = self
            .panels
            .review
            .composer
            .as_ref()
            .filter(|c| c.open && c.focused && c.repo == changes.repo)
            .map(|c| c.place.file().to_owned());
        let held = written.filter(|path| changes.files.iter().any(|f| f.path == *path));
        let writing = held.is_some();
        let kept = held.or(kept);
        let found = kept.and_then(|path| changes.files.iter().position(|f| f.path == path));
        // The open file went away: back to the list.
        self.panels.file_open = same && found.is_some() && (open || writing);
        self.panels.selected = found.unwrap_or(0);
        if self.panels.changes.diff != changes.diff {
            self.force_dirty = true;
        }
        self.panels.changes = changes;
        if let Some((_, _, at)) = lost
            && found.is_some()
        {
            self.panels.diff_first = at;
        }
        self.clamp_panel_scroll();
        self.panels_resized(before);
        self.composer_reanchor();
        self.composer_check_shown();
    }

    fn load_files(&mut self, dir: String) {
        self.load_files_with_root(dir, None);
    }

    fn load_files_with_root(&mut self, dir: String, allowed: Option<String>) {
        let roots = self
            .panels
            .focused_row()
            .into_iter()
            .flat_map(|row| [row.cwd.as_ref(), row.repo.as_ref()])
            .flatten()
            .chain(allowed.as_ref())
            .map(|path| json!(path))
            .collect();
        let files = &mut self.panels.files;
        files.dir = dir.clone();
        files.selected = 0;
        files.first = 0;
        files.entries.clear();
        files.error = None;
        files.denied = false;
        self.force_dirty = true;
        self.panels.files_requested = Some((dir, roots));
        self.start_files_load();
    }

    fn start_files_load(&mut self) {
        if self.panels.files_loading {
            return;
        }
        let Some((dir, to_add)) = self.panels.files_requested.take() else {
            return;
        };
        let request = move |call: &mut dyn FnMut(&str, Value) -> super::backend::CallResult| {
            // Preserve the focused pane's default access before listing the requested directory.
            if !to_add.is_empty() {
                let mut roots = call("files.roots", json!({}))?["roots"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let count = roots.len();
                for path in to_add {
                    if !roots.contains(&path) {
                        roots.push(path);
                    }
                }
                if roots.len() != count {
                    call("files.roots", json!({"set":roots}))?;
                }
            }
            call("files.list", json!({"path":dir}))
        };
        self.panels.files_loading = true;
        let requested_dir = self.panels.files.dir.clone();
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let result = request(&mut |method, params| rt.call_background(method, params));
                let _ = proxy.send_event(UserEvent::FilesReady(requested_dir, result));
            });
        } else {
            let result = request(&mut |method, params| self.rt.call(method, params));
            self.finish_files(requested_dir, result);
        }
    }

    pub(super) fn finish_files(&mut self, dir: String, result: super::backend::CallResult) {
        self.panels.files_loading = false;
        if self.panels.files_requested.is_some() {
            self.start_files_load();
            return;
        }
        let files = &mut self.panels.files;
        if files.dir != dir {
            return;
        }
        match result {
            Ok(value) => files.entries = parse_entries(&value),
            Err(e) if e.code == "denied" => files.denied = true,
            Err(e) => files.error = Some(super::panels::plain(&e.message, 120)),
        }
        self.force_dirty = true;
    }

    fn clamp_panel_scroll(&mut self) {
        let rect = self.geometry().right_panel;
        let Some(rect) = rect else {
            return;
        };
        let layout = panel_layout(rect, &self.panels);
        let rows = layout.list_rows();
        let p = &mut self.panels;
        p.selected = p.selected.min(p.changes_rows().saturating_sub(1));
        if !p.split_changes() {
            p.first = keep_visible(p.first, p.selected, rows, p.changes_rows());
        } else if p.shown_file().is_none() {
            // An open file leaves the list where it was.
            let items = panels::changes_items(&p.changes.files);
            p.first = panels::changes_keep_file(&items, p.first, p.selected, layout.list[3]);
        }
        p.act_sel = p
            .act_sel
            .min((p.act_agents.len() + p.activity.background.len()).saturating_sub(1));
        // A refresh bounds the wheel offset. Only keyboard navigation follows the selection.
        p.act_first = p.act_first.min(p.act_items().len().saturating_sub(1));
        let f = &mut p.files;
        f.selected = f.selected.min(f.row_count().saturating_sub(1));
        f.first = keep_visible(f.first, f.selected, rows, f.row_count());
        let (area, _, strip) = p.panel_rows(&layout);
        p.diff_first = strip.first(p.diff_first, area[3]);
    }

    /// When the panels should look again, if they should.
    pub(super) fn panel_refresh_due(&self) -> Option<Instant> {
        let showing = self.panel_plan() != PanelPlan::default();
        if self.panels.refreshing
            || self.window.is_none()
            || !self.window_focused
            || self.window_occluded
        {
            return None;
        }
        let every = if showing || self.panels.right_shown() || self.review_view_up() {
            REFRESH_SHOWN
        } else {
            REFRESH_HIDDEN
        };
        Some(
            self.panels
                .refreshed
                .map_or_else(Instant::now, |at| at + every),
        )
    }

    // ------------------------------------------------------------ commands

    /// Shows or hides a panel through `panel.toggle`; opening one by command gives it the keyboard.
    pub(super) fn toggle_panel(&mut self, which: &str) {
        let plan = self.panel_plan();
        // A panel that is on but gave way to the other one is brought back, not closed.
        let right = self.panels.right_shown() && plan.right > 0.0;
        let sidebar = self.panels.sidebar_on && plan.left > 0.0;
        let on = match which {
            "sidebar" => !sidebar,
            "changes" => !(right && self.panels.mode == RightMode::Changes),
            "files" => !(right && self.panels.mode == RightMode::Files),
            "activity" => !(right && self.panels.mode == RightMode::Activity),
            _ => !right,
        };
        // Asking for the right panel while it only shows by itself pins its changes view.
        let which = if which == "right" && on {
            "changes"
        } else {
            which
        };
        self.set_panel(which, on, true);
    }

    pub(super) fn set_panel(&mut self, which: &str, on: bool, take_focus: bool) {
        if on {
            self.panels.right_first = which != "sidebar" && which != "compact";
        }
        if let Err(e) = self.rt.call("panel.toggle", json!({"panel":which,"on":on})) {
            self.fail("panel.toggle", &e.code, &e.message);
            return;
        }
        self.read_panel_settings();
        self.panels.keyboard_focus = false;
        self.panels.focus = match (on, which) {
            (true, "sidebar") if take_focus => Some(PanelFocus::Sidebar),
            (true, "changes" | "files" | "activity" | "right") if take_focus => {
                Some(PanelFocus::Right)
            }
            _ => None,
        };
        self.panels.files.origin.clear();
        self.panels.refreshed = None;
        self.refresh_panels();
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn activate_accessible_activity(&mut self, node: accesskit::NodeId) -> bool {
        if self.panels.mode != RightMode::Activity
            || self.panels.run_evidence.is_some()
            || self.geometry().right_panel.is_none()
        {
            return false;
        }
        let Some(place) = self.accessibility_ids.activity_target(node).cloned() else {
            return false;
        };
        self.goto_place(&place);
        true
    }

    pub(super) fn activate_accessible_navigation(&mut self, target: NavigationTarget) {
        if target == NavigationTarget::ViewActivity {
            self.set_panel("activity", true, true);
            return;
        }
        if let NavigationTarget::Agent(key) = &target {
            let item = self
                .panels
                .activity_items()
                .into_iter()
                .find_map(|(k, item)| (k == *key).then_some(item));
            if let Some(item) = item {
                self.activate_agent_item(item);
            }
            return;
        }
        let index = self
            .panels
            .navigator
            .iter()
            .position(|row| row.target() == target);
        if let Some(index) = index {
            self.activate_sidebar_row(index);
        }
    }

    pub(super) fn activate_sidebar_row(&mut self, index: usize) {
        match self.panels.navigator.get(index) {
            Some(NavigatorRow::Workspace(workspace)) => {
                let id = workspace.id.clone();
                self.action("workspace.activate", json!({"workspace": id}));
            }
            Some(NavigatorRow::Tab(tab)) => {
                self.focus_tab(tab.id.clone(), None);
            }
            Some(NavigatorRow::Pane(pane)) => {
                let id = pane.id.clone();
                self.panels.focus = None;
                self.reveal_pane(id);
            }
            None => return,
        }
        self.sync();
    }

    /// Takes the person to a pane: its workspace and tab first, then the pane itself, shown
    /// even when another pane is zoomed over it.
    /// A click on a row of the Agents section takes the person there.
    pub(super) fn activate_agent_item(&mut self, item: super::panels::AgentItem) {
        if let Some(place) = self.panels.item_place(item).cloned() {
            self.goto_place(&place);
        }
    }

    /// Folds the Agents section to its header, or opens it again.
    pub(super) fn toggle_agents_section(&mut self) {
        if self.panels.tabs_titlebar {
            // It is the whole sidebar then: there is nothing to fold it into.
            return;
        }
        self.panels.agents_collapsed = !self.panels.agents_collapsed;
        self.panels.agents_first = 0;
        self.save_agents_setting("ui.agents_collapsed", json!(self.panels.agents_collapsed));
        self.force_dirty = true;
        self.sync();
    }

    /// A press on the divider above the section starts resizing it.
    pub(super) fn begin_agents_drag(&mut self) -> bool {
        if !matches!(self.overlay, Overlay::None) {
            return false;
        }
        let Some(rect) = self.geometry().left_panel else {
            return false;
        };
        let point = self.logical_pointer();
        let layout = self.panels.sidebar_view(rect);
        if !contains(layout.agents.divider, point) {
            return false;
        }
        let height = layout.agents.section[3];
        self.panels.agents_drag = Some((point[1], height));
        if let Some(window) = &self.window {
            window.set_cursor(winit::window::CursorIcon::RowResize);
        }
        true
    }

    pub(super) fn update_agents_drag(&mut self) {
        let Some((origin, start)) = self.panels.agents_drag else {
            return;
        };
        let pointer = self.logical_pointer()[1];
        // Dragging up grows the section. Its own limits apply when the layout is computed.
        self.panels.agents_height = (start + origin - pointer).max(0.0);
        self.force_dirty = true;
        self.sync();
    }

    /// Keeps the section's height or fold across restarts, as every sidebar size is kept.
    fn save_agents_setting(&mut self, key: &str, value: Value) {
        let params =
            appearance_setting_params(key, value, self.saves_portable_preferences("settings.set"));
        if let Err(error) = self.rt.call("settings.set", params) {
            self.failed("Couldn\u{2019}t save the setting", error.message);
        }
    }

    pub(super) fn end_agents_drag(&mut self) {
        if self.panels.agents_drag.take().is_some() {
            self.save_agents_setting(
                "ui.agents_height",
                json!(self.panels.agents_height.round().clamp(0.0, 4000.0) as u32),
            );
            if let Some(window) = &self.window {
                window.set_cursor(winit::window::CursorIcon::Default);
            }
            self.force_dirty = true;
            self.sync();
        }
    }

    pub(super) fn goto_place(&mut self, place: &Place) {
        if self.input_transition.pending && !place.tab.is_empty() {
            self.panels.focus = None;
            self.reveal_pane(place.pane.clone());
            return;
        }
        let steps = goto_actions(place, &self.panels.activity.active_workspace, &self.tab);
        for (name, params) in steps {
            self.action(name, params);
        }
        self.panels.focus = None;
        self.panels.refreshed = None;
        self.refresh_panels();
        self.sync();
    }

    /// Tells Core the focused pane was looked at, when the window is in front and the pane
    /// changed or its agent finished unseen. Older Cores without the action are fine.
    pub(super) fn mark_focused_seen(&mut self) {
        if !self.window_focused {
            return;
        }
        let Some(pane) = self.panels.focused_row().map(|r| r.pane.clone()) else {
            return;
        };
        if pane != self.focused {
            return;
        }
        let changed = self.panels.seen_pane.as_deref() != Some(pane.as_str());
        if changed || self.panels.activity.unseen_pane(&pane) {
            let _ = self.rt.call("activity.seen", json!({"pane": pane}));
            self.panels.seen_pane = Some(pane);
        }
    }

    /// Opens the selected changed file's diff in a new pane that pages it.
    pub(super) fn open_selected_diff(&mut self) {
        if self
            .panels
            .run_evidence
            .as_ref()
            .is_some_and(|run| run.view == super::panels::RunView::Timeline)
        {
            return;
        }
        let Some(file) = self.panels.selected_file().map(|f| f.path.clone()) else {
            return;
        };
        if !self.panels.changes.usable(&file) {
            self.review_status(super::panels::READ_ONLY);
            return;
        }
        let repo = self.panels.changes.repo.clone();
        if self.proxy.is_some() {
            self.launch_action("diff.view".into(), json!({"path":repo,"file":file}));
        } else {
            self.action("diff.view", json!({"path":repo,"file":file}));
        }
        self.panels.focus = None;
        self.refresh_panels();
        self.sync();
    }

    /// Enter on a row of the explorer: into a folder, or the file's name typed (quoted) into the
    /// terminal. Nothing is ever run.
    fn open_selected_entry(&mut self) {
        let files = &self.panels.files;
        if files.denied {
            self.allow_folder();
            return;
        }
        let parent = files.has_parent();
        let dir = files.dir.clone();
        let selected = files.selected;
        if parent && selected == 0 {
            if let Some(up) = parent_of(&dir) {
                self.load_files(up);
            }
            return;
        }
        let Some(entry) = files.entries.get(selected - usize::from(parent)).cloned() else {
            return;
        };
        let path = join_path(&dir, &entry.name);
        if entry.dir {
            self.load_files(path);
        } else if let Some(session) = self.active_session().map(str::to_owned) {
            self.terminal_input(
                "session.insert_path",
                json!({"session":session,"path":path}),
            );
            self.panels.focus = None;
        }
    }

    /// The person agreed to let the browser read this folder.
    fn allow_folder(&mut self) {
        let dir = self.panels.files.dir.clone();
        self.load_files_with_root(dir.clone(), Some(dir));
    }

    // ----------------------------------------------------------- pointer

    pub(super) fn panel_contains(&self, point: super::Point) -> bool {
        let g = self.geometry();
        [g.left_panel, g.right_panel]
            .into_iter()
            .flatten()
            .any(|r| contains(r, point))
    }

    /// The palette's rows for the tabs and agents there are right now: each runs a Core action.
    pub(super) fn palette_extras(&self) -> Vec<Value> {
        let mut out = Vec::new();
        // Every tab of every workspace: a jump to it.
        for tab in super::tab_jump::tabs(self, true) {
            out.push(palette_rows::jump_row(&tab));
        }
        for agent in &self.palette_agents {
            let Some(name) = agent["agent"].as_str() else {
                continue;
            };
            let name = super::panels::plain(name, 48);
            let state = agent["state"].as_str().unwrap_or("unknown");
            out.push(palette_rows::local_row(
                &format!("Go to Agent: {name}"),
                &format!("Focus this agent ({state})."),
                "Agents",
                json!({"action":"agent.focus","params":{"agent":agent["agent"]}}),
            ));
        }
        out.extend(self.transfer_rows());
        out.extend(self.review_palette_rows());
        out.push(palette_rows::settings_row());
        out.push(palette_rows::shortcuts_row());
        out.push(palette_rows::local_row(
            "Check for Updates",
            "Look for a newer Seyal release.",
            "Help",
            json!({"action": super::update::ACTION, "params": {}}),
        ));
        out
    }

    pub(super) fn preset_rows(&self) -> Vec<Value> {
        let portable_settings = self.action_accepts_param("settings.set", "config");
        let portable_themes = self.saves_portable_preferences("theme.apply");
        let legacy =
            (!portable_settings).then(|| self.call("settings.list", json!({"section":"ui"})));
        appearance_palette_entries(portable_settings && !self.snapshot_mode, portable_themes)
            .filter(|preset| {
                let key = &preset["run"]["params"]["key"];
                key.is_null()
                    || legacy.as_ref().is_none_or(|settings| {
                        settings
                            .as_array()
                            .is_some_and(|rows| rows.iter().any(|row| row["key"] == *key))
                    })
            })
            .map(|mut row| {
                row["title"] = row["name"].clone();
                row["group"] = json!("Appearance and settings");
                row["description"] = json!("");
                row["available"] = json!(true);
                row
            })
            .collect()
    }

    /// Opens the palette: the form and query are cleared and the list is asked for.
    pub(super) fn reset_palette_items(&mut self) {
        self.scopes_reset();
        self.form = None;
        self.pick = None;
        self.probing = false;
        self.pending_action = None;
        self.param_fields.clear();
        self.palette_presets = self.preset_rows();
        // The person's own opening: what the rows before it were is nothing to compare with.
        self.scopes.listed = String::from("\n");
        self.cx.quick.moved.by_person();
        self.refilter();
    }
}

#[path = "panel_ctl/inbox.rs"]
mod inbox;

#[cfg(test)]
#[path = "panel_ctl/tests.rs"]
mod tests;
