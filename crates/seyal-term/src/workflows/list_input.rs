//! Keys, typing, the pointer and the wheel while the workflows list is up. The search field is
//! the shared editor; nothing here reaches a pane.

use super::list_draw::{Hit, Layout};
use super::{
    list::{Menu, Phase},
    *,
};
use crate::app::field_editor::LineKey;
use winit::{event::MouseScrollDelta, keyboard::NamedKey};

const QUERY_MAX: usize = 256;

impl App {
    /// A key while the list is up. False: not ours (the caller closes on Esc).
    pub(in crate::app) fn workflows_key(&mut self, key: &WinitKey, text: Option<&str>) -> bool {
        let named = match key {
            WinitKey::Named(named) => Some(*named),
            _ => None,
        };
        if self.workflows.form.is_some() {
            return self.workflows_form_key(key, text);
        }
        if self.workflows.save.is_some() {
            return self.workflows_save_key(key, text);
        }
        if self.workflows.starting() && named != Some(NamedKey::Escape) {
            // A run is on its way: nothing is edited, and Return cannot start it twice.
            return true;
        }
        if let Some(menu) = &self.workflows.menu {
            let (item, selected) = (menu.item, menu.selected);
            let count = self
                .workflows
                .items
                .get(item)
                .map_or(0, |item| row_menu::choices(item).len());
            match named {
                Some(NamedKey::Escape) => self.workflows.menu = None,
                Some(NamedKey::ArrowDown) if count > 0 => {
                    self.workflows_menu_move((selected + 1) % count);
                }
                Some(NamedKey::ArrowUp) if count > 0 => {
                    self.workflows_menu_move((selected + count - 1) % count);
                }
                Some(NamedKey::Enter) => {
                    let choice = self
                        .workflows
                        .items
                        .get(item)
                        .and_then(|it| row_menu::choices(it).get(selected).map(|c| c.0));
                    if let Some(choice) = choice {
                        self.workflows_choose(item, choice);
                    }
                }
                _ => {}
            }
            return true;
        }
        if named == Some(NamedKey::Escape) {
            self.close_workflows();
            return true;
        }
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        if primary
            && self.workflows.undo.is_some()
            && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("z"))
            && !self.modifiers.shift_key()
        {
            self.workflows_undo();
            return true;
        }
        if primary
            && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("n"))
            && !self.modifiers.shift_key()
        {
            self.workflows_new();
            return true;
        }
        if self.is_actions_key(key) {
            if !self.workflows.items.is_empty() && !self.workflows.busy() {
                self.workflows.menu = Some(Menu {
                    item: self.workflows.selected,
                    selected: 0,
                });
            }
            return true;
        }
        let selected = self.workflows.line(&self.preedit).selected();
        if let Some(edit) = self.line_key(key, selected) {
            match edit {
                LineKey::Paste(text) => self.workflows_text(&text),
                LineKey::Edit(command) => {
                    let state = &mut self.workflows;
                    let changed =
                        state
                            .edit
                            .with_editor(&mut state.query, false, QUERY_MAX, |editor| {
                                let before = editor.text().to_owned();
                                editor.apply(command);
                                editor.text() != before
                            });
                    if changed {
                        self.workflows_changed();
                    }
                }
                LineKey::Consumed => {}
            }
            return true;
        }
        let chorded = self.modifiers.control_key() || self.modifiers.super_key();
        match key {
            WinitKey::Named(NamedKey::ArrowDown) => self.workflows_step(1),
            WinitKey::Named(NamedKey::ArrowUp) => self.workflows_step(-1),
            WinitKey::Named(NamedKey::Enter) => {
                let at = self.workflows.selected;
                if self.workflows.phase == Phase::Ready || !self.workflows.items.is_empty() {
                    self.workflows_activate(at);
                } else if matches!(self.workflows.phase, Phase::Failed(_)) {
                    self.workflows_list();
                }
            }
            WinitKey::Character(_) | WinitKey::Named(NamedKey::Space) if !chorded => {
                if let Some(text) = text {
                    self.workflows_text(text);
                }
            }
            _ => return false,
        }
        true
    }

    fn workflows_menu_move(&mut self, to: usize) {
        if let Some(menu) = &mut self.workflows.menu {
            menu.selected = to;
        }
    }

    fn workflows_step(&mut self, by: isize) {
        let count = self.workflows.items.len();
        if count == 0 {
            return;
        }
        self.workflows.selected =
            (self.workflows.selected as isize + by).rem_euclid(count as isize) as usize;
        self.workflows.message = None;
        self.workflows_fit();
    }

    /// Typed or pasted text, into the search field as one line.
    pub(in crate::app) fn workflows_text(&mut self, text: &str) {
        if self.workflows.form.is_some() {
            return self.workflows_form_text(text);
        }
        if self.workflows.save.is_some() {
            return self.workflows_save_text(text);
        }
        if self.workflows.menu.is_some() || self.workflows.starting() {
            return;
        }
        let Ok(line) = form::field_line(text) else {
            return;
        };
        let state = &mut self.workflows;
        if !line.is_empty() && state.edit.insert(&mut state.query, &line, QUERY_MAX) {
            self.workflows_changed();
        }
    }

    /// What is typed changed: ask Core for what fits it.
    fn workflows_changed(&mut self) {
        self.workflows.selected = 0;
        self.workflows.first = 0;
        self.workflows.message = None;
        self.workflows_list();
    }

    /// A press while the list is up.
    pub(in crate::app) fn workflows_click(&mut self) {
        if self.workflows.form.is_some() {
            return self.workflows_form_click();
        }
        if self.workflows.save.is_some() {
            return self.workflows_save_click();
        }
        let point = self.logical_pointer();
        let layout = Layout::for_app(self);
        if !scene::contains(layout.card, point) {
            self.close_workflows();
            return;
        }
        match layout.hit(point) {
            Some(Hit::Undo) => self.workflows_undo(),
            Some(Hit::New) => self.workflows_new(),
            Some(Hit::Menu(index)) => {
                if let Some(menu) = &self.workflows.menu {
                    let item = menu.item;
                    let choice = self
                        .workflows
                        .items
                        .get(item)
                        .and_then(|it| row_menu::choices(it).get(index).map(|c| c.0));
                    if let Some(choice) = choice {
                        self.workflows_choose(item, choice);
                    }
                }
            }
            Some(Hit::Row(index))
                if self.workflows.menu.is_none()
                    && self.workflows.form.is_none()
                    && self.workflows.save.is_none() =>
            {
                self.workflows.selected = index;
                self.workflows_activate(index);
            }
            _ => {
                if scene::contains(layout.field, point) {
                    let rect = [
                        layout.field[0] + 36.0,
                        layout.field[1],
                        (layout.field[2] - 48.0).max(0.0),
                        layout.field[3],
                    ];
                    let at = self.workflows.line(&self.preedit).hit(rect, 13.5, point[0]);
                    let state = &mut self.workflows;
                    let extend = self.modifiers.shift_key();
                    state
                        .edit
                        .with_editor(&mut state.query, false, QUERY_MAX, |editor| {
                            editor.point(at, false, extend);
                        });
                }
            }
        }
    }

    /// The lens follows the pointer over rows.
    pub(in crate::app) fn workflows_hover(&mut self) {
        let layout = Layout::for_app(self);
        match layout.hit(self.logical_pointer()) {
            Some(Hit::Row(index))
                if self.workflows.menu.is_none() && self.workflows.form.is_none() =>
            {
                if self.workflows.selected != index {
                    self.workflows.selected = index;
                    self.force_dirty = true;
                }
            }
            Some(Hit::Menu(index)) => {
                if let Some(menu) = &mut self.workflows.menu
                    && menu.selected != index
                {
                    menu.selected = index;
                    self.force_dirty = true;
                }
            }
            _ => {}
        }
    }

    pub(in crate::app) fn workflows_wheel(&mut self, delta: MouseScrollDelta) {
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y.round() as isize,
            MouseScrollDelta::PixelDelta(p) => {
                -(p.y / f64::from(kit::ROW_TWO_LINE)).round() as isize
            }
        };
        if self.workflows.form.is_some() {
            return self.workflows_form_scroll(lines);
        }
        if lines == 0 || self.workflows.menu.is_some() || self.workflows.save.is_some() {
            return;
        }
        let total = model::lines(&self.workflows.items).len();
        let shown = Layout::for_app(self).shown();
        let last = total.saturating_sub(shown.max(1));
        self.workflows.first =
            (self.workflows.first as isize + lines).clamp(0, last as isize) as usize;
    }
}
