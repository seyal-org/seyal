//! Editing a form's text fields: the platform's editing keys, the clipboard, and the pointer
//! (place, drag, Shift+click, double and triple click, wheel). The editor itself is
//! [`super::text_edit`]; where the text is drawn comes from the form's own layout, so a click
//! lands on what is seen.

use std::ops::Range;
use std::time::{Duration, Instant};

use super::form::{Form, FormKey, Outcome};
use super::popover::form_ui::{self, TextArea};
use super::text_edit::{EditCommand, EditLayout, Motion, Platform, Unit, edit_command};
use super::*;
use crate::clipboard::Clipboard;

/// Clicks this close in time and place count as a double or triple click.
const MULTI_CLICK: Duration = Duration::from_millis(500);
const MULTI_CLICK_SLOP: f32 = 4.0;

#[derive(Default)]
pub(super) struct FormPointer {
    drag: Option<Drag>,
    last_click: Option<(Instant, Point, u8)>,
}

struct Drag {
    field: usize,
    unit: Unit,
    /// What the press selected: a drag keeps it.
    first: Range<usize>,
}

/// What a press at `pointer` selects by: a character, on the second click in the same place the
/// word, on the third the line.
pub(crate) fn click_unit(last: &mut Option<(Instant, Point, u8)>, pointer: Point) -> Unit {
    let clicks = last
        .filter(|(when, at, _)| {
            when.elapsed() <= MULTI_CLICK
                && (at[0] - pointer[0]).abs() <= MULTI_CLICK_SLOP
                && (at[1] - pointer[1]).abs() <= MULTI_CLICK_SLOP
        })
        .map_or(1, |(.., count)| count % 3 + 1);
    *last = Some((Instant::now(), pointer, clicks));
    match clicks {
        2 => Unit::Word,
        3 => Unit::Line,
        _ => Unit::Char,
    }
}

/// Whether the focused control of `form` is a text field that keys edit.
pub(super) fn editing(form: &Form) -> bool {
    !form.busy
        && !form.on_choose
        && form
            .fields
            .get(form.focus)
            .is_some_and(|f| f.accepts_text())
}

impl App {
    /// The command `key` is for the focused text field, when it is one.
    fn form_edit_command(&self, key: &WinitKey) -> Option<EditCommand> {
        let form = self.form.as_ref().filter(|f| editing(f))?;
        let multiline = form.fields[form.focus].multiline();
        edit_command(key, self.modifiers, multiline, Platform::current())
    }

    /// Whether a shortcut belongs to the focused text field, ahead of the window's own.
    pub(crate) fn form_takes(&self, key: &WinitKey) -> bool {
        self.overlay == Overlay::Palette
            && self.chord_held()
            && self.form_edit_command(key).is_some()
    }

    /// Runs `key` as an editing key of the focused text field. False when it is not one.
    pub(crate) fn form_edit_key(&mut self, key: &WinitKey) -> bool {
        let chord = match Platform::current() {
            Platform::Mac => self.modifiers.super_key(),
            Platform::Linux => self.modifiers.control_key(),
        };
        if chord
            && *key == WinitKey::Named(NamedKey::Enter)
            && self
                .form
                .as_ref()
                .is_some_and(|f| editing(f) && f.fields[f.focus].multiline())
        {
            let outcome = self
                .form
                .as_mut()
                .map_or(Outcome::Nothing, |f| f.key(FormKey::Submit));
            self.form_outcome(outcome);
            return true;
        }
        let Some(command) = self.form_edit_command(key) else {
            return false;
        };
        self.form_edit(command);
        true
    }

    fn form_edit(&mut self, command: EditCommand) {
        let layout = self.form_focus_layout(command);
        let outcome = match command {
            EditCommand::Copy | EditCommand::Cut => {
                let Some(text) = self
                    .form
                    .as_ref()
                    .and_then(|f| f.selected_text().map(str::to_owned))
                else {
                    return;
                };
                // Nothing is cut unless the clipboard took it.
                if !self.put_clipboard(&text) || command == EditCommand::Copy {
                    return;
                }
                self.form
                    .as_mut()
                    .map_or(Outcome::Nothing, |f| f.command(command, None))
            }
            EditCommand::Paste => {
                let Some(text) = self.clipboard_text() else {
                    return;
                };
                self.form
                    .as_mut()
                    .map_or(Outcome::Nothing, |f| f.key(FormKey::Paste(text)))
            }
            EditCommand::SelectAll => self
                .form
                .as_mut()
                .map_or(Outcome::Nothing, |f| f.key(FormKey::SelectAll)),
            _ => self
                .form
                .as_mut()
                .map_or(Outcome::Nothing, |f| f.command(command, layout.as_ref())),
        };
        self.form_outcome(outcome);
    }

    /// Puts selected text on the clipboard; false, with the reason shown, when it would not.
    pub(crate) fn put_clipboard(&mut self, text: &str) -> bool {
        match crate::clipboard::RealClipboard.set_text(text) {
            Ok(()) => true,
            Err(error) => {
                self.failed("Not copied", error.to_string());
                false
            }
        }
    }

    pub(super) fn form_areas(&self) -> Vec<(usize, TextArea)> {
        let Some(form) = self.form.as_ref() else {
            return Vec::new();
        };
        let [_, _, width, height] = self.geometry().viewport;
        form_ui::text_areas(form, width, height)
    }

