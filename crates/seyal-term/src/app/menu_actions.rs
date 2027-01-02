//! What the macOS menu bar does inside the window: every item runs something the window already
//! does (see `menu_model.rs`), on the UI thread, from a `UserEvent`.

use super::menu_model::{AgentState, MenuAction, MenuState, StatusAgent, StatusState, safe_label};
use super::*;
use winit::platform::macos::ActiveEventLoopExtMacOS;

impl App {
    /// Edit > Copy: the focused pane's selection, or what the page in front can copy. It never
    /// reaches the pane behind a page.
    fn menu_can_copy(&self) -> bool {
        if self.window_tab_front() {
            return self.output_front()
                && self
                    .commands
                    .output
                    .as_ref()
                    .is_some_and(|view| view.doc().is_some());
        }
        !self.focused.is_empty()
    }

    /// Edit > Paste: the focused pane, or the text field that has the keys of the page in front.
    fn menu_can_paste(&self) -> bool {
        if self.window_tab_front() {
            return self.page_has_keys()
                && (!self.output_front()
                    || self
                        .commands
                        .output
                        .as_ref()
                        .is_some_and(|view| view.find.is_some()));
        }
        !self.focused.is_empty()
    }

    /// What the menus need to know, cheap enough to compute after every update.
    pub(super) fn menu_state(&self) -> MenuState {
        let workspaces = self.last_layout["model"]["workspaces"]
            .as_array()
            .map_or(0, Vec::len);
        let mut state = MenuState {
            edits: macos_menu::edit_labels(self.rt.restarts()),
            has_pane: !self.focused.is_empty() && !self.window_tab_front(),
            can_copy: self.menu_can_copy(),
            can_paste: self.menu_can_paste(),
            has_output: self.output_available(),
            tabs: self.shown_tabs().len(),
            workspaces,
            blocked_agents: self.blocked_agent_count(),
            notices: self.notices.len(),
            unseen_notices: self.notices.unseen(),
            keep_awake: self.keep_awake,
            ..MenuState::default()
        };
        state.shortcuts = menu_model::model(&state)
            .into_iter()
            .flat_map(|menu| menu.entries)
            .filter_map(|entry| {
                let menu_model::Entry::Item(item) = entry else {
                    return None;
                };
                let action = item.action;
                let chord = match action.key_command() {
                    Some(command) => self.command_chord(command),
                    None => {
                        let id = match action {
                            MenuAction::CloseTab => Some("tab.close"),
                            MenuAction::CloseOtherTabs => Some("tab.close_others"),
                            MenuAction::CloseWorkspace => Some("workspace.close"),
                            MenuAction::RecentlyClosed => Some("closed.list"),
                            _ => None,
                        };
                        let fixed_key = keys::window::native_menu_key(&action)
                            .map(|(mods, key)| palette_rows::chord_string(mods, key));
                        fixed_key
                            .or_else(|| {
                                self.effective_window_key(kit::MAC, None, |binding| {
                                    id.is_some_and(|id| {
                                        self.binding_matches_control(binding, id, None)
                                    })
                                })
                            })
                            .map(|chord| kit::format_chord(&chord, kit::MAC))
                    }
                };
                chord.map(|text| (action, text))
            })
            .collect();
        state
    }

    /// Agents waiting for a person: what `attention.jump` can reach.
    fn blocked_agent_count(&self) -> usize {
        self.agent_status
            .values()
            .filter(|(_, state, _)| state == "blocked")
            .count()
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
            needs_you: self.attention_count(),
            blocked_agents: self.blocked_agent_count(),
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
        // The Dock number is the bell's number.
        super::dock::show(self.attention_count());
        if !macos_menu::ready() {
            return;
        }
        macos_menu::update(&self.menu_state());
        // Off, the icon costs nothing: no state is built or compared.
        if self.status_item {
            macos_status::update(&self.status_state());
        } else {
            macos_status::remove();
        }
    }

