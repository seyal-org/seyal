//! The window's side of the panels: what refreshes their data, and what a click or a key in them
//! does. Every effect is a Core action (`panel.toggle`, `tab.activate`, `pane.focus`,
//! `diff.view`, `files.list`, `session.insert_path`); the panels hold no behaviour of their own.

use super::palette_rows;
use super::{
    App, Overlay, UserEvent,
    accessibility::NavigationTarget,
    panels::{
        NavigatorRow, PanelAsk, PanelFocus, PanelPlan, Place, RAIL_SNAP, RAIL_WIDTH, RightHit,
        RightMode, RightPref, SidebarHit, TreeDepth, act_hit, act_keep_visible, goto_actions,
        join_path, keep_visible, navigator_rows, pane_rows, parent_of, parse_activity,
        parse_changes, parse_entries, plan, right_hit, right_layout, sidebar_hit,
    },
    scene::contains,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use winit::keyboard::{Key as WinitKey, NamedKey};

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
/// The fewest cells a dragged width is saved as: the narrowest full sidebar, rounded up.
const SIDEBAR_MIN_CELLS: f32 = 34.0;
const SIDEBAR_MAX_CELLS: f32 = 80.0;
/// The width a double click on the edge returns to (about 256 pt).
const SIDEBAR_DEFAULT_CELLS: f32 = 41.0;
const SIDEBAR_RESIZE_TARGET: f32 = 4.0;

pub(super) struct SidebarDrag {
    origin: f32,
    start_width: f32,
    preview_width: f32,
    /// The drag started on the rail.
    from_rail: bool,
    /// The pointer left where it pressed: this was a drag, not a click.
    moved: bool,
}

fn sidebar_width(cells: f32) -> f32 {
    (cells * SIDEBAR_CELL_WIDTH).round()
}

#[path = "panel_ctl/preferences.rs"]
mod preferences;
#[path = "panel_ctl/right_resize.rs"]
mod right_resize;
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
        let planned = plan(
            window_width,
            PanelAsk {
                sidebar: self.panels.sidebar_on,
                // Dragging the rail out previews the full sidebar at the dragged width.
                rail: self.panels.rail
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
        self.panels.rail_fit.set(planned.rail);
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
            Err(error) => self.toast(error.message),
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
            Err(error) => self.toast(error.message),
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
        std::thread::spawn(move || {
            let state = rt
                .call_background("panel.state", json!({}))
                .unwrap_or_default();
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

    fn apply_panel_state(&mut self, state: Value) {
        let before = self.panel_plan();
        if state["rows"].is_array() {
            let mut rows = pane_rows(&state);
            self.retile(&mut rows);
            let activity = parse_activity(&state);
            if activity != self.panels.activity {
                self.panels.activity = activity;
                self.force_dirty = true;
            }
            if rows != self.panels.rows {
                self.panels.replace_pane_rows(rows);
                self.force_dirty = true;
            }
        }
        self.refresh_navigator();
        self.panels.refreshed = Some(Instant::now());
        self.probe_focused_host();
        self.mark_focused_seen();
        let focus = self.panels.focused_row().cloned();
        let repo = focus
            .as_ref()
            .and_then(|r| r.repo.clone())
            .unwrap_or_default();
        if repo.is_empty() {
            if !self.panels.changes.repo.is_empty() || !self.panels.changes.files.is_empty() {
                self.panels.changes = Default::default();
                self.force_dirty = true;
            }
        } else if self.panels.loading.is_none() {
            let every = if self.panels.right_shown() {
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
            let tile = row.process.as_deref().map(|process| {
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
            });
            // An agent running a program the icon list does not know still gets the agent glyph.
            let tile = match tile {
                Some(token) if row.agent.is_some() => {
                    Some(super::process_tile::agent_token(&token))
                }
                other => other,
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
            self.panels.replace_pane_rows(rows);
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

    fn request_changes(&mut self, repo: String) {
        self.panels.loading = Some(repo.clone());
        let params = json!({"path":repo});
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let value = rt
                    .call_background("changes.get", params)
                    .unwrap_or_else(|e| json!({"error":{"message":e.message}}));
                let _ = proxy.send_event(UserEvent::PanelChanges(repo, value));
            });
        } else {
            let value = self.call("changes.get", params);
            self.apply_changes(repo, value);
        }
    }

    /// A reading of the repository's changes arrived.
    pub(super) fn apply_changes(&mut self, repo: String, value: Value) {
        self.panels.loading = None;
        let current = self.panels.focused_row().and_then(|r| r.repo.as_deref());
        if current != Some(repo.as_str()) {
            return;
        }
        let before = self.panel_plan();
        let kept = self.panels.selected_file().map(|f| f.path.clone());
        let changes = parse_changes(&repo, &value);
        if changes == self.panels.changes {
            return;
        }
        self.panels.selected = kept
            .and_then(|path| changes.files.iter().position(|f| f.path == path))
            .unwrap_or(0);
        if self.panels.changes.diff != changes.diff {
            self.force_dirty = true;
        }
        self.panels.changes = changes;
        self.clamp_panel_scroll();
        self.panels_resized(before);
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
        let layout = right_layout(rect, self.panels.mode, self.panels.list_len());
        let rows = layout.list_rows();
        let p = &mut self.panels;
        p.selected = p.selected.min(p.changes.files.len().saturating_sub(1));
        p.first = keep_visible(p.first, p.selected, rows, p.changes.files.len());
        p.act_sel = p
            .act_sel
            .min((p.act_agents.len() + p.activity.background.len()).saturating_sub(1));
        let items = p.act_items();
        p.act_first = act_keep_visible(&items, p.act_first, p.act_sel, layout.list[3]);
        let f = &mut p.files;
        f.selected = f.selected.min(f.row_count().saturating_sub(1));
        f.first = keep_visible(f.first, f.selected, rows, f.row_count());
        let lines = p.selected_file().map_or(0, |file| {
            super::panels::diff_lines(&p.changes.diff, &file.path).len()
        });
        p.diff_first = p.diff_first.min(lines.saturating_sub(layout.diff_rows()));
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
        let every = if showing || self.panels.right_shown() {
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
            self.fail(&e.code, &e.message);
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

    pub(super) fn activate_accessible_navigation(&mut self, target: NavigationTarget) {
        if let NavigationTarget::Activity(key) = &target {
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
    /// A click or Show on a row of the agents and processes section: takes the person there.
    pub(super) fn activate_agent_item(&mut self, item: super::panels::AgentItem) {
        if let Some(place) = self.panels.item_place(item).cloned() {
            self.goto_place(&place);
        }
    }

    /// Folds the agents and processes section to its header, or opens it again.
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
            self.toast(error.message);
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
    fn open_selected_diff(&mut self) {
        let Some(file) = self.panels.selected_file().map(|f| f.path.clone()) else {
            return;
        };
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

    pub(super) fn open_workspace_row_menu(&mut self) {
        let anchor = self.logical_pointer();
        let geometry = self.geometry();
        if self.overlay == Overlay::Workspaces {
            // A workspace row of the title-bar dropdown has the workspace menu.
            let dropdown =
                super::workspaces::Dropdown::new(self, geometry.viewport[2], geometry.viewport[3]);
            if let Some(super::workspaces::Target::Workspace(id)) = dropdown.hit(anchor) {
                self.show_sidebar_menu(NavigationTarget::Workspace(id), anchor);
                self.sync();
            }
            return;
        }
        if !matches!(self.overlay, Overlay::None | Overlay::WorkspaceMenu) {
            return;
        }
        let width = geometry.viewport[2];
        let toolbar = super::chrome::Toolbar::new(self, width);
        let target = geometry
            .left_panel
            .filter(|rect| contains(*rect, anchor))
            .map(|rect| {
                let layout = self.panels.sidebar_view(rect);
                match sidebar_hit(&layout, anchor) {
                    Some(SidebarHit::Row(index)) => self
                        .panels
                        .navigator
                        .get(index)
                        .map_or(NavigationTarget::Sidebar, NavigatorRow::target),
                    // Empty space, the section's rows and header: the sidebar's own menu.
                    _ => NavigationTarget::Sidebar,
                }
            })
            .or_else(|| {
                toolbar
                    .tab_slots()
                    .into_iter()
                    .find(|(rect, _)| contains(*rect, anchor))
                    .map(|(_, tab)| NavigationTarget::Tab(tab))
            })
            // The workspace button opens the menu of the workspace it names.
            .or_else(|| {
                toolbar
                    .workspace_button()
                    .filter(|rect| contains(*rect, anchor))
                    .map(|_| NavigationTarget::Workspace(self.workspace.clone()))
            })
            // The rest of the tab tray in the title bar.
            .or_else(|| {
                toolbar
                    .tray()
                    .filter(|rect| contains(*rect, anchor))
                    .map(|_| NavigationTarget::TabTray)
            })
            .or_else(|| {
                let (view, pane, point) = self.pane_at(anchor)?;
                contains(pane.header, point).then(|| NavigationTarget::Pane(view.pane.clone()))
            });
        if let Some(target) = target {
            self.show_sidebar_menu(target, anchor);
        } else if self.overlay == Overlay::WorkspaceMenu {
            self.panels.workspace_menu = None;
            self.set_overlay(Overlay::None);
        }
        self.sync();
    }

    fn workspace_directory(&self, id: &str) -> Option<&std::path::Path> {
        self.last_layout["model"]["workspaces"]
            .as_array()?
            .iter()
            .find(|workspace| workspace["id"] == id)?
            .get("cwd")?
            .as_str()
            .map(std::path::Path::new)
            .filter(|path| path.is_absolute())
    }

    fn show_sidebar_menu(&mut self, target: NavigationTarget, anchor: super::Point) {
        use super::panels::{SidebarMenu, SidebarMenuAction::*};
        let colors = self.chrome_colors();
        let mut caption = None;
        let mut current_color = None;
        let tabs_in_titlebar = self.panels.tabs_titlebar;
        let actions = match &target {
            NavigationTarget::Workspace(id) => {
                let mut actions = vec![RenameWorkspace];
                if cfg!(unix) && self.workspace_directory(id).is_some() {
                    actions.push(RevealDirectory);
                }
                actions.push(CopyWorkspaceId);
                actions.extend((0..super::panels::SWATCHES).map(Color));
                actions.push(CustomColor);
                actions.push(CloseWorkspace);
                let slot = self.last_layout["model"]["workspaces"]
                    .as_array()
                    .and_then(|all| all.iter().position(|w| w["id"] == id.as_str()));
                if let Some(workspace) =
                    slot.and_then(|i| self.last_layout["model"]["workspaces"].get(i))
                {
                    let color = workspace["color"]
                        .as_str()
                        .and_then(super::appearance::hex_color)
                        .unwrap_or_else(|| colors.workspace_color(slot.unwrap_or(0)));
                    let name = workspace["name"].as_str().unwrap_or("Workspace").to_owned();
                    current_color = (0..super::panels::SWATCHES)
                        .find(|n| super::panels::swatch_color(*n, colors) == color);
                    caption = Some((color, name));
                }
                actions
            }
            NavigationTarget::Tab(_) => vec![
                RenameTab,
                if tabs_in_titlebar {
                    MoveTabsToSidebar
                } else {
                    MoveTabsToTitleBar
                },
            ],
            NavigationTarget::Pane(_) => vec![RenamePane],
            NavigationTarget::Sidebar => vec![
                NewTab,
                if self.panels.rail {
                    ExpandSidebar
                } else {
                    CollapseToRail
                },
                if tabs_in_titlebar {
                    MoveTabsToSidebar
                } else {
                    MoveTabsToTitleBar
                },
            ],
            NavigationTarget::TabTray => vec![MoveTabsToSidebar],
            NavigationTarget::Activity(_) => return,
        };
        self.panels.workspace_menu = Some(SidebarMenu {
            target,
            anchor,
            actions,
            caption,
            current_color,
        });
        self.selected = 0;
        self.menu_lens = false;
        self.set_overlay(Overlay::WorkspaceMenu);
    }

    /// Stores one `ui.*` choice through `settings.set` and reads the panels again.
    fn set_ui_choice(&mut self, key: &str, value: &str) {
        let params = appearance_setting_params(
            key,
            json!(value),
            self.saves_portable_preferences("settings.set"),
        );
        match self.rt.call("settings.set", params) {
            Ok(_) => {
                self.read_panel_settings();
                self.refresh_navigator();
                self.force_dirty = true;
            }
            Err(error) => self.toast(error.message),
        }
    }

    /// Opens the menu of `target` from the keyboard or a screen reader. A workspace's menu hangs
    /// below the title-bar workspace button; a tab's or pane's below its sidebar row.
    pub(super) fn sidebar_menu_for_target(&mut self, target: NavigationTarget) {
        if self.overlay != Overlay::None {
            return;
        }
        if matches!(target, NavigationTarget::Workspace(_)) {
            let width = self.geometry().viewport[2];
            let Some(button) = super::chrome::Toolbar::new(self, width).workspace_button() else {
                return;
            };
            self.show_sidebar_menu(target, [button[0] + 15.0, button[1] + button[3]]);
            self.menu_lens = true;
            self.sync();
            return;
        }
        let Some(index) = self
            .panels
            .navigator
            .iter()
            .position(|row| row.target() == target)
        else {
            return;
        };
        let Some(rect) = self.geometry().left_panel else {
            return;
        };
        let layout = self.panels.sidebar_view(rect);
        let row = layout
            .rows
            .iter()
            .find(|(_, i)| *i == index)
            .map_or(layout.header, |(row, _)| *row);
        self.show_sidebar_menu(target, [row[0] + 15.0, row[1] + row[3]]);
        self.menu_lens = true;
        self.sync();
    }

    fn workspace_menu_item_at_pointer(&self) -> Option<usize> {
        let menu = self.panels.workspace_menu.as_ref()?;
        let [_, _, w, h] = self.geometry().viewport;
        super::panels::workspace_menu_layout(menu.anchor, w, h, menu)
            .items
            .iter()
            .position(|rect| contains(*rect, self.logical_pointer()))
    }

    pub(super) fn workspace_menu_hover(&mut self) {
        if let Some(choice) = self.workspace_menu_item_at_pointer() {
            self.selected = choice;
            self.menu_lens = true;
        }
    }

    pub(super) fn workspace_menu_click(&mut self) {
        self.finish_workspace_menu(self.workspace_menu_item_at_pointer());
    }

    pub(super) fn workspace_menu_key(&mut self, key: &WinitKey) {
        let count = self
            .panels
            .workspace_menu
            .as_ref()
            .map_or(1, |menu| menu.actions.len());
        // A key brings the lens up; Enter acts only on a row that was shown.
        let lens_was_shown = std::mem::replace(&mut self.menu_lens, true);
        match key {
            WinitKey::Named(NamedKey::Escape) => self.finish_workspace_menu(None),
            WinitKey::Named(NamedKey::Enter) if !lens_was_shown => {
                self.force_dirty = true;
                self.sync();
            }
            WinitKey::Named(NamedKey::Enter) => self.finish_workspace_menu(Some(self.selected)),
            WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Tab) => {
                let previous = *key == WinitKey::Named(NamedKey::ArrowUp)
                    || (*key == WinitKey::Named(NamedKey::Tab) && self.modifiers.shift_key());
                self.selected = (self.selected + if previous { count - 1 } else { 1 }) % count;
                self.force_dirty = true;
                self.sync();
            }
            _ => {}
        }
    }

    pub(super) fn finish_workspace_menu(&mut self, choice: Option<usize>) {
        use super::panels::SidebarMenuAction::*;
        let menu = self.panels.workspace_menu.take();
        self.set_overlay(Overlay::None);
        if let Some(menu) = menu
            && let Some(action) = choice.and_then(|i| menu.actions.get(i))
        {
            match (action, menu.target) {
                (RenameWorkspace, NavigationTarget::Workspace(id)) => self.rename_workspace_at(&id),
                (CustomColor, NavigationTarget::Workspace(id)) => self.change_workspace_color(&id),
                (Color(n), NavigationTarget::Workspace(id)) => {
                    let color = super::panels::color_hex(super::panels::swatch_color(
                        *n,
                        self.chrome_colors(),
                    ));
                    let mut params = json!({"workspace":id,"color":color});
                    if self.saves_portable_preferences("workspace.defaults") {
                        params["config"] = json!(true);
                    }
                    self.action("workspace.defaults", params);
                    self.refresh_layout();
                }
                (MoveTabsToTitleBar, _) => self.set_ui_choice("ui.tabs", "titlebar"),
                (MoveTabsToSidebar, _) => self.set_ui_choice("ui.tabs", "sidebar"),
                (NewTab, _) => self.new_tab(),
                (CollapseToRail, _) => self.set_sidebar_state("collapsed"),
                (ExpandSidebar, _) => self.set_sidebar_state("expanded"),
                (CloseWorkspace, NavigationTarget::Workspace(id)) => {
                    self.confirm_action("workspace.close", "workspace", &id)
                }
                (CopyWorkspaceId, NavigationTarget::Workspace(id)) => {
                    let result = (|| {
                        let clipboard = match &mut self.clipboard_owner {
                            Some(clipboard) => clipboard,
                            None => self.clipboard_owner.insert(arboard::Clipboard::new()?),
                        };
                        clipboard.set_text(id)
                    })();
                    match result {
                        Ok(()) => self.confirm("Workspace ID copied"),
                        Err(error) => self.toast(format!("Could not copy workspace ID: {error}")),
                    }
                }
                (RevealDirectory, NavigationTarget::Workspace(id)) => {
                    if let Some(path) = self.workspace_directory(&id) {
                        let outcome = super::links::reveal_directory(path);
                        if outcome.done {
                            self.confirm(outcome.text);
                        } else {
                            self.toast(outcome.text);
                        }
                    }
                }
                (RenameTab, NavigationTarget::Tab(id)) => self.rename_tab_at(&id),
                (RenamePane, NavigationTarget::Pane(id)) => self.rename_pane_at(&id),
                _ => {}
            }
        }
        self.sync();
    }

    /// A press inside a panel. True when the panel took it.
    pub(super) fn panel_click_at_pointer(&mut self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let point = self.logical_pointer();
        let geometry = self.geometry();
        if let Some(rect) = geometry.left_panel
            && contains(rect, point)
        {
            let layout = self.panels.sidebar_view(rect);
            match sidebar_hit(&layout, point) {
                Some(SidebarHit::Row(i)) => {
                    // A second press on a tab or pane name edits the name in place.
                    let rename = self
                        .panels
                        .navigator
                        .get(i)
                        .filter(|row| {
                            !self.panels.rail_shown() && !matches!(row, NavigatorRow::Workspace(_))
                        })
                        .map(NavigatorRow::target);
                    if let Some(target) = rename
                        && self.double_clicked_name(&target)
                    {
                        self.panels.focus = None;
                        self.start_inline_rename(&target);
                        self.force_dirty = true;
                        return true;
                    }
                    let tree = self.panels.tree_depth;
                    let row = layout.rows.iter().find(|(_, at)| *at == i).map(|r| r.0);
                    match self.panels.navigator.get(i) {
                        Some(NavigatorRow::Workspace(_)) => {
                            let on_chevron = row.is_some_and(|row| {
                                contains(super::panels::draw::workspace_header_chevron(row), point)
                            });
                            if on_chevron {
                                self.toggle_workspace_disclosure(i);
                            } else {
                                self.click_workspace_row(i);
                            }
                        }
                        Some(NavigatorRow::Tab(_))
                            if tree == TreeDepth::Panes && !self.panels.rail_shown() =>
                        {
                            self.click_tab_row(i);
                        }
                        _ => self.activate_sidebar_row(i),
                    }
                }
                Some(SidebarHit::NewTab) => self.new_tab(),
                Some(SidebarHit::Agent(item)) => self.activate_agent_item(item),
                Some(SidebarHit::AgentsHeader) => self.toggle_agents_section(),
                Some(SidebarHit::AgentsDivider) => {}
                Some(SidebarHit::Host) => self.toggle_connections(),
                _ => {
                    self.panels.focus = Some(PanelFocus::Sidebar);
                    self.panels.keyboard_focus = false;
                }
            }
            self.force_dirty = true;
            self.sync();
            return true;
        }
        if let Some(rect) = geometry.right_panel
            && contains(rect, point)
        {
            let layout = right_layout(rect, self.panels.mode, self.panels.list_len());
            self.panels.focus = Some(PanelFocus::Right);
            self.panels.keyboard_focus = false;
            match right_hit(&layout, point) {
                Some(RightHit::Tab(RightMode::Changes)) => self.set_panel("changes", true, true),
                Some(RightHit::Tab(RightMode::Files)) => self.set_panel("files", true, true),
                Some(RightHit::Tab(RightMode::Activity)) => self.set_panel("activity", true, true),
                Some(RightHit::Activity) => {
                    let items = self.panels.act_items();
                    let first = self.panels.act_first;
                    if let Some(row) = act_hit(&items, first, layout.list, point) {
                        self.panels.act_sel = row;
                        self.open_selected_activity();
                    }
                }
                Some(RightHit::Close) => self.set_panel("right", false, false),
                Some(RightHit::Row(row)) => self.click_row(row),
                _ => {}
            }
            self.force_dirty = true;
            self.sync();
            return true;
        }
        if self.panels.focus.is_some() {
            self.panels.focus = None;
            self.force_dirty = true;
        }
        false
    }

    /// Takes the person to the pane of the selected Activity row.
    fn open_selected_activity(&mut self) {
        let place = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.place.clone());
        if let Some(place) = place {
            self.goto_place(&place);
        }
    }

    /// A click on a list row selects it; a second click on the selected row opens it.
    fn click_row(&mut self, row: usize) {
        match self.panels.mode {
            RightMode::Changes => {
                let index = self.panels.first + row;
                if index >= self.panels.changes.files.len() {
                    return;
                }
                if self.panels.selected == index {
                    self.open_selected_diff();
                } else {
                    self.panels.selected = index;
                    self.panels.diff_first = 0;
                }
            }
            RightMode::Activity => {}
            RightMode::Files => {
                let index = self.panels.files.first + row;
                if index >= self.panels.files.row_count() {
                    return;
                }
                if self.panels.files.selected == index || self.panels.files.denied {
                    self.panels.files.selected = index;
                    self.open_selected_entry();
                } else {
                    self.panels.files.selected = index;
                }
            }
        }
    }

    /// The wheel over a panel scrolls it. True when the pointer was over one.
    pub(super) fn panel_wheel(&mut self, lines: i32) -> bool {
        let point = self.logical_pointer();
        let geometry = self.geometry();
        let step = |first: usize, len: usize, visible: usize| {
            (first as i64 + i64::from(lines)).clamp(0, len.saturating_sub(visible) as i64) as usize
        };
        if let Some(rect) = geometry.left_panel
            && contains(rect, point)
        {
            let layout = self.panels.sidebar_view(rect);
            if contains(layout.agents.section, point) {
                let entries = layout.agents.entries;
                self.panels.agents_first =
                    step(self.panels.agents_first, entries, layout.agents.visible);
            } else {
                self.panels.sidebar_first = step(
                    self.panels.sidebar_first,
                    self.panels.navigator_len(),
                    layout.visible,
                );
            }
        } else if let Some(rect) = geometry.right_panel
            && contains(rect, point)
        {
            let layout = right_layout(rect, self.panels.mode, self.panels.list_len());
            if contains(layout.body, point) {
                let lines = self.panels.selected_file().map_or(0, |f| {
                    super::panels::diff_lines(&self.panels.changes.diff, &f.path).len()
                });
                self.panels.diff_first = step(self.panels.diff_first, lines, layout.diff_rows());
            } else if self.panels.mode == RightMode::Activity {
                let items = self.panels.act_items();
                self.panels.act_first = step(self.panels.act_first, items.len(), 1);
            } else if self.panels.mode == RightMode::Changes {
                self.panels.first = step(
                    self.panels.first,
                    self.panels.changes.files.len(),
                    layout.list_rows(),
                );
            } else {
                let files = &mut self.panels.files;
                files.first = step(files.first, files.row_count(), layout.list_rows());
            }
        } else {
            return false;
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    // ---------------------------------------------------------- keyboard

    /// A key while a panel has the keyboard. True when the panel used it; Escape hands the
    /// keyboard back to the terminal.
    pub(super) fn panel_key(&mut self, key: &WinitKey) -> bool {
        let Some(focus) = self.panels.focus else {
            return false;
        };
        let geometry = self.geometry();
        let present = match focus {
            PanelFocus::Sidebar => geometry.left_panel.is_some(),
            PanelFocus::Right => geometry.right_panel.is_some(),
        };
        if !present {
            // The panel went away (narrow window, auto-hide): the terminal has the keyboard.
            self.panels.focus = None;
            return false;
        }
        if self.overlay != Overlay::None {
            return false;
        }
        let WinitKey::Named(named) = key else {
            return false;
        };
        let (rows, page) = match focus {
            PanelFocus::Sidebar => (self.panels.navigator_len(), 4),
            PanelFocus::Right => match self.panels.mode {
                RightMode::Changes => (self.panels.changes.files.len(), 4),
                RightMode::Files => (self.panels.files.row_count(), 8),
                RightMode::Activity => (self.panels.list_len(), 4),
            },
        };
        let mut used = true;
        let mut delta = 0i64;
        match named {
            NamedKey::ContextMenu | NamedKey::F10
                if focus == PanelFocus::Sidebar
                    && (*named == NamedKey::ContextMenu || self.modifiers.shift_key()) =>
            {
                let Some(row) = self.panels.navigator.get(self.panels.sidebar_sel) else {
                    return false;
                };
                self.sidebar_menu_for_target(row.target());
                return true;
            }
            NamedKey::Escape => self.panels.focus = None,
            NamedKey::ArrowDown => delta = 1,
            NamedKey::ArrowUp => delta = -1,
            NamedKey::Home => delta = i64::MIN / 2,
            NamedKey::End => delta = i64::MAX / 2,
            NamedKey::Tab => {
                self.panels.focus = match (focus, self.geometry().right_panel.is_some()) {
                    (PanelFocus::Sidebar, true) => Some(PanelFocus::Right),
                    (PanelFocus::Right, _) if self.geometry().left_panel.is_some() => {
                        Some(PanelFocus::Sidebar)
                    }
                    _ => None,
                };
            }
            NamedKey::PageDown | NamedKey::PageUp if focus == PanelFocus::Sidebar => {
                let sign = if *named == NamedKey::PageDown { 1 } else { -1 };
                if let Some(rect) = geometry.left_panel {
                    let layout = self.panels.sidebar_view(rect);
                    delta = sign * layout.visible.max(1) as i64;
                }
            }
            NamedKey::PageDown | NamedKey::PageUp if focus == PanelFocus::Right => {
                if self.panels.mode == RightMode::Changes {
                    let sign = if *named == NamedKey::PageDown { 1 } else { -1 };
                    let n = self.panels.diff_first as i64 + sign * 10;
                    self.panels.diff_first = n.max(0) as usize;
                } else {
                    delta = if *named == NamedKey::PageDown {
                        page
                    } else {
                        -page
                    };
                }
            }
            NamedKey::ArrowLeft | NamedKey::ArrowRight if focus == PanelFocus::Sidebar => {
                let index = self.panels.sidebar_sel;
                let expand = *named == NamedKey::ArrowRight;
                match self.panels.navigator.get(index) {
                    Some(NavigatorRow::Workspace(workspace)) if workspace.expanded != expand => {
                        self.toggle_workspace_disclosure(index);
                    }
                    Some(NavigatorRow::Tab(tab))
                        if tab.pane_count > 1
                            && tab.expanded != expand
                            && self.panels.tree_depth == TreeDepth::Panes =>
                    {
                        self.toggle_tab_disclosure(index);
                    }
                    Some(NavigatorRow::Pane(_) | NavigatorRow::Tab(_)) if !expand => {
                        // Left from a pane goes to its tab, from a tab to its workspace header
                        // when the list has them.
                        if let Some(parent) = self.panels.owning_row(index) {
                            self.panels.sidebar_sel = parent;
                        }
                    }
                    Some(_) => {}
                    None => return false,
                }
            }
            NamedKey::Enter => match focus {
                PanelFocus::Sidebar => {
                    let at = self.panels.sidebar_sel;
                    if at < self.panels.navigator_len() {
                        self.activate_sidebar_row(at);
                    }
                }
                PanelFocus::Right => match self.panels.mode {
                    RightMode::Changes => self.open_selected_diff(),
                    RightMode::Files => self.open_selected_entry(),
                    RightMode::Activity => self.open_selected_activity(),
                },
            },
            NamedKey::Backspace | NamedKey::ArrowLeft
                if focus == PanelFocus::Right && self.panels.mode == RightMode::Files =>
            {
                if let Some(up) = parent_of(&self.panels.files.dir) {
                    self.load_files(up);
                }
            }
            NamedKey::ArrowRight
                if focus == PanelFocus::Right && self.panels.mode == RightMode::Files =>
            {
                let files = &self.panels.files;
                let parent = usize::from(files.has_parent());
                if files.selected >= parent
                    && files
                        .entries
                        .get(files.selected - parent)
                        .is_some_and(|e| e.dir)
                {
                    self.open_selected_entry();
                }
            }
            _ => used = false,
        }
        if delta != 0 && rows > 0 {
            let move_to = |current: usize| {
                (current as i64)
                    .saturating_add(delta)
                    .clamp(0, rows as i64 - 1) as usize
            };
            match (focus, self.panels.mode) {
                (PanelFocus::Sidebar, _) => {
                    self.panels.sidebar_sel = move_to(self.panels.sidebar_sel)
                }
                (_, RightMode::Changes) => {
                    self.panels.selected = move_to(self.panels.selected);
                    self.panels.diff_first = 0;
                }
                (_, RightMode::Files) => {
                    self.panels.files.selected = move_to(self.panels.files.selected)
                }
                (_, RightMode::Activity) => self.panels.act_sel = move_to(self.panels.act_sel),
            }
        }
        if focus == PanelFocus::Sidebar
            && let Some(rect) = self.geometry().left_panel
        {
            let visible = self.panels.sidebar_view(rect).visible;
            let nav_len = self.panels.navigator_len();
            if self.panels.sidebar_sel < nav_len {
                self.panels
                    .keep_sidebar_visible(self.panels.sidebar_sel, visible);
            }
        }
        self.clamp_panel_scroll();
        self.panels.keyboard_focus = used && self.panels.focus.is_some();
        self.force_dirty = true;
        self.sync();
        used
    }

    // ----------------------------------------------------------- palette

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
        out.push(palette_rows::local_row(
            "Settings…",
            "Open the settings window.",
            "Settings",
            Value::Null,
        ));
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
        self.form = None;
        self.pending_action = None;
        self.param_fields.clear();
        self.palette_presets = self.preset_rows();
        // Whether to keep "Show advanced" comes back with the search, off the UI thread.
        self.refilter();
    }

    // ------------------------------------------------------------- bell

    /// What needs a person: agents waiting, requests nobody has answered, problems not cleared.
    /// The badge on the bell and the inbox's Needs-you group count the same things.
    pub(super) fn attention_count(&self) -> usize {
        super::panels::needs_you_count(
            self.agent_status
                .values()
                .filter(|(_, state, _)| state == "blocked")
                .count(),
            self.pending_total.max(self.pending_requests.len()),
            self.notices.open_errors(),
        )
    }

    /// Opens the inbox, or closes it when it is open.
    pub(super) fn show_notifications(&mut self) {
        if self.overlay == Overlay::Bell {
            self.set_overlay(Overlay::None);
            return;
        }
        // The inbox: everything that needs a person, set-aside requests included, then what is
        // working and what finished. A request opens from its row.
        self.reload_pending(false);
        self.open_bell();
        self.force_dirty = true;
    }

    pub(super) fn open_bell(&mut self) {
        self.read_inbox();
        self.notices.mark_all_seen();
        self.selected = 0;
        self.inbox_first = 0;
        self.inbox_act = 0;
        self.menu_lens = false;
        self.set_overlay(Overlay::Bell);
    }

    /// Reads the rows the inbox groups: requests and notices, then agents.
    fn read_inbox(&mut self) {
        self.panels.bell = self.centre_rows();
        self.panels.bell.extend(self.bell_items());
        // Background work (processes and jobs an agent or a tab started) is working too.
        let background: Vec<Value> = self
            .panels
            .activity
            .background
            .iter()
            .enumerate()
            .map(|(i, b)| {
                json!({"type":"background","bg":i,"label":b.label,"program":b.program,
                    "foreground":b.foreground,"agent":b.owner,"secs":b.secs})
            })
            .collect();
        self.panels.bell.extend(background);
        let finished = self.finished_turn_rows();
        self.panels.bell.extend(finished);
    }

    /// Agents that finished a turn and are idle again, from Core's unread alerts: they have no
    /// row of their own, so this is where "finished" is listed until it is seen.
    fn finished_turn_rows(&self) -> Vec<Value> {
        let alerts = self.call("alert.list", json!({"unread": true, "limit": 50}));
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut seen = std::collections::HashSet::new();
        alerts["alerts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["kind"] == "turn")
            .filter_map(|a| {
                let name = a["agent"].as_str()?;
                let agent = self
                    .agents
                    .as_array()?
                    .iter()
                    .find(|x| x["agent"] == name && x["state"] == "idle")?;
                seen.insert(name.to_owned()).then(|| {
                    json!({"type": "alert", "alert_id": a["id"], "agent": name,
                        "pane": agent["pane"], "workspace": agent["workspace"],
                        "program": agent["kind"],
                        "age_secs": a["at_ms"].as_u64().map(|at| now_ms.saturating_sub(at) / 1000)})
                })
            })
            .collect()
    }

    /// The inbox's entries in the order they are drawn and walked with the keys.
    pub(super) fn inbox_entries(&self) -> Vec<super::panels::InboxEntry> {
        let mut entries =
            super::panels::inbox_entries(&self.panels.bell, &self.panels.workspace_names);
        // An agent's tile is the one its sidebar row shows (its pane's tile token), not a generic
        // run glyph from the kind of agent.
        for entry in &mut entries {
            if let Some(tile) = self
                .panels
                .bell
                .get(entry.source)
                .and_then(|row| row["pane"].as_str())
                .and_then(|pane| self.panels.pane_tile(pane))
            {
                entry.retile(tile);
            }
        }
        entries
    }

    /// Does what button `act` of entry `index` says.
    pub(super) fn inbox_act(&mut self, index: usize, act: super::panels::Act) {
        use super::panels::Act;
        let entries = self.inbox_entries();
        let Some(entry) = entries.get(index) else {
            return;
        };
        let Some(row) = self.panels.bell.get(entry.source).cloned() else {
            return;
        };
        if act == Act::Clear && self.motion_allowed() {
            // The row slides out while the list closes up (the design's 200 ms exit).
            let g = self.geometry().viewport;
            let layout = super::panels::inbox_layout(g[2], g[3], &entries, self.inbox_first);
            if let Some(laid) = layout.rows.iter().find(|r| r.entry == index) {
                self.inbox_leaving = Some((entry.clone(), laid.rect, Instant::now()));
            }
        }
        match act {
            Act::Review | Act::Answer => {
                // Reaching a request puts it first in line again, on the card that shows all of
                // it: Allow is answered there, never from a row that shows only a headline.
                let id = row["request_id"].as_str().unwrap_or("").to_owned();
                self.set_overlay(Overlay::None);
                self.replace_pending(|app| {
                    app.dismissed_approvals.remove(&id);
                    if let Some(at) = app
                        .pending_requests
                        .iter()
                        .position(|r| r["id"] == id.as_str())
                    {
                        let request = app.pending_requests.remove(at);
                        app.pending_requests.insert(0, request);
                    }
                });
                self.attention_shown_at = Some(Instant::now());
                self.open_attention(true);
                self.sync();
            }
            Act::Reject => {
                let id = row["request_id"].as_str().unwrap_or("").to_owned();
                let Some(request) = self
                    .pending_requests
                    .iter()
                    .find(|r| r["id"] == id.as_str())
                    .cloned()
                else {
                    return;
                };
                let (method, params) =
                    super::request_card::Card::from_request(&request).deny_call();
                self.answer_with(&id, &method, params);
                self.refresh_inbox_after_answer();
                self.sync();
            }
            Act::Show => {
                let pane = row["pane"].as_str().map(str::to_owned);
                self.set_overlay(Overlay::None);
                match row["type"].as_str() {
                    Some("background") => {
                        let place = row["bg"]
                            .as_u64()
                            .and_then(|i| self.panels.activity.background.get(i as usize))
                            .and_then(|b| b.place.clone());
                        if let Some(place) = place {
                            self.goto_place(&place);
                        }
                    }
                    Some("request") => {
                        if let Some(pane) = pane {
                            self.reveal_pane(pane);
                        }
                    }
                    _ => {
                        let agent = row["agent"].clone();
                        self.action("agent.focus", json!({"agent": agent}));
                        // Its tab (and workspace) come to the front too.
                        if let Some(pane) = pane {
                            self.reveal_pane(pane);
                        }
                    }
                }
                self.sync();
            }
            Act::Clear => {
                if let Some(id) = row["notice_id"].as_u64() {
                    self.notices.clear(id);
                }
                if let Some(id) = row["alert_id"].as_str() {
                    // Seen: Core keeps the alert, no longer unread.
                    self.action("alert.ack", json!({"id": id}));
                }
                self.refresh_inbox_after_answer();
                self.sync();
            }
        }
    }

    /// Reads the list again after an entry went away and keeps the selection on a real row.
    fn refresh_inbox_after_answer(&mut self) {
        self.read_inbox();
        let last = self.inbox_entries().len().saturating_sub(1);
        self.selected = self.selected.min(last);
        self.inbox_act = 0;
        self.force_dirty = true;
    }

    /// A press while the inbox is open. True when it was used.
    pub(super) fn bell_click(&mut self, toolbar_hit: bool) -> bool {
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        let entries = self.inbox_entries();
        let layout = super::panels::inbox_layout(width, height, &entries, self.inbox_first);
        for row in &layout.rows {
            if let Some((_, act)) = row.acts.iter().find(|(r, _)| contains(*r, point)) {
                self.selected = row.entry;
                self.inbox_act(row.entry, *act);
                return true;
            }
            if contains(row.rect, point) {
                self.selected = row.entry;
                self.inbox_act(row.entry, entries[row.entry].primary);
                return true;
            }
        }
        if contains(layout.frame, point) {
            return true;
        }
        if !toolbar_hit {
            self.set_overlay(Overlay::None);
            self.sync();
            return true;
        }
        false
    }

    /// Keys in the inbox: Up and Down walk the entries, Left and Right (or Tab) the buttons of
    /// the one selected, Enter presses the focused button, Escape closes.
    pub(super) fn bell_key(&mut self, key: &WinitKey) {
        let entries = self.inbox_entries();
        let count = entries.len().min(super::panels::BELL_MAX_ROWS);
        let height = self.geometry().viewport[3];
        let buttons = entries.get(self.selected).map_or(0, |e| e.acts.len());
        self.menu_lens = true;
        match key {
            WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1));
                self.inbox_act = 0;
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                self.selected = self.selected.saturating_sub(1);
                self.inbox_act = 0;
            }
            WinitKey::Named(NamedKey::ArrowRight | NamedKey::Tab) => {
                if buttons > 0 {
                    self.inbox_act = (self.inbox_act + 1) % buttons;
                }
            }
            WinitKey::Named(NamedKey::ArrowLeft) => {
                if buttons > 0 {
                    self.inbox_act = (self.inbox_act + buttons - 1) % buttons;
                }
            }
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(entry) = entries.get(self.selected) {
                    let act = entry
                        .acts
                        .get(self.inbox_act)
                        .copied()
                        .unwrap_or(entry.primary);
                    self.inbox_act(self.selected, act);
                }
            }
            _ => {}
        }
        // The selected entry stays in view.
        self.inbox_first =
            super::panels::inbox_first(height, &entries, self.selected, self.inbox_first);
        self.force_dirty = true;
        self.sync();
    }

    /// The wheel over the inbox: it moves by whole entries. True when the inbox took it.
    pub(super) fn bell_wheel(&mut self, rows: isize) -> bool {
        let [_, _, width, height] = self.geometry().viewport;
        let entries = self.inbox_entries();
        let layout = super::panels::inbox_layout(width, height, &entries, self.inbox_first);
        if !contains(layout.frame, self.logical_pointer()) {
            return false;
        }
        self.inbox_first = super::panels::inbox_wheel(height, &entries, self.inbox_first, rows);
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The inbox as a screen reader reads it: a list with one row per entry (pressing it does the
    /// entry's main action, and the row says what that is) and one row per extra button.
    pub(super) fn accessible_inbox(&self) -> super::panels::AccessiblePanel {
        let entries = self.inbox_entries();
        let mut rows = Vec::new();
        for (i, entry) in entries
            .iter()
            .enumerate()
            .take(super::panels::BELL_MAX_ROWS)
        {
            let base = super::accessibility::A11Y_INBOX + 1 + 4 * i as u64;
            let age = if entry.age.is_empty() {
                String::new()
            } else {
                format!(", {}", entry.age)
            };
            rows.push((
                base,
                format!(
                    "{}: {}. {}{age}. Press to {}.",
                    entry.group.title(),
                    entry.title,
                    if entry.evidence.is_empty() {
                        entry.detail.clone()
                    } else {
                        format!("{} ({})", entry.detail, entry.evidence)
                    },
                    entry.primary.label().to_lowercase()
                ),
                i == self.selected,
            ));
            // The first button is the row's own action; the others get their own rows.
            for (j, act) in entry.acts.iter().enumerate().skip(1).take(2) {
                rows.push((
                    base + j as u64,
                    format!("{}: {}", act.label(), entry.title),
                    i == self.selected && j == self.inbox_act,
                ));
            }
        }
        super::panels::AccessiblePanel {
            id: super::accessibility::A11Y_INBOX,
            label: format!("Notifications, {} need you", self.attention_count()),
            rows,
        }
    }

    /// An assistive technology pressing button `act` (0 = the row's own action) of entry `index`.
    pub(super) fn accessible_inbox_click(&mut self, index: usize, act: usize) {
        let entries = self.inbox_entries();
        let Some(entry) = entries.get(index) else {
            return;
        };
        let act = if act == 0 {
            entry.primary
        } else {
            match entry.acts.get(act) {
                Some(a) => *a,
                None => return,
            }
        };
        self.selected = index;
        self.inbox_act(index, act);
    }

    /// Agents on every workspace, grouped for the inbox: the ones waiting for a person, then the
    /// ones working, then the ones that finished or failed.
    pub(super) fn bell_items(&self) -> Vec<Value> {
        let mut items: Vec<Value> = self
            .call("agent.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| {
                matches!(
                    a["state"].as_str(),
                    Some("blocked" | "working" | "done" | "failed")
                )
            })
            .cloned()
            .collect();
        items.sort_by_key(|a| match a["state"].as_str() {
            Some("blocked") => 0,
            Some("working") => 1,
            _ => 2,
        });
        items
    }
}

#[cfg(test)]
impl App {
    /// Presses the main button of the inbox entry made from source row `source`.
    pub(super) fn bell_activate(&mut self, source: usize) {
        let entries = self.inbox_entries();
        if let Some(i) = entries.iter().position(|e| e.source == source) {
            self.inbox_act(i, entries[i].primary);
        }
    }
}

#[cfg(test)]
#[path = "panel_ctl/tests.rs"]
mod tests;
