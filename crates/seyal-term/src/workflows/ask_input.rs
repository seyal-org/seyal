//! Keys, typing and the pointer on the asking card. Text goes through the shared editor; a secret
//! is only ever appended to or cut back, so it never reaches an editor's undo history.

use super::{
    ask::{Field, Kind, VALUE_MAX},
    ask_draw::{Hit, Layout},
    *,
};
use crate::app::field_editor::{Line, LineKey};
use winit::keyboard::NamedKey;

impl App {
    /// A key while the card is up. Always ours.
    pub(in crate::app) fn workflows_form_key(
        &mut self,
        key: &WinitKey,
        text: Option<&str>,
    ) -> bool {
        let named = match key {
            WinitKey::Named(named) => Some(*named),
            _ => None,
        };
        let count = self.workflows.form.as_ref().map_or(0, |f| f.fields.len());
        let starting = self.workflows.starting();
        match named {
            Some(NamedKey::Escape) => {
                // Back to the list; what was typed, a secret included, is dropped. A run that
                // is on its way is not: its answer comes to a notice.
                self.workflows.form = None;
                if !starting {
                    self.workflows.pending = None;
                }
                self.force_dirty = true;
                return true;
            }
            _ if starting => return true,
            Some(NamedKey::PageDown) => {
                let page = self.workflows_form_page();
                self.workflows_form_scroll(page);
                return true;
            }
            Some(NamedKey::PageUp) => {
                let page = self.workflows_form_page();
                self.workflows_form_scroll(-page);
                return true;
            }
            Some(NamedKey::ArrowDown) if self.modifiers.alt_key() => {
                self.workflows_form_scroll(1);
                return true;
            }
            Some(NamedKey::ArrowUp) if self.modifiers.alt_key() => {
                self.workflows_form_scroll(-1);
                return true;
            }
            Some(NamedKey::Enter) => {
                self.workflows_form_run(self.modifiers.alt_key());
                return true;
            }
            Some(NamedKey::Tab) if count > 0 => {
                let back = self.modifiers.shift_key();
                if let Some(form) = &mut self.workflows.form {
                    form.focus = if back {
                        (form.focus + count - 1) % count
                    } else {
                        (form.focus + 1) % count
                    };
                }
                self.workflows_form_focus_visible();
                return true;
            }
            _ => {}
        }
        let Some(form) = &self.workflows.form else {
            return true;
        };
        let Some(field) = form.fields.get(form.focus) else {
            return true;
        };
        if field.kind.chosen() {
            match named {
                Some(NamedKey::ArrowLeft) => self.workflows_form_step(-1),
                Some(NamedKey::ArrowRight | NamedKey::Space) => self.workflows_form_step(1),
                _ => {}
            }
            return true;
        }
        if field.kind == Kind::Secret {
            // A secret is only ever appended to or cut back: no editor, no selection, no undo
            // history, no copy.
            match (named, key) {
                (Some(NamedKey::Backspace), _) => self.workflows_secret_back(),
                (None | Some(NamedKey::Space), WinitKey::Character(_) | WinitKey::Named(_)) => {
                    let paste = matches!(key, WinitKey::Character(c)
                        if c.eq_ignore_ascii_case("v")
                            && (self.modifiers.super_key() || self.modifiers.control_key()));
                    let chorded = self.modifiers.control_key() || self.modifiers.super_key();
                    if paste {
                        use crate::clipboard::Clipboard;
                        if let Ok(text) = crate::clipboard::RealClipboard.get_text() {
                            self.workflows_form_text(&text);
                        }
                    } else if !chorded && let Some(text) = text {
                        self.workflows_form_text(text);
                    }
                }
                _ => {}
            }
            return true;
        }
        let selected = Line {
            text: &field.value,
            edit: &field.edit,
            preedit: None,
        }
        .selected();
        if let Some(edit) = self.line_key(key, selected) {
            match edit {
                LineKey::Paste(text) => self.workflows_form_text(&text),
                LineKey::Edit(command) => {
                    if let Some(form) = &mut self.workflows.form {
                        let focus = form.focus;
                        let field = &mut form.fields[focus];
                        let changed =
                            field
                                .edit
                                .with_editor(&mut field.value, false, VALUE_MAX, |editor| {
                                    let before = editor.text().to_owned();
                                    editor.apply(command);
                                    editor.text() != before
                                });
                        if changed {
                            self.workflows_form_changed();
                        }
                    }
                }
                LineKey::Consumed => {}
            }
            return true;
        }
        let chorded = self.modifiers.control_key() || self.modifiers.super_key();
        if matches!(
            key,
            WinitKey::Character(_) | WinitKey::Named(NamedKey::Space)
        ) && !chorded
            && let Some(text) = text
        {
            self.workflows_form_text(text);
        }
        true
    }

