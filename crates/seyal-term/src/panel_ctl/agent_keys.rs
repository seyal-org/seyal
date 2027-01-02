//! Keyboard traversal between the sidebar's tabs and agents.
use super::*;
use winit::keyboard::{Key, NamedKey};

impl App {
    /// Whether the pointer or the keys are in the Agents list: its rows then stay where they are.
    pub(in crate::app) fn agent_list_held(&self) -> bool {
        if self.panels.focus == Some(PanelFocus::Sidebar) && self.panels.agent_keyboard.is_some() {
            return true;
        }
        let Some(sidebar) = self.geometry().left_panel else {
            return false;
        };
        let point = self.logical_pointer();
        contains(sidebar, point)
            && contains(self.panels.sidebar_view(sidebar).agents.section, point)
    }

    pub(in crate::app) fn panel_key(&mut self, key: &Key) -> bool {
        if self.agent_row_key(key) {
            return true;
        }
        if self.panels.focus == Some(PanelFocus::Sidebar)
            && self.panels.agent_keyboard.is_some()
            && let Key::Named(named) = key
        {
            if matches!(
                named,
                NamedKey::ArrowUp
                    | NamedKey::ArrowDown
                    | NamedKey::Home
                    | NamedKey::End
                    | NamedKey::PageUp
                    | NamedKey::PageDown
            ) {
                // The agent is gone or no longer a row: the tab selection is shown again.
                self.panels.agent_keyboard = None;
            } else if !matches!(named, NamedKey::Escape | NamedKey::Tab) {
                // Nothing may act on the tab selection while an agent is highlighted.
                return true;
            }
        }
        self.panel_key_other(key)
    }

    fn agent_row_key(&mut self, key: &Key) -> bool {
        if self.panels.focus != Some(PanelFocus::Sidebar) || !self.panel_unobstructed() {
            self.panels.agent_keyboard = None;
            return false;
        }
        let context = matches!(key, Key::Named(NamedKey::ContextMenu))
            || (matches!(key, Key::Named(NamedKey::F10)) && self.modifiers.shift_key());
        let activation = matches!(key, Key::Named(NamedKey::Enter)) || context;
        let was_on_agent = self.panels.agent_keyboard.is_some();
        let Some(sidebar) = self.geometry().left_panel else {
            self.panels.agent_keyboard = None;
            return was_on_agent && activation;
        };
        let layout = self.panels.sidebar_view(sidebar).agents;
        let items = self.panels.agent_rows();
        if layout.visible == 0 || items.is_empty() {
            if !was_on_agent || !activation {
                self.panels.agent_keyboard = None;
            }
            return was_on_agent && activation;
        }
        let current = self
            .panels
            .agent_keyboard
            .as_ref()
            .and_then(|selected| items.iter().position(|&i| self.panels.selects(selected, i)));
        if activation && was_on_agent && current.is_none() {
            return true;
        }
        if context && let Some(at) = current {
            // The fold row has no menu of its own.
            if let Some(index) = items[at].agent() {
                let name = &self.panels.activity.agents[index].name;
                self.sidebar_menu_for_target(NavigationTarget::Agent(format!("agent:{name}")));
            }
            return true;
        }
        let tabs = if self.panels.tabs_titlebar {
            0
        } else {
            self.panels.navigator_len()
        };
        let pos = match (key, current) {
            (Key::Named(NamedKey::ArrowDown), Some(at)) => (at + 1).min(items.len() - 1),
            (Key::Named(NamedKey::ArrowUp), Some(at)) if at > 0 => at - 1,
            (Key::Named(NamedKey::ArrowUp), Some(0)) if tabs == 0 => 0,
            (Key::Named(NamedKey::ArrowUp), Some(0)) => {
                self.panels.agent_keyboard = None;
                self.panels.sidebar_sel = tabs - 1;
                let view = self.panels.sidebar_view(sidebar);
                self.panels.keep_sidebar_visible(tabs - 1, view.visible);
                self.force_dirty = true;
                self.sync();
                return true;
            }
            (Key::Named(NamedKey::Home), Some(_)) => 0,
            (Key::Named(NamedKey::End), Some(_)) => items.len() - 1,
            (Key::Named(NamedKey::Enter), Some(at)) => {
                let item = items[at];
                self.panels.agent_keyboard = None;
                self.activate_agent_item(item);
                self.force_dirty = true;
                self.sync();
                return true;
            }
            (Key::Named(NamedKey::ArrowDown), None)
                if tabs == 0 || self.panels.sidebar_sel >= tabs - 1 =>
            {
                0
            }
            _ => {
                if matches!(
                    key,
                    Key::Named(
                        NamedKey::Escape | NamedKey::Tab | NamedKey::PageUp | NamedKey::PageDown
                    )
                ) {
                    self.panels.agent_keyboard = None;
                }
                return false;
            }
        };
        self.panels.agent_keyboard = Some(self.panels.selection_of(items[pos]));
        self.panels.agents_first =
            super::panels::keep_visible(layout.first, pos, layout.visible, items.len());
        self.panels.keyboard_focus = true;
        self.force_dirty = true;
        self.sync();
        true
    }
}
