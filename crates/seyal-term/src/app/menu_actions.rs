//! What the macOS menu bar does inside the window: every item runs something the window already
//! does (see `menu_model.rs`), on the UI thread, from a `UserEvent`.

use super::menu_model::{AgentState, MenuAction, MenuState, StatusAgent, StatusState, safe_label};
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
            keep_awake: self.keep_awake,
        }
    }

    /// What the menu-bar icon's menu shows. Names come from outside, so each is made safe.
    pub(super) fn status_state(&self) -> StatusState {
        let workspace_name = |id: &str| {
            self.last_layout["model"]["workspaces"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|w| w["id"] == id)
                .and_then(|w| w["name"].as_str())
                .unwrap_or("")
                .to_owned()
        };
        let agents = self
            .agents
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|agent| {
                let id = agent["agent"].as_str()?;
                let state = AgentState::parse(agent["state"].as_str().unwrap_or(""));
                let place = agent["workspace"].as_str().map(&workspace_name);
                Some(StatusAgent::new(id, place.as_deref().unwrap_or(""), state))
            })
            .collect();
        StatusState {
            agents,
            latest_notices: self
                .notices
                .recent()
                .take(3)
                .map(|n| safe_label(&n.text))
                .collect(),
            notices: self.notices.len(),
            unseen_notices: self.notices.unseen(),
            keep_awake: self.keep_awake,
        }
    }

    /// Keeps the menu bar's enabled states in line with the window.
    pub(super) fn refresh_menu(&self) {
        if !macos_menu::ready() {
            return;
        }
        macos_menu::update(&self.menu_state());
        macos_status::update(self.status_item, &self.status_state());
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
            MenuAction::RaiseWindow => self.raise_window(),
            MenuAction::JumpToAgent(agent) => {
                self.raise_window();
                self.set_overlay(Overlay::None);
                self.action("agent.focus", json!({"agent":agent}));
            }
            MenuAction::ToggleKeepAwake => {
                match self.rt.call("power.keep_awake", json!({})) {
                    Ok(v) => self.keep_awake = v["on"].as_bool(),
                    Err(e) => self.fail(&e.code, &e.message),
                }
                macos_menu::invalidate();
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Brings the window back from the Dock, another Space or behind other apps.
    fn raise_window(&self) {
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.set_minimized(false);
            window.focus_window();
        }
    }

    /// Reads whether Keep Mac Awake is on (Core says when it is not available here).
    pub(super) fn read_keep_awake(&mut self) {
        self.keep_awake = self
            .rt
            .call("power.status", json!({}))
            .ok()
            .filter(|v| v["supported"] != false)
            .and_then(|v| v["on"].as_bool());
    }
}