    /// The wrapped lines of the focused field, for a command that goes by visual lines.
    fn form_focus_layout(&self, command: EditCommand) -> Option<EditLayout> {
        use Motion as M;
        let (EditCommand::Move(motion) | EditCommand::Extend(motion) | EditCommand::Delete(motion)) =
            command
        else {
            return None;
        };
        if !matches!(
            motion,
            M::LineUp | M::LineDown | M::LineStart | M::LineEnd | M::PageUp | M::PageDown
        ) {
            return None;
        }
        let form = self.form.as_ref()?;
        let field = form
            .fields
            .get(form.focus)
            .filter(|field| field.multiline())?;
        let (_, area) = self
            .form_areas()
            .into_iter()
            .find(|(at, _)| *at == form.focus)?;
        Some(form_ui::view(field, area, true, "").0)
    }

    /// The byte of field `at` at `pointer`. A press inside the box stays on the rows that show;
    /// a drag may go past them, which scrolls.
    fn form_byte(&self, at: usize, pointer: Point, press: bool) -> Option<(usize, bool)> {
        let form = self.form.as_ref()?;
        let (_, area) = self.form_areas().into_iter().find(|(i, _)| *i == at)?;
        let field = &form.fields[at];
        let focused = form.focus == at && !form.on_choose;
        let preedit = if focused { self.preedit.as_str() } else { "" };
        let (layout, first, scroll, _) =
            form_ui::editing_view(field, area, focused, preedit, form.selected);
        let [x, y, ..] = area.rect;
        let y = if field.multiline() {
            let mut inside = pointer[1] - y;
            if press {
                inside = inside.clamp(0.0, area.rows as f32 * area.line_height - 1.0);
            }
            inside + first as f32 * area.line_height
        } else {
            area.line_height * 0.5
        };
        let (byte, upstream) = layout.byte_at(pointer[0] - x + scroll, y);
        let byte = if preedit.is_empty() {
            byte
        } else {
            let caret = field.caret();
            let selection = if form.selected {
                0..field.text.len()
            } else {
                field.selection().unwrap_or(caret..caret)
            };
            super::field_editor::composed_byte(byte, selection, preedit.len())
        };
        Some((byte, upstream))
    }

    /// A press on the text field at `at`: place the caret, extend with Shift, select a word on
    /// the second click and a line on the third.
    pub(crate) fn form_press(&mut self, at: usize, pointer: Point) {
        let inside = self
            .form_areas()
            .into_iter()
            .any(|(i, area)| i == at && contains(area.hit, pointer));
        let Some((byte, upstream)) = self.form_byte(at, pointer, true).filter(|_| inside) else {
            if let Some(form) = self.form.as_mut() {
                form.focus_field(at);
            }
            return;
        };
        let unit = click_unit(&mut self.form_pointer.last_click, pointer);
        let shift = self.modifiers.shift_key();
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let held = form.focus == at;
        let first = if unit == Unit::Char {
            form.point(at, byte, upstream, shift && held);
            // Dragging on extends from where the selection started.
            let anchor = form.fields[at].selection().map_or(byte, |r| {
                if r.start == form.fields[at].caret() {
                    r.end
                } else {
                    r.start
                }
            });
            anchor..anchor
        } else {
            let first = form.fields[at].with_editor(|e| e.unit_range(byte, unit));
            form.point_unit(at, byte, unit, first.clone());
            first
        };
        self.form_pointer.drag = Some(Drag {
            field: at,
            unit,
            first,
        });
    }

    /// The pointer moved with the button held on a text field. False when no such drag is on.
    pub(crate) fn form_drag(&mut self) -> bool {
        let Some(drag) = self.form_pointer.drag.as_ref() else {
            return false;
        };
        let (at, unit, first) = (drag.field, drag.unit, drag.first.clone());
        let open =
            self.overlay == Overlay::Palette && self.form.as_ref().is_some_and(|f| f.focus == at);
        let byte = open
            .then(|| self.form_byte(at, self.logical_pointer(), false))
            .flatten();
        let Some((byte, upstream)) = byte else {
            self.form_pointer.drag = None;
            return false;
        };
        if let Some(form) = self.form.as_mut() {
            if unit == Unit::Char {
                form.point(at, byte, upstream, true);
            } else {
                form.point_unit(at, byte, unit, first);
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    pub(crate) fn form_release(&mut self) {
        self.form_pointer.drag = None;
    }

    /// Whether `pointer` is over text the form edits, for the pointer's shape.
    pub(crate) fn over_form_text(&self, pointer: Point) -> bool {
        self.overlay == Overlay::Palette
            && self
                .form_areas()
                .into_iter()
                .any(|(_, area)| contains(area.hit, pointer))
    }

    /// The wheel over a long multiline text scrolls it by lines; the caret stays where it is.
    pub(crate) fn form_text_wheel(&mut self, travel: f32) -> bool {
        let pointer = self.logical_pointer();
        let Some((at, area)) = self
            .form_areas()
            .into_iter()
            .find(|(_, area)| area.wrap.is_some() && contains(area.hit, pointer))
        else {
            return false;
        };
        let Some(form) = self.form.as_mut() else {
            return false;
        };
        let focused = form.focus == at;
        let (layout, first, _) = form_ui::view(&form.fields[at], area, focused, "");
        let most = layout.line_count().saturating_sub(area.rows);
        if most == 0 {
            return false;
        }
        form.wheel += travel;
        let steps = (form.wheel / area.line_height).trunc();
        if steps != 0.0 {
            form.wheel -= steps * area.line_height;
            let field = &mut form.fields[at];
            let to = (first as isize + steps as isize).clamp(0, most as isize);
            field.window.set(to as usize);
            field.browsing = true;
            self.force_dirty = true;
        }
        true
    }
}