    /// Typed or pasted text, into the field that has focus, as one line.
    pub(in crate::app) fn workflows_form_text(&mut self, text: &str) {
        if self.workflows.starting() {
            return;
        }
        let Ok(line) = form::field_line(text) else {
            return;
        };
        let Some(form) = &mut self.workflows.form else {
            return;
        };
        let focus = form.focus;
        let Some(field) = form.fields.get_mut(focus) else {
            return;
        };
        if line.is_empty() || field.kind.chosen() {
            return;
        }
        let inserted = if field.kind == Kind::Secret {
            // Appended as it is, with no editor in between.
            let room = VALUE_MAX.saturating_sub(field.value.len());
            let fits = line.len() <= room;
            if fits {
                field.value.push_str(&line);
            }
            fits
        } else {
            field.edit.insert(&mut field.value, &line, VALUE_MAX)
        };
        if inserted {
            self.workflows_form_changed();
        }
    }

    fn workflows_secret_back(&mut self) {
        if let Some(form) = &mut self.workflows.form {
            let focus = form.focus;
            if let Some(field) = form.fields.get_mut(focus) {
                field.value.pop();
            }
        }
        self.workflows_form_changed();
    }

    fn workflows_form_step(&mut self, by: isize) {
        let Some(form) = &mut self.workflows.form else {
            return;
        };
        let focus = form.focus;
        step_choice(&mut form.fields[focus], by);
        self.workflows_form_changed();
    }

    /// What is typed changed: the commands are rendered again.
    fn workflows_form_changed(&mut self) {
        if self.workflows.starting() {
            return;
        }
        if let Some(form) = &mut self.workflows.form {
            form.edited();
        }
        self.workflows_check();
        self.force_dirty = true;
    }

    /// How many lines a page of the commands box is.
    fn workflows_form_page(&self) -> isize {
        Layout::for_app(self).map_or(1, |l| l.lines.max(2) as isize - 1)
    }

    #[cfg(test)]
    pub(super) fn workflows_form_page_for_test(&self) -> isize {
        self.workflows_form_page()
    }

    /// Scrolls the commands box by `by` lines: wheel, keys, or a screen reader's press.
    pub(in crate::app) fn workflows_form_scroll(&mut self, by: isize) {
        let Some(layout) = Layout::for_app(self) else {
            return;
        };
        if let Some(form) = &mut self.workflows.form {
            if form.cols != layout.cols {
                form.cols = layout.cols;
                form.commands_moved();
            }
            // At most one box at a time, so no line is passed without having been on screen.
            let by = by.clamp(-(layout.lines as isize), layout.lines as isize);
            let most = layout.total.saturating_sub(layout.lines) as isize;
            form.scroll = (form.scroll as isize + by).clamp(0, most) as usize;
            // The person moved: a file that changed has been looked at.
            form.changed = false;
            form.looked(layout.lines);
        }
        self.force_dirty = true;
    }

    fn workflows_form_focus_visible(&mut self) {
        let Some(layout) = Layout::for_app(self) else {
            return;
        };
        if let Some(form) = &mut self.workflows.form {
            let fits = layout.fits.max(1);
            if form.focus < form.first {
                form.first = form.focus;
            } else if form.focus >= form.first + fits {
                form.first = form.focus + 1 - fits;
            }
        }
        self.force_dirty = true;
    }

    /// A press while the card is up.
    pub(in crate::app) fn workflows_form_click(&mut self) {
        if self.workflows.starting() {
            return;
        }
        let point = self.logical_pointer();
        let Some(layout) = Layout::for_app(self) else {
            return;
        };
        match layout.hit(point) {
            Some(Hit::Run) => self.workflows_form_run(false),
            Some(Hit::TypeIt) => self.workflows_form_run(true),
            Some(Hit::Choice(i, j)) => {
                if let Some(form) = &mut self.workflows.form
                    && let Some(field) = form.fields.get_mut(i)
                    && let Some(choice) = field.choices.get(j).cloned()
                {
                    field.value = choice;
                    form.focus = i;
                    self.workflows_form_changed();
                }
            }
            Some(Hit::Step(i, by)) => {
                if let Some(form) = &mut self.workflows.form {
                    form.focus = i;
                    step_choice(&mut form.fields[i], by);
                    self.workflows_form_changed();
                }
            }
            Some(Hit::Field(i)) => {
                let Some(form) = &mut self.workflows.form else {
                    return;
                };
                form.focus = i;
                let field = &mut form.fields[i];
                if field.kind == Kind::Secret {
                    return;
                }
                let control = layout.fields.iter().find(|(at, ..)| *at == i).map(|f| f.2);
                if let Some(control) = control {
                    let inner = [
                        control[0] + 14.0,
                        control[1],
                        (control[2] - 28.0).max(0.0),
                        control[3],
                    ];
                    let at = Line {
                        text: &field.value,
                        edit: &field.edit,
                        preedit: Some(&self.preedit),
                    }
                    .hit(inner, 13.5, point[0]);
                    let extend = self.modifiers.shift_key();
                    field
                        .edit
                        .with_editor(&mut field.value, false, VALUE_MAX, |editor| {
                            editor.point(at, false, extend);
                        });
                }
            }
            None => {}
        }
        self.force_dirty = true;
    }
}

fn step_choice(field: &mut Field, by: isize) {
    let count = field.choices.len() as isize;
    if count == 0 {
        return;
    }
    let at = (field.picked() as isize + by).rem_euclid(count) as usize;
    field.value = field.choices[at].clone();
}
