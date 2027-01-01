use super::*;
use crate::app::field_editor::{Line, LineKey};
use crate::app::text_edit::TextEditState;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Search,
    Bindings,
    Options,
    Hex,
    Value,
}

impl Input {
    fn limit(self) -> usize {
        match self {
            Self::Search => 120,
            Self::Bindings | Self::Options => 60,
            Self::Hex => 7,
            Self::Value => 1024,
        }
    }
}

impl SettingsSheet {
    pub(in crate::app) fn focused_line(&self) -> Option<Line<'_>> {
        self.input_line(self.input()?)
    }

    fn input(&self) -> Option<Input> {
        if self.recording.is_some() {
            return None;
        }
        match &self.popup {
            Some(Popup::Select { .. }) => Some(Input::Options),
            Some(Popup::Color { .. }) if self.focus == Target::Hex => Some(Input::Hex),
            Some(_) => None,
            None if self.editing.is_some() => Some(Input::Value),
            None if self.focus == Target::BindingFilter => Some(Input::Bindings),
            None if self.focus == Target::Search => Some(Input::Search),
            None => None,
        }
    }

    fn input_line(&self, input: Input) -> Option<Line<'_>> {
        let (text, edit) = match input {
            Input::Search => (&self.query, &self.query_edit),
            Input::Bindings => (&self.binding_filter, &self.binding_edit),
            Input::Options => match &self.popup {
                Some(Popup::Select { filter, .. }) => (filter, &self.popup_edit),
                _ => return None,
            },
            Input::Hex => match &self.popup {
                Some(Popup::Color { hex, .. }) => (hex, &self.popup_edit),
                _ => return None,
            },
            Input::Value => (&self.editing.as_ref()?.1, &self.value_edit),
        };
        Some(Line {
            text,
            edit,
            preedit: Some(""),
        })
    }

    fn input_parts(&mut self, input: Input) -> Option<(&mut String, &mut TextEditState)> {
        Some(match (input, &mut self.popup) {
            (Input::Search, _) => (&mut self.query, &mut self.query_edit),
            (Input::Bindings, _) => (&mut self.binding_filter, &mut self.binding_edit),
            (Input::Options, Some(Popup::Select { filter, .. })) => (filter, &mut self.popup_edit),
            (Input::Hex, Some(Popup::Color { hex, .. })) => (hex, &mut self.popup_edit),
            (Input::Value, _) => (&mut self.editing.as_mut()?.1, &mut self.value_edit),
            _ => return None,
        })
    }
}

impl App {
    pub(in crate::app) fn settings_input_edit_key(&mut self, key: &WinitKey) -> bool {
        let Some(sheet) = &self.settings_sheet else {
            return false;
        };
        let Some(input) = sheet.input() else {
            return false;
        };
        let selected = sheet.input_line(input).and_then(Line::selected);
        let Some(edit) = self.line_key(key, selected) else {
            return false;
        };
        match edit {
            LineKey::Paste(text) => self.settings_text(&text),
            LineKey::Edit(command) => {
                let mut changed = false;
                if let Some(sheet) = &mut self.settings_sheet {
                    sheet.keyboard_focus = true;
                    if let Some((text, editor)) = sheet.input_parts(input) {
                        changed = editor.with_editor(text, false, input.limit(), |field| {
                            let before = field.text().to_owned();
                            field.apply(command);
                            field.text() != before
                        });
                    }
                }
                self.settings_input_changed(input, changed);
            }
            LineKey::Consumed => {}
        }
        true
    }

    pub(in crate::app) fn settings_text(&mut self, text: &str) {
        let Some(input) = self.settings_sheet.as_ref().and_then(SettingsSheet::input) else {
            return;
        };
        let Some(mut clean) = self.field_text(text).filter(|s| !s.is_empty()) else {
            return;
        };
        let Some((text, editor)) = self
            .settings_sheet
            .as_mut()
            .and_then(|s| s.input_parts(input))
        else {
            return;
        };
        if input == Input::Hex {
            let range = editor.selection(text).unwrap_or_else(|| {
                let caret = editor.caret(text);
                caret..caret
            });
            if range.start == 0 && !clean.starts_with('#') && (range.end > 0 || text.is_empty()) {
                clean.insert(0, '#');
            }
        }
        if !editor.insert(text, &clean, input.limit()) {
            let why = if input == Input::Value {
                "A value here holds at most 1024 bytes"
            } else {
                crate::app::cx::NOT_ADDED
            };
            return self.failed("Not added", why);
        }
        self.settings_input_changed(input, true);
    }

    fn settings_input_changed(&mut self, input: Input, changed: bool) {
        if changed && let Some(sheet) = &mut self.settings_sheet {
            if matches!(input, Input::Search | Input::Bindings) {
                sheet.scroll = 0;
                sheet.scroll_px = 0.0;
            }
            if input == Input::Options
                && let Some(Popup::Select { highlight, .. }) = &mut sheet.popup
            {
                *highlight = 0;
            }
            if input == Input::Search {
                self.settings_search();
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn settings_point_field(&mut self, hit: &Hit, x: f32) -> bool {
        let Some(sheet) = &mut self.settings_sheet else {
            return false;
        };
        if sheet.recording.is_some()
            || sheet
                .editing
                .as_ref()
                .is_some_and(|(key, _)| !matches!(&hit.target, Target::Text(k) if k == key))
        {
            return false;
        }
        let (input, left, right) = match hit.target {
            Target::Search => (Input::Search, 28.0, 6.0),
            Target::BindingFilter => (Input::Bindings, 14.0, 14.0),
            Target::Hex => (Input::Hex, 10.0, 6.0),
            Target::Text(ref k) if sheet.editing.as_ref().is_some_and(|(key, _)| key == k) => {
                (Input::Value, 12.0, 12.0)
            }
            Target::OptionFilter => (Input::Options, 10.0, 10.0),
            _ => return false,
        };
        let Some(mut line) = sheet.input_line(input) else {
            return false;
        };
        line.preedit = (sheet.input() == Some(input)).then_some(&self.preedit);
        let [l, y, w, h] = hit.rect;
        let at = line.hit([l + left, y, (w - left - right).max(0.0), h], 13.0, x);
        let extend = self.modifiers.shift_key();
        if input != Input::Options {
            sheet.focus = hit.target.clone();
        }
        if let Some((text, editor)) = sheet.input_parts(input) {
            editor.with_editor(text, false, input.limit(), |e| e.point(at, false, extend));
        }
        true
    }
}
