use super::super::*;
use super::form::{Control, FormKey, Outcome};
use super::palette_rows;
use super::{SEARCH_QUERY_BYTES, SEARCH_QUERY_CHARS};
use crate::app::text_edit::{EditCommand, Platform, alt_shortcut, edit_command};

impl App {
    /// Edits the search line with the same command map and grapheme-aware state as a form field.
    pub(crate) fn palette_edit_key(&mut self, key: &WinitKey) -> bool {
        let Some(command) = edit_command(key, self.modifiers, false, Platform::current()) else {
            return false;
        };
        let before = self.query.clone();
        match command {
            EditCommand::Paste => {
                if let Some(text) = self.clipboard_text() {
                    self.push_palette_query(&text);
                }
            }
            EditCommand::Copy | EditCommand::Cut => {
                let text = self.query_edit.with_editor(
                    &mut self.query,
                    false,
                    SEARCH_QUERY_BYTES,
                    |editor| editor.selected_text().map(str::to_owned),
                );
                if let Some(text) = text
                    && self.put_clipboard(&text)
                    && command == EditCommand::Cut
                {
                    self.query_edit
                        .apply(&mut self.query, EditCommand::Cut, SEARCH_QUERY_BYTES);
                }
            }
            command => {
                self.query_edit
                    .apply(&mut self.query, command, SEARCH_QUERY_BYTES);
            }
        }
        self.palette_query_edited(&before);
        self.force_dirty = true;
        self.sync();
        true
    }

    fn palette_query_edited(&mut self, before: &str) {
        if self.query == before || self.overlay != Overlay::Palette || self.pending_action.is_some()
        {
            return;
        }
        if self.pick.is_some() {
            self.show_pick_rows();
        } else {
            self.refilter();
        }
    }

    pub(in crate::app) fn type_palette_query(&mut self, text: &str) {
        let before = self.query.clone();
        self.push_palette_query(text);
        self.palette_query_edited(&before);
    }

    /// Whether Cmd (macOS) or Ctrl (elsewhere) is held: a shortcut, never text.
    pub(crate) fn chord_held(&self) -> bool {
        self.modifiers.super_key() || self.modifiers.control_key()
    }

    /// What the clipboard holds, for a field to take whole or refuse: bounded, one past what
    /// any field takes.
    pub(crate) fn clipboard_text(&self) -> Option<String> {
        // Tests read a stand-in, never the person's clipboard.
        #[cfg(test)]
        let text = self.fake_clipboard.clone();
        #[cfg(not(test))]
        let text = {
            use crate::clipboard::Clipboard;
            crate::clipboard::RealClipboard.get_text().ok()
        };
        text.map(|t| t.chars().take(crate::app::cx::HOLD_MAX + 1).collect())
            .filter(|t: &String| !t.trim().is_empty())
    }

    /// Feeds one key to the form. A held Cmd or Ctrl makes a shortcut: V pastes, A selects the
    /// field, and nothing types a letter.
    pub(crate) fn form_key(&mut self, key: &WinitKey) {
        // A text field takes its editing keys first (app/form_pointer.rs).
        if self.form_edit_key(key) {
            return;
        }
        let shift = self.modifiers.shift_key();
        let key = if self.chord_held() {
            match key {
                WinitKey::Character(c) if c.eq_ignore_ascii_case("v") => {
                    let Some(text) = self.clipboard_text() else {
                        return;
                    };
                    FormKey::Paste(text)
                }
                WinitKey::Character(c) if c.eq_ignore_ascii_case("a") => FormKey::SelectAll,
                WinitKey::Named(NamedKey::ArrowLeft) if cfg!(target_os = "macos") => FormKey::Home,
                WinitKey::Named(NamedKey::ArrowRight) if cfg!(target_os = "macos") => FormKey::End,
                _ => return,
            }
        } else {
            let types = !alt_shortcut(self.modifiers, Platform::current());
            match key {
                WinitKey::Named(NamedKey::Escape) => FormKey::Escape,
                WinitKey::Named(NamedKey::Enter) if self.modifiers.alt_key() => FormKey::AltEnter,
                WinitKey::Named(NamedKey::Enter) => FormKey::Enter,
                WinitKey::Named(NamedKey::Tab) if shift => FormKey::BackTab,
                WinitKey::Named(NamedKey::Tab) => FormKey::Tab,
                WinitKey::Named(NamedKey::ArrowLeft) => FormKey::Left,
                WinitKey::Named(NamedKey::ArrowRight) => FormKey::Right,
                WinitKey::Named(NamedKey::Home) => FormKey::Home,
                WinitKey::Named(NamedKey::End) => FormKey::End,
                WinitKey::Named(NamedKey::ArrowUp) => FormKey::Up,
                WinitKey::Named(NamedKey::ArrowDown) => FormKey::Down,
                WinitKey::Named(NamedKey::Backspace) => FormKey::Backspace,
                WinitKey::Named(NamedKey::Space) if types => FormKey::Space,
                WinitKey::Character(text) if types => FormKey::Text(text.to_string()),
                _ => return,
            }
        };
        let outcome = self.form.as_mut().map_or(Outcome::Nothing, |f| f.key(key));
        self.form_outcome(outcome);
    }