    /// Runs the action of a chosen menu item.
    pub(super) fn run_menu_action(&mut self, el: &ActiveEventLoop, action: MenuAction) {
        match action {
            MenuAction::CloseWindow => self.window_close_requested(el),
            MenuAction::HideApp => el.hide_application(),
            MenuAction::HideOthers => el.hide_other_applications(),
            MenuAction::Quit => {
                if !self.ask_before_leaving("exit") {
                    self.revert_open_preview();
                    el.exit();
                }
            }
            other => self.apply_menu_action(other),
        }
        self.force_dirty = true;
        self.sync();
    }

    /// The actions that need nothing from the event loop (the rest are in `run_menu_action`).
    pub(super) fn apply_menu_action(&mut self, action: MenuAction) {
        // What a menu item does to the focused pane is not done while a window tab is in front.
        if self.window_tab_front()
            && !(self.output_front() && matches!(action, MenuAction::Copy))
            && matches!(
                action,
                MenuAction::Copy
                    | MenuAction::CopyOutput
                    | MenuAction::CopyCommandAndOutput
                    | MenuAction::OpenOutput
                    | MenuAction::GiveToAgent
            )
        {
            self.refused_in_page();
            return;
        }
        match action {
            MenuAction::OpenSettings => {
                self.set_overlay(Overlay::None);
                self.open_settings(None);
            }
            MenuAction::Command(command) => self.run_command(command),
            MenuAction::Palette => self.open_palette_list(""),
            MenuAction::GoToWorkspace => self.open_palette_list("workspace."),
            MenuAction::UndoEdit => self.launch_action("edit.undo".into(), json!({})),
            MenuAction::RedoEdit => self.launch_action("edit.redo".into(), json!({})),
            MenuAction::RecentlyClosed => self.open_palette_for(pick::recently_closed::LIST),
            MenuAction::Copy if self.output_front() => self.output_copy(false),
            MenuAction::Copy => self.copy_selection(&mut crate::clipboard::RealClipboard),
            MenuAction::CopyOutput => self.copy_chosen_command(command_results::Part::Output),
            MenuAction::CopyCommandAndOutput => {
                self.copy_chosen_command(command_results::Part::Both)
            }
            MenuAction::OpenOutput => self.open_chosen_output(),
            MenuAction::GiveToAgent => self.give_to_agent(),
            MenuAction::Paste => self.handle_paste(),
            MenuAction::CloseTab => {
                let tab = self.shown_tab_id().to_owned();
                self.confirm_action("tab.close", "tab", &tab);
            }
            // The others are the ordinary tabs: a window tab in front leaves them be.
            MenuAction::CloseOtherTabs if !self.window_tab_front() => {
                let tab = self.tab.clone();
                self.confirm_action("tab.close_others", "tab", &tab);
            }
            MenuAction::CloseOtherTabs => {}
            MenuAction::CloseWorkspace => {
                let workspace = self.workspace.clone();
                self.confirm_action("workspace.close", "workspace", &workspace);
            }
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
                // Core wants an explicit answer, so a repeated call cannot flip the state: ask what
                // it is now, then ask for the opposite.
                self.read_keep_awake();
                let want = self.keep_awake != Some(true);
                match self.rt.call("power.keep_awake", json!({"on": want})) {
                    Ok(v) => self.keep_awake = v["on"].as_bool(),
                    Err(e) => self.fail("power.keep_awake", &e.code, &e.message),
                }
                // A checkmark flips when it is clicked, whatever came of the click: draw what is true.
                macos_menu::invalidate();
                macos_status::invalidate();
            }
            MenuAction::Minimize => {
                if let Some(window) = &self.window {
                    window.set_minimized(true);
                }
            }
            MenuAction::CloseWindow
            | MenuAction::HideApp
            | MenuAction::HideOthers
            | MenuAction::Quit => {}
        }
    }

    /// Brings the window back from the Dock, another Space or behind other apps.
    fn raise_window(&self) {
        use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.set_minimized(false);
            window.focus_window();
        }
        // The window alone cannot bring the app forward after Hide, or from another app: unhide
        // and activate it, all windows with it.
        let me = NSRunningApplication::currentApplication();
        me.unhide();
        me.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }

    /// A `power.keep_awake` event from Core: Keep Mac Awake was turned on or off (by anyone).
    pub(super) fn apply_power_event(&mut self, event: &Value) {
        if event["kind"] == "power.keep_awake" {
            self.keep_awake = event["on"].as_bool();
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
