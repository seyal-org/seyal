//! What the macOS menu bar does inside the window: every item runs something the window already
//! does (see `menu_model.rs`), on the UI thread, from a `UserEvent`.

use super::menu_model::{MenuAction, MenuState};
use super::*;

impl App {
    /// What the menus need to know, cheap enough to compute after every update.
    pub(super) fn menu_state(&self) -> MenuState {
        let workspaces = self.last_layout["model"]["workspaces"]
            .as_array()
            .map_or(0, Vec::len);
        MenuState {
            has_pane: !self.focused.is_empty(),
            tabs: active_workspace_tabs(&self.last_layout).len(),
            workspaces,
            blocked_agents: self
                .agent_status
                .values()
                .filter(|(_, state, _)| state == "blocked")
                .count(),
            notices: self.notices.len(),
            unseen_notices: self.notices.unseen(),
        }
    }

    /// Keeps the menu bar's enabled states in line with the window.
    pub(super) fn refresh_menu(&self) {
        macos_menu::update(&self.menu_state());
    }

    /// Runs the action of a chosen menu item.
    pub(super) fn run_menu_action(&mut self, el: &ActiveEventLoop, action: MenuAction) {
        match action {
            MenuAction::OpenSettings => {
                self.set_overlay(Overlay::None);
                self.open_settings(None);
            }
            MenuAction::Command(command) => self.run_command(command),
            MenuAction::Palette => self.open_palette_list(""),
            MenuAction::GoToWorkspace => self.open_palette_list("workspace."),
            MenuAction::Copy => self.copy_selection(),
            MenuAction::Paste => self.handle_paste(),
            MenuAction::CloseTab => {
                let tab = self.tab.clone();
                self.confirm_action("tab.close", "tab", &tab);
            }
            MenuAction::CloseOtherTabs => {
                let tab = self.tab.clone();
                self.confirm_action("tab.close_others", "tab", &tab);
            }
            MenuAction::CloseWorkspace => {
                let workspace = self.workspace.clone();
                self.confirm_action("workspace.close", "workspace", &workspace);
            }
            MenuAction::CloseWindow => self.window_close_requested(el),
            MenuAction::ShowNotifications => self.show_notifications(),
            MenuAction::MarkAllRead => self.notices.mark_all_seen(),
            MenuAction::ClearAllNotices => self.notices.clear_all(),
            MenuAction::Help(page) => self.activate_link(page.url()),
        }
        self.force_dirty = true;
        self.sync();
    }
}
