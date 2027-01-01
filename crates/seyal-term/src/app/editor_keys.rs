//! What follows from a text editor having the keys: the comment box, the Send sheet's message or
//! a form's text field. It only reads which of them it is.

use super::accessibility::safe_text;
use super::panels::review_composer::Control;
use super::panels::review_composer::PLACEHOLDER;
use super::panels::review_sheet::{Focus, SheetHit};
use super::panels::{CardHit, ReviewHit};
use super::popover::form_ui;
use super::scene::Rect;
use super::text_edit::Platform;
use super::*;
use accesskit::{Action, Node, NodeId, Role, TreeUpdate};

/// Node ids of the text runs of the comment box and of the sheet's message, clear of the
/// review rows' ranges. A comment or message has fewer lines than the step between them.
const A11Y_BOX_RUNS: u64 = 0x7D00_0000;
const A11Y_SHEET_RUNS: u64 = 0x7D00_2000;

impl App {
    /// The text editor that has the keys, by whether it takes more than one line.
    pub(super) fn editor_multiline(&self) -> Option<bool> {
        if self.composer_focused() {
            // The sheet has the keys from the box whether or not it can be drawn.
            let in_text = match &self.panels.review.sheet {
                Some(sheet) => sheet.focus == Focus::Message,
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
            None if self.chrome.field_caret.is_some() => {
                rules::repeats_in_text(key, self.modifiers, false, Platform::current())
            }
            None => rules::repeats(key, self.modifiers),
        }
    }

    /// Where the input method's candidates belong, in device pixels: the caret of the editor
    /// that has the keys, else the terminal's `cursor`. While the box or the sheet has the keys
    /// but is not on screen, nothing: the candidates stay where its caret last was rather than
    /// follow the terminal, which gets none of this text.
    pub(super) fn ime_area(&self, cursor: Option<[f64; 4]>) -> Option<[f64; 4]> {
        match self.editor_caret().or(self.chrome.field_caret) {
            Some(caret) => Some(caret.map(|v| f64::from(v * self.scale))),
            None if self.composer_focused() || self.overlay == Overlay::ConnectionsView => None,
            None => cursor,
        }
    }

    /// Tells the window where that is, given the terminal's cursor cell.
    pub(super) fn place_ime(&self, window: &winit::window::Window, cols: usize) {
        let cursor = self.screen.as_ref().and_then(|screen| screen.cursor);
        let cursor = cursor.map(|cursor| {
            let offset = self.cell_offsets[usize::from(cursor.y) * cols + usize::from(cursor.x)]
                .unwrap_or_default();
            [
                f64::from(f32::from(cursor.x) * self.cell.0 + offset[0]),
                f64::from(f32::from(cursor.y) * self.cell.1 + offset[1]),
                f64::from(self.cell.0.max(1.0)),
                f64::from(self.cell.1.max(1.0)),
            ]
        });
        if let Some([x, y, w, h]) = self.ime_area(cursor) {
            window.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(x, y),
                winit::dpi::PhysicalSize::new(w as u32, h as u32),
            );
        }
    }

    /// The caret of the editor that has the keys, after the input method's unfinished text, in
    /// points of the window. `None` when no editor has them or it is not on screen.
    fn editor_caret(&self) -> Option<Rect> {
        self.editor_multiline()?;
        // In a text area `text`, `caret` in the coordinates of a layout scrolled by `by`.
        let place = |text: Rect, caret: Rect, by: [f32; 2]| {
            let right = text[0] + (text[2] - caret[2]).max(0.0);
            let x = (text[0] + caret[0] - by[0]).clamp(text[0], right);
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
            let (layout, first, scroll, caret) =
                form_ui::editing_view(field, area, true, &self.preedit, form.selected);
            let by = [scroll, first as f32 * area.line_height];
            let caret = if field.multiline() {
                layout.caret_rect(caret, field.upstream())
            } else {
                layout.field_caret_rect(caret)
            };
            return Some(place(area.rect, caret, by));
        }
        let preedit = self.panels.review.preedit.as_str();
        let (text, (layout, first), caret, upstream) = match &self.panels.review.sheet {
            Some(sheet) => {
                let parts = self.sheet_parts()?;
                let text = parts.text;
                let message = &sheet.message;
                let caret = sheet.shown(preedit).1;
                let laid = sheet.layout(text[2], parts.lines, preedit);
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

    /// Makes the rows that stand for the comment box's text and the sheet's message into text
    /// inputs, with the caret and selection, and puts the reader on the one with the keys.
    pub(super) fn describe_editors(&self, tree: &mut TreeUpdate) {
        self.describe_focused_line(tree);
        let keys = self.editor_multiline().is_some() && self.composer_focused();
        let sheet = self
            .panels
            .review
            .sheet
            .as_ref()
            .filter(|_| self.sheet_shown());
        let mut runs = Vec::new();
        for (id, node) in &mut tree.nodes {
            let (label, placeholder, editor, focused, first) = match panels::review_node(id.0) {
                Some(ReviewHit::Card(CardHit::Text)) => {
                    let composer = self.panels.review.composer.as_ref();
                    let Some(c) = composer.filter(|c| c.open) else {
                        continue;
                    };
                    let error = c.error.as_ref();
                    let label =
                        error.map_or_else(|| c.title(), |e| format!("{}. Error. {e}", c.title()));
                    let focused = keys && self.panels.review.sheet.is_none();
                    (label, PLACEHOLDER, &c.editor, focused, A11Y_BOX_RUNS)
                }
                Some(ReviewHit::Sheet(SheetHit::Message)) => {
                    let Some(sheet) = sheet else { continue };
                    let label = "Message (optional)".to_owned();
                    (label, "", &sheet.message, keys, A11Y_SHEET_RUNS)
                }
                _ => continue,
            };
            let text = editor.text();
            let mut input = Node::new(Role::MultilineTextInput);
            input.set_label(safe_text(&label, 200));
            let lines: Vec<String> = text.split('\n').map(|l| safe_text(l, usize::MAX)).collect();
            input.set_value(lines.join("\n"));
            if !placeholder.is_empty() {
                input.set_placeholder(placeholder);
            }
            input.add_action(Action::Click);
            if focused {
                tree.focus = *id;
                let count = text.split('\n').count() as u64;
                let ids: Vec<NodeId> = (0..count).map(|i| NodeId(first + i)).collect();
                let (caret, selected) = (editor.caret(), editor.selection());
                a11y_text::describe(&mut input, text, caret, selected, &ids, &mut runs);
            }
            *node = input;
        }
        tree.nodes.append(&mut runs);
    }
}
