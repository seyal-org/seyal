//! Review comments in the Changes view: reading them after each reading of the changes, and what
//! a key, a click, the wheel or a screen reader does with them. Every effect is a Core action
//! (`review.*`, `agent.list`) made off the UI thread; nothing is polled, and a frame is drawn
//! only when something shown changed.

use super::super::panels::{
    CardHit, Comment, ReviewDragBefore, ReviewDragOrigin, ReviewHit, ReviewMode, line_numbers,
    review_hit, review_hunk_rows, review_list_area, review_list_rows, review_marks, review_model,
    review_node, review_row_of, review_target, row_words, within_hunk,
};
use super::super::review_flow::{OFF_NOTE, Reply};
use super::*;

#[path = "composer.rs"]
pub(in crate::app) mod composer;
#[path = "review_drag.rs"]
mod drag;
#[path = "send_sheet.rs"]
mod send_sheet;
#[path = "review_view.rs"]
mod view;

/// Pages of `review.list` read for one listing (Core keeps at most 256 comments).
const MAX_PAGES: usize = 6;
const PAGE: u64 = 100;

/// A snapshot or commit id as Core writes it, else nothing.
fn object_id(value: &Value) -> String {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or("")
        .to_owned()
}

/// Every page of `review.list` for `repo`, as one answer.
fn read_all(repo: &str, mut call: impl FnMut(Value) -> Value) -> Value {
    let mut comments = Vec::new();
    let mut since = Value::Null;
    let mut offset = 0;
    for number in 0..MAX_PAGES {
        let page = call(json!({"path":repo,"offset":offset,"limit":PAGE}));
        if page.get("error").is_some() {
            return page;
        }
        comments.extend(page["comments"].as_array().into_iter().flatten().cloned());
        if number == 0 {
            since = page["since"].clone();
        }
        match page["next"].as_u64() {
            Some(next) if page["more"] == true && next > offset => offset = next,
            _ => break,
        }
    }
    json!({ "comments": comments, "since": since })
}

impl App {
    /// A reading of the changes of `repo` arrived: its snapshot is what a new comment refers to,
    /// and the comments are read again.
    pub(in crate::app) fn review_reading(&mut self, repo: &str, value: &Value) {
        if repo.is_empty() {
            return;
        }
        if self.panels.review.repo != repo {
            self.force_dirty |= !self.panels.review.comments.is_empty();
            self.composer_change_checkout(repo);
            self.panels.review.reset(repo);
        }
        self.review_apply_saved(repo);
        let failed = value.get("error").is_some();
        // The view's loading words give way even when the diff stays empty.
        self.force_dirty |= self.review_view_up() && (failed || self.panels.changes.repo != repo);
        let tree = object_id(&value["tree"]);
        let review = &mut self.panels.review;
        review.base = object_id(&value["base"]);
        if tree != review.tree {
            // The rows on screen are about to change under the selection.
            review.select = None;
            if let ReviewMode::Cursor { anchor, .. } = &mut review.mode {
                *anchor = None;
            }
            review.view.file_changed();
            review.tree = tree;
        }
        review.place();
        // A failed since reading asks the list again: its starting point may be gone.
        if !failed || review.show_since {
            self.review_refresh();
        }
    }

