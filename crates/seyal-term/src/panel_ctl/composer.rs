//! The box a comment is written in, under its lines: opening it, what keys, the input method,
//! the clipboard and the pointer do in it, and sending what it holds to Core. While it has the
//! keys nothing typed reaches a terminal or runs a pane command.

use super::*;
use crate::app::form_pointer::click_unit;
use crate::app::keyboard::KeyInput;
use crate::app::keys;
use crate::app::panels::review_composer::{Composer, Control, LINE, Place};
use crate::app::panels::{CardHit, panel_layout, review_card, review_model};
use crate::app::review_flow::Reply;
use crate::app::scene::{Point, Rect, contains};
use crate::app::text_edit::{
    EditCommand, EditLayout, Platform, Unit, alt_shortcut, edit_command,
};
use std::ops::Range;
use std::time::Instant;
use winit::event::MouseScrollDelta;
use winit::keyboard::ModifiersState;

/// Drafts kept for checkouts that are not on screen.
const MAX_DRAFTS: usize = 32;

/// A held press in the box's text.
#[derive(Debug)]
pub(in crate::app) struct TextDrag {
    unit: Unit,
    /// What the press selected: the drag keeps it.
    first: Range<usize>,
}

#[derive(Default)]
pub(in crate::app) struct ComposerPointer {
    drag: Option<TextDrag>,
    /// A held press in the sheet's message.
    pub(super) sheet_drag: bool,
    last_click: Option<(Instant, Point, u8)>,
    /// The part of a line the wheel has moved over the box and not yet scrolled.
    wheel: f32,
}

/// What a key does while the box has the keys.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Take {
    Edit(EditCommand),
    Submit,
    Close,
    Tab(bool),
    Activate,
    Newline,
    Type(String),
    /// Taken so that it does nothing elsewhere.
    Swallow,
    /// A window command that may run as ever.
    Pass,
}

/// The one place that says which keys are the box's: every editing key of the platform, typing,
/// Enter, Escape, Tab and the send chord, before any window or pane command.
pub(in crate::app) fn composer_takes(
    mac: bool,
    mods: ModifiersState,
    key: &WinitKey,
    base: Option<keys::Key>,
    text: Option<&str>,
    in_text: bool,
) -> Take {
    let platform = if mac { Platform::Mac } else { Platform::Linux };
    let chord = if mac {
        mods.super_key()
    } else {
        mods.control_key()
    };
    match key {
        WinitKey::Named(NamedKey::Enter) if chord => return Take::Submit,
        WinitKey::Named(NamedKey::Escape) => return Take::Close,
        WinitKey::Named(NamedKey::Tab) if !mods.control_key() && !mods.super_key() => {
            return Take::Tab(mods.shift_key());
        }
        _ => {}
    }
    // The terminal's own copy chord copies the box's text while the box has the keys.
    if !mac
        && mods.control_key()
        && mods.shift_key()
        && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("c"))
    {
        return Take::Edit(EditCommand::Copy);
    }
    if let Some(command) = edit_command(key, mods, true, platform) {
        return if in_text {
            Take::Edit(command)
        } else {
            Take::Swallow
        };
    }
    use keys::Command as C;
    let window =
        base.and_then(|base| keys::command(mac, crate::app::commands::mods_of(mods), base));
    if matches!(
        window,
        Some(
            C::NewTab
                | C::NewWorkspace
                | C::TabAt(_)
                | C::NextTab
                | C::PreviousTab
                | C::ToggleFullscreen
                | C::FontLarger
                | C::FontSmaller
                | C::FontReset
                | C::OpenSettings
        )
    ) {
        return Take::Pass;
    }
    // AltGr arrives as Control with Alt and types a character.
    let shortcut = mods.super_key()
        || (mods.control_key() && !mods.alt_key())
        || alt_shortcut(mods, platform);
    match key {
        WinitKey::Named(NamedKey::Enter | NamedKey::Space) if !in_text => Take::Activate,
        WinitKey::Named(NamedKey::Enter) => Take::Newline,
        WinitKey::Named(NamedKey::Space) if !shortcut => Take::Type(" ".into()),
        WinitKey::Character(c) if !shortcut && in_text => {
            Take::Type(text.map_or_else(|| c.to_string(), str::to_owned))
        }
        _ => Take::Swallow,
    }
}

