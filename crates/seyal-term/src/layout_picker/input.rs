//! Input stays on the chooser, including while a request or the name editor is open.

use super::*;
use crate::app::field_editor::LineKey;

impl App {
    pub(in crate::app) fn layout_picker_key(&mut self, key: &WinitKey, typed: Option<&str>) {
        if *key == WinitKey::Named(NamedKey::Escape) {
            if self.layout_picker.editing.is_some() && !self.layout_picker.applying() {
                self.layout_picker.editing = None;
                self.layout_picker.message = None;
                self.preedit.clear();
            } else {
                self.close_layout_picker();
            }
            self.force_dirty = true;
            return;
        }
        if self.layout_picker.applying() || self.layout_picker.stale {
            return;
        }
        if self.layout_picker.editing.is_some() {
            if *key == WinitKey::Named(NamedKey::Enter) {
                self.commit_layout_name();
                return;
            }
            let selected = self
                .layout_picker
                .line(&self.preedit)
                .and_then(|line| line.selected());
            match self.line_key(key, selected) {
                Some(LineKey::Paste(value)) => self.layout_picker_text(&value),
                Some(LineKey::Edit(command)) => {
                    if let Some(editing) = &mut self.layout_picker.editing {
                        editing.edit.apply(&mut editing.text, command, NAME_LIMIT);
                    }
                    self.force_dirty = true;
                }
                Some(LineKey::Consumed) => {}
                None if !self.modifiers.super_key()
                    && !self.modifiers.control_key()
                    && !text_edit::alt_shortcut(self.modifiers, text_edit::Platform::current()) =>
                {
                    if let Some(text) = typed.or_else(|| key.to_text()) {
                        self.layout_picker_text(text);
                    }
                }
                None => {}
            }
            return;
        }
        let layout = card::Layout::for_app(self);
        let backward = self.modifiers.shift_key();
        let key = match key {
            WinitKey::Named(key) => *key,
            _ => return,
        };
        let focus = self.layout_picker.focus.clone().unwrap_or(Hit::Preset(0));
        match key {
            NamedKey::Tab => {
                let stops = layout.stops(&self.layout_picker);
                if !stops.is_empty() {
                    let direction = if backward { -1 } else { 1 };
                    let at = stops.iter().position(|hit| *hit == focus).unwrap_or(0);
                    self.focus_layout_control(
                        stops[(at as isize + direction).rem_euclid(stops.len() as isize) as usize]
                            .clone(),
                    );
                }
            }
            NamedKey::ArrowLeft
            | NamedKey::ArrowRight
            | NamedKey::ArrowUp
            | NamedKey::ArrowDown => {
                let saved = self
                    .layout_picker
                    .open
                    .as_ref()
                    .map_or(0, |offer| offer.saved.len());
                let target = match (focus, key) {
                    (Hit::Preset(i), NamedKey::ArrowLeft) => Hit::Preset(i.saturating_sub(1)),
                    (Hit::Preset(i), NamedKey::ArrowRight) => {
                        Hit::Preset((i + 1).min(PRESETS.len() - 1))
                    }
                    (Hit::Preset(i), NamedKey::ArrowUp) => {
                        Hit::Preset(i.saturating_sub(layout.columns))
                    }
                    (Hit::Preset(i), NamedKey::ArrowDown) if i + layout.columns < PRESETS.len() => {
                        Hit::Preset(i + layout.columns)
                    }
                    (Hit::Preset(_), NamedKey::ArrowDown) if saved > 0 => Hit::Saved(0),
                    (Hit::Preset(_), NamedKey::ArrowDown) => Hit::Save,
                    (Hit::Saved(i), NamedKey::ArrowLeft) => Hit::Saved(i.saturating_sub(1)),
                    (Hit::Saved(i), NamedKey::ArrowRight) if i + 1 < saved => Hit::Saved(i + 1),
                    (Hit::Saved(_), NamedKey::ArrowRight) => Hit::Save,
                    (Hit::Saved(_) | Hit::Save, NamedKey::ArrowUp) => {
                        Hit::Preset(PRESETS.len() - layout.columns)
                    }
                    (Hit::Save, NamedKey::ArrowLeft) if saved > 0 => Hit::Saved(saved - 1),
                    (other, _) => other,
                };
                self.focus_layout_control(target);
            }
            NamedKey::Enter if self.modifiers.alt_key() => self.apply_layout_picker(true),
            NamedKey::Enter | NamedKey::Space => self.press_layout_control(focus),
            _ => {}
        }
    }