    /// Text for a filter or a name box: given back to add as it is, or refused whole with why.
    pub(crate) fn field_text(&mut self, text: &str) -> Option<String> {
        match form::field_line(text) {
            Ok(line) => Some(line),
            Err(why) => {
                self.failed("Not added", why);
                None
            }
        }
    }

    /// Text from an input method goes to the focused field.
    pub(crate) fn form_text(&mut self, text: &str) {
        let outcome = self
            .form
            .as_mut()
            .map_or(Outcome::Nothing, |f| f.key(FormKey::Paste(text.to_owned())));
        self.form_outcome(outcome);
    }

    /// Puts typed or pasted text in the search, as it is or not at all ([`form::field_line`]).
    /// A line that can be run (under a pill, or an ssh command line) stays whole, or is refused
    /// rather than cut. Anything else only searches, and is cut so a huge paste cannot become a
    /// huge search; nothing is then selected.
    pub(crate) fn push_palette_query(&mut self, text: &str) {
        let line = match form::field_line(text) {
            Ok(line) => line,
            Err(why) => {
                // Lines that would run are spoken of as commands.
                let runs = |l: &str| self.scopes_runs(&format!("{}{l}", self.query));
                let command = why == form::PASTE_LINE && text.lines().any(|l| runs(l.trim_start()));
                return self.failed("Not pasted", if command { form::PASTE_ONE } else { why });
            }
        };
        let selected = self.query_edit.selection(&self.query);
        let (before, after) = selected.as_ref().map_or_else(
            || {
                let caret = self.query_edit.caret(&self.query);
                (&self.query[..caret], &self.query[caret..])
            },
            |range| (&self.query[..range.start], &self.query[range.end..]),
        );
        let runs = |line: &str| self.scopes_runs(&format!("{before}{line}{after}"));
        if runs(&line) {
            let retained_bytes = self.query.len() - selected.as_ref().map_or(0, |r| r.len());
            if retained_bytes + line.len() > crate::app::cx::HOLD_MAX {
                return self.failed("Not pasted", crate::app::cx::NOT_ADDED);
            }
            self.query_edit
                .insert(&mut self.query, &line, crate::app::cx::HOLD_MAX);
        } else {
            let selected_chars = selected
                .as_ref()
                .map_or(0, |range| self.query[range.clone()].chars().count());
            let current_chars = self.query.chars().count().saturating_sub(selected_chars);
            let room = SEARCH_QUERY_CHARS.saturating_sub(current_chars);
            let bounded = line.chars().take(room).collect::<String>();
            self.query_edit
                .insert(&mut self.query, &bounded, SEARCH_QUERY_BYTES);
            // The rows then answer something shorter than what was asked: none is picked.
            if line.chars().count() > room {
                self.scopes.unselected = Some(self.query.clone());
            }
        }
    }