impl App {
    /// The file whose diff is on screen for the box to sit in.
    fn composer_surface(&self) -> Option<(bool, String)> {
        if self.overlay == Overlay::ReviewView {
            return Some((true, review_model_path(&self.panels)?));
        }
        if self.overlay != Overlay::None
            || self.geometry().right_panel.is_none()
            || !self.panels.review_here()
            || self.panels.review.listed()
            || (self.panels.split_changes() && self.panels.shown_file().is_none())
        {
            return None;
        }
        Some((false, self.panels.selected_file()?.path.clone()))
    }

    /// The box is on screen, in the wide view (`true`) or the side panel.
    fn composer_shown(&self) -> Option<bool> {
        let composer = self.panels.review.composer.as_ref().filter(|c| c.open)?;
        let (view, path) = self.composer_surface()?;
        (composer.place.file() == path).then_some(view)
    }

    /// The box or the Send sheet has the keys.
    pub(in crate::app) fn composer_focused(&self) -> bool {
        self.sheet_shown()
            || self
                .panels
                .review
                .composer
                .as_ref()
                .is_some_and(|c| c.focused)
                && self.composer_shown().is_some()
    }

    /// The row the box is in and how far its card starts in.
    fn composer_row(&self) -> Option<(Rect, f32)> {
        use review_model::Row;
        if self.composer_shown()? {
            let layout = self.review_view_layout();
            let rows = self.view_rows();
            let strip = crate::app::panels::review_view::strip(&self.panels, &rows, &layout);
            let first = strip.first(self.panels.review.view.first, layout.height());
            let at = strip
                .visible(first, layout.height())
                .find(|&i| rows[i] == Row::Compose)?;
            return Some((
                layout.place(&strip, first, at),
                crate::app::panels::review_view::COMMENT_INSET,
            ));
        }
        let layout = panel_layout(self.geometry().right_panel?, &self.panels);
        let (area, rows, strip) = self.panels.panel_rows(&layout);
        let first = strip.first(self.panels.diff_first, area[3]);
        let at = strip
            .visible(first, area[3])
            .find(|&i| rows[i] == Row::Compose)?;
        let row = [
            area[0],
            area[1] + strip.offset(first, at),
            area[2],
            strip.height(at),
        ];
        Some((row, crate::app::panels::REVIEW_PANEL_INSET))
    }

    /// The box's parts where it is drawn.
    pub(in crate::app) fn composer_parts(
        &self,
    ) -> Option<crate::app::panels::review_composer::Parts> {
        let (row, inset) = self.composer_row()?;
        let composer = self.panels.review.composer.as_ref()?;
        Some(review_card::box_parts(
            row,
            inset,
            composer,
            &self.panels.review.preedit,
        ))
    }

    /// Scrolls so that the whole box shows, with the lines above it.
    fn composer_scroll_to(&mut self) {
        use review_model::Row;
        let Some(view) = self.composer_shown() else {
            return;
        };
        if view {
            let rows = self.view_rows();
            if let Some(at) = rows.iter().position(|r| *r == Row::Compose) {
                self.view_show_row(&rows, at.saturating_sub(1));
                self.view_show_row(&rows, at);
            }
        } else if let Some(rect) = self.geometry().right_panel {
            let (area, rows, strip) = self.panels.panel_rows(&panel_layout(rect, &self.panels));
            if let Some(at) = rows.iter().position(|r| *r == Row::Compose) {
                let first = strip.first(self.panels.diff_first, area[3]);
                let first = strip.show(first, at.saturating_sub(1), area[3]);
                self.panels.diff_first = strip.show(first, at, area[3]);
            }
        }
    }