    pub(in crate::app) fn layout_picker_text(&mut self, value: &str) {
        if !self.layout_picker.applying()
            && !self.layout_picker.stale
            && let Some(editing) = &mut self.layout_picker.editing
            && let Ok(value) = form::field_line(value)
        {
            editing.edit.insert(&mut editing.text, &value, NAME_LIMIT);
            self.force_dirty = true;
        }
    }

    pub(in crate::app) fn layout_picker_click(&mut self, point: [f32; 2]) {
        let layout = card::Layout::for_app(self);
        if let Some(hit) = layout.hit(point) {
            if hit == Hit::Field {
                let at = self
                    .layout_picker
                    .line(&self.preedit)
                    .zip(layout.field())
                    .map(|(line, field)| line.hit(field, layout.text, point[0]));
                if let Some(at) = at
                    && let Some(editing) = &mut self.layout_picker.editing
                {
                    editing
                        .edit
                        .with_editor(&mut editing.text, false, NAME_LIMIT, |editor| {
                            editor.point(at, false, self.modifiers.shift_key());
                        });
                }
                self.force_dirty = true;
                return;
            }
            if matches!(hit, Hit::Preset(_) | Hit::Saved(_)) {
                self.focus_layout_control(hit);
            } else {
                self.press_layout_control(hit);
            }
        } else if !super::super::scene::contains(layout.panel, point) {
            self.close_layout_picker();
        }
    }

    pub(in crate::app) fn layout_picker_wheel(&mut self, delta: winit::event::MouseScrollDelta) {
        let dy = self.wheel_points(delta, 30.0);
        if dy.abs() < 8.0 {
            return;
        }
        // Positive points are a scroll down, as in every other list.
        let key = if dy > 0.0 {
            NamedKey::ArrowDown
        } else {
            NamedKey::ArrowUp
        };
        self.layout_picker_key(&WinitKey::Named(key), None);
    }

    pub(super) fn focus_layout_control(&mut self, hit: Hit) {
        if self.layout_picker.applying() || self.layout_picker.stale {
            return;
        }
        self.layout_picker.focus = Some(hit.clone());
        if matches!(hit, Hit::Preset(_) | Hit::Saved(_))
            && self.layout_picker.choice.as_ref() != Some(&hit)
            && self.layout_picker.open.is_some()
        {
            self.layout_picker.choice = Some(hit);
            self.layout_picker.apply_after_preview = None;
            self.layout_picker.preview.clear();
            self.layout_picker.preview_focus = None;
            self.layout_picker.message = None;
            self.preview_layout_picker();
        }
        self.force_dirty = true;
    }

    pub(super) fn preview_layout_picker(&mut self) {
        let state = &self.layout_picker;
        if state.pending.is_some() || state.stale {
            return;
        }
        let (Some(lease), Some((choice, key))) = (&state.lease, state.choice()) else {
            return;
        };
        if let Some(words) = choice.unavailable.clone() {
            self.layout_picker.message = Some(words);
            return;
        }
        let mut params = json!({"operation":"preview", "lease":lease});
        params[key] = json!(choice.id);
        self.layout_picker
            .preview_requested
            .clone_from(&self.layout_picker.choice);
        self.layout_picker_send(ACTION, Operation::Preview, params);
    }

