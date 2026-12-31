//! The box a comment is written in, under its lines: opening it, what keys, the input method,
//! the clipboard and the pointer do in it, and sending what it holds to Core. While it has the
//! keys nothing typed reaches a terminal or runs a pane command.

use super::*;
use crate::app::form_pointer::click_unit;
use crate::app::keyboard::KeyInput;
use crate::app::keys;
use crate::app::panels::review_composer::{Composer, Control, LINE, Place};
use crate::app::panels::{
    CardHit, DiffKind, panel_layout, review_card, review_model, review_target_side,
};
use crate::app::review_flow::Reply;
use crate::app::scene::{Point, Rect, contains};
use crate::app::text_edit::{EditCommand, EditLayout, Platform, Unit, alt_shortcut, edit_command};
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
    pub(super) wheel: f32,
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
    // Ctrl+PageUp and Ctrl+PageDown stay previous and next tab outside macOS.
    if !mac
        && mods.control_key()
        && matches!(key, WinitKey::Named(NamedKey::PageUp | NamedKey::PageDown))
    {
        return Take::Pass;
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
    let shortcut =
        mods.super_key() || (mods.control_key() && !mods.alt_key()) || alt_shortcut(mods, platform);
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
        if !self.panel_unobstructed()
            || self.geometry().right_panel.is_none()
            || !self.panels.review_here()
            || self.panels.review.listed()
            || (self.panels.split_changes() && self.panels.shown_file().is_none())
        {
            return None;
        }
        Some((false, self.panels.selected_file()?.path.clone()))
    }

    /// Nothing is in front of the side panel but, at most, a request card that has not taken
    /// the keys: the panel is drawn and pressed as ever around it.
    pub(in crate::app) fn panel_unobstructed(&self) -> bool {
        self.overlay == Overlay::None
            || (self.overlay == Overlay::Attention && !self.attention_focused)
    }

    /// `point` is on the request card, which is over everything else.
    pub(in crate::app) fn on_request_card(&self, point: Point) -> bool {
        self.overlay == Overlay::Attention && self.card_contains(point)
    }

    /// The box is on screen, in the wide view (`true`) or the side panel.
    fn composer_shown(&self) -> Option<bool> {
        let composer = self.panels.review.composer.as_ref().filter(|c| c.open)?;
        let (view, path) = self.composer_surface()?;
        (composer.place.file() == path && composer.repo == self.panels.review.repo).then_some(view)
    }

    /// The person is writing: the sheet is up, or the box has the keys. This says nothing about
    /// what happens to be drawn.
    pub(in crate::app) fn composer_owns(&self) -> bool {
        self.panels.review.sheet.is_some()
            || self
                .panels
                .review
                .composer
                .as_ref()
                .is_some_and(|c| c.open && c.focused)
    }

    /// Whether keys, pasted and composed text are the box's or the sheet's now. A dialog on top
    /// takes them for itself; a pane never does.
    pub(in crate::app) fn composer_focused(&self) -> bool {
        let closing = matches!(self.popover_transition, Some((_, false)));
        let here = closing
            || matches!(self.overlay, Overlay::None | Overlay::ReviewView)
            || (self.overlay == Overlay::Attention && !self.attention_focused);
        here && self.composer_owns()
    }

    /// The person went elsewhere: the keys go with them. The box keeps its text for its place
    /// and the sheet closes.
    pub(in crate::app) fn release_review_keys(&mut self) {
        if self.panels.review.sheet.is_some() {
            self.sheet_close();
        }
        let repo = self.panels.review.repo.clone();
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        if !composer.focused {
            return;
        }
        composer.focused = false;
        self.composer_pointer.drag = None;
        self.panels.review.preedit.clear();
        // Held through a change of checkout: now it goes back to its own.
        if composer.repo != repo
            && let Some(composer) = self.panels.review.composer.take()
        {
            self.composer_keep(composer);
            if let Some(at) = self.composer_drafts.iter().rposition(|c| c.repo == repo) {
                self.panels.review.composer = Some(self.composer_drafts.remove(at));
            }
        }
        self.force_dirty = true;
    }

    /// Says once that the box is still open when something took it off screen.
    pub(in crate::app) fn composer_check_shown(&mut self) {
        if self.panels.review.sheet.is_some() {
            let shown = self.sheet_shown();
            let Some(sheet) = self.panels.review.sheet.as_mut() else {
                return;
            };
            let tell = !shown && !sheet.told_hidden;
            sheet.told_hidden = !shown;
            if tell {
                self.confirm("Still writing your message. Esc closes it and keeps it");
            }
            return;
        }
        if !self.composer_owns() {
            return;
        }
        let shown = self.composer_shown().is_some();
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        let tell = !shown && !composer.told_hidden;
        composer.told_hidden = !shown;
        if tell {
            self.confirm("Still writing your comment. Esc closes it and keeps the draft");
        }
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
        let repo = self.panels.review.repo.clone();
        let draft = self
            .panels
            .review
            .composer
            .as_ref()
            .filter(|c| c.repo == repo && (!c.editor.text().trim().is_empty() || c.busy))
            .map(|c| (c.place.same(&place), c.place.file().to_owned()));
        let quote = self.composer_quote(&place);
        let mut say = None;
        match draft {
            // The same lines: what was typed, on the code as it is now.
            Some((true, _)) => {
                if let Some(composer) = self.panels.review.composer.as_mut() {
                    composer.place = place;
                    composer.quote = quote;
                    composer.stale = false;
                    composer.error = None;
                }
            }
            Some((false, file)) if listed(self, &file) => {
                say = Some("Add or cancel your unfinished comment first");
                self.composer_go_to(&file);
            }
            // The file it was for is gone: its text comes along to new lines, and is set aside
            // while another comment is rewritten.
            Some((false, _)) if matches!(place, Place::New { .. }) => {
                if let Some(composer) = self.panels.review.composer.as_mut() {
                    composer.place = place;
                    composer.quote = quote;
                    composer.stale = false;
                }
            }
            other => {
                if other.is_some() {
                    self.composer_aside = self.panels.review.composer.take();
                } else if let Some(left) = self.panels.review.composer.take()
                    && !left.editor.text().trim().is_empty()
                {
                    self.composer_keep(left);
                }
                let mut composer = Composer::new(place, text);
                composer.repo = repo;
                composer.quote = quote;
                self.panels.review.composer = Some(composer);
            }
        }
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        composer.open = true;
        composer.focused = true;
        composer.control = Control::Text;
        composer.told_hidden = false;
        let title = composer.title();
        self.panels.review.status = None;
        if self.panel_unobstructed() {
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

    /// The diff lines a new comment is about.
    fn composer_quote(&self, place: &Place) -> Vec<(DiffKind, String)> {
        let Place::New {
            file,
            new_side,
            line,
            end_line,
            ..
        } = place
        else {
            return Vec::new();
        };
        let (lines, nos) = self.panels.review_rows_of(file);
        let number = |i: usize| if *new_side { nos[i].new } else { nos[i].old };
        let at: Vec<usize> = (0..lines.len())
            .filter(|&i| number(i).is_some_and(|n| n >= *line && n <= *end_line))
            .collect();
        match (at.first(), at.last()) {
            (Some(&a), Some(&b)) => lines[a..=b].to_vec(),
            _ => Vec::new(),
        }
    }

    /// A new reading is on screen: the box's lines are found again, or it says they changed.
    pub(in crate::app) fn composer_reanchor(&mut self) {
        let tree = self.panels.review.tree.clone();
        let base = self.panels.review.base.clone();
        let repo = self.panels.review.repo.clone();
        let Some(composer) = self
            .panels
            .review
            .composer
            .as_ref()
            .filter(|c| c.repo == repo && !c.busy && !tree.is_empty())
        else {
            return;
        };
        let Place::New {
            file,
            new_side,
            params,
            ..
        } = composer.place.clone()
        else {
            return;
        };
        if params.get("tree") == Some(&json!(tree)) {
            return;
        }
        let (lines, nos) = self.panels.review_rows_of(&file);
        let quote = composer.quote.clone();
        let found = (!quote.is_empty())
            .then(|| lines.windows(quote.len()).position(|w| w == quote))
            .flatten();
        let target = found.and_then(|at| {
            let right = Some(new_side);
            review_target_side(&lines, &nos, at, at + quote.len() - 1, right)
        });
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        match target {
            Some(target) => {
                if let Place::New {
                    line,
                    end_line,
                    new_side,
                    params,
                    ..
                } = &mut composer.place
                {
                    (*line, *end_line, *new_side) = (target.line, target.end_line, target.new_side);
                    params.insert("tree".into(), json!(tree));
                    params.insert("base".into(), json!(base));
                    params.insert("line".into(), json!(target.line));
                    params.insert("end_line".into(), json!(target.end_line));
                    if composer.stale {
                        composer.stale = false;
                        composer.error = None;
                    }
                }
            }
            None => {
                composer.stale = true;
                composer.error = Some("The code changed. Select the lines again.".into());
            }
        }
    }

    /// The comments were read again: a box rewriting one that is gone says so.
    pub(in crate::app) fn composer_check_comment(&mut self) {
        let repo = self.panels.review.repo.clone();
        let comments = &self.panels.review.comments;
        if let Some(composer) = self.panels.review.composer.as_mut()
            && composer.repo == repo
            && let Place::Edit { id, .. } = composer.place
            && !comments.iter().any(|c| c.id == id)
        {
            composer.stale = true;
            composer.error = Some("This comment was deleted. Copy your text, then Cancel.".into());
        }
    }

    /// A draft set aside for its checkout.
    fn composer_keep(&mut self, mut composer: Composer) {
        composer.focused = false;
        // A newer text for the same place takes its draft's; a different draft stays.
        self.composer_drafts
            .retain(|c| c.repo != composer.repo || !c.place.same(&composer.place));
        self.composer_drafts.push(composer);
        if self.composer_drafts.len() > MAX_DRAFTS {
            self.composer_drafts.remove(0);
        }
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
        self.release_review_keys();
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

    /// The draft that made way for a rewrite comes back, closed.
    fn composer_restore_aside(&mut self) {
        if self.panels.review.composer.is_none()
            && let Some(mut draft) = self.composer_aside.take()
        {
            draft.open = false;
            draft.focused = false;
            if draft.repo == self.panels.review.repo {
                self.panels.review.composer = Some(draft);
            } else {
                self.composer_keep(draft);
            }
        }
    }

    /// The latest draft kept for the checkout on screen, when no box is held for it.
    fn composer_restore_kept(&mut self) {
        let repo = &self.panels.review.repo;
        if self.panels.review.composer.is_none()
            && let Some(at) = self.composer_drafts.iter().rposition(|c| c.repo == *repo)
        {
            self.panels.review.composer = Some(self.composer_drafts.remove(at));
        }
    }

    fn composer_done(&mut self) {
        self.composer_restore_aside();
        self.composer_restore_kept();
        self.composer_pointer.drag = None;
        self.panels.review.preedit.clear();
        self.panels.review.select = None;
        self.panels.review.view.anchor = None;
        self.force_dirty = true;
        self.sync();
    }

    pub(in crate::app) fn composer_submit(&mut self) {
        let ticket = self.panels.review.next_ticket();
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        if composer.busy {
            return;
        }
        // Its place is gone: the reason is already in the box.
        if composer.stale {
            let why = composer.error.clone().unwrap_or_default();
            self.announce(format!("Error. {why}"));
            return;
        }
        // It may already be there: read the list before adding it again.
        if let Some(after) = composer.failed_after {
            if self.panels.review.listed_ticket <= after {
                self.review_refresh();
            }
            if self.composer_found_saved() {
                return;
            }
            let unknown = self.panels.review.listed_ticket <= after;
            let Some(composer) = self.panels.review.composer.as_mut() else {
                return;
            };
            if unknown {
                composer.error = Some("Not known yet whether it was saved. Try again.".into());
                self.force_dirty = true;
                return;
            }
            composer.failed_after = None;
        }
        let known: Vec<u64> = self.panels.review.comments.iter().map(|c| c.id).collect();
        let Some(composer) = self.panels.review.composer.as_mut() else {
            return;
        };
        let text = composer.editor.text().to_owned();
        if text.trim().is_empty() {
            composer.error = Some("Write a comment first".into());
            self.announce("Error. Write a comment first".to_owned());
            self.force_dirty = true;
            return;
        }
        let repo = composer.repo.clone();
        let (method, mut params) = match &composer.place {
            Place::New { params, .. } => ("review.comment", params.clone()),
            Place::Edit { id, .. } => {
                let mut params = serde_json::Map::new();
                params.insert("path".into(), json!(repo));
                params.insert("id".into(), json!(id));
                ("review.edit", params)
            }
        };
        params.insert("text".into(), json!(text));
        composer.busy = true;
        composer.known = known;
        composer.ticket = Some(ticket);
        composer.error = None;
        self.force_dirty = true;
        self.review_call(method, Value::Object(params), move |value| {
            Reply::Composer { ticket, value }
        });
    }

    /// A comment whose adding seemed to fail is in the list after all: the box is done with it.
    pub(in crate::app) fn composer_found_saved(&mut self) -> bool {
        let review = &self.panels.review;
        let saved = review.composer.as_ref().is_some_and(|c| {
            let Place::New { file, new_side, .. } = &c.place else {
                return false;
            };
            c.failed_after
                .is_some_and(|after| review.listed_ticket > after)
                && c.repo == review.repo
                && review.comments.iter().any(|x| {
                    !c.known.contains(&x.id)
                        && x.file == *file
                        && x.new_side == *new_side
                        && x.text.trim() == c.editor.text().trim()
                })
        });
        if saved {
            self.composer_cancel();
            self.confirm("The comment had been saved");
        }
        saved
    }

    /// Core's answer to what the box sent, wherever that box is by now.
    pub(in crate::app) fn composer_answered(&mut self, ticket: u64, failure: Option<String>) {
        let after = self.panels.review.ticket;
        let sent = |c: &Composer| c.ticket == Some(ticket);
        if self.panels.review.composer.as_ref().is_some_and(sent) {
            match &failure {
                Some(message) => {
                    if let Some(composer) = self.panels.review.composer.as_mut() {
                        composer.busy = false;
                        composer.ticket = None;
                        composer.error = Some(message.clone());
                        composer.failed_after = Some(after);
                    }
                    self.announce(format!("Error. {message}"));
                }
                None => self.composer_cancel(),
            }
        } else if let Some(at) = self.composer_drafts.iter().position(sent) {
            match &failure {
                Some(message) => {
                    let draft = &mut self.composer_drafts[at];
                    draft.busy = false;
                    draft.ticket = None;
                    draft.error = Some(message.clone());
                    draft.failed_after = Some(after);
                    self.failed("Comment not saved", message);
                }
                // Added: the copy set aside is not a draft any more.
                None => {
                    self.composer_drafts.remove(at);
                }
            }
        } else if self.composer_aside.as_ref().is_some_and(sent) {
            match &failure {
                Some(message) => {
                    if let Some(aside) = self.composer_aside.as_mut() {
                        aside.busy = false;
                        aside.ticket = None;
                        aside.error = Some(message.clone());
                        aside.failed_after = Some(after);
                    }
                    self.failed("Comment not saved", message);
                }
                None => self.composer_aside = None,
            }
        } else if let Some(message) = &failure {
            self.failed("Comment not saved", message);
        }
        self.force_dirty = true;
        self.review_refresh();
    }

    /// The box of the checkout being left is set aside, unless the person is writing in it;
    /// the one kept for the next checkout comes back.
    pub(in crate::app) fn composer_change_checkout(&mut self, repo: &str) {
        if self
            .panels
            .review
            .composer
            .as_ref()
            .is_some_and(|c| c.open && c.focused)
        {
            return;
        }
        if let Some(composer) = self.panels.review.composer.take()
            && (!composer.editor.text().trim().is_empty() || composer.busy)
        {
            self.composer_keep(composer);
        }
        if let Some(at) = self.composer_drafts.iter().rposition(|c| c.repo == repo) {
            self.panels.review.composer = Some(self.composer_drafts.remove(at));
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
        let sheet = self.panels.review.sheet.is_some();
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
            // Another tab, workspace or the settings: deliberate, and run as ever.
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
        if self.panels.review.sheet.is_some() {
            self.sheet_insert(text);
            self.force_dirty = true;
            return self.sync();
        }
        self.composer_insert(text);
        self.composer_typed();
    }

    pub(in crate::app) fn composer_paste(&mut self) {
        if self.panels.review.sheet.is_some() {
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
        if self.panels.review.sheet.is_some() {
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
        let pointer = self.logical_pointer();
        // The card's presses are the card's, and the keys go with them.
        if self.on_request_card(pointer) {
            self.release_review_keys();
            return false;
        }
        // A press beside the panel takes the keys from a card that had them.
        if self.overlay == Overlay::Attention
            && self.attention_focused
            && (self.geometry().right_panel).is_some_and(|rect| contains(rect, pointer))
        {
            self.attention_focused = false;
            self.force_dirty = true;
        }
        if self.sheet_press() {
            return true;
        }
        let parts = self.composer_parts().filter(|p| contains(p.card, pointer));
        let Some(parts) = parts else {
            self.release_review_keys();
            return false;
        };
        if self.panel_unobstructed() {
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
        if self.on_request_card(self.logical_pointer()) {
            return false;
        }
        // The Send sheet is over the box.
        if self.sheet_shown() {
            return self.sheet_wheel(delta);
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
        !self.on_request_card(pointer)
            && self
                .composer_parts()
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