    /// Reads the comments again; one request at a time.
    pub(in crate::app) fn review_refresh(&mut self) {
        let review = &mut self.panels.review;
        if review.repo.is_empty() {
            return;
        }
        if review.listing {
            review.list_again = true;
            return;
        }
        let ticket = review.next_ticket();
        review.list_ticket = ticket;
        review.listing = true;
        let repo = review.repo.clone();
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let value = read_all(&repo, |params| {
                    rt.call_background("review.list", params)
                        .unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}))
                });
                let _ = proxy.send_event(UserEvent::Review(Reply::List {
                    ticket,
                    repo,
                    value,
                }));
            });
        } else {
            let value = read_all(&repo, |params| self.call("review.list", params));
            self.review_finished(Reply::List {
                ticket,
                repo,
                value,
            });
        }
    }

    /// Makes a review call off the UI thread; `reply` wraps its answer.
    pub(in crate::app) fn review_call(
        &mut self,
        method: &'static str,
        params: Value,
        reply: impl FnOnce(Value) -> Reply + Send + 'static,
    ) {
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let value = rt
                    .call_background(method, params)
                    .unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
                let _ = proxy.send_event(UserEvent::Review(reply(value)));
            });
        } else {
            let value = self.call(method, params);
            self.review_finished(reply(value));
        }
    }

    /// Says what happened, in the footer and to a screen reader.
    pub(in crate::app) fn review_status(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.announce(text.clone());
        self.panels.review.status = Some(text);
        self.force_dirty = true;
    }

    fn review_off(&mut self) -> bool {
        if !self.panels.review.off {
            return false;
        }
        self.panels.review.off_shown = true;
        self.panels.review.status = None;
        self.announce(OFF_NOTE.to_owned());
        self.force_dirty = true;
        true
    }

    // ------------------------------------------------------------- keys

    /// What `changes.get` is asked for `repo`: since the last send when that view is chosen.
    pub(in crate::app) fn changes_params(&self, repo: &str) -> Value {
        let review = &self.panels.review;
        match &review.since {
            Some(since) if review.show_since && review.repo == repo => {
                json!({"path":repo,"begin":since.begin})
            }
            _ => json!({"path":repo}),
        }
    }

    /// A key with the right panel focused, before its own handlers. True when a comment mode
    /// took it. Outside the modes only `M` is taken, and only while the keyboard is in the
    /// panel and there is a diff or a comment to show.
    pub(super) fn review_key(&mut self, key: &WinitKey) -> bool {
        if !self.panels.review_here() {
            return false;
        }
        let keyed = self.panels.keyboard_focus;
        let letter = match key {
            WinitKey::Character(c) => c.to_ascii_lowercase(),
            _ => String::new(),
        };
        let used = match self.panels.review.mode.clone() {
            ReviewMode::Normal => keyed && letter == "m" && self.review_cursor_start(),
            ReviewMode::Cursor { at, anchor } => {
                if !keyed {
                    // A click or a shortcut took the keyboard elsewhere: the mode is over.
                    self.panels.review.mode = ReviewMode::Normal;
                    return self.review_key(key);
                }
                self.review_cursor_key(key, &letter, at, anchor)
            }
            ReviewMode::List { sel, armed, .. } => {
                self.review_list_key(key, &letter, sel, armed, keyed)
            }
        };
        if used {
            self.panels.keyboard_focus = true;
            self.force_dirty = true;
            self.sync();
        }
        used
    }

    fn review_cursor_start(&mut self) -> bool {
        // The line cursor walks a file: from the list, the selected one opens.
        if self.panels.split_changes() && self.panels.shown_file().is_none() {
            self.open_changed_file(self.panels.selected);
        }
        let rows = self
            .geometry()
            .right_panel
            .map_or(0, |rect| panel_layout(rect, &self.panels).diff_rows());
        let (lines, _) = self.panels.review_rows();
        if lines.is_empty() || rows == 0 {
            // No diff to walk (the changes were reverted, say): the comments stay reachable.
            self.review_show_list(0);
            return self.panels.review.listed();
        }
        if self.review_off() {
            return true;
        }
        if self.panels.review.tree.is_empty() {
            return false;
        }
        let at = self
            .panels
            .review
            .select
            .map_or_else(|| self.panel_top_line(), |(anchor, _)| anchor)
            .min(lines.len() - 1);
        self.panels.review.status = None;
        self.panels.review.select = None;
        self.review_cursor_to(at, None);
        true
    }

    /// Scrolls so that the card of comment `id` shows, with the line above it.
    fn panel_show_comment(&mut self, id: u64) {
        let Some(rect) = self.geometry().right_panel else {
            return;
        };
        let (area, rows, strip) = self.panels.panel_rows(&panel_layout(rect, &self.panels));
        if let Some(head) = rows.iter().position(|r| *r == review_model::Row::Head(id)) {
            let end = (head + 2).min(rows.len().saturating_sub(1));
            let first = strip.first(self.panels.diff_first, area[3]);
            let first = strip.show(first, end, area[3]);
            self.panels.diff_first = strip.show(first, head.saturating_sub(1), area[3]);
        }
    }

    /// The first diff line on screen.
    fn panel_top_line(&self) -> usize {
        let Some(rect) = self.geometry().right_panel else {
            return 0;
        };
        let (area, rows, strip) = self.panels.panel_rows(&panel_layout(rect, &self.panels));
        rows.iter()
            .skip(strip.first(self.panels.diff_first, area[3]))
            .find_map(|r| r.line(true))
            .unwrap_or(0)
    }

    /// Scrolls the side panel's diff by `by` rows.
    pub(in crate::app) fn panel_scroll(&mut self, by: isize) {
        let Some(rect) = self.geometry().right_panel else {
            return;
        };
        let (area, _, strip) = self.panels.panel_rows(&panel_layout(rect, &self.panels));
        let first = strip.first(self.panels.diff_first, area[3]);
        self.panels.diff_first = strip.first(first.saturating_add_signed(by), area[3]);
    }

    /// Scrolls the side panel so that diff line `line` shows.
    pub(in crate::app) fn panel_show_line(&mut self, line: usize) {
        let Some(rect) = self.geometry().right_panel else {
            return;
        };
        let (area, rows, strip) = self.panels.panel_rows(&panel_layout(rect, &self.panels));
        if let Some(row) = review_model::row_index(&rows, line) {
            let first = strip.first(self.panels.diff_first, area[3]);
            self.panels.diff_first = strip.show(first, row, area[3]);
        }
    }

    /// Puts the line cursor on line `at` and scrolls it into view.
    fn review_cursor_to(&mut self, at: usize, anchor: Option<usize>) {
        self.panels.review.mode = ReviewMode::Cursor { at, anchor };
        self.panel_show_line(at);
        let (lines, nos) = self.panels.review_rows();
        let file = self
            .panels
            .selected_file()
            .map_or_else(String::new, |f| f.path.clone());
        let words = row_words(&lines, &nos, at, &self.panels.review.comments, &file);
        self.announce(words);
    }

    /// The comment marking row `at`, as an index into the list.
    fn review_comment_at(&self, at: usize) -> Option<usize> {
        let (lines, nos) = self.panels.review_rows();
        let file = &self.panels.selected_file()?.path;
        let (kind, no) = (lines.get(at)?.0, *nos.get(at)?);
        self.panels
            .review
            .comments
            .iter()
            .position(|c| review_marks(c, file, kind, no))
    }

    fn review_cursor_key(
        &mut self,
        key: &WinitKey,
        letter: &str,
        at: usize,
        anchor: Option<usize>,
    ) -> bool {
        // Put back works with no diff left: the undone hunk may have been the only one.
        if letter == "z" && self.panels.review.undo.is_some() {
            self.review_undo_last();
            return true;
        }
        let (lines, nos) = self.panels.review_rows();
        if lines.is_empty() {
            self.panels.review.mode = ReviewMode::Normal;
            return false;
        }
        let last = lines.len() - 1;
        let (at, anchor) = (at.min(last), anchor.map(|a| a.min(last)));
        self.panels.review.status = None;
        match key {
            WinitKey::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let mut to = if *key == WinitKey::Named(NamedKey::ArrowDown) {
                    (at + 1).min(last)
                } else {
                    at.saturating_sub(1)
                };
                let anchor = self.modifiers.shift_key().then(|| anchor.unwrap_or(at));
                if let Some(from) = anchor {
                    to = within_hunk(&nos, from, to);
                }
                self.review_cursor_to(to, anchor);
            }
            WinitKey::Named(NamedKey::Enter) => {
                match self.review_comment_at(at).filter(|_| anchor.is_none()) {
                    Some(index) => self.review_show_list(index),
                    None => {
                        if let Some(target) = review_target(&lines, &nos, anchor.unwrap_or(at), at)
                        {
                            self.open_comment_form(target);
                        }
                    }
                }
            }
            WinitKey::Named(NamedKey::Escape) => self.panels.review.mode = ReviewMode::Normal,
            // Never a pin or a prune of the run behind the diff.
            WinitKey::Named(NamedKey::Space | NamedKey::Delete) => {
                return self.panels.run_evidence.is_some();
            }
            _ => match letter {
                "m" => self.panels.review.mode = ReviewMode::Normal,
                "l" => {
                    let index = self.review_comment_at(at).unwrap_or(0);
                    self.review_show_list(index);
                }
                "s" => self.review_send(),
                "w" => self.review_open_view(),
                "r" => self.review_ask_undo(at),
                _ => return false,
            },
        }
        true
    }

    fn review_show_list(&mut self, sel: usize) {
        let count = self.panels.review.comments.len();
        if count == 0 {
            return;
        }
        self.panels.review.select = None;
        self.panels.review.mode = ReviewMode::List {
            sel: sel.min(count - 1),
            first: 0,
            armed: None,
        };
        self.review_keep_row(sel.min(count - 1));
    }

    fn review_list_visible(&self) -> usize {
        self.geometry().right_panel.map_or(0, |rect| {
            let layout = panel_layout(rect, &self.panels);
            review_list_rows(review_list_area(&layout, &self.panels))
        })
    }

    /// Selects comment `sel` of the list and scrolls it into view.
    fn review_keep_row(&mut self, to: usize) {
        let rows = self.review_list_visible();
        let count = self.panels.review.comments.len();
        if let ReviewMode::List { sel, first, armed } = &mut self.panels.review.mode {
            if *sel != to {
                *armed = None;
            }
            *sel = to;
            *first = keep_visible(*first, to, rows, count);
        }
        if let Some(c) = self.panels.review.comments.get(to) {
            let words = format!("{}. {}", c.spoken(), c.first_line());
            self.announce(words);
        }
    }

    fn review_list_key(
        &mut self,
        key: &WinitKey,
        letter: &str,
        sel: usize,
        armed: Option<u64>,
        keyed: bool,
    ) -> bool {
        let count = self.panels.review.comments.len();
        if let ReviewMode::List { armed, .. } = &mut self.panels.review.mode {
            *armed = None;
        }
        self.panels.review.status = None;
        match key {
            WinitKey::Named(NamedKey::ArrowDown) => {
                self.review_keep_row((sel + 1).min(count.saturating_sub(1)));
            }
            WinitKey::Named(NamedKey::ArrowUp) => self.review_keep_row(sel.saturating_sub(1)),
            WinitKey::Named(NamedKey::Enter) => self.review_jump(sel),
            WinitKey::Named(NamedKey::Escape) => self.panels.review.mode = ReviewMode::Normal,
            WinitKey::Named(NamedKey::Space) if keyed => self.review_resolve(sel),
            // A Mac's delete key is Backspace.
            WinitKey::Named(NamedKey::Delete | NamedKey::Backspace) if keyed => {
                if let ReviewMode::List { armed: now, .. } = &mut self.panels.review.mode {
                    *now = armed;
                }
                self.review_delete(sel);
            }
            _ => match letter {
                "l" if keyed => self.panels.review.mode = ReviewMode::Normal,
                "s" if keyed => self.review_send(),
                "e" if keyed => self.review_edit_there(sel),
                "z" if keyed && self.panels.review.undo.is_some() => self.review_undo_last(),
                _ => return false,
            },
        }
        true
    }

    // ---------------------------------------------------------- actions

    fn review_comment(&self, index: usize) -> Option<Comment> {
        self.panels.review.comments.get(index).cloned()
    }

    /// Edit from the list: to the comment's lines first, so the box is where it can be seen. A
    /// file with no changes now has no place in the panel, so the wide view shows it.
    fn review_edit_there(&mut self, index: usize) {
        let Some(comment) = self.review_comment(index) else {
            return;
        };
        if self
            .panels
            .changes
            .files
            .iter()
            .any(|f| f.path == comment.file)
        {
            self.review_jump(index);
            self.review_edit(index);
            return;
        }
        self.panels.review.mode = ReviewMode::Normal;
        self.review_open_view();
        let files = crate::app::panels::review_view::files(&self.panels);
        if let Some(at) = files.iter().position(|f| f.path == comment.file) {
            self.view_select_file(at);
            self.review_edit(index);
        }
    }

    pub(in crate::app) fn review_edit(&mut self, index: usize) {
        if let Some(comment) = self.review_comment(index)
            && !self.review_off()
        {
            self.open_edit_form(&comment);
        }
    }

    pub(in crate::app) fn review_resolve(&mut self, index: usize) {
        let Some(comment) = self.review_comment(index) else {
            return;
        };
        let params = json!({
            "path": self.panels.review.repo,
            "id": comment.id,
            "resolved": comment.resolved.is_none(),
        });
        self.review_call("review.resolve", params, |value| Reply::Changed { value });
    }

    /// The first press asks, the second deletes.
    fn review_delete(&mut self, index: usize) {
        let Some(comment) = self.review_comment(index) else {
            return;
        };
        let ReviewMode::List { armed, .. } = &mut self.panels.review.mode else {
            return;
        };
        if *armed != Some(comment.id) {
            *armed = Some(comment.id);
            self.announce(format!(
                "Press Delete again to delete the comment on {}",
                comment.location()
            ));
            return;
        }
        *armed = None;
        let params = json!({"path": self.panels.review.repo, "id": comment.id});
        self.review_call("review.delete", params, |value| Reply::Changed { value });
    }

    /// Asks which agents are running; the send form opens with the answer.
    pub(in crate::app) fn review_send(&mut self) {
        if self.review_off() {
            return;
        }
        if self.panels.review.sendable() == 0 {
            self.review_status("Nothing new to send");
            return;
        }
        let ticket = self.panels.review.next_ticket();
        self.panels.review.agents_ticket = ticket;
        let repo = self.panels.review.repo.clone();
        // The diff may still be opening. Check the service capability before falling back
        // to the prior recipient behavior without a successful Changes response.
        let describe = self
            .panels
            .changes
            .attribution_context
            .is_none()
            .then(|| self.rt.clone());
        self.review_call("agent.list", json!({}), move |value| {
            let value = if let Some(rt) = describe.filter(|_| value.is_array()) {
                let support = rt
                    .call_background("actions.describe", json!({"action":"review.send"}))
                    .ok()
                    .and_then(|action| {
                        Some(action["params"].as_str()?.contains("automatic?:string"))
                    });
                json!({"agents":value, "attribution_support":support})
            } else {
                value
            };
            Reply::Agents {
                ticket,
                repo,
                value,
            }
        });
    }

    /// Shows the file and line a comment is about, leaving the list.
    fn review_jump(&mut self, index: usize) {
        let Some(comment) = self.review_comment(index) else {
            return;
        };
        let Some(file) = self
            .panels
            .changes
            .files
            .iter()
            .position(|f| f.path == comment.file)
        else {
            self.review_status(format!("{} has no changes now", comment.file));
            return;
        };
        self.panels.review.mode = ReviewMode::Normal;
        self.panels.selected = file;
        self.panels.file_open = true;
        self.panels.diff_first = 0;
        let (_, nos) = self.panels.review_rows();
        let row = review_row_of(&comment, &nos)
            .filter(|_| comment.anchor != super::super::panels::ReviewAnchor::Outdated);
        self.panels.review.view.comment = Some(comment.id);
        self.panels.review.select = row.map(|row| (row, row));
        self.panel_show_line(row.unwrap_or(0));
        self.panel_show_comment(comment.id);
    }

    // ------------------------------------------------------------ mouse

    /// A press in the right panel. Any press ends the line cursor and disarms Delete; true
    /// when the press was on a comment control or a diff row.
    pub(in crate::app) fn review_click(
        &mut self,
        layout: &RightLayout,
        point: super::super::Point,
    ) -> bool {
        if matches!(self.panels.review.mode, ReviewMode::Cursor { .. }) {
            self.panels.review.mode = ReviewMode::Normal;
        }
        self.panels.review.status = None;
        let hit = review_hit(layout, &self.panels, point);
        if !matches!(hit, Some(ReviewHit::Delete(_)))
            && let ReviewMode::List { armed, .. } = &mut self.panels.review.mode
        {
            *armed = None;
        }
        let Some(hit) = hit else {
            return false;
        };
        self.review_mouse_press(hit, self.modifiers.shift_key());
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A press of the button: on a diff line it may become a drag, anything else acts at once.
    fn review_mouse_press(&mut self, hit: ReviewHit, extend: bool) {
        let (at, origin) = match hit {
            ReviewHit::Gutter(at) => (at, ReviewDragOrigin::Mark),
            ReviewHit::Number(at) => (at, ReviewDragOrigin::Number),
            ReviewHit::Line(at) => (at, ReviewDragOrigin::Code),
            _ => return self.review_press(hit, extend),
        };
        let before = self.panels.review.select;
        // A press in the code selects its line at once, as a click does.
        if origin == ReviewDragOrigin::Code {
            self.review_press(hit, extend);
        }
        let before = ReviewDragBefore::Panel(before);
        let dragging = self.review_drag_begin(false, at, false, origin, extend, before);
        if !dragging && origin != ReviewDragOrigin::Code {
            self.review_press(hit, extend);
        }
    }

    fn review_press(&mut self, hit: ReviewHit, extend: bool) {
        let (lines, nos) = self.panels.review_rows();
        match hit {
            ReviewHit::Line(at) | ReviewHit::Number(at) => {
                if at >= lines.len() {
                    return;
                }
                self.panels.review.select = match self.panels.review.select {
                    Some((from, _)) if extend => Some((from, within_hunk(&nos, from, at))),
                    // The `@@` row stands for its hunk.
                    _ if lines[at].0 == super::super::panels::DiffKind::Hunk => {
                        review_hunk_rows(&lines, &nos, nos[at].hunk)
                    }
                    _ => Some((at, at)),
                };
            }
            // Lines that take a comment are pressed as drags; here are the `@@` row and the rest.
            ReviewHit::Gutter(at) => {
                if at >= lines.len() {
                    return;
                }
                if let Some(index) = self.review_comment_at(at) {
                    self.review_show_list(index);
                    return;
                }
                let (from, to) = (at, at);
                if let Some(target) = review_target(&lines, &nos, from, to)
                    && !self.review_off()
                    && !self.panels.review.tree.is_empty()
                {
                    self.panels.review.select = Some((from, to));
                    self.open_comment_form(target);
                }
            }
            ReviewHit::Comments if !self.panels.review.listed() => self.review_show_list(0),
            ReviewHit::Comments | ReviewHit::Back => {
                self.panels.review.mode = ReviewMode::Normal;
            }
            ReviewHit::Send => self.review_send(),
            ReviewHit::All => self.review_set_since(false),
            ReviewHit::Since => self.review_set_since(true),
            ReviewHit::Expand => self.review_open_view(),
            ReviewHit::Undo => self.review_undo_last(),
            ReviewHit::UndoHunk(at) => self.review_ask_undo(at),
            ReviewHit::Row(index) => {
                self.review_keep_row(index);
                self.review_jump(index);
            }
            ReviewHit::Card(hit) => self.review_card(hit),
            ReviewHit::Sheet(hit) => self.sheet_act(hit),
            ReviewHit::Edit(index) => {
                self.review_keep_row(index);
                self.review_edit_there(index);
            }
            ReviewHit::Resolve(index) => {
                self.review_keep_row(index);
                self.review_resolve(index);
            }
            ReviewHit::Delete(index) => {
                self.review_keep_row(index);
                self.review_delete(index);
            }
        }
    }

    /// A press on a comment's card or the box.
    pub(in crate::app) fn review_card(&mut self, hit: CardHit) {
        let index =
            |app: &Self, id: u64| app.panels.review.comments.iter().position(|c| c.id == id);
        match hit {
            CardHit::Comment(id) => self.panels.review.view.comment = Some(id),
            CardHit::Edit(id) | CardHit::Resolve(id) | CardHit::Delete(id) => {
                let armed = self.panels.review.view.armed.take();
                self.panels.review.view.comment = Some(id);
                let Some(i) = index(self, id) else {
                    return;
                };
                match hit {
                    CardHit::Edit(_) => self.review_edit(i),
                    CardHit::Resolve(_) => self.review_resolve(i),
                    _ => {
                        self.panels.review.view.armed = armed;
                        self.view_delete(i);
                    }
                }
            }
            CardHit::Text | CardHit::Cancel | CardHit::Add | CardHit::Box => {
                self.composer_card(hit);
            }
        }
    }

    /// The wheel over the comment list moves it by rows.
    pub(super) fn review_wheel(&mut self, lines: i32) -> bool {
        let Some(rect) = self.geometry().right_panel else {
            return false;
        };
        if !self.panels.review_listing() {
            return false;
        }
        let layout = panel_layout(rect, &self.panels);
        let area = review_list_area(&layout, &self.panels);
        if !contains(area, self.logical_pointer()) {
            return false;
        }
        let rows = review_list_rows(area);
        let count = self.panels.review.comments.len();
        if let ReviewMode::List { sel, first, armed } = &mut self.panels.review.mode {
            *first = (*first as i64 + i64::from(lines)).clamp(0, count.saturating_sub(rows) as i64)
                as usize;
            let kept = (*sel).clamp(*first, *first + rows.saturating_sub(1));
            if kept != *sel {
                (*sel, *armed) = (kept, None);
            }
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A screen reader pressed a review node.
    pub(in crate::app) fn review_accessible_click(&mut self, node: u64) -> bool {
        let Some(hit) = review_node(node) else {
            return false;
        };
        if self.geometry().right_panel.is_none()
            || !(self.panels.review_here() || self.panels.since_shown())
        {
            return false;
        }
        self.panels.focus = Some(PanelFocus::Right);
        if let ReviewHit::Line(at) = hit {
            self.panels.keyboard_focus = true;
            let count = line_numbers(&self.panels.review_rows().0).len();
            if at < count {
                self.review_cursor_to(at, None);
            }
        } else {
            self.review_press(hit, false);
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}