    /// Opens the box for `place`, holding `text` when it is new. A draft that was never added is
    /// not dropped: it comes back instead, to be added or cancelled.
    pub(in crate::app) fn open_composer(&mut self, place: Place, text: &str) {
        let listed =
            |app: &Self, file: &str| app.panels.changes.files.iter().any(|f| f.path == file);
        let draft = self
            .panels
            .review
            .composer
            .as_ref()
            .filter(|c| !c.editor.text().trim().is_empty() || c.busy)
            .map(|c| (c.place.same(&place), c.place.file().to_owned()));
        let mut say = None;
        match draft {
            Some((true, _)) => {}
            Some((false, file)) if listed(self, &file) => {
                say = Some("Add or cancel your unfinished comment first");
                self.composer_go_to(&file);
            }
            // The file it was for is gone: its text comes along.
            Some((false, _)) => {
                if let Some(composer) = self.panels.review.composer.as_mut() {
                    composer.place = place;
                }
            }
            None => self.panels.review.composer = Some(Composer::new(place, text)),
        }
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        composer.open = true;
        composer.focused = true;
        composer.control = Control::Text;
        let title = composer.title();
        self.panels.review.status = None;
        if self.overlay == Overlay::None {
            self.panels.focus = Some(PanelFocus::Right);
        }
        match say {
            Some(words) => self.review_status(words),
            None => self.announce(title),
        }
        self.composer_scroll_to();
        self.force_dirty = true;
        self.sync();
    }

    fn composer_go_to(&mut self, file: &str) {
        let Some(index) = self
            .panels
            .changes
            .files
            .iter()
            .position(|f| f.path == file)
        else {
            return;
        };
        if self.overlay == Overlay::ReviewView {
            self.view_select_file(index);
        } else {
            self.open_changed_file(index);
        }
    }

    /// Closes the box; what was typed waits for its place.
    pub(in crate::app) fn composer_close(&mut self) {
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        composer.open = false;
        composer.focused = false;
        if composer.editor.text().trim().is_empty() && !composer.busy {
            self.panels.review.composer = None;
        } else {
            self.announce("Draft kept".to_owned());
        }
        self.composer_done();
    }

    fn composer_cancel(&mut self) {
        self.panels.review.composer = None;
        self.composer_done();
    }

    fn composer_done(&mut self) {
        self.composer_pointer.drag = None;
        self.panels.review.preedit.clear();
        self.panels.review.select = None;
        self.panels.review.view.anchor = None;
        self.force_dirty = true;
        self.sync();
    }

    pub(in crate::app) fn composer_submit(&mut self) {
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        if composer.busy {
            return;
        }
        let text = composer.editor.text().to_owned();
        if text.trim().is_empty() {
            composer.error = Some("Write a comment first".into());
            self.announce("Error. Write a comment first".to_owned());
            self.force_dirty = true;
            return;
        }
        let (method, mut params) = match &composer.place {
            Place::New { params, .. } => ("review.comment", params.clone()),
            Place::Edit { id, .. } => {
                let mut params = serde_json::Map::new();
                params.insert("path".into(), json!(self.panels.review.repo));
                params.insert("id".into(), json!(id));
                ("review.edit", params)
            }
        };
        params.insert("text".into(), json!(text));
        composer.busy = true;
        composer.error = None;
        let ticket = self.panels.review.next_ticket();
        self.panels.review.form_ticket = ticket;
        let repo = self.panels.review.repo.clone();
        self.force_dirty = true;
        self.review_call(method, Value::Object(params), move |value| {
            Reply::Composer {
                ticket,
                repo,
                value,
            }
        });
    }

