//! Keyboard traversal between the sidebar's tabs and agents.
use super::*;
use winit::keyboard::{Key, NamedKey};

impl App {
    pub(in crate::app) fn panel_key(&mut self, key: &Key) -> bool {
        self.agent_row_key(key) || self.panel_key_other(key)
    }

    fn agent_row_key(&mut self, key: &Key) -> bool {
        if self.panels.focus != Some(PanelFocus::Sidebar) || !self.panel_unobstructed() {
            self.panels.agent_keyboard = None;
            return false;
        }
        let Some(sidebar) = self.geometry().left_panel else {
            self.panels.agent_keyboard = None;
            return false;
        };
        let layout = self.panels.sidebar_view(sidebar).agents;
        let items = &self.panels.activity.tree;
        if layout.visible == 0 || items.is_empty() {
            self.panels.agent_keyboard = None;
            return false;
        }
        let current = self.panels.agent_keyboard.as_deref().and_then(|name| {
            items
                .iter()
                .position(|&i| self.panels.activity.agents[i].name == name)
        });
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
                let item = super::panels::AgentItem(items[at]);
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
                self.panels.agent_keyboard = None;
                return false;
            }
        };
        self.panels.agent_keyboard = Some(self.panels.activity.agents[items[pos]].name.clone());
        self.panels.agents_first =
            super::panels::keep_visible(self.panels.agents_first, pos, layout.visible, items.len());
        self.panels.keyboard_focus = true;
        self.force_dirty = true;
        self.sync();
        true
    }
}
