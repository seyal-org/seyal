//! Keys, typing and the pointer on the save form. Text goes through the shared editor.

use super::{
    save::{Focus, NAME_MAX, STEP_MAX, Save},
    save_draw::{Hit, Layout},
    *,
};
use crate::app::{
    field_editor::{Line, LineKey},
    text_edit::TextEditState,
};
use winit::keyboard::NamedKey;

impl Save {
    /// The text and editor of the focused field, with how long it may be.
    fn field(&mut self) -> Option<(&mut String, &mut TextEditState, usize)> {
        match self.focus {
            Focus::Name => Some((&mut self.name, &mut self.name_edit, NAME_MAX)),
            Focus::ValueName => Some((&mut self.value_name, &mut self.value_edit, 40)),
            Focus::Text(i) => {
                let step = self.steps.get_mut(i)?;
                Some((&mut step.text, &mut step.edit, STEP_MAX))
            }
            _ => None,
        }
    }

    /// Tab: the next stop, or the one before.
    fn tab(&mut self, back: bool) {
        let mut stops = vec![Focus::Name];
        for i in 0..self.steps.len() {
            stops.push(Focus::Check(i));
            stops.push(Focus::Text(i));
        }
        stops.push(Focus::ValueName);
        stops.push(Focus::Place);
        let at = stops.iter().position(|f| *f == self.focus).unwrap_or(0);
        let count = stops.len();
        self.focus = stops[if back {
            (at + count - 1) % count
        } else {
            (at + 1) % count
        }];
        if let Focus::Text(i) = self.focus {
            self.last_text = Some(i);
        }
    }
}

impl App {
    pub(in crate::app) fn workflows_save_cancel(&mut self) {
        self.workflows.save = None;
        self.force_dirty = true;
    }

    /// A key while the form is up. Always ours.
    pub(in crate::app) fn workflows_save_key(
        &mut self,
        key: &WinitKey,
        text: Option<&str>,
    ) -> bool {
        let named = match key {
            WinitKey::Named(named) => Some(*named),
            _ => None,
        };
        let shift = self.modifiers.shift_key();
        match named {
            Some(NamedKey::Escape) => {
                self.workflows_save_cancel();
                return true;
            }
            Some(NamedKey::Tab) => {
                if let Some(save) = &mut self.workflows.save {
                    save.tab(shift);
                }
                self.force_dirty = true;
                return true;
            }
            Some(NamedKey::Enter) => {
                let focus = self.workflows.save.as_ref().map(|s| s.focus);
                match focus {
                    Some(Focus::ValueName) => self.workflows_save_make_value(),
                    _ => self.workflows_save(),
                }
                return true;
            }
            _ => {}
        }
        let Some(focus) = self.workflows.save.as_ref().map(|s| s.focus) else {
            return true;
        };
        match focus {
            Focus::Check(i) => {
                if matches!(named, Some(NamedKey::Space))
                    || matches!(key, WinitKey::Character(c) if c.as_str() == " ")
                {
                    self.workflows_save_toggle(i);
                }
                return true;
            }
            Focus::Place => {
                if let Some(save) = &mut self.workflows.save {
                    match named {
                        Some(NamedKey::ArrowLeft) => save.project = false,
                        Some(NamedKey::ArrowRight) => save.project = true,
                        Some(NamedKey::Space) => save.project = !save.project,
                        _ => {}
                    }
                }
                self.force_dirty = true;
                return true;
            }
            _ => {}
        }
        let selected = {
            let Some(save) = &mut self.workflows.save else {
                return true;
            };
            let Some((value, edit, _)) = save.field() else {
                return true;
            };
            Line {
                text: value,
                edit,
                preedit: None,
            }
            .selected()
        };
        if let Some(edit) = self.line_key(key, selected) {
            match edit {
                LineKey::Paste(text) => self.workflows_save_text(&text),
                LineKey::Edit(command) => {
                    if let Some(save) = &mut self.workflows.save
                        && let Some((value, state, max)) = save.field()
                    {
                        state.with_editor(value, false, max, |editor| editor.apply(command));
                    }
                }
                LineKey::Consumed => {}
            }
            self.force_dirty = true;
            return true;
        }
        let chorded = self.modifiers.control_key() || self.modifiers.super_key();
        if matches!(
            key,
            WinitKey::Character(_) | WinitKey::Named(NamedKey::Space)
        ) && !chorded
            && let Some(text) = text
        {
            self.workflows_save_text(text);
        }
        true
    }