    /// Core's answer to what the box sent.
    pub(in crate::app) fn composer_answered(
        &mut self,
        ticket: u64,
        repo: &str,
        failure: Option<String>,
    ) {
        let current = ticket == self.panels.review.form_ticket && repo == self.panels.review.repo;
        let composer = self.panels.review.composer.as_mut().filter(|c| c.busy);
        match (current, composer, failure) {
            (true, Some(composer), Some(message)) => {
                composer.busy = false;
                composer.error = Some(message.clone());
                self.announce(format!("Error. {message}"));
            }
            (true, Some(_), None) => self.composer_cancel(),
            (_, _, Some(message)) => self.failed("Comment not saved", &message),
            _ => {}
        }
        self.force_dirty = true;
        self.review_refresh();
    }

    /// The box kept for another checkout, set aside and brought back with it.
    pub(in crate::app) fn composer_change_checkout(&mut self, repo: &str) {
        let left = self.panels.review.repo.clone();
        if let Some(mut composer) = self.panels.review.composer.take()
            && !composer.editor.text().trim().is_empty()
        {
            composer.focused = false;
            composer.busy = false;
            self.composer_drafts.retain(|(r, _)| *r != left);
            self.composer_drafts.push((left, composer));
            if self.composer_drafts.len() > MAX_DRAFTS {
                self.composer_drafts.remove(0);
            }
        }
        if let Some(at) = self.composer_drafts.iter().position(|(r, _)| r == repo) {
            self.panels.review.composer = Some(self.composer_drafts.remove(at).1);
        }
    }

    // ------------------------------------------------------------- keys

    /// A key while the box has the keys. False when it is not the box's.
    pub(in crate::app) fn composer_key(
        &mut self,
        input: &KeyInput,
        base: Option<keys::Key>,
    ) -> bool {
        if !self.composer_focused() {
            return false;
        }
        // Over the box, the sheet has the keys.
        let sheet = self.sheet_shown();
        let control = match self.panels.review.composer.as_ref() {
            _ if sheet => Control::Text,
            Some(composer) => composer.control,
            None => return false,
        };
        let in_text = match self.panels.review.sheet.as_ref().filter(|_| sheet) {
            Some(held) => held.focus == crate::app::panels::review_sheet::Focus::Message,
            None => control == Control::Text,
        };
        let take = composer_takes(
            cfg!(target_os = "macos"),
            self.modifiers,
            &input.logical,
            base,
            input.text.as_deref(),
            in_text,
        );
        if sheet {
            if take == Take::Pass {
                return false;
            }
            self.sheet_take(take, &input.logical);
            self.force_dirty = true;
            self.sync();
            return true;
        }
        match take {
            Take::Pass => return false,
            Take::Swallow => {}
            Take::Close => self.composer_close(),
            Take::Submit => self.composer_submit(),
            Take::Tab(back) => {
                let order = [Control::Text, Control::Cancel, Control::Add];
                let at = order.iter().position(|c| *c == control).unwrap_or(0);
                let step = if back { 2 } else { 1 };
                if let Some(composer) = self.panels.review.composer.as_mut() {
                    composer.control = order[(at + step) % 3];
                    let words = match composer.control {
                        Control::Text => "Comment text",
                        Control::Cancel => "Cancel",
                        Control::Add => composer.submit_label(),
                    };
                    self.announce(words.to_owned());
                }
            }
            Take::Activate => match control {
                Control::Cancel => self.composer_cancel(),
                _ => self.composer_submit(),
            },
            Take::Newline => self.composer_insert("\n"),
            Take::Type(text) => self.composer_insert(&text),
            Take::Edit(command) => self.composer_edit(command),
        }
        self.composer_typed();
        true
    }

    /// Keeps the caret in view after a change.
    fn composer_typed(&mut self) {
        self.composer_scroll_to();
        self.force_dirty = true;
        self.sync();
    }

    /// Typed, committed or pasted text, as it is or not at all.
    pub(in crate::app) fn composer_insert(&mut self, text: &str) {
        let Some(composer) = self.panels.review.composer.as_mut().filter(|c| !c.busy) else {
            return;
        };
        composer.control = Control::Text;
        if composer.editor.insert(text) {
            composer.error = None;
        } else if !composer.editor.fits(text) {
            composer.error = Some("That is more than a comment can hold".into());
        }
    }

