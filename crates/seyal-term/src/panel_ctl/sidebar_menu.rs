use super::panels::run_now::{NowButtonKind, NowRowKind, RunAction, now_summary, run_segments};
use super::*;

impl App {
    pub(in crate::app) fn open_workspace_row_menu(&mut self) {
        if self.cx_right_press() {
            return;
        }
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
                    Some(SidebarHit::Agent(item)) => self
                        .panels
                        .activity_items()
                        .into_iter()
                        .find_map(|(key, i)| (i == item).then_some(NavigationTarget::Agent(key)))
                        .unwrap_or(NavigationTarget::Sidebar),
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
        if target.is_none() && self.overlay == Overlay::None && self.right_click_in_terminal(anchor)
        {
            return;
        }
        if let Some(target) = target {
            self.show_sidebar_menu(target, anchor);
        } else if self.overlay == Overlay::WorkspaceMenu {
            self.panels.workspace_menu = None;
            self.set_overlay(Overlay::None);
        }
        self.sync();
    }

    /// A right-click in a pane's text. A program that asked for the mouse gets the click unless
    /// Option or Shift is held; everything else opens the terminal's menu. True when handled.
    fn right_click_in_terminal(&mut self, anchor: super::super::Point) -> bool {
        let Some((view, pane, point)) = self.pane_at(anchor) else {
            return false;
        };
        if !contains(pane.content, point) {
            return false;
        }
        let (id, session) = (view.pane.clone(), view.session.clone());
        let mouse_mode = self
            .rt
            .screen(&session)
            .is_some_and(|(screen, _)| screen.mouse);
        if mouse_mode && !self.modifiers.shift_key() && !self.modifiers.alt_key() {
            let (x, y) = self.geometry().terminal_cell(&pane, point);
            for action in ["Press", "Release"] {
                let event =
                    json!({"action":action,"button":"Right","x":x,"y":y,"mods":self.mouse_mods()});
                self.terminal_input("session.mouse", json!({"session":session,"event":event}));
            }
            return true;
        }
        self.terminal_input("pane.focus", json!({"pane":id}));
        self.focused = id.clone();
        self.show_sidebar_menu_with(NavigationTarget::Pane(id), anchor, true);
        self.sync();
        true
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

    #[cfg(test)]
    pub(crate) fn show_sidebar_menu_in_text_for_test(&mut self, pane: &str) {
        self.show_sidebar_menu_with(NavigationTarget::Pane(pane.to_owned()), [10.0, 10.0], true);
    }

    pub(in crate::app) fn show_sidebar_menu(
        &mut self,
        target: NavigationTarget,
        anchor: super::super::Point,
    ) {
        self.show_sidebar_menu_with(target, anchor, false);
    }

    fn show_sidebar_menu_with(
        &mut self,
        target: NavigationTarget,
        anchor: super::super::Point,
        in_text: bool,
    ) {
        use super::panels::{SidebarMenu, SidebarMenuAction::*};
        self.commands.menu_pick = match &target {
            NavigationTarget::Pane(id) if in_text => self.output_pick(id),
            _ => None,
        };
        let colors = self.chrome_colors();
        let mut caption = None;
        let mut run_id = None;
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
                MoveTab,
                CloseOtherTabs,
                CloseTab,
                if tabs_in_titlebar {
                    MoveTabsToSidebar
                } else {
                    MoveTabsToTitleBar
                },
            ],
            NavigationTarget::Pane(id) if in_text => [
                Some(CopySelection),
                Some(GiveToAgent),
                self.output_available_in_pane(id).then_some(OpenOutput),
                Some(PasteText),
                Some(FindInPane),
                Some(SplitPaneRight),
                Some(SplitPaneDown),
                Some(MovePaneToTab),
                Some(ZoomPane),
                Some(ClosePane),
            ]
            .into_iter()
            .flatten()
            .collect(),
            NavigationTarget::Pane(id) => {
                let mut actions = vec![
                    RenamePane,
                    MovePaneToTab,
                    SetObjective,
                    ViewObjective,
                    ClearObjective,
                ];
                if self
                    .panels
                    .pane_metadata(id)
                    .is_some_and(|row| row.agent.is_some())
                {
                    actions.push(HandoffAgent);
                } else {
                    actions.push(GiveToAgent);
                }
                if self.transfer_host(id).is_some() {
                    actions.push(DownloadFromHost);
                }
                // A finished, failed or exited outcome the pane shows, which Core lets a person
                // clear. An outcome nobody can see (a shell command that worked) has nothing to
                // clear.
                if let Some(a) = self
                    .panels
                    .pane_metadata(id)
                    .filter(|row| row.attention.key.is_some() && row.shows_outcome())
                    .map(|row| &row.attention)
                {
                    if a.hidden.is_some() {
                        actions.push(RestoreStatus);
                    } else {
                        actions.extend([ClearStatus, SnoozeStatus]);
                    }
                }
                actions
            }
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
            NavigationTarget::Agent(key) => {
                run_id = key.strip_prefix("agent:").and_then(|name| {
                    self.panels
                        .activity
                        .agents
                        .iter()
                        .find(|agent| agent.name == name)?
                        .run_id
                        .clone()
                });
                let mut actions = vec![ShowAgentChanges];
                if run_id.is_some() {
                    actions.push(ShowAgentRun);
                }
                actions
            }
        };
        self.panels.workspace_menu = Some(SidebarMenu {
            target,
            anchor,
            actions,
            run_id,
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
            Err(error) => self.failed("Couldn\u{2019}t save the setting", error.message),
        }
    }

