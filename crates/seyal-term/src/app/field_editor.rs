//! Shared single-line UI over the same editor used by forms.

use super::appearance::ChromeColors;
use super::text_edit::{self, Draw, EditCommand, EditLayout, Face, Platform, TextEditState};
use super::{
    App, WinitKey,
    gpu::{UiColor, UiRect, UiScene, UiShape, UiText},
    tokens,
};

pub(super) enum LineKey {
    Edit(EditCommand),
    Paste(String),
    Consumed,
}

impl App {
    /// Translate editor shortcuts and do clipboard I/O before borrowing the field mutably.
    pub(super) fn line_key(&mut self, key: &WinitKey, selected: Option<String>) -> Option<LineKey> {
        let command = text_edit::edit_command(key, self.modifiers, false, Platform::current())?;
        Some(match command {
            EditCommand::Paste => self
                .clipboard_text()
                .map_or(LineKey::Consumed, LineKey::Paste),
            EditCommand::Copy | EditCommand::Cut => {
                if selected.is_some_and(|text| self.put_clipboard(&text))
                    && command == EditCommand::Cut
                {
                    LineKey::Edit(command)
                } else {
                    LineKey::Consumed
                }
            }
            _ => LineKey::Edit(command),
        })
    }

    pub(super) fn field_history_chord(&self, key: &WinitKey) -> bool {
        self.chord_held()
            && matches!(
                text_edit::edit_command(key, self.modifiers, false, Platform::current()),
                Some(EditCommand::Undo | EditCommand::Redo)
            )
    }

    /// Local history owns Undo and Redo before the window can act on the same chord.
    pub(super) fn field_history_key(&mut self, key: &WinitKey, leader: bool) -> bool {
        if !self.field_history_chord(key) {
            return false;
        }
        match self.overlay {
            super::Overlay::Search | super::Overlay::Sessions | super::Overlay::Workspaces => {
                return self.overlay_query_key(key, None);
            }
            super::Overlay::Palette if self.form.is_none() && self.form_prep.is_none() => {
                if self.pending_action.is_some() {
                    return self.overlay_query_key(key, None);
                }
                if self.pick.is_some() {
                    self.pick_edit_key(key);
                } else {
                    return self.palette_edit_key(key);
                }
            }
            super::Overlay::Attention
                if self.attention_focused
                    && self
                        .eligible_request()
                        .is_some_and(|r| r["kind"] == "prompt") =>
            {
                self.attention_key(key, false, leader);
            }
            _ => return false,
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A new query owns its own selection, scroll and history.
    pub(super) fn clear_overlay_query(&mut self) {
        self.query.clear();
        self.query_edit = TextEditState::default();
    }

    pub(super) fn query_line(&self, focused: bool) -> Line<'_> {
        Line {
            text: &self.query,
            edit: &self.query_edit,
            preedit: focused.then_some(&self.preedit),
        }
    }

    /// Editing for the legacy one-line prompt and the workspace, session and pane filters.
    pub(super) fn overlay_query_key(&mut self, key: &WinitKey, typed: Option<&str>) -> bool {
        if let Some(edit) = self.line_key(key, self.query_line(true).selected()) {
            match edit {
                LineKey::Paste(text) => self.overlay_query_text(&text),
                LineKey::Edit(command) => {
                    let changed = self.query_edit.with_editor(
                        &mut self.query,
                        false,
                        super::cx::HOLD_MAX,
                        |field| {
                            let before = field.text().to_owned();
                            field.apply(command);
                            field.text() != before
                        },
                    );
                    if changed {
                        self.overlay_query_changed();
                    }
                }
                LineKey::Consumed => {}
            }
        } else if !self.modifiers.control_key()
            && !self.modifiers.super_key()
            && !text_edit::alt_shortcut(self.modifiers, Platform::current())
            && let Some(text) = match key {
                WinitKey::Character(text) => Some(typed.unwrap_or(text.as_str())),
                WinitKey::Named(winit::keyboard::NamedKey::Space) => Some(" "),
                _ => None,
            }
        {
            self.overlay_query_text(text);
        } else {
            return false;
        }
        self.list_is_mine();
        self.force_dirty = true;
        self.sync();
        true
    }

    pub(super) fn overlay_query_text(&mut self, text: &str) {
        let Some(line) = self.field_text(text).filter(|line| !line.is_empty()) else {
            return;
        };
        if self
            .query_edit
            .insert(&mut self.query, &line, super::cx::HOLD_MAX)
        {
            self.overlay_query_changed();
        } else {
            self.failed("Not added", super::cx::NOT_ADDED);
        }
    }

    fn overlay_query_changed(&mut self) {
        match self.overlay {
            super::Overlay::Search => {
                self.selected = 0;
                self.refresh_search_results();
            }
            super::Overlay::Sessions | super::Overlay::Workspaces => {
                self.selected = 0;
                self.overflow_first = 0;
            }
            _ => {}
        }
    }

    pub(super) fn point_query(&mut self, point: [f32; 2]) -> bool {
        let Some((rect, size)) = self.chrome.field_hit else {
            return false;
        };
        if !super::scene::contains(rect, point) {
            return false;
        }
        let line = Line {
            text: &self.query,
            edit: &self.query_edit,
            preedit: Some(&self.preedit),
        };
        let at = line.hit(rect, size, point[0]);
        self.query_edit
            .with_editor(&mut self.query, false, super::cx::HOLD_MAX, |editor| {
                editor.point(at, false, self.modifiers.shift_key());
            });
        self.force_dirty = true;
        self.sync();
        true
    }
}

/// A composition previews the same range the eventual commit will replace.
pub(super) fn composed_text(
    text: &str,
    caret: usize,
    selection: Option<std::ops::Range<usize>>,
    preedit: &str,
) -> (String, usize) {
    let mut shown = text.to_owned();
    if preedit.is_empty() {
        return (shown, caret);
    }
    let range = selection.unwrap_or(caret..caret);
    let at = range.start + preedit.len();
    shown.replace_range(range, preedit);
    (shown, at)
}

#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    pub text: &'a str,
    pub edit: &'a TextEditState,
    /// `Some` when focused, including when there is no pending composition.
    pub preedit: Option<&'a str>,
}