    pub(in crate::app) fn composer_text(&mut self, text: &str) {
        self.panels.review.preedit.clear();
        if self.sheet_shown() {
            self.sheet_insert(text);
            self.force_dirty = true;
            return self.sync();
        }
        self.composer_insert(text);
        self.composer_typed();
    }

    pub(in crate::app) fn composer_paste(&mut self) {
        if self.sheet_shown() {
            self.sheet_edit(EditCommand::Paste);
            self.force_dirty = true;
            return self.sync();
        }
        if let Some(text) = self.clipboard_text() {
            self.composer_insert(&text);
            self.composer_typed();
        }
    }

    /// The box's selected text, for the Copy menu item.
    pub(in crate::app) fn composer_selection(&self) -> Option<String> {
        if self.sheet_shown() {
            let held = self.panels.review.sheet.as_ref()?;
            return held.message.selected_text().map(str::to_owned);
        }
        let composer = self.panels.review.composer.as_ref()?;
        composer.editor.selected_text().map(str::to_owned)
    }

    /// The wrapped lines, for a command that goes by what is seen.
    fn composer_layout(&self) -> Option<EditLayout> {
        let parts = self.composer_parts()?;
        let composer = self.panels.review.composer.as_ref()?;
        Some(composer.layout(parts.text[2], "").0)
    }

    pub(in crate::app) fn composer_edit(&mut self, command: EditCommand) {
        match command {
            EditCommand::Paste => return self.composer_paste(),
            EditCommand::Copy | EditCommand::Cut => {
                let Some(text) = self.composer_selection() else {
                    return;
                };
                if !self.put_clipboard(&text) || command == EditCommand::Copy {
                    return;
                }
            }
            _ => {}
        }
        let layout = self.composer_layout();
        if let Some(composer) = self.panels.review.composer.as_mut().filter(|c| !c.busy) {
            let changed = match &layout {
                Some(layout) => composer.editor.apply_in(command, layout),
                None => composer.editor.apply(command),
            };
            if changed {
                composer.error = None;
            }
        }
    }

    // ------------------------------------------------------------ mouse

    /// The byte of the box's text at `pointer`, held to the lines that show on a press.
    fn composer_byte(&self, pointer: Point, press: bool) -> Option<(usize, bool)> {
        let parts = self.composer_parts()?;
        let composer = self.panels.review.composer.as_ref()?;
        let (layout, first) = composer.layout(parts.text[2], "");
        let mut y = pointer[1] - parts.text[1];
        if press {
            y = y.clamp(0.0, layout.page_rows as f32 * layout.line_height - 1.0);
        }
        Some(layout.byte_at(
            pointer[0] - parts.text[0],
            y + first as f32 * layout.line_height,
        ))
    }

