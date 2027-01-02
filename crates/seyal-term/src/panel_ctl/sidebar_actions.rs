use super::*;

impl App {
    pub(in crate::app) fn finish_workspace_menu(&mut self, choice: Option<usize>) {
        let menu = self.panels.workspace_menu.take();
        self.set_overlay(Overlay::None);
        if let Some(menu) = menu
            && let Some(action) = choice.and_then(|i| menu.actions.get(i)).copied()
        {
            self.apply_sidebar_action(&action, menu.target, menu.run_id);
        }
        self.sync();
    }

    /// Does what a row menu's item says. Right-click and ⌘K both end here (`row_menu.rs`).
    pub(in crate::app) fn apply_sidebar_action(
        &mut self,
        action: &super::panels::SidebarMenuAction,
        target: NavigationTarget,
        run_id: Option<String>,
    ) {
        use super::panels::SidebarMenuAction::*;
        {
            match (action, target) {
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
                (ConfigureRecovery, NavigationTarget::Pane(id)) => {
                    self.run_core_row_item("pane", &id, "resume.recovery")
                }
                (GoToAgent, NavigationTarget::Agent(key)) => self.run_core_row_item(
                    "agent",
                    key.strip_prefix("agent:").unwrap_or(&key),
                    "agent.focus",
                ),
                (PassToAgent | RenameAgent | InterruptAgent, NavigationTarget::Agent(key)) => {
                    let action = match action {
                        PassToAgent => "agent.handover",
                        RenameAgent => "agent.rename",
                        _ => "agent.interrupt",
                    };
                    self.run_core_row_item(
                        "agent",
                        key.strip_prefix("agent:").unwrap_or(&key),
                        action,
                    )
                }
                (StopAgent, NavigationTarget::Agent(key)) => self.run_core_row_item(
                    "agent",
                    key.strip_prefix("agent:").unwrap_or(&key),
                    "agent.close",
                ),
                (ShowAgentChanges, NavigationTarget::Agent(key)) => self.open_agent_changes(&key),
                (ShowAgentRun, NavigationTarget::Agent(_)) => {
                    if let Some(id) = run_id {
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
    }
}
