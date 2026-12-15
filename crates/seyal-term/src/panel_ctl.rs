//! The window's side of the panels: what refreshes their data, and what a click or a key in them
//! does. Every effect is a Core action (`panel.toggle`, `tab.activate`, `pane.focus`,
//! `diff.view`, `files.list`, `session.insert_path`); the panels hold no behaviour of their own.

use super::{
    App, Overlay, UserEvent,
    accessibility::NavigationTarget,
    panels::{
        ACT_LINE, ActClick, ActLine, NavigatorRow, PanelFocus, PanelPlan, Place, RightHit,
        RightMode, RightPref, SidebarHit, TreeDepth, accessible_activity, activity_hit,
        goto_actions, join_path, keep_visible, navigator_rows, pane_rows, parent_of,
        parse_activity, parse_changes, parse_entries, plan, right_hit, right_layout, section_of,
        sidebar_hit,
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

impl App {
    pub(super) fn panel_plan(&self) -> PanelPlan {
        plan(
            self.viewport_size.0 as f32 / self.scale,
            self.panels.sidebar_on,
            self.panels.right_shown(),
            self.panels.sidebar_width,
        )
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
        self.panels.sidebar_on = setting(self, "ui.sidebar") != "hidden";
        let old_depth = self.panels.tree_depth;
        self.panels.tree_depth = TreeDepth::parse(&setting(self, "ui.sidebar_mode"));
        let number = |app: &Self, key: &str, default: f32| {
            app.call("settings.get", json!({"key":key}))["value"]
                .as_f64()
                .map_or(default, |n| n as f32)
        };
        let cells = number(self, "ui.sidebar_width", 28.0);
        self.panels.sidebar_width = cells * (174.0 / 28.0);
        self.panels.sidebar_metrics = super::panels::SidebarMetrics {
            padding: number(self, "ui.sidebar_padding", 7.0),
            spacing: number(self, "ui.sidebar_spacing", 4.0),
            text: self.appearance.metrics.text_size,
        };
        self.panels.pref = RightPref::parse(&setting(self, "ui.right_panel"));
        self.panels.mode = if self.panels.pref == RightPref::Files {
            RightMode::Files
        } else {
            RightMode::Changes
        };
        if self.panels.tree_depth != old_depth {
            self.refresh_navigator();
        }
        self.panels_resized(before)
    }

    /// The grid has to be laid out again when the room the panels take changes.
    fn panels_resized(&mut self, before: PanelPlan) -> bool {
        let changed = before != self.panel_plan();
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
            let rows = pane_rows(&state);
            let activity = parse_activity(&state);
            if activity != self.panels.activity {
                self.panels.activity = activity;
                self.force_dirty = true;
            }
            if rows != self.panels.rows {
                self.panels.rows = rows;
                self.force_dirty = true;
            }
        }
        self.refresh_navigator();
        self.panels.refreshed = Some(Instant::now());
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

    /// Projects the current layout using the pane metadata already available to the window.
    pub(super) fn refresh_navigator(&mut self) {
        let navigator = navigator_rows(
            &self.last_layout,
            &self.panels.rows,
            self.panels.tree_depth,
            &mut self.panels.tab_disclosure,
        );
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
            let visible = self.panels.activity_view(rect).0.visible;
            self.panels.sidebar_first = keep_visible(
                self.panels.sidebar_first,
                self.panels.sidebar_sel,
                visible,
                self.panels.navigator_len(),
            );
            if following_focus && self.panels.focus != Some(PanelFocus::Sidebar) {
                let selected = self.panels.sidebar_sel;
                if let Some(workspace) = self.panels.navigator[..=selected]
                    .iter()
                    .rposition(|row| matches!(row, NavigatorRow::Workspace(_)))
                    && selected - workspace < visible
                {
                    self.panels.sidebar_first = self.panels.sidebar_first.min(workspace);
                }
            }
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
        let right = self.panels.right_shown();
        let on = match which {
            "sidebar" => !self.panels.sidebar_on,
            "changes" => !(right && self.panels.mode == RightMode::Changes),
            "files" => !(right && self.panels.mode == RightMode::Files),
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
        if let Err(e) = self.rt.call("panel.toggle", json!({"panel":which,"on":on})) {
            self.toast(format!("{}: {}", e.code, e.message));
            return;
        }
        self.read_panel_settings();
        self.panels.focus = match (on, which) {
            (true, "sidebar") if take_focus => Some(PanelFocus::Sidebar),
            (true, "changes" | "files" | "right") if take_focus => Some(PanelFocus::Right),
            _ => None,
        };
        self.panels.files.origin.clear();
        self.panels.refreshed = None;
        self.refresh_panels();
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn activate_accessible_navigation(&mut self, target: NavigationTarget) {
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
            Some(NavigatorRow::Workspace(w)) => {
                if let Some(tab) = w.active_tab.clone() {
                    self.focus_tab(tab, None);
                } else {
                    self.action("workspace.activate", json!({"workspace":w.id}));
                }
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

    fn toggle_workspace_disclosure(&mut self, index: usize) {
        if let Some(NavigatorRow::Workspace(workspace)) = self.panels.navigator.get(index) {
            let params = json!({"workspace":workspace.id,"collapsed":workspace.expanded});
            self.panels.sidebar_sel = index;
            self.panels.focus = Some(PanelFocus::Sidebar);
            self.action("workspace.collapse", params);
        }
    }

    fn toggle_tab_disclosure(&mut self, index: usize) {
        if self.panels.tree_depth != TreeDepth::Panes {
            return;
        }
        if let Some(NavigatorRow::Tab(tab)) = self.panels.navigator.get(index) {
            self.panels.sidebar_sel = index;
            self.panels.focus = Some(PanelFocus::Sidebar);
            if tab.persistent_disclosure {
                let params =
                    json!({"workspace":tab.workspace, "tab":tab.id, "collapsed":tab.expanded});
                self.action("workspace.collapse", params);
            } else {
                // An older daemon would ignore the tab argument and fold the whole workspace.
                self.panels
                    .tab_disclosure
                    .insert(tab.id.clone(), !tab.expanded);
                self.refresh_navigator();
            }
        }
    }

    /// Takes the person to a pane: its workspace and tab first, then the pane itself, shown
    /// even when another pane is zoomed over it.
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

    /// What a click on an activity line does (also its Enter key).
    fn act_click(&mut self, click: ActClick) {
        match click {
            ActClick::Toggle(agents) => {
                if agents {
                    self.panels.agents_open = !self.panels.agents_open;
                } else {
                    self.panels.bg_open = !self.panels.bg_open;
                }
                self.panels.act_first = [0, 0];
            }
            ActClick::Goto(place) => self.goto_place(&place),
            ActClick::Scroll { agents, page, wrap } => {
                let first = &mut self.panels.act_first[usize::from(!agents)];
                *first = if wrap { 0 } else { *first + page };
            }
        }
        self.force_dirty = true;
    }

    /// A screen reader's click on activity row `index` (rows are listed in full, not as drawn).
    pub(super) fn accessible_activity_click(&mut self, index: usize) {
        if let Some((_, Some(place))) = accessible_activity(&self.panels.activity).get(index) {
            let place = place.clone();
            self.goto_place(&place);
        }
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
        if !matches!(self.overlay, Overlay::None | Overlay::WorkspaceMenu) {
            return;
        }
        let anchor = self.logical_pointer();
        let geometry = self.geometry();
        let target = geometry
            .left_panel
            .and_then(|rect| {
                let layout = self.panels.activity_view(rect).0;
                let SidebarHit::Row(index) = sidebar_hit(&layout, anchor)? else {
                    return None;
                };
                self.panels.navigator.get(index).map(NavigatorRow::target)
            })
            .or_else(|| {
                super::chrome::Toolbar::new(self, geometry.viewport[2])
                    .tab_slots()
                    .into_iter()
                    .find(|(rect, _)| contains(*rect, anchor))
                    .map(|(_, tab)| NavigationTarget::Tab(tab))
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
        let actions = match &target {
            NavigationTarget::Workspace(id) => {
                let mut actions = vec![RenameWorkspace, CloseWorkspace, CopyWorkspaceId];
                if cfg!(unix) && self.workspace_directory(id).is_some() {
                    actions.push(RevealDirectory);
                }
                actions
            }
            NavigationTarget::Tab(_) => vec![RenameTab],
            NavigationTarget::Pane(_) => vec![RenamePane],
        };
        self.panels.workspace_menu = Some(SidebarMenu {
            target,
            anchor,
            actions,
        });
        self.selected = 0;
        self.set_overlay(Overlay::WorkspaceMenu);
    }

    pub(super) fn sidebar_menu_for_target(&mut self, target: NavigationTarget) {
        if self.overlay != Overlay::None {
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
        let layout = self.panels.activity_view(rect).0;
        let row = layout
            .rows
            .iter()
            .find(|(_, i)| *i == index)
            .map_or(layout.header, |(row, _)| *row);
        self.show_sidebar_menu(target, [row[0] + 15.0, row[1] + row[3]]);
        self.sync();
    }

    fn workspace_menu_item_at_pointer(&self) -> Option<usize> {
        let menu = self.panels.workspace_menu.as_ref()?;
        let [_, _, w, h] = self.geometry().viewport;
        super::panels::workspace_menu_layout(menu.anchor, w, h, &menu.actions)
            .1
            .iter()
            .position(|rect| contains(*rect, self.logical_pointer()))
    }

    pub(super) fn workspace_menu_hover(&mut self) {
        if let Some(choice) = self.workspace_menu_item_at_pointer() {
            self.selected = choice;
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
        match key {
            WinitKey::Named(NamedKey::Escape) => self.finish_workspace_menu(None),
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
                        Ok(()) => self.toast("Workspace ID copied"),
                        Err(error) => self.toast(format!("Could not copy workspace ID: {error}")),
                    }
                }
                (RevealDirectory, NavigationTarget::Workspace(id)) => {
                    if let Some(path) = self.workspace_directory(&id) {
                        self.toast(super::links::reveal_directory(path));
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
        if !matches!(self.overlay, Overlay::None | Overlay::Work) {
            return false;
        }
        let point = self.logical_pointer();
        let geometry = self.geometry();
        if let Some(rect) = geometry.left_panel
            && contains(rect, point)
        {
            let (layout, lines) = self.panels.activity_view(rect);
            if let Some(click) = activity_hit(&layout, &lines, point) {
                self.act_click(click);
                return true;
            }
            match sidebar_hit(&layout, point) {
                Some(SidebarHit::Row(i)) => {
                    let row = layout
                        .rows
                        .iter()
                        .find(|(_, index)| *index == i)
                        .map(|(row, _)| *row);
                    let offset = row.map_or(f32::INFINITY, |row| point[0] - row[0]);
                    match self.panels.navigator.get(i) {
                        Some(NavigatorRow::Workspace(workspace))
                            if self.panels.tree_depth != TreeDepth::Workspaces
                                && row.is_some_and(|row| {
                                    let disclosure = super::panels::workspace_row_layout(
                                        row,
                                        workspace.tab_count,
                                        self.panels.sidebar_metrics.text,
                                        true,
                                    )
                                    .disclosure;
                                    disclosure[2] >= 10.0 && contains(disclosure, point)
                                }) =>
                        {
                            self.toggle_workspace_disclosure(i);
                        }
                        Some(NavigatorRow::Tab(_))
                            if self.panels.tree_depth == TreeDepth::Panes
                                && offset < super::panels::TAB_DISCLOSURE_END =>
                        {
                            self.toggle_tab_disclosure(i);
                        }
                        _ => self.activate_sidebar_row(i),
                    }
                }
                Some(SidebarHit::NewWorkspace) => self.new_workspace(),
                _ => self.panels.focus = Some(PanelFocus::Sidebar),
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
            match right_hit(&layout, point) {
                Some(RightHit::Tab(RightMode::Changes)) => self.set_panel("changes", true, true),
                Some(RightHit::Tab(RightMode::Files)) => self.set_panel("files", true, true),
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
            let (layout, shown, max) = self.panels.activity_view_full(rect);
            if contains(
                [rect[0], layout.activity[1], rect[2], layout.activity[3]],
                point,
            ) && !shown.is_empty()
            {
                let at = (((point[1] - layout.activity[1]) / ACT_LINE).max(0.0) as usize)
                    .min(shown.len() - 1);
                let section = section_of(&shown, at);
                let first = self.panels.act_first[section];
                self.panels.act_first[section] = step(first, max[section], 0);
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
            PanelFocus::Sidebar => {
                let shown = geometry
                    .left_panel
                    .map_or(0, |rect| self.panels.activity_view(rect).1.len());
                (self.panels.navigator_len() + shown, 4)
            }
            PanelFocus::Right => match self.panels.mode {
                RightMode::Changes => (self.panels.changes.files.len(), 4),
                RightMode::Files => (self.panels.files.row_count(), 8),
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
                let nav_len = self.panels.navigator_len();
                if let Some(rect) = geometry.left_panel {
                    let (layout, shown, max) = self.panels.activity_view_full(rect);
                    if self.panels.sidebar_sel < nav_len {
                        delta = sign * layout.visible.max(1) as i64;
                    } else if !shown.is_empty() {
                        let index = (self.panels.sidebar_sel - nav_len).min(shown.len() - 1);
                        let section = section_of(&shown, index);
                        let page = shown
                            .iter()
                            .enumerate()
                            .filter(|(index, line)| {
                                !matches!(line, ActLine::Header { .. } | ActLine::More { .. })
                                    && section_of(&shown, *index) == section
                            })
                            .count()
                            .max(1) as i64;
                        let first = &mut self.panels.act_first[section];
                        *first =
                            (*first as i64 + sign * page).clamp(0, max[section] as i64) as usize;
                    }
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
                    Some(NavigatorRow::Workspace(w))
                        if self.panels.tree_depth != TreeDepth::Workspaces
                            && w.expanded != expand =>
                    {
                        self.toggle_workspace_disclosure(index);
                    }
                    Some(NavigatorRow::Tab(tab))
                        if tab.expanded != expand && self.panels.tree_depth == TreeDepth::Panes =>
                    {
                        self.toggle_tab_disclosure(index);
                    }
                    Some(NavigatorRow::Pane(_) | NavigatorRow::Tab(_)) if !expand => {
                        let pane = matches!(self.panels.navigator[index], NavigatorRow::Pane(_));
                        if let Some(parent) =
                            self.panels.navigator[..index].iter().rposition(|row| {
                                if pane {
                                    matches!(row, NavigatorRow::Tab(_))
                                } else {
                                    matches!(row, NavigatorRow::Workspace(_))
                                }
                            })
                        {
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
                    let nav_len = self.panels.navigator_len();
                    if at < nav_len {
                        self.activate_sidebar_row(at);
                    } else if let Some(rect) = geometry.left_panel {
                        let lines = self.panels.activity_view(rect).1;
                        if let Some(click) = lines.get(at - nav_len).and_then(|l| l.click()) {
                            self.act_click(click);
                        }
                    }
                }
                PanelFocus::Right => match self.panels.mode {
                    RightMode::Changes => self.open_selected_diff(),
                    RightMode::Files => self.open_selected_entry(),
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
            }
        }
        if focus == PanelFocus::Sidebar
            && let Some(rect) = self.geometry().left_panel
        {
            let visible = self.panels.activity_view(rect).0.visible;
            let nav_len = self.panels.navigator_len();
            if self.panels.sidebar_sel < nav_len {
                self.panels.sidebar_first = keep_visible(
                    self.panels.sidebar_first,
                    self.panels.sidebar_sel,
                    visible,
                    nav_len,
                );
            }
        }
        self.clamp_panel_scroll();
        self.force_dirty = true;
        self.sync();
        used
    }

    // ----------------------------------------------------------- palette

    /// The palette's entries for the tabs and agents there are right now: each runs a Core action.
    pub(super) fn palette_extras(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for tab in super::active_workspace_tabs(&self.last_layout) {
            let (Some(id), name) = (
                tab["id"].as_str(),
                tab["name"].as_str().unwrap_or("Terminal"),
            ) else {
                continue;
            };
            let name = super::panels::plain(name, 60);
            out.push(json!({
                "name": format!("tab: {name}"),
                "description": format!("Switch to the tab {name} (tab.activate)"),
                "params": "{}",
                "run": {"action":"tab.activate","params":{"tab":id}},
            }));
        }
        for agent in self
            .call("agent.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(name) = agent["agent"].as_str() else {
                continue;
            };
            let name = super::panels::plain(name, 48);
            let state = agent["state"].as_str().unwrap_or("unknown");
            out.push(json!({
                "name": format!("agent: {name}"),
                "description": format!("Focus the agent {name}, {state} (agent.focus)"),
                "params": "{}",
                "run": {"action":"agent.focus","params":{"agent":agent["agent"]}},
            }));
        }
        out
    }

    /// Opens the palette with every action, tab and agent.
    pub(super) fn reset_palette_items(&mut self) {
        let mut all = self.base_actions.clone();
        all.extend(self.palette_extras());
        self.actions = all;
        self.filtered = self.actions.clone();
    }

    // ------------------------------------------------------------- bell

    /// Agents waiting for a person or finished, plus requests nobody has answered.
    pub(super) fn attention_count(&self) -> usize {
        self.agent_status
            .values()
            .filter(|(_, state, _)| matches!(state.as_str(), "blocked" | "done"))
            .count()
            + self.pending_total.max(self.pending_requests.len())
    }

    pub(super) fn open_bell(&mut self) {
        self.panels.bell = self.bell_items();
        self.selected = 0;
        self.set_overlay(Overlay::Bell);
    }

    /// Jumps to the agent a bell row names.
    pub(super) fn bell_activate(&mut self, index: usize) {
        let Some(agent) = self.panels.bell.get(index).map(|a| a["agent"].clone()) else {
            return;
        };
        self.set_overlay(Overlay::None);
        self.action("agent.focus", json!({"agent":agent}));
        self.sync();
    }

    /// A press while the bell's list is open. True when it was used.
    pub(super) fn bell_click(&mut self, toolbar_hit: bool) -> bool {
        let point = self.logical_pointer();
        let width = self.geometry().viewport[2];
        let (frame, rows) = super::panels::bell_layout(width, self.panels.bell.len());
        if let Some(i) = rows.iter().position(|r| contains(*r, point)) {
            self.bell_activate(i);
            return true;
        }
        if contains(frame, point) {
            return true;
        }
        if !toolbar_hit {
            self.set_overlay(Overlay::None);
            self.sync();
            return true;
        }
        false
    }

    pub(super) fn bell_key(&mut self, key: &WinitKey) {
        let count = self.panels.bell.len().min(8);
        match key {
            WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1));
            }
            WinitKey::Named(NamedKey::ArrowUp) => self.selected = self.selected.saturating_sub(1),
            WinitKey::Named(NamedKey::Enter) => self.bell_activate(self.selected),
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Agents that want a person or just finished, across every workspace: the bell's list.
    pub(super) fn bell_items(&self) -> Vec<Value> {
        let mut items: Vec<Value> = self
            .call("agent.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| matches!(a["state"].as_str(), Some("blocked" | "done")))
            .cloned()
            .collect();
        items.sort_by_key(|a| a["state"] != "blocked");
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_core::runtime::Runtime;
    use std::process::Command;

    fn repo(tag: &str) -> std::path::PathBuf {
        let dir = std::fs::canonicalize(crate::test_support::root())
            .unwrap()
            .join(format!("seyal-panel-ui-{tag}-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(&dir)
                    .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q", "-b", "work"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        dir
    }

    fn app_in(dir: &std::path::Path) -> App {
        let mut app = App::with_runtime(None, Runtime::new());
        app.snapshot_mode = true;
        app.viewport_size = (1280, 760);
        app.cell = (8.0, 16.0);
        app.setup_layout();
        let pane = app.focused.clone();
        let script = format!("cd {} && sleep 30", dir.display());
        app.rt
            .call(
                "pane.restore",
                json!({"pane":pane,"argv":["/bin/sh","-c",script],"cols":80,"rows":24}),
            )
            .unwrap();
        app.call("files.roots", json!({"set":[dir]}));
        app.refresh_layout();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app
            .panels
            .focused_row()
            .and_then(|r| r.branch.as_ref())
            .is_none()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(50));
            app.refresh_panels();
        }
        app
    }

    #[test]
    fn panels_shrink_the_grid_show_changes_and_browse_without_running_anything() {
        let dir = repo("grid");
        let mut app = app_in(&dir);
        let row = app
            .panels
            .focused_row()
            .expect("a focused pane row")
            .clone();
        assert_eq!(row.branch.as_deref(), Some("work"));
        assert_eq!(row.folder, dir.file_name().unwrap().to_string_lossy());

        // The sidebar is on by default and gives the grid less room; hiding it gives it back.
        let with_sidebar = app.geometry().workspace;
        assert!(app.geometry().left_panel.is_some() && with_sidebar[0] > 100.0);
        app.toggle_panel("right");
        app.panels.focus = None;
        assert!(app.geometry().right_panel.is_none());
        let sidebar_only = app.geometry().workspace;
        assert!(
            sidebar_only[2] > with_sidebar[2],
            "closing the right panel gives its room back"
        );
        app.set_panel("right", true, false);
        app.toggle_panel("sidebar");
        assert!(app.geometry().left_panel.is_none());
        assert_eq!(app.geometry().workspace[0], 0.0);
        assert_eq!(
            app.panels.focus, None,
            "closing a panel leaves the keyboard alone"
        );
        app.toggle_panel("sidebar");
        assert_eq!(app.panels.focus, Some(PanelFocus::Sidebar));
        app.panels.focus = None;

        // The repository has a change, so the right panel shows by itself (auto).
        app.panels.changes_at = None;
        app.refresh_panels();
        assert_eq!(app.panels.changes.files.len(), 1);
        assert_eq!(app.panels.changes.files[0].status, 'M');
        assert!(app.panels.right_shown() && app.geometry().right_panel.is_some());
        assert_eq!(app.geometry().workspace[2], with_sidebar[2]);
        app.toggle_panel("right");
        assert!(app.geometry().right_panel.is_none(), "the command hides it");

        // Enter on a changed file opens its diff in a new pane.
        let panes = |app: &App| app.last_layout["model"]["panes"].as_array().unwrap().len();
        let before = panes(&app);
        app.set_panel("changes", true, true);
        app.panel_key(&WinitKey::Named(NamedKey::Enter));
        assert_eq!(panes(&app), before + 1, "the diff pane");

        // The explorer lists the folder; Enter on a file types its name and does not run it.
        app.action("pane.focus", json!({"pane":row.pane}));
        app.set_panel("files", true, true);
        assert_eq!(app.panels.files.dir, dir.to_string_lossy());
        assert!(app.panels.files.entries.iter().any(|e| e.name == "a.txt"));
        assert!(app.panels.files.entries.iter().all(|e| e.name != ".git"));
        let at = app
            .panels
            .files
            .entries
            .iter()
            .position(|e| e.name == "a.txt")
            .unwrap();
        app.panels.files.selected = at + usize::from(app.panels.files.has_parent());
        app.panel_key(&WinitKey::Named(NamedKey::Enter));
        assert_eq!(
            app.panels.focus, None,
            "the terminal has the keyboard again"
        );
        let session = app.active_session().unwrap().to_owned();
        let deadline = Instant::now() + Duration::from_secs(5);
        let typed = loop {
            let seen = app
                .rt
                .screen(&session)
                .is_some_and(|(screen, _)| super::super::screen_contains(&screen, "a.txt"));
            if seen || Instant::now() > deadline {
                break seen;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(typed, "the file name was typed into the terminal");
        let _ = crate::test_support::remove_own(dir);
    }

    #[test]
    fn panes_cwd_and_git_root_are_authorized_by_default_other_folders_can_be_allowed() {
        let dir = repo("auth");
        let mut app = app_in(&dir);

        // Open files panel; the pane's cwd should be authorized automatically
        app.panels.files.origin.clear();
        app.set_panel("files", true, true);
        assert!(
            !app.panels.files.denied,
            "pane's cwd should be authorized by default"
        );
        assert!(app.panels.files.entries.iter().any(|e| e.name == "a.txt"));

        // Navigate to a folder that's not authorized (outside pane cwd and git root)
        let unauthorized =
            dir.with_file_name(format!("seyal-panel-ui-other-{}", std::process::id()));
        std::fs::create_dir_all(&unauthorized).unwrap();
        std::fs::write(unauthorized.join("other.txt"), "").unwrap();

        // Clear roots to test the allow flow
        app.call("files.roots", json!({"set":[]}));
        app.panels
            .files
            .origin
            .clone_from(&unauthorized.to_string_lossy().to_string());
        app.load_files(unauthorized.to_string_lossy().to_string());
        assert!(app.panels.files.denied && app.panels.files.entries.is_empty());

        // Press Enter to allow
        app.panel_key(&WinitKey::Named(NamedKey::Enter));
        assert!(
            !app.panels.files.denied,
            "folder should be allowed after pressing Enter"
        );
        assert!(
            app.panels
                .files
                .entries
                .iter()
                .any(|e| e.name == "other.txt")
        );

        let _ = crate::test_support::remove_own(dir);
        let _ = crate::test_support::remove_own(&unauthorized);
    }
}