    /// A press anywhere: true when it was the box's. Elsewhere the box gives up the keys and
    /// keeps what it holds.
    pub(in crate::app) fn composer_press(&mut self) -> bool {
        if self.sheet_press() {
            return true;
        }
        let pointer = self.logical_pointer();
        let parts = self.composer_parts().filter(|p| contains(p.card, pointer));
        let Some(parts) = parts else {
            if let Some(composer) = self.panels.review.composer.as_mut()
                && composer.focused
            {
                composer.focused = false;
                self.panels.review.preedit.clear();
                self.force_dirty = true;
            }
            return false;
        };
        if self.overlay == Overlay::None {
            self.panels.focus = Some(PanelFocus::Right);
            self.panels.keyboard_focus = false;
        }
        if let Some(composer) = self.panels.review.composer.as_mut() {
            composer.focused = true;
        }
        if contains(parts.cancel, pointer) {
            self.composer_cancel();
        } else if contains(parts.add, pointer) {
            self.composer_submit();
        } else if contains(parts.area, pointer)
            && let Some((byte, upstream)) = self.composer_byte(pointer, true)
        {
            let unit = click_unit(&mut self.composer_pointer.last_click, pointer);
            let shift = self.modifiers.shift_key();
            if let Some(composer) = self.panels.review.composer.as_mut() {
                composer.control = Control::Text;
                let first = if unit == Unit::Char {
                    composer.editor.point(byte, upstream, shift);
                    let anchor = composer.editor.anchor();
                    anchor..anchor
                } else {
                    let first = composer.editor.unit_range(byte, unit);
                    composer.editor.drag(byte, unit, first.clone());
                    first
                };
                self.composer_pointer.drag = Some(TextDrag { unit, first });
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The pointer moved with the button held in the text. False when no such drag is on.
    pub(in crate::app) fn composer_drag(&mut self) -> bool {
        if self.sheet_drag() {
            return true;
        }
        let Some(drag) = self.composer_pointer.drag.as_ref() else {
            return false;
        };
        let (unit, first) = (drag.unit, drag.first.clone());
        let Some((byte, upstream)) = self.composer_byte(self.logical_pointer(), false) else {
            self.composer_pointer.drag = None;
            return false;
        };
        if let Some(composer) = self.panels.review.composer.as_mut() {
            if unit == Unit::Char {
                composer.editor.point(byte, upstream, true);
            } else {
                composer.editor.drag(byte, unit, first);
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    pub(in crate::app) fn composer_release(&mut self) {
        self.composer_pointer.drag = None;
        self.composer_pointer.sheet_drag = false;
    }

    /// The wheel over a box whose text overflows scrolls that text by lines, the caret left
    /// where it is. False elsewhere, and past an end, where the diff may scroll.
    pub(in crate::app) fn composer_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        // The Send sheet is over the box.
        if self.sheet_shown() {
            return false;
        }
        let pointer = self.logical_pointer();
        let Some(parts) = self.composer_parts().filter(|p| contains(p.area, pointer)) else {
            return false;
        };
        let travel = self.wheel_points(delta, LINE);
        let Some(composer) = self.panels.review.composer.as_ref() else {
            return false;
        };
        let (layout, first) = composer.layout(parts.text[2], &self.panels.review.preedit);
        let most = layout.line_count().saturating_sub(layout.page_rows);
        if most == 0 || (travel < 0.0 && first == 0) || (travel > 0.0 && first == most) {
            self.composer_pointer.wheel = 0.0;
            return false;
        }
        self.composer_pointer.wheel += travel;
        let steps = (self.composer_pointer.wheel / LINE).trunc();
        if steps != 0.0 {
            self.composer_pointer.wheel -= steps * LINE;
            let to = (first as isize + steps as isize).clamp(0, most as isize);
            composer.window.set(to as usize);
            composer.browsing.set(Some(composer.place_of_caret()));
            self.force_dirty = true;
            self.sync();
        }
        true
    }

    /// Whether `pointer` is over the box's text, for the pointer's shape.
    pub(in crate::app) fn over_composer_text(&self, pointer: Point) -> bool {
        self.composer_parts()
            .is_some_and(|p| contains(p.area, pointer))
    }

    /// A press on a comment's button that the box takes the place of.
    pub(in crate::app) fn composer_card(&mut self, hit: CardHit) {
        match hit {
            CardHit::Cancel => self.composer_cancel(),
            CardHit::Add => self.composer_submit(),
            CardHit::Text | CardHit::Box => {
                if let Some(composer) = self.panels.review.composer.as_mut() {
                    composer.focused = true;
                    composer.control = Control::Text;
                    self.force_dirty = true;
                }
            }
            _ => {}
        }
    }
}

fn review_model_path(state: &crate::app::panels::PanelsState) -> Option<String> {
    crate::app::panels::review_view::shown_path(state)
}

#[cfg(test)]
#[path = "../app/composer_tests.rs"]
mod tests;