    /// Opens the menu of `target` from the keyboard or a screen reader. A workspace's menu hangs
    /// below the title-bar workspace button; a tab's or pane's below its sidebar row.
    pub(in crate::app) fn sidebar_menu_for_target(&mut self, target: NavigationTarget) {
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
        let Some(rect) = self.geometry().left_panel else {
            return;
        };
        let layout = self.panels.sidebar_view(rect);
        let row = if let NavigationTarget::Agent(key) = &target {
            let Some((_, item)) = self
                .panels
                .activity_items()
                .into_iter()
                .find(|(id, _)| id == key)
            else {
                return;
            };
            layout
                .agents
                .rows
                .iter()
                .find(|(_, candidate)| *candidate == item)
                .map_or(layout.agents.header, |(row, _)| *row)
        } else {
            let index = self
                .panels
                .navigator
                .iter()
                .position(|row| row.target() == target);
            if index.is_none()
                && !matches!(&target, NavigationTarget::Pane(id) if self.panels.rows.iter().any(|row| &row.pane == id))
            {
                return;
            }
            layout
                .rows
                .iter()
                .find(|(_, i)| Some(*i) == index)
                .map_or(layout.header, |(row, _)| *row)
        };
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

    pub(in crate::app) fn workspace_menu_hover(&mut self) {
        if let Some(choice) = self.workspace_menu_item_at_pointer() {
            self.selected = choice;
            self.menu_lens = true;
        }
    }

    pub(in crate::app) fn workspace_menu_click(&mut self) {
        self.finish_workspace_menu(self.workspace_menu_item_at_pointer());
    }

    pub(in crate::app) fn workspace_menu_key(&mut self, key: &WinitKey) {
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

    pub(in crate::app) fn finish_workspace_menu(&mut self, choice: Option<usize>) {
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
                    use crate::clipboard::Clipboard;
                    let result = crate::clipboard::RealClipboard.set_text(&id);
                    match result {
                        Ok(()) => self.confirm("Copied"),
                        Err(error) => self
                            .failed("Couldn\u{2019}t copy", format!("The workspace ID: {error}")),
                    }
                }
                (RevealDirectory, NavigationTarget::Workspace(id)) => {
                    if let Some(path) = self.workspace_directory(&id) {
                        let outcome = super::links::reveal_directory(path);
                        if !outcome.done {
                            self.failed("Couldn\u{2019}t reveal", outcome.text);
                        }
                    }
                }
                (ShowAgentChanges, NavigationTarget::Agent(key)) => self.open_agent_changes(&key),
                (ShowAgentRun, NavigationTarget::Agent(_)) => {
                    if let Some(id) = menu.run_id {
                        self.open_run_changes(&id);
                    }
                }
                (RenameTab, NavigationTarget::Tab(id)) => self.rename_tab_at(&id),
                (RenamePane, NavigationTarget::Pane(id)) => self.rename_pane_at(&id),
                (MoveTab, NavigationTarget::Tab(id)) => {
                    self.open_move_picker(crate::app::move_pick::Source::Tab(id));
                }
                (CloseTab, NavigationTarget::Tab(id)) => {
                    self.confirm_action("tab.close", "tab", &id)
                }
                (CloseOtherTabs, NavigationTarget::Tab(id)) => {
                    self.confirm_action("tab.close_others", "tab", &id)
                }
                (CopySelection, NavigationTarget::Pane(_)) => {
                    self.copy_selection(&mut crate::clipboard::RealClipboard)
                }
                (PasteText, NavigationTarget::Pane(_)) => self.handle_paste(),
                (FindInPane, NavigationTarget::Pane(_)) => self.open_find(),
                (SplitPaneRight, NavigationTarget::Pane(id)) => {
                    self.activate_pane_control(&id, crate::app::chrome::PaneControl::SplitRight)
                }
                (SplitPaneDown, NavigationTarget::Pane(id)) => {
                    self.activate_pane_control(&id, crate::app::chrome::PaneControl::SplitDown)
                }
                (ZoomPane, NavigationTarget::Pane(id)) => {
                    self.activate_pane_control(&id, crate::app::chrome::PaneControl::Zoom)
                }
                (ClosePane, NavigationTarget::Pane(id)) => self.request_pane_close(&id),
                (MovePaneToTab, NavigationTarget::Pane(id)) => {
                    self.set_overlay(Overlay::Palette);
                    self.start_palette_action(
                        "pane.move".to_owned(),
                        &json!({"name":"pane.move", "preset":{"pane":id}}),
                        false,
                    );
                }
                (SetObjective, NavigationTarget::Pane(id)) => {
                    let value = self.call("pane.objective.get", json!({"pane":id}));
                    let initial = if value["source"] == "manual" {
                        value["objective"].as_str().unwrap_or("").to_owned()
                    } else {
                        String::new()
                    };
                    self.ask_sidebar_name(
                        "pane.objective.set",
                        "objective",
                        json!({"pane":id}),
                        initial,
                    );
                }
                (ViewObjective, NavigationTarget::Pane(id)) => {
                    let value = self.call("pane.objective.get", json!({"pane":id}));
                    let objective = value["objective"].as_str().unwrap_or("Nothing noted yet");
                    let label = if value["source"] == "assignment" {
                        "Current assignment"
                    } else if value["historical"] == true {
                        "What it is for · earlier note"
                    } else {
                        "What it is for"
                    };
                    self.confirm(format!(
                        "{label}: {}",
                        super::panels::plain(objective, 1024)
                    ));
                }
                (ClearObjective, NavigationTarget::Pane(id)) => {
                    let result = self.call("pane.objective.clear", json!({"pane":id}));
                    if result.get("error").is_none() {
                        self.confirm("Note cleared");
                    } else {
                        self.note_action_result("pane.objective.clear", &result);
                    }
                }
                (HandoffAgent, NavigationTarget::Pane(id)) => {
                    if let Some(agent) = self
                        .panels
                        .pane_metadata(&id)
                        .and_then(|row| row.agent.as_ref().map(|a| a.name.clone()))
                    {
                        self.open_cross_folder_handoff(&agent, &id);
                    }
                }
                (GiveToAgent, NavigationTarget::Pane(id)) => {
                    if self.focused != id {
                        self.terminal_input("pane.focus", json!({"pane": id}));
                        self.focused = id;
                    }
                    self.give_to_agent();
                }
                (OpenOutput, NavigationTarget::Pane(id)) => {
                    if self.focused != id {
                        self.terminal_input("pane.focus", json!({"pane": id}));
                        self.focused = id;
                    }
                    match self.commands.menu_pick.take() {
                        Some((session, id)) => self.open_command(&session, id),
                        None => self.open_chosen_output(),
                    }
                }
                (DownloadFromHost, NavigationTarget::Pane(id)) => self.open_download(&id),
                (ClearStatus | SnoozeStatus | RestoreStatus, NavigationTarget::Pane(id)) => {
                    if let Some(key) = self
                        .panels
                        .pane_metadata(&id)
                        .and_then(|row| row.attention.key.clone())
                    {
                        if *action == RestoreStatus {
                            self.restore_attention(&id, &key);
                        } else {
                            self.hide_attention(&id, &key, *action == SnoozeStatus);
                        }
                    }
                }
                _ => {}
            }
        }
        self.sync();
    }

    /// A press inside a panel. True when the panel took it.
    pub(in crate::app) fn panel_click_at_pointer(&mut self) -> bool {
        // Around a card without the keys, the changes panel is still pressed.
        let beside_card = self.panel_unobstructed()
            && (self.geometry().right_panel)
                .is_some_and(|rect| contains(rect, self.logical_pointer()));
        let point = self.logical_pointer();
        if self.overlay != Overlay::None && !beside_card {
            // A press away from the panel and the card leaves the panel, as it does with no card.
            if self.panel_unobstructed()
                && !self.on_request_card(point)
                && self.panels.focus.take().is_some()
            {
                self.force_dirty = true;
            }
            return false;
        }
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
                Some(SidebarHit::Host) => self.open_connections_at_focus(),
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
            let layout = panel_layout(rect, &self.panels);
            self.panels.focus = Some(PanelFocus::Right);
            self.panels.keyboard_focus = false;
            if self.changes_click(&layout, point) || self.review_click(&layout, point) {
                return true;
            }
            if self.click_run_button(&layout, point) {
                self.force_dirty = true;
                self.sync();
                return true;
            }
            match right_hit(&layout, point, self.panels.run_evidence.is_some()) {
                Some(RightHit::Tab(RightMode::Changes)) => {
                    self.clear_run_detail_for_context_change();
                    self.set_panel("changes", true, true);
                }
                Some(RightHit::Tab(RightMode::Files)) => {
                    self.clear_run_detail_for_context_change();
                    self.set_panel("files", true, true);
                }
                Some(RightHit::Tab(RightMode::Activity)) => self.set_panel("activity", true, true),
                Some(RightHit::Activity) => {
                    let items = self.panels.act_items();
                    let first = self.panels.act_first;
                    if let Some(row) = act_hit(&items, first, layout.list, point) {
                        self.panels.act_sel = row;
                        self.open_selected_activity();
                    }
                }
                Some(RightHit::Back) => {
                    self.close_agent_changes();
                }
                Some(RightHit::Close) => self.set_panel("right", false, false),
                Some(RightHit::Row(row)) => self.click_row(row),
                Some(RightHit::RunSegment(index)) => {
                    self.click_run_segment(index);
                }
                Some(RightHit::NeedsCard) if self.failed_card_click(layout.card, point) => {}
                Some(RightHit::NeedsCard) => {
                    self.open_run_attention();
                }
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

    /// A press on one of the Summary's buttons.
    fn click_run_button(&mut self, layout: &RightLayout, point: super::super::Point) -> bool {
        let Some(run) = self
            .panels
            .run_evidence
            .as_ref()
            .filter(|run| run.view == panels::RunView::Now)
        else {
            return false;
        };
        let summary = now_summary(run, 0);
        let hit = panels::button_rects(layout.footer, &summary.buttons)
            .iter()
            .position(|rect| contains(*rect, point));
        let Some(hit) = hit else {
            return false;
        };
        if summary.buttons[hit].enabled {
            self.panels.selected =
                summary.rows.len() + summary.buttons[..hit].iter().filter(|b| b.enabled).count();
        }
        self.press_run_button(summary.buttons[hit].kind);
        true
    }

    /// Takes the person to the pane of the selected Activity row.
    fn open_selected_activity(&mut self) {
        let selected = self.panels.act_rows().get(self.panels.act_sel).cloned();
        if selected
            .as_ref()
            .is_some_and(|row| row.key.as_deref() == Some("activity:more-runs"))
        {
            self.load_more_activity_runs();
            return;
        }
        if let Some(run_id) = selected.as_ref().and_then(|row| row.run_id.as_deref()) {
            self.open_run_changes(run_id);
            return;
        }
        let place = selected.and_then(|row| row.place);
        if let Some(place) = place {
            self.goto_place(&place);
        }
    }

    /// A click on a segment of a run's views opens it, unless it has nothing to show.
    pub(super) fn click_run_segment(&mut self, index: usize) -> bool {
        let Some(run) = &self.panels.run_evidence else {
            return false;
        };
        let Some(view) = run_segments(run)
            .get(index)
            .filter(|segment| segment.enabled && segment.view != run.view)
            .map(|segment| segment.view)
        else {
            return false;
        };
        self.show_run_view(view);
        true
    }

    pub(super) fn open_run_attention(&mut self) -> bool {
        if !self.panels.run_evidence.as_ref().is_some_and(|run| {
            run.view == panels::RunView::Now
                && now_summary(run, 0)
                    .needs
                    .is_some_and(|needs| needs.hint.is_some())
        }) {
            return false;
        }
        self.show_run_view(panels::RunView::Tasks);
        true
    }

    /// Left and Right between a run's views, skipping those with nothing to show. Only offered
    /// where the view has no use for the keys itself (Reply steps turns, Changes worktrees).
    fn step_run_segment(&mut self, delta: i32) {
        let Some(run) = &self.panels.run_evidence else {
            return;
        };
        let segments = run_segments(run);
        let Some(current) = segments.iter().position(|segment| segment.view == run.view) else {
            return;
        };
        let mut at = current as i32 + delta;
        while (0..segments.len() as i32).contains(&at) {
            if segments[at as usize].enabled {
                self.show_run_view(segments[at as usize].view);
                return;
            }
            at += delta;
        }
    }

    /// Enter or a click on a Summary row: a linked fact opens its view, Details opens or closes,
    /// an action of the run acts, and the rows after the last one are its buttons.
    pub(super) fn activate_now_row(&mut self, index: usize) -> bool {
        let Some(run) = self
            .panels
            .run_evidence
            .as_mut()
            .filter(|run| run.view == panels::RunView::Now)
        else {
            return false;
        };
        let summary = now_summary(run, 0);
        if let Some(button) = summary.button_at(index).map(|at| &summary.buttons[at]) {
            self.press_run_button(button.kind);
            return true;
        }
        let Some(row) = summary.rows.get(index).cloned() else {
            return false;
        };
        match (row.kind, row.link) {
            (NowRowKind::Toggle, _) => run.details_open = !run.details_open,
            (NowRowKind::Action(action), _) => match action {
                RunAction::Export => self.export_selected_run(),
                RunAction::Pin => self.toggle_selected_run_pin(),
                RunAction::Prune => self.preview_selected_run_prune(),
            },
            (_, Some(view)) => self.show_run_view(view),
            _ => return false,
        }
        true
    }

    /// A screen reader pressing one of the Summary's buttons or a run action under Details.
    pub(super) fn activate_run_control(&mut self, control: panels::RunControl) -> bool {
        match control {
            panels::RunControl::Button(kind) => self.press_run_button(kind),
            panels::RunControl::Action(RunAction::Export) => self.export_selected_run(),
            panels::RunControl::Action(RunAction::Pin) => self.toggle_selected_run_pin(),
            panels::RunControl::Action(RunAction::Prune) => self.preview_selected_run_prune(),
            _ => return false,
        }
        true
    }

    /// The Summary's buttons: Review opens the run's changes; Ask for a Change writes to the same
    /// agent through `agent.prompt`, and says why it cannot when the agent is not running.
    pub(super) fn press_run_button(&mut self, kind: NowButtonKind) {
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        match kind {
            NowButtonKind::Review => self.show_run_view(panels::RunView::Changes),
            NowButtonKind::Ask if run.disposition == "live" && !run.agent.is_empty() => {
                let (agent, run_id) = (run.agent.clone(), run.run_id.clone());
                if let Err(reason) = self.agent_runs_this(&agent, &run_id) {
                    self.failed("Ask for a Change is not possible now", reason.to_string());
                    return;
                }
                // `expected_run` is checked when the text is sent and never reaches Core.
                self.ask_sidebar_name(
                    "agent.prompt",
                    "text",
                    json!({ "agent": agent, "expected_run": run_id }),
                    String::new(),
                );
            }
            NowButtonKind::Ask => self.failed(
                "Ask for a Change is not possible now",
                "The agent is not running. Start it again to ask it for a change.",
            ),
        }
    }

    /// Whether the agent named `agent` is now working on run `run_id`: a later run of the same
    /// name is another piece of work, and a request meant for this one must not reach it.
    pub(in crate::app) fn agent_runs_this<'a>(
        &self,
        agent: &'a str,
        run_id: &str,
    ) -> Result<(), RunMismatch<'a>> {
        let current = self
            .panels
            .activity
            .agents
            .iter()
            .find(|node| node.name == agent)
            .and_then(|node| node.run_id.as_deref());
        match current {
            Some(current) if current == run_id => Ok(()),
            Some(_) => Err(RunMismatch::Another(agent)),
            None => Err(RunMismatch::NotRunning(agent)),
        }
    }

    /// A click on a list row selects it; a second click on the selected row opens it.
    fn click_row(&mut self, row: usize) {
        if self
            .panels
            .run_evidence
            .as_ref()
            .is_some_and(|run| run.view == panels::RunView::Now)
        {
            let index = self.panels.first + row;
            if index < self.panels.changes_rows() {
                self.panels.selected = index;
                self.activate_now_row(index);
            }
            return;
        }
        if let Some(run) = &self.panels.run_evidence
            && (run.view != panels::RunView::Changes || !run.git_loaded)
        {
            let index = self.panels.first + row;
            if index >= self.panels.changes_rows() {
                return;
            }
            let current_target = run.target_key_at(index);
            if run.view == panels::RunView::Tasks
                && !run.selection_disarmed
                && run.selected_target == current_target
                && self.panels.selected == index
            {
                self.inspect_selected_run_target();
            } else {
                self.panels.selected = index;
                self.remember_selected_run_target();
            }
            return;
        }
        match self.panels.content_mode() {
            RightMode::Changes => {
                let index = self.panels.first + row;
                if index >= self.panels.changes_rows() {
                    return;
                }
                if self.panels.agent_changes.is_some() {
                    self.panels.selected = index;
                    return;
                }
                if self.panels.selected == index {
                    self.open_selected_diff();
                } else {
                    self.panels.selected = index;
                    self.panels.diff_first = 0;
                    self.panels.review.file_changed();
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
    pub(in crate::app) fn panel_wheel(&mut self, lines: i32) -> bool {
        if self.review_wheel(lines) {
            return true;
        }
        let point = self.logical_pointer();
        if self.changes_wheel(lines, point) {
            return true;
        }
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
            let layout = panel_layout(rect, &self.panels);
            if contains(layout.body, point) {
                self.panel_scroll(lines as isize);
            } else if self.panels.run_evidence.is_some()
                && self.panels.content_mode() == RightMode::Activity
            {
                self.panels.first = step(
                    self.panels.first,
                    self.panels.changes_rows(),
                    layout.list_rows(),
                );
            } else if self.panels.content_mode() == RightMode::Activity {
                let items = self.panels.act_items();
                self.panels.act_first = step(self.panels.act_first, items.len(), 1);
            } else if self.panels.content_mode() == RightMode::Changes {
                self.panels.first = step(
                    self.panels.first,
                    self.panels.changes_rows(),
                    layout.list_rows(),
                );
            } else {
                let files = &mut self.panels.files;
                files.first = step(files.first, files.row_count(), layout.list_rows());
            }
        } else {
            return false;
        }
        self.keep_panel_selection_in_view();
        self.force_dirty = true;
        self.sync();
        true
    }

    /// After the wheel, the row Enter would act on in the panel with the keyboard is one that
    /// shows.
    fn keep_panel_selection_in_view(&mut self) {
        let geometry = self.geometry();
        let within = |at: usize, first: usize, shown: usize| {
            at.clamp(first, first + shown.saturating_sub(1))
        };
        match (self.panels.focus, geometry.left_panel, geometry.right_panel) {
            (Some(PanelFocus::Sidebar), Some(rect), _) => {
                let shown = self.panels.sidebar_view(rect).visible;
                let first = self.panels.sidebar_first;
                self.panels.sidebar_sel = within(self.panels.sidebar_sel, first, shown);
            }
            (Some(PanelFocus::Right), _, Some(rect)) => {
                let layout = panel_layout(rect, &self.panels);
                match self.panels.mode {
                    // The split list keeps its own selection (`changes_wheel`).
                    RightMode::Changes if self.panels.split_changes() => {}
                    RightMode::Changes => {
                        let lit =
                            within(self.panels.selected, self.panels.first, layout.list_rows());
                        if lit != self.panels.selected {
                            (self.panels.selected, self.panels.diff_first) = (lit, 0);
                            self.panels.review.file_changed();
                        }
                    }
                    RightMode::Files => {
                        let files = &mut self.panels.files;
                        files.selected = within(files.selected, files.first, layout.list_rows());
                    }
                    RightMode::Activity => {
                        let items = self.panels.act_items();
                        let first = self.panels.act_first;
                        let height = layout.list[3];
                        let shows =
                            |at: usize| act_keep_visible(&items, first, at, height) == first;
                        let above = items.iter().take(first).filter_map(|item| match item {
                            ActItem::Row(at) => Some(*at),
                            _ => None,
                        });
                        let mut lit = self.panels.act_sel.max(above.max().map_or(0, |at| at + 1));
                        while lit > 0 && !shows(lit) {
                            lit -= 1;
                        }
                        self.panels.act_sel = lit;
                    }
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------- keyboard

    /// A key while a panel has the keyboard. True when the panel used it; Escape hands the
    /// keyboard back to the terminal.
    pub(super) fn panel_key_other(&mut self, key: &WinitKey) -> bool {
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
        if !self.panel_unobstructed() {
            return false;
        }
        // Reply and Changes use Left and Right themselves; with Alt they step the run's views.
        if focus == PanelFocus::Right
            && self.modifiers.alt_key()
            && self.panels.run_evidence.is_some()
            && let WinitKey::Named(named @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) = key
        {
            self.step_run_segment(if *named == NamedKey::ArrowRight {
                1
            } else {
                -1
            });
            return true;
        }
        if focus == PanelFocus::Right
            && (self.review_key(key) || self.changes_key(key) || self.failed_card_key(key))
        {
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && let WinitKey::Character(character) = key
            && character.eq_ignore_ascii_case("e")
        {
            self.export_selected_run();
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && let WinitKey::Character(character) = key
            && character.eq_ignore_ascii_case("t")
        {
            let view = if self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Timeline)
            {
                panels::RunView::Changes
            } else {
                panels::RunView::Timeline
            };
            self.show_run_view(view);
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && let WinitKey::Character(character) = key
        {
            if character.eq_ignore_ascii_case("v") {
                let view = if self
                    .panels
                    .run_evidence
                    .as_ref()
                    .is_some_and(|run| run.view == panels::RunView::Reply)
                {
                    panels::RunView::Now
                } else {
                    panels::RunView::Reply
                };
                self.show_run_view(view);
                return true;
            }
            let view = match character.to_ascii_lowercase().as_str() {
                "n" => Some(panels::RunView::Now),
                "c" => Some(panels::RunView::Changes),
                "k" => Some(panels::RunView::Tasks),
                _ => None,
            };
            if let Some(view) = view {
                self.show_run_view(view);
                return true;
            }
        }
        if focus == PanelFocus::Right
            && self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Now)
            && *key == WinitKey::Named(NamedKey::Enter)
        {
            self.activate_now_row(self.panels.selected);
            self.clamp_panel_scroll();
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.as_ref().is_some_and(|run| {
                matches!(
                    run.view,
                    panels::RunView::Now | panels::RunView::Timeline | panels::RunView::Tasks
                )
            })
            && let WinitKey::Named(named @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) = key
        {
            self.step_run_segment(if *named == NamedKey::ArrowRight {
                1
            } else {
                -1
            });
            return true;
        }
        if focus == PanelFocus::Right
            && self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Tasks)
            && *key == WinitKey::Named(NamedKey::Enter)
        {
            self.inspect_selected_run_target();
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && let WinitKey::Character(character) = key
            && character.eq_ignore_ascii_case("r")
        {
            self.refresh_run_evidence();
            return true;
        }
        if focus == PanelFocus::Right
            && self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Timeline && run.timeline_more)
            && *key == WinitKey::Named(NamedKey::PageDown)
        {
            self.load_more_run_timeline();
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Reply)
            && let WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) = key
        {
            let delta = if *key == WinitKey::Named(NamedKey::ArrowRight) {
                1
            } else {
                -1
            };
            self.select_run_reply_turn(delta);
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && self
                .panels
                .run_evidence
                .as_ref()
                .is_some_and(|run| run.view == panels::RunView::Changes)
            && let WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) = key
        {
            let delta = if *key == WinitKey::Named(NamedKey::ArrowRight) {
                1
            } else {
                -1
            };
            self.switch_run_worktree(delta);
            return true;
        }
        if focus == PanelFocus::Right
            && self.panels.run_evidence.is_some()
            && self.panels.content_mode() == RightMode::Activity
            && *key == WinitKey::Named(NamedKey::Enter)
        {
            return true;
        }
        let WinitKey::Named(named) = key else {
            return false;
        };
        let (rows, page) = match focus {
            PanelFocus::Sidebar => (self.panels.navigator_len(), 4),
            PanelFocus::Right => match self.panels.content_mode() {
                RightMode::Changes => (self.panels.changes_rows(), 4),
                RightMode::Files => (self.panels.files.row_count(), 8),
                RightMode::Activity => (self.panels.list_len(), 4),
            },
        };
        let mut used = true;
        let mut delta = 0i64;
        match named {
            NamedKey::Space if focus == PanelFocus::Right && self.panels.run_evidence.is_some() => {
                self.toggle_selected_run_pin();
            }
            NamedKey::Delete
                if focus == PanelFocus::Right && self.panels.run_evidence.is_some() =>
            {
                self.preview_selected_run_prune();
            }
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
            NamedKey::Escape if focus == PanelFocus::Right && self.close_agent_changes() => {}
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
                if self.panels.content_mode() == RightMode::Changes {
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
                PanelFocus::Right => match self.panels.content_mode() {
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
            match (focus, self.panels.content_mode()) {
                (PanelFocus::Sidebar, _) => {
                    self.panels.sidebar_sel = move_to(self.panels.sidebar_sel)
                }
                (_, RightMode::Changes) => {
                    let from = self.panels.selected;
                    self.panels.selected = move_to(from);
                    self.panels.diff_first = 0;
                    if self.panels.selected != from {
                        self.panels.review.file_changed();
                    }
                    if self.panels.run_evidence.is_some() {
                        self.remember_selected_run_target();
                    }
                }
                (_, RightMode::Activity) if self.panels.run_evidence.is_some() => {
                    self.panels.selected = move_to(self.panels.selected);
                    self.remember_selected_run_target();
                }
                (_, RightMode::Files) => {
                    self.panels.files.selected = move_to(self.panels.files.selected)
                }
                (_, RightMode::Activity) => {
                    self.panels.act_sel = move_to(self.panels.act_sel);
                    if let Some(rect) = geometry.right_panel {
                        let layout = right_layout(rect, RightMode::Activity, rows);
                        self.panels.act_first = act_keep_visible(
                            &self.panels.act_items(),
                            self.panels.act_first,
                            self.panels.act_sel,
                            layout.list[3],
                        );
                    }
                }
            }
        }
        if (focus == PanelFocus::Sidebar || self.panels.focus == Some(PanelFocus::Sidebar))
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
}

/// Why a request meant for one run of an agent is not sent: the name is now another run's, or
/// nothing.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::app) enum RunMismatch<'a> {
    Another(&'a str),
    NotRunning(&'a str),
}

impl std::fmt::Display for RunMismatch<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Another(agent) => write!(
                f,
                "{agent} is now working on another run. Open that run to ask it for a change."
            ),
            Self::NotRunning(agent) => write!(
                f,
                "{agent} is not running this work now. Start it again to ask it for a change."
            ),
        }
    }
}
