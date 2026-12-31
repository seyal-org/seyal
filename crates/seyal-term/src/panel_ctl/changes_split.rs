//! What a press, a key and a screen reader do in the Changes list and in the head of an open
//! file.

use super::super::panels::{
    ChangesHit, changes_hit, changes_items, changes_keep_file, changes_node, changes_order,
    changes_strip, panel_layout,
};
use super::super::scene::Point;
use super::*;

impl App {
    /// Fills the panel with changed file `index`, from its first line.
    pub(in crate::app) fn open_changed_file(&mut self, index: usize) {
        if index >= self.panels.changes.files.len() {
            return;
        }
        if index != self.panels.selected {
            self.panels.review.file_changed();
        }
        self.panels.selected = index;
        self.panels.file_open = true;
        self.panels.diff_first = 0;
        let path = self.panels.changes.files[index].path.clone();
        self.announce(format!("File {path}"));
        self.force_dirty = true;
    }

    /// Back to the list, at the scroll and row it was left at.
    pub(in crate::app) fn close_changed_file(&mut self) -> bool {
        if self.panels.shown_file().is_none() || self.panels.changes.files.len() < 2 {
            return false;
        }
        self.panels.file_open = false;
        self.panels.review.file_changed();
        self.force_dirty = true;
        let Some(rect) = self.geometry().right_panel else {
            return true;
        };
        let height = panel_layout(rect, &self.panels).list[3];
        let p = &mut self.panels;
        p.first = changes_keep_file(
            &changes_items(&p.changes.files),
            p.first,
            p.selected,
            height,
        );
        true
    }

    /// The previous or next file, in the order the list has them.
    pub(in crate::app) fn step_changed_file(&mut self, forward: bool) {
        let order = changes_order(&changes_items(&self.panels.changes.files));
        let Some(at) = order.iter().position(|&i| i == self.panels.selected) else {
            return;
        };
        let to = if forward {
            (at + 1).min(order.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        if to != at {
            self.open_changed_file(order[to]);
        }
    }

    fn changes_act(&mut self, hit: ChangesHit) {
        match hit {
            ChangesHit::File(index) => self.open_changed_file(index),
            ChangesHit::Back => {
                self.close_changed_file();
            }
            ChangesHit::Prev => self.step_changed_file(false),
            ChangesHit::Next => self.step_changed_file(true),
            ChangesHit::Expand => self.review_open_view(),
            ChangesHit::OpenPane => self.open_selected_diff(),
        }
    }

    /// A press on the list or the head of the open file.
    pub(in crate::app) fn changes_click(&mut self, layout: &RightLayout, point: Point) -> bool {
        let Some(hit) = changes_hit(layout, &self.panels, point) else {
            return false;
        };
        self.changes_act(hit);
        true
    }

    pub(in crate::app) fn changes_accessible_click(&mut self, node: u64) -> bool {
        let Some(hit) = changes_node(node) else {
            return false;
        };
        if self.geometry().right_panel.is_none() || !self.panels.split_changes() {
            return false;
        }
        self.panels.focus = Some(PanelFocus::Right);
        self.changes_act(hit);
        self.sync();
        true
    }

    /// A key in the list or an open file, with the keyboard in the panel. True when taken.
    pub(super) fn changes_key(&mut self, key: &WinitKey) -> bool {
        if !self.panels.split_changes() || self.panels.review.listed() {
            return false;
        }
        let Some(rect) = self.geometry().right_panel else {
            return false;
        };
        let open = self.panels.shown_file().is_some();
        let layout = panel_layout(rect, &self.panels);
        let taken = match key {
            WinitKey::Character(c) if self.panels.keyboard_focus && !self.chord_held() => {
                match c.to_ascii_lowercase().as_str() {
                    "o" => self.open_selected_diff(),
                    "[" if open => self.step_changed_file(false),
                    "]" if open => self.step_changed_file(true),
                    _ => return false,
                }
                true
            }
            WinitKey::Named(NamedKey::Enter | NamedKey::ArrowRight) if !open => {
                self.open_changed_file(self.panels.selected);
                true
            }
            WinitKey::Named(NamedKey::Enter) => true,
            WinitKey::Named(NamedKey::Escape | NamedKey::ArrowLeft) => self.close_changed_file(),
            WinitKey::Named(
                named @ (NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::PageUp
                | NamedKey::PageDown
                | NamedKey::Home
                | NamedKey::End),
            ) => {
                let by: i64 = match named {
                    NamedKey::ArrowUp => -1,
                    NamedKey::ArrowDown => 1,
                    NamedKey::PageUp => -10,
                    NamedKey::PageDown => 10,
                    NamedKey::Home => i64::MIN / 2,
                    _ => i64::MAX / 2,
                };
                if open {
                    let at = (self.panels.diff_first as i64).saturating_add(by).max(0);
                    self.panels.diff_first = at as usize;
                    self.clamp_panel_scroll();
                } else {
                    self.move_in_list(by, layout.list[3]);
                }
                true
            }
            _ => false,
        };
        if taken {
            self.panels.keyboard_focus = self.panels.focus.is_some();
            self.force_dirty = true;
            self.sync();
        }
        taken
    }

    fn move_in_list(&mut self, by: i64, height: f32) {
        let items = changes_items(&self.panels.changes.files);
        let order = changes_order(&items);
        let at = order
            .iter()
            .position(|&i| i == self.panels.selected)
            .unwrap_or(0);
        let to = (at as i64)
            .saturating_add(by)
            .clamp(0, order.len() as i64 - 1) as usize;
        if order[to] != self.panels.selected {
            self.panels.selected = order[to];
            self.panels.diff_first = 0;
            self.panels.review.file_changed();
        }
        self.panels.first = changes_keep_file(&items, self.panels.first, order[to], height);
        let path = self.panels.changes.files[order[to]].path.clone();
        self.announce(path);
    }

    /// The wheel over the list moves it by rows, and the row Enter would open stays one that
    /// shows.
    pub(super) fn changes_wheel(&mut self, lines: i32, point: Point) -> bool {
        let Some(rect) = self.geometry().right_panel else {
            return false;
        };
        let layout = panel_layout(rect, &self.panels);
        if !self.panels.split_changes() || !super::super::scene::contains(layout.list, point) {
            return false;
        }
        let items = changes_items(&self.panels.changes.files);
        let strip = changes_strip(&items);
        let height = layout.list[3];
        let first = (strip.first(self.panels.first, height) as i64 + i64::from(lines))
            .clamp(0, strip.most(height) as i64) as usize;
        self.panels.first = first;
        if self.panels.focus == Some(PanelFocus::Right) {
            let shown = changes_order(&items[strip.visible(first, height)]);
            if !shown.contains(&self.panels.selected)
                && let Some(&near) = if lines > 0 {
                    shown.first()
                } else {
                    shown.last()
                }
            {
                self.panels.selected = near;
                self.panels.diff_first = 0;
                self.panels.review.file_changed();
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}

#[cfg(test)]
#[path = "../app/changes_split_tests.rs"]
mod tests;