    /// Typed or pasted text, into the field that has focus, as one line.
    pub(in crate::app) fn workflows_save_text(&mut self, text: &str) {
        let Ok(line) = form::field_line(text) else {
            return;
        };
        let Some(save) = &mut self.workflows.save else {
            return;
        };
        let Some((value, edit, max)) = save.field() else {
            return;
        };
        if !line.is_empty() && edit.insert(value, &line, max) {
            save.wrong = None;
            self.force_dirty = true;
        }
    }

    fn workflows_save_toggle(&mut self, i: usize) {
        if let Some(save) = &mut self.workflows.save
            && let Some(step) = save.steps.get_mut(i)
        {
            step.on = !step.on;
            step.note = None;
            save.wrong = None;
        }
        self.force_dirty = true;
    }

    fn workflows_save_make_value(&mut self) {
        if let Some(save) = &mut self.workflows.save {
            match save.last_text {
                Some(i) => {
                    save.make_value(i);
                }
                None => save.wrong = Some("Select a part of a command first".into()),
            }
        }
        self.force_dirty = true;
    }

    /// A press while the form is up.
    pub(in crate::app) fn workflows_save_click(&mut self) {
        let point = self.logical_pointer();
        let Some(layout) = Layout::for_app(self) else {
            return;
        };
        if !crate::app::scene::contains(layout.card, point) {
            return self.workflows_save_cancel();
        }
        match layout.hit(point) {
            Some(Hit::Save) => self.workflows_save(),
            Some(Hit::Cancel) => self.workflows_save_cancel(),
            Some(Hit::Add) => {
                if let Some(save) = &mut self.workflows.save {
                    save.add_step();
                }
            }
            Some(Hit::MakeValue) => self.workflows_save_make_value(),
            Some(Hit::Place(project)) => {
                if let Some(save) = &mut self.workflows.save {
                    save.project = project;
                    save.focus = Focus::Place;
                }
            }
            Some(Hit::Chip(i)) => {
                if let Some(save) = &mut self.workflows.save {
                    save.cycle_kind(i);
                }
            }
            Some(Hit::Check(i)) => {
                self.workflows_save_toggle(i);
                if let Some(save) = &mut self.workflows.save {
                    save.focus = Focus::Check(i);
                }
            }
            Some(hit @ (Hit::Name | Hit::ValueName | Hit::Text(_))) => {
                let rect = layout.rect(&hit);
                let shift = self.modifiers.shift_key();
                let preedit = self.preedit.clone();
                if let Some(save) = &mut self.workflows.save {
                    save.focus = match hit {
                        Hit::Name => Focus::Name,
                        Hit::ValueName => Focus::ValueName,
                        Hit::Text(i) => {
                            save.last_text = Some(i);
                            Focus::Text(i)
                        }
                        _ => save.focus,
                    };
                    if let (Some(rect), Some((value, edit, max))) = (rect, save.field()) {
                        let inner = [rect[0] + 12.0, rect[1], (rect[2] - 24.0).max(0.0), rect[3]];
                        let at = Line {
                            text: value,
                            edit,
                            preedit: Some(&preedit),
                        }
                        .hit(inner, 13.5, point[0]);
                        edit.with_editor(value, false, max, |editor| {
                            editor.point(at, false, shift);
                        });
                    }
                }
            }
            None => {}
        }
        self.force_dirty = true;
    }
}