impl<'a> Line<'a> {
    pub(super) fn selected(self) -> Option<String> {
        self.edit
            .selection(self.text)
            .map(|r| self.text[r].to_owned())
    }

    fn layout(self, rect: UiRect, face: Face) -> (EditLayout, usize, f32) {
        let (shown, caret) = composed_text(
            self.text,
            self.edit.caret(self.text),
            self.edit.selection(self.text),
            self.preedit.unwrap_or_default(),
        );
        let layout = EditLayout::new(&shown, None, rect[3].max(1.0), face);
        let scroll = if self.preedit.is_some() {
            layout.scroll_x(self.edit.scroll.get(), caret, rect[2])
        } else {
            0.0
        };
        (layout, caret, scroll)
    }

    pub(super) fn draw(
        self,
        scene: &mut UiScene,
        rect: UiRect,
        size: f32,
        hint: &str,
        c: ChromeColors,
    ) {
        self.draw_face(scene, rect, Face { size, mono: false }, hint, c);
    }

    pub(super) fn draw_face(
        self,
        scene: &mut UiScene,
        rect: UiRect,
        face: Face,
        hint: &str,
        c: ChromeColors,
    ) {
        self.draw_face_with_full_selection(scene, rect, face, hint, c, None);
    }

    pub(super) fn draw_face_with_full_selection(
        self,
        scene: &mut UiScene,
        rect: UiRect,
        face: Face,
        hint: &str,
        c: ChromeColors,
        full_selection: Option<UiColor>,
    ) {
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return;
        }
        let (layout, caret, scroll_x) = self.layout(rect, face);
        let focused = self.preedit.is_some();
        if focused {
            self.edit.scroll.set(scroll_x);
            scene.field_hit = Some((rect, face.size));
            let [x, _, w, h] = layout.caret_rect(caret, false);
            scene.field_caret = Some([rect[0] + (x - scroll_x).clamp(0.0, rect[2]), rect[1], w, h]);
        }
        let empty = self.text.is_empty() && self.preedit.unwrap_or_default().is_empty();
        if empty && !hint.is_empty() {
            let text = UiText {
                rect,
                size: face.size,
                mono: face.mono,
                color: c.text,
                caret: focused,
                ..Default::default()
            };
            let muted = tokens::text_tertiary(c.dark);
            if focused {
                scene.caret_and_hint(text, hint, muted);
            } else {
                scene.text(UiText {
                    text: hint.to_owned(),
                    color: muted,
                    ..text
                });
            }
            return;
        }
        let mut selection = self
            .preedit
            .filter(|s| s.is_empty())
            .and_then(|_| self.edit.selection(self.text));
        // A full selection is the active edit target until it collapses or composition starts.
        let entire_field = selection
            .as_ref()
            .is_some_and(|r| r.len() == self.text.len());
        let show_caret = focused && !entire_field;
        if entire_field && let Some(fill) = full_selection {
            scene.shape(UiShape {
                rect,
                fill,
                border_width: Some(0.0),
                radii: [3.0; 4],
                ..Default::default()
            });
            selection = None;
        }
        layout.draw(
            scene,
            &Draw {
                rect,
                clip: rect,
                first: 0,
                rows: 1,
                scroll_x,
                selection,
                caret: show_caret.then_some((caret, false)),
                color: c.text,
                wash: tokens::line_select(c.accent, c.dark),
            },
        );
    }

    /// Translate a point on the shown string back to a committed-text position.
    pub(super) fn hit(self, rect: UiRect, size: f32, x: f32) -> usize {
        self.hit_face(rect, Face { size, mono: false }, x)
    }

    pub(super) fn hit_face(self, rect: UiRect, face: Face, x: f32) -> usize {
        let (layout, _, scroll) = self.layout(rect, face);
        let (byte, _) = layout.byte_at(x - rect[0] + scroll, 0.0);
        let Some(preedit) = self.preedit.filter(|s| !s.is_empty()) else {
            return byte;
        };
        let caret = self.edit.caret(self.text);
        let range = self.edit.selection(self.text).unwrap_or(caret..caret);
        if byte <= range.start {
            byte
        } else if byte <= range.start + preedit.len() {
            range.start
        } else {
            byte - preedit.len() + range.len()
        }
    }
}