    pub(super) fn press_layout_control(&mut self, hit: Hit) {
        if hit == Hit::Cancel {
            self.layout_picker_key(&WinitKey::Named(NamedKey::Escape), None);
            return;
        }
        if self.layout_picker.applying() || self.layout_picker.stale {
            return;
        }
        match hit {
            Hit::Keep if self.layout_picker.editing.is_some() => self.commit_layout_name(),
            Hit::Keep => self.apply_layout_picker(false),
            Hit::NewTab => self.apply_layout_picker(true),
            Hit::Preset(_) | Hit::Saved(_) => {
                if self.layout_picker.choice.as_ref() == Some(&hit) {
                    self.apply_layout_picker(false);
                } else {
                    self.focus_layout_control(hit);
                }
            }
            Hit::Save if self.layout_picker.open.is_some() => self.edit_layout_name(None),
            Hit::Rename => {
                if let Some(name) = self.layout_picker.saved().map(|choice| choice.id.clone()) {
                    self.edit_layout_name(Some(name));
                }
            }
            Hit::Delete => {
                if let Some(lease) = &self.layout_picker.lease
                    && let Some(name) = self.layout_picker.saved().map(|choice| choice.id.clone())
                {
                    self.layout_picker_send(
                        "layout.template.delete",
                        Operation::Delete,
                        json!({"lease":lease,"name":name}),
                    );
                }
            }
            Hit::Undo => {
                if let Some(revision) = self.layout_picker.undo {
                    self.layout_picker_send(
                        "edit.undo",
                        Operation::Undo,
                        json!({"expected_revision":revision}),
                    );
                }
            }
            Hit::Earlier | Hit::Later => {
                let len = self
                    .layout_picker
                    .open
                    .as_ref()
                    .map_or(0, |offer| offer.saved.len());
                let at = match self.layout_picker.choice {
                    Some(Hit::Saved(at)) => at,
                    _ => 0,
                };
                if len > 0 {
                    let step = card::Layout::for_app(self).saved_visible.max(1);
                    let target = if hit == Hit::Later {
                        (at + step).min(len - 1)
                    } else {
                        at.saturating_sub(step)
                    };
                    self.focus_layout_control(Hit::Saved(target));
                }
            }
            Hit::Cancel | Hit::Field | Hit::Save => {}
        }
    }

    pub(super) fn apply_layout_picker(&mut self, new_tab: bool) {
        if self.input_transition.pending || self.layout_picker.stale {
            return;
        }
        if self
            .layout_picker
            .pending
            .is_some_and(|(_, op)| op == Operation::Preview)
        {
            self.layout_picker.apply_after_preview = Some(new_tab);
            return;
        }
        let ready = if new_tab {
            self.layout_picker.can_open_new_tab()
        } else {
            self.layout_picker.ready()
        };
        if !ready {
            if self.layout_picker.lease.is_none() && self.layout_picker.pending.is_none() {
                self.reload_layout_picker();
            }
            return;
        }
        let Some((choice, key)) = self.layout_picker.choice() else {
            return;
        };
        let mut params =
            json!({"operation":"apply","lease":self.layout_picker.lease,"new_tab":new_tab});
        params[key] = json!(choice.id);
        self.layout_picker_send(ACTION, Operation::Apply, params);
    }

    fn edit_layout_name(&mut self, old: Option<String>) {
        let mut text = old.clone().unwrap_or_default();
        let mut edit = text_edit::TextEditState::default();
        edit.apply(&mut text, text_edit::EditCommand::SelectAll, NAME_LIMIT);
        self.preedit.clear();
        self.layout_picker.editing = Some(Editing { old, text, edit });
        self.layout_picker.message = None;
        self.force_dirty = true;
    }

    fn commit_layout_name(&mut self) {
        let Some(editing) = &self.layout_picker.editing else {
            return;
        };
        let name = editing.text.trim();
        if name.is_empty() {
            self.layout_picker.message = Some("Enter a name for the layout.".into());
            self.force_dirty = true;
            return;
        }
        if let Some(old) = &editing.old {
            let Some(lease) = &self.layout_picker.lease else {
                return;
            };
            if old == name {
                self.layout_picker.editing = None;
                self.force_dirty = true;
                return;
            }
            self.layout_picker_send(
                ACTION,
                Operation::Rename,
                json!({"operation":"rename_saved","lease":lease,"saved":old,"name":name}),
            );
        } else {
            self.layout_picker_send(
                ACTION,
                Operation::Save,
                json!({"operation":"save","tab":self.layout_picker.tab,"name":name}),
            );
        }
    }
}
