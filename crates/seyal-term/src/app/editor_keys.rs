//! What follows from a text editor having the keys: the comment box, the Send sheet's message or
//! a form's text field. It only reads which of them it is.

use super::panels::review_composer::Control;
use super::panels::review_sheet::Focus;
use super::popover::form_ui;
use super::scene::Rect;
use super::text_edit::Platform;
use super::*;

impl App {
    /// The text editor that has the keys, by whether it takes more than one line.
    pub(super) fn editor_multiline(&self) -> Option<bool> {
        if self.composer_focused() {
            let in_text = match &self.panels.review.sheet {
                Some(sheet) if self.sheet_shown() => sheet.focus == Focus::Message,
                _ => self
                    .panels
                    .review
                    .composer
                    .as_ref()
                    .is_some_and(|c| c.control == Control::Text),
            };
            return in_text.then_some(true);
        }
        if self.overlay != Overlay::Palette || self.cx_open() {
            return None;
        }
        let form = self.form.as_ref().filter(|f| form_pointer::editing(f))?;
        Some(form.fields[form.focus].multiline())
    }

    /// Whether a held `key` is given on: to an editor as typing and editing, else as anywhere.
    pub(super) fn held_key_goes_on(&self, key: &WinitKey) -> bool {
        match self.editor_multiline() {
            Some(multiline) => {
                rules::repeats_in_text(key, self.modifiers, multiline, Platform::current())
            }
            None => rules::repeats(key, self.modifiers),
        }
    }

    /// Where the input method's candidates belong, in device pixels: the caret of the editor
    /// that has the keys, else the terminal's `cursor`.
    pub(super) fn ime_area(&self, cursor: Option<[f64; 4]>) -> Option<[f64; 4]> {
        match self.editor_caret() {
            Some(caret) => Some(caret.map(|v| f64::from(v * self.scale))),
            None => cursor,
        }
    }

    /// The caret of the editor that has the keys, after the input method's unfinished text, in
    /// points of the window. `None` when no editor has them or it is not on screen.
    fn editor_caret(&self) -> Option<Rect> {
        self.editor_multiline()?;
        // In a text area `text`, `caret` in the coordinates of a layout scrolled by `by`.
        let place = |text: Rect, caret: Rect, by: [f32; 2]| {
            let x = (text[0] + caret[0] - by[0]).clamp(text[0], text[0] + text[2]);
            let low = (text[1] + text[3] - caret[3]).max(text[1]);
            let y = (text[1] + caret[1] - by[1]).clamp(text[1], low);
            [x, y, caret[2], caret[3]]
        };
        if !self.composer_focused() {
            let form = self.form.as_ref()?;
            let (_, area) = self
                .form_areas()
                .into_iter()
                .find(|(at, _)| *at == form.focus)?;
            let field = &form.fields[form.focus];
            let (layout, first, scroll) = form_ui::view(field, area, true, &self.preedit);
            let caret = field.caret() + self.preedit.len();
            let by = [scroll, first as f32 * area.line_height];
            return Some(place(area.rect, layout.caret_rect(caret, field.upstream()), by));
        }
        let preedit = self.panels.review.preedit.as_str();
        let (text, (layout, first), caret, upstream) = match &self.panels.review.sheet {
            Some(sheet) if self.sheet_shown() => {
                let text = self.sheet_parts()?.text;
                let message = &sheet.message;
                let caret = message.caret() + preedit.len();
                let laid = sheet.layout(text[2], preedit);
                (text, laid, caret, message.upstream())
            }
            _ => {
                let text = self.composer_parts()?.text;
                let composer = self.panels.review.composer.as_ref()?;
                let caret = composer.shown(preedit).1;
                let laid = composer.layout(text[2], preedit);
                (text, laid, caret, composer.editor.upstream())
            }
        };
        let by = [0.0, first as f32 * layout.line_height];
        Some(place(text, layout.caret_rect(caret, upstream), by))
    }
}