    /// Keys while the palette list is showing. Returns after handling.
    pub(crate) fn palette_list_key(&mut self, key: &WinitKey, leader: bool) {
        if self.pick.is_some() {
            return self.pick_key(key, leader);
        }
        if self.scopes_palette_key(key, leader) {
            return;
        }
        // While a chosen command's form loads there is no list: only Esc does anything.
        if self.form_prep.is_some() {
            if matches!(key, WinitKey::Named(NamedKey::Escape)) {
                self.set_overlay(Overlay::None);
            }
            return;
        }
        if self.is_actions_key(key) {
            self.open_row_actions();
            return;
        }
        if keyboard::key_chord(key, self.modifiers).as_deref()
            == Some(self.palette_favorite_key.as_str())
        {
            self.toggle_palette_favorite();
            return;
        }
        if self.palette_edit_key(key) {
            return;
        }
        if self.chord_held() {
            // A shortcut is never text; V pastes one line into the search.
            if matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v"))
                && let Some(text) = self.clipboard_text()
            {
                self.type_palette_query(&text);
            }
            return;
        }
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                self.pending_action = None;
                self.param_fields.clear();
                self.set_overlay(Overlay::None);
            }
            WinitKey::Named(NamedKey::Enter) => {
                self.run_palette_entry(self.selected);
            }
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.selected = palette_rows::step_selection(&self.filtered, self.selected, 1)
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                self.selected = palette_rows::step_selection(&self.filtered, self.selected, -1)
            }
            WinitKey::Named(NamedKey::Tab) => self.palette_tab(),
            // The key after the leader is a shortcut of its own, never text.
            WinitKey::Character(t) if !leader => {
                self.type_palette_query(t);
            }
            _ => {}
        }
    }

    /// Keys for the one-line name prompt that renaming a workspace, tab or pane still uses.
    pub(crate) fn param_prompt_key(&mut self, key: &WinitKey, typed: Option<&str>) {
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                self.pending_action = None;
                self.param_fields.clear();
                self.set_overlay(Overlay::None);
            }
            WinitKey::Named(NamedKey::Enter) => self.accept_param_field(),
            _ => {
                self.overlay_query_key(key, typed);
            }
        }
    }

    /// A click inside the palette overlay at `pointer`; true when it hit something.
    pub(crate) fn palette_click(&mut self, width: f32, height: f32, pointer: [f32; 2]) -> bool {
        if self.form.is_some() {
            use super::popover::FormHit;
            match super::popover::form_hit(self, width, height, pointer) {
                Some(FormHit::Back) => self.form_back(),
                Some(FormHit::Cancel) => self.form_outcome(Outcome::Cancel),
                Some(hit @ (FormHit::Run | FormHit::Also)) => {
                    if let Some(form) = self.form.as_mut() {
                        form.choose_also(hit == FormHit::Also);
                    }
                    let outcome = if self.form.as_mut().is_some_and(|f| f.validate()) {
                        Outcome::Submit
                    } else {
                        Outcome::Changed
                    };
                    self.form_outcome(outcome);
                }
                Some(FormHit::Field(at, option)) => {
                    if let Some(form) = self.form.as_mut() {
                        match option {
                            Some(o) => {
                                form.select(at, o);
                            }
                            None if matches!(form.fields[at].control, Control::Toggle) => {
                                form.toggle(at)
                            }
                            None => self.form_press(at, pointer),
                        }
                    }
                }
                Some(FormHit::Choose(at)) => self.choose_folder(at),
                Some(FormHit::Plus(at)) => {
                    if let Some(f) = self.form.as_mut() {
                        f.step(at, 1.0)
                    }
                }
                Some(FormHit::Minus(at)) => {
                    if let Some(f) = self.form.as_mut() {
                        f.step(at, -1.0)
                    }
                }
                None => return false,
            }
            self.force_dirty = true;
            return true;
        }
        if self.point_query(pointer) {
            return true;
        }
        match super::popover::palette_hit(self, width, height, pointer) {
            Some(super::popover::PaletteHit::Row(index)) => {
                self.selected = index;
                self.run_palette_entry(index);
            }
            None => return false,
        }
        self.force_dirty = true;
        true
    }
}
