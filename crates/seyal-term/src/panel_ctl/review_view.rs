//! The wide review view's keys, presses, wheel and screen reader. The view takes the keyboard
//! whole: nothing here ever reaches a terminal, and the pane sizes never change.

use super::super::super::panels::Strip;
use super::super::super::panels::review_view::{self as view, Row, ViewHit, ViewLayout};
use super::super::super::panels::{
    DiffKind, ReviewDragBefore, ReviewDragOrigin, review_hunk_rows, review_marks, review_target,
};
use super::super::super::{Rect, UiScene};
use super::*;
use winit::event::MouseScrollDelta;

/// Lines per wheel line of a touchpad.
const WHEEL_LINE: f32 = 20.0;

impl App {
    /// Everything right of the sidebar, as high as the panes reach: the page covers the right panel.
    pub(in crate::app) fn review_region(&self) -> Rect {
        let geometry = self.geometry();
        let [_, _, width, height] = geometry.viewport;
        let left = geometry.left_panel.map_or(0.0, |r| r[0] + r[2]);
        // As far up as the panes reach: under the title bar, or the whole height when the sidebar
        // holds the window controls.
        let top = geometry.workspace[1].min(height);
        [left, top, (width - left).max(0.0), height - top]
    }

    pub(in crate::app) fn review_view_layout(&self) -> ViewLayout {
        const GAP: f32 = 8.0;
        let [x, y, w, h] = self.review_region();
        view::view_layout(
            [
                x + GAP,
                y + GAP,
                (w - 2.0 * GAP).max(0.0),
                (h - 2.0 * GAP).max(0.0),
            ],
            self.panels.since_known(),
        )
    }

    pub(in crate::app) fn review_view_draw(&self, scene: &mut UiScene, width: f32, height: f32) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        scene.start_overlay();
        scene.start_popover();
        view::draw(
            scene,
            self.review_region(),
            &self.review_view_layout(),
            &self.panels,
            self.logical_pointer(),
            self.chrome_colors(),
        );
        if let Some(parts) = self.sheet_parts() {
            scene.start_popover();
            view::draw_sheet(
                scene,
                &self.panels,
                &parts,
                self.logical_pointer(),
                self.chrome_colors(),
            );
        }
    }

    pub(in crate::app) fn review_view_accessible(
        &self,
    ) -> super::super::super::panels::AccessiblePanel {
        view::accessible_view(&self.panels, &self.review_view_layout())
    }

    fn view_split(&self) -> bool {
        self.panels.review.view.split && self.review_view_layout().split_allowed
    }

    pub(super) fn view_rows(&self) -> Vec<Row> {
        view::rows(
            &self.panels,
            self.view_split(),
            self.review_view_layout().diff[2],
        )
    }

    fn view_done(&mut self) {
        self.force_dirty = true;
        self.sync();
    }

    fn view_strip(&self, rows: &[Row]) -> (ViewLayout, Strip) {
        let layout = self.review_view_layout();
        let strip = view::strip(&self.panels, rows, &layout);
        (layout, strip)
    }

    /// Scrolls so that row `at` of `rows` shows.
    pub(super) fn view_show_row(&mut self, rows: &[Row], at: usize) {
        let (layout, strip) = self.view_strip(rows);
        let first = strip.first(self.panels.review.view.first, layout.height());
        self.panels.review.view.first = strip.show(first, at, layout.height());
    }

    pub(super) fn view_scroll(&mut self, by: isize) {
        let rows = self.view_rows();
        let (layout, strip) = self.view_strip(&rows);
        let first = strip.first(self.panels.review.view.first, layout.height());
        self.panels.review.view.first =
            strip.first(first.saturating_add_signed(by), layout.height());
    }

    fn view_announce_cursor(&mut self) {
        let (lines, nos) = view::lines(&self.panels);
        let path = view::shown_path(&self.panels).unwrap_or_default();
        let words = row_words(
            &lines,
            &nos,
            self.panels.review.view.cursor,
            &self.panels.review.comments,
            &path,
        );
        self.announce(words);
    }

    /// The comment the keys act on: the chosen one, else one on the cursor's line.
    pub(super) fn view_comment(&self) -> Option<usize> {
        let review = &self.panels.review;
        if let Some(id) = review.view.comment {
            return review.comments.iter().position(|c| c.id == id);
        }
        let (lines, nos) = view::lines(&self.panels);
        let path = view::shown_path(&self.panels)?;
        let at = review.view.cursor;
        let (kind, no) = (lines.get(at)?.0, *nos.get(at)?);
        review
            .comments
            .iter()
            .position(|c| review_marks(c, &path, kind, no))
    }

    pub(super) fn view_select_file(&mut self, index: usize) {
        let files = view::files(&self.panels);
        let Some(file) = files.get(index).cloned() else {
            return;
        };
        if index < self.panels.changes.files.len() {
            self.panels.selected = index;
            self.panels.review.view.orphan = None;
        } else {
            self.panels.review.view.orphan = Some(file.path.clone());
        }
        self.panels.diff_first = 0;
        self.panels.review.file_changed();
        let list = self.review_view_layout().file_rows();
        let index_in_list = view::file_list_row(&self.panels, &files, index, list);
        let review = &mut self.panels.review.view;
        review.first = 0;
        review.cursor = 0;
        review.comment = None;
        if let Some(index) = index_in_list {
            if index < review.file_first {
                review.file_first = index;
            } else if index >= review.file_first + list {
                review.file_first = index + 1 - list;
            }
        }
        self.announce(format!("File {}", file.path));
    }

    fn view_step_file(&mut self, forward: bool) {
        let files = view::files(&self.panels);
        let Some(current) = view::current_file(&self.panels, &files) else {
            return;
        };
        let order = view::file_step_order(&self.panels, &files);
        let Some(at) = order.iter().position(|index| *index == current) else {
            return;
        };
        let next = if forward {
            (at + 1).min(order.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        let next = order[next];
        if next != current {
            self.view_select_file(next);
        }
    }

    /// Moves the line cursor up or down the rows, extending the selection with Shift.
    fn view_move(&mut self, down: bool) {
        let rows = self.view_rows();
        let right = self.panels.review.view.right_side;
        let (_, nos) = view::lines(&self.panels);
        if nos.is_empty() {
            return self.view_scroll(if down { 1 } else { -1 });
        }
        let at = self.panels.review.view.cursor.min(nos.len() - 1);
        let Some(row) = view::row_index(&rows, at) else {
            return;
        };
        let found = if down {
            rows.iter().skip(row + 1).find_map(|r| r.line(right))
        } else {
            rows[..row].iter().rev().find_map(|r| r.line(right))
        };
        let Some(mut to) = found else {
            // Past the first line: the comments above it scroll into view.
            return self.view_scroll(if down { 1 } else { -1 });
        };
        let shift = self.modifiers.shift_key();
        let review = &mut self.panels.review.view;
        review.anchor = shift.then(|| review.anchor.unwrap_or(at));
        if let Some(from) = review.anchor {
            to = within_hunk(&nos, from, to);
        }
        review.cursor = to;
        review.comment = None;
        if let Some(row) = view::row_index(&rows, to) {
            self.view_show_row(&rows, row);
        }
        self.view_announce_cursor();
    }

    fn view_side(&mut self, right: bool) {
        if !self.view_split() {
            return;
        }
        let rows = self.view_rows();
        let review = &mut self.panels.review.view;
        review.right_side = right;
        review.anchor = None;
        review.comment = None;
        if let Some(line) = view::row_index(&rows, review.cursor)
            .and_then(|i| rows.get(i))
            .and_then(|r| r.line(right))
        {
            review.cursor = line;
        }
        self.view_announce_cursor();
    }

    /// The next comment, in file and line order, wrapping at the end.
    fn view_next_comment(&mut self) {
        let files = view::files(&self.panels);
        let mut order: Vec<(usize, u64, u64)> = self
            .panels
            .review
            .comments
            .iter()
            .filter_map(|c| {
                let file = files.iter().position(|f| f.path == c.file)?;
                Some((file, c.line, c.id))
            })
            .collect();
        order.sort_unstable();
        if order.is_empty() {
            return;
        }
        let chosen = self.panels.review.view.comment;
        let next = order
            .iter()
            .position(|o| Some(o.2) == chosen)
            .map_or(0, |i| (i + 1) % order.len());
        let (file, _, id) = order[next];
        if view::current_file(&self.panels, &files) != Some(file) {
            self.view_select_file(file);
        }
        self.view_show_comment(id);
    }

    pub(super) fn view_show_comment(&mut self, id: u64) {
        let rows = self.view_rows();
        let Some(head) = rows.iter().position(|r| *r == Row::Head(id)) else {
            return;
        };
        let right = self.panels.review.view.right_side;
        let review = &mut self.panels.review.view;
        review.comment = Some(id);
        review.anchor = None;
        if let Some(line) = rows[..head].iter().rev().find_map(|r| r.line(right)) {
            review.cursor = line;
        }
        // The line above the comment and the comment's first rows.
        let end = (head + 3).min(rows.len().saturating_sub(1));
        self.view_show_row(&rows, end);
        self.view_show_row(&rows, head.saturating_sub(2));
        if let Some(c) = self.panels.review.comments.iter().find(|c| c.id == id) {
            let words = format!("{}. {}", c.spoken(), c.first_line());
            self.announce(words);
        }
    }

    /// Whether the cursor's line is on screen. When it is not, it is brought there and nothing
    /// is done with it: a key never acts on a line the person cannot see.
    fn view_cursor_seen(&mut self) -> bool {
        let rows = self.view_rows();
        let (layout, strip) = self.view_strip(&rows);
        let first = strip.first(self.panels.review.view.first, layout.height());
        match view::row_index(&rows, self.panels.review.view.cursor) {
            Some(row) if strip.visible(first, layout.height()).contains(&row) => return true,
            Some(row) => self.view_show_row(&rows, row),
            None => {
                // The reading changed under the cursor: it starts again at the first line.
                let right = self.panels.review.view.right_side;
                let line = rows.iter().find_map(|r| r.line(right));
                self.panels.review.view.cursor = line.unwrap_or(0);
                self.panels.review.view.anchor = None;
                if let Some(row) = line.and_then(|line| view::row_index(&rows, line)) {
                    self.view_show_row(&rows, row);
                }
            }
        }
        self.view_announce_cursor();
        false
    }

    fn view_comment_form(&mut self) {
        let (lines, nos) = view::lines(&self.panels);
        let review = &self.panels.review;
        if lines.is_empty() {
            return;
        }
        let at = review.view.cursor.min(lines.len() - 1);
        let from = review.view.anchor.unwrap_or(at);
        let target = review_target(&lines, &nos, from, at);
        if let Some(target) = target
            && !self.review_off()
            && !self.panels.review.tree.is_empty()
        {
            self.open_comment_form(target);
        }
    }

    /// The first press asks, the second deletes.
    pub(super) fn view_delete(&mut self, index: usize) {
        let Some(comment) = self.panels.review.comments.get(index).cloned() else {
            return;
        };
        if self.panels.review.view.armed != Some(comment.id) {
            self.panels.review.view.armed = Some(comment.id);
            self.panels.review.view.comment = Some(comment.id);
            self.announce(format!(
                "Press Delete again to delete the comment on {}",
                comment.location()
            ));
            return;
        }
        self.panels.review.view.armed = None;
        self.panels.review.view.comment = None;
        let params = json!({"path": self.panels.review.repo, "id": comment.id});
        self.review_call("review.delete", params, |value| Reply::Changed { value });
    }

    /// Every key while the view is up.
    pub(in crate::app) fn review_view_key(&mut self, key: &WinitKey) -> bool {
        if self.chord_held() && !matches!(key, WinitKey::Named(NamedKey::Escape)) {
            return true;
        }
        let armed = std::mem::take(&mut self.panels.review.view.armed);
        self.panels.review.status = None;
        let visible = self.review_view_layout().visible() as isize;
        match key {
            // Esc ends a selection; it never closes the tab.
            WinitKey::Named(NamedKey::Escape) => {
                self.panels.review.view.anchor = None;
            }
            WinitKey::Named(NamedKey::ArrowDown) => self.view_move(true),
            WinitKey::Named(NamedKey::ArrowUp) => self.view_move(false),
            WinitKey::Named(NamedKey::ArrowLeft) => self.view_side(false),
            WinitKey::Named(NamedKey::ArrowRight) => self.view_side(true),
            WinitKey::Named(NamedKey::PageDown) => self.view_scroll(visible),
            WinitKey::Named(NamedKey::PageUp) => self.view_scroll(-visible),
            WinitKey::Named(NamedKey::Enter) => {
                if self.view_cursor_seen() {
                    self.view_comment_form();
                }
            }
            WinitKey::Named(NamedKey::Space) => {
                if let Some(index) = self.view_comment() {
                    self.review_resolve(index);
                }
            }
            // A Mac's delete key is Backspace.
            WinitKey::Named(NamedKey::Delete | NamedKey::Backspace) => {
                if let Some(index) = self.view_comment() {
                    self.panels.review.view.armed = armed;
                    self.view_delete(index);
                }
            }
            WinitKey::Character(c) => match c.to_ascii_lowercase().as_str() {
                "e" => {
                    if let Some(index) = self.view_comment() {
                        self.review_edit(index);
                    }
                }
                "l" => self.view_next_comment(),
                "s" => self.review_send(),
                "[" => self.view_step_file(false),
                "]" => self.view_step_file(true),
                "u" => self.view_mode(!self.panels.review.view.split),
                "v" => self.review_set_since(!self.panels.review.show_since),
                "r" => {
                    if self.view_cursor_seen() {
                        self.review_ask_undo(self.panels.review.view.cursor);
                    }
                }
                "z" => self.review_undo_last(),
                _ => {}
            },
            _ => {}
        }
        self.force_dirty = true;
        true
    }

    fn view_mode(&mut self, split: bool) {
        if split && !self.review_view_layout().split_allowed {
            self.review_status("Too narrow for side by side");
            return;
        }
        let review = &mut self.panels.review.view;
        review.split = split;
        review.first = 0;
        review.anchor = None;
        let cursor = review.cursor;
        if split {
            // Side by side, a removed line is on the left and an added one on the right.
            let (lines, _) = view::lines(&self.panels);
            match lines.get(cursor).map(|l| l.0) {
                Some(DiffKind::Del) => self.panels.review.view.right_side = false,
                Some(DiffKind::Add) => self.panels.review.view.right_side = true,
                _ => {}
            }
        }
        let rows = self.view_rows();
        if let Some(row) = view::row_index(&rows, cursor) {
            self.view_show_row(&rows, row);
        }
        self.announce(if split { "Side by side" } else { "Unified" }.to_owned());
    }

    pub(super) fn view_line_press(&mut self, at: usize, right: bool, extend: bool) {
        let (lines, nos) = view::lines(&self.panels);
        if at >= lines.len() {
            return;
        }
        let review = &mut self.panels.review.view;
        review.right_side = right;
        review.comment = None;
        if extend {
            let from = review.anchor.unwrap_or(review.cursor.min(lines.len() - 1));
            review.anchor = Some(from);
            review.cursor = within_hunk(&nos, from, at);
        } else if lines[at].0 == DiffKind::Hunk
            && let Some((first, last)) = review_hunk_rows(&lines, &nos, nos[at].hunk)
        {
            // The `@@` row stands for its hunk.
            review.anchor = Some(first);
            review.cursor = last;
        } else {
            review.anchor = None;
            review.cursor = at;
        }
        self.view_announce_cursor();
    }

    fn view_press(&mut self, hit: ViewHit, extend: bool) {
        let index =
            |app: &Self, id: u64| app.panels.review.comments.iter().position(|c| c.id == id);
        if !matches!(hit, ViewHit::Delete(_)) {
            self.panels.review.view.armed = None;
        }
        self.panels.review.status = None;
        match hit {
            ViewHit::Send => self.review_send(),
            ViewHit::Unified => self.view_mode(false),
            ViewHit::Split => self.view_mode(true),
            ViewHit::All => self.review_set_since(false),
            ViewHit::Since => self.review_set_since(true),
            ViewHit::Prev => self.view_step_file(false),
            ViewHit::Next => self.view_step_file(true),
            ViewHit::File(i) => self.view_select_file(i),
            ViewHit::Line(at, right) | ViewHit::Number(at, right) => {
                self.view_line_press(at, right, extend);
            }
            ViewHit::Gutter(at, right) => {
                let covering = self.panels.review.view.anchor.is_some_and(|a| {
                    let c = self.panels.review.view.cursor;
                    a != c && at >= a.min(c) && at <= a.max(c)
                });
                if !covering {
                    self.view_line_press(at, right, false);
                    if let Some(found) = self.view_comment() {
                        let id = self.panels.review.comments[found].id;
                        return self.view_show_comment(id);
                    }
                }
                self.view_comment_form();
            }
            ViewHit::Box(hit) => self.review_card(hit),
            ViewHit::Sheet(hit) => self.sheet_act(hit),
            ViewHit::UndoHunk(at) => self.review_ask_undo(at),
            ViewHit::Comment(id) => self.panels.review.view.comment = Some(id),
            ViewHit::Edit(id) => {
                self.panels.review.view.comment = Some(id);
                if let Some(i) = index(self, id) {
                    self.review_edit(i);
                }
            }
            ViewHit::Resolve(id) => {
                self.panels.review.view.comment = Some(id);
                if let Some(i) = index(self, id) {
                    self.review_resolve(i);
                }
            }
            ViewHit::Delete(id) => {
                if let Some(i) = index(self, id) {
                    self.view_delete(i);
                }
            }
            ViewHit::Undo => self.review_undo_last(),
        }
    }

    /// A press of the button: on a diff line it may become a drag, anything else acts at once.
    fn view_mouse_press(&mut self, hit: ViewHit, extend: bool) {
        let (at, right, origin) = match hit {
            ViewHit::Gutter(at, right) => (at, right, ReviewDragOrigin::Mark),
            ViewHit::Number(at, right) => (at, right, ReviewDragOrigin::Number),
            ViewHit::Line(at, right) => (at, right, ReviewDragOrigin::Code),
            _ => return self.view_press(hit, extend),
        };
        // A `@@` row is a click: it stands for its hunk.
        let on_header = view::lines(&self.panels)
            .0
            .get(at)
            .is_none_or(|l| l.0 == DiffKind::Hunk);
        if on_header {
            return self.view_press(hit, extend);
        }
        let review = &self.panels.review.view;
        let before = ReviewDragBefore::View {
            anchor: review.anchor,
            cursor: review.cursor,
        };
        self.panels.review.view.armed = None;
        self.panels.review.status = None;
        // A press in the code selects its line at once, as a click does.
        if origin == ReviewDragOrigin::Code {
            self.view_press(hit.clone(), extend);
        } else {
            self.panels.review.view.right_side = right;
        }
        let dragging = self.review_drag_begin(true, at, right, origin, extend, before);
        if !dragging && origin != ReviewDragOrigin::Code {
            self.view_press(hit, extend);
        }
    }

    pub(in crate::app) fn review_view_click(&mut self) {
        let layout = self.review_view_layout();
        if let Some(hit) = view::view_hit(&layout, &self.panels, self.logical_pointer()) {
            self.view_mouse_press(hit, self.modifiers.shift_key());
            self.force_dirty = true;
        }
    }

    pub(in crate::app) fn review_view_hover(&mut self) {
        let layout = self.review_view_layout();
        let hit = view::view_hit(&layout, &self.panels, self.logical_pointer());
        if self.panels.review.view.hover != hit {
            self.panels.review.view.hover = hit;
            self.view_done();
        }
    }

    pub(in crate::app) fn review_view_wheel(&mut self, delta: MouseScrollDelta) {
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.scale / WHEEL_LINE,
        };
        if !lines.is_finite() {
            return;
        }
        let travel = self.panels.review.view.wheel + lines;
        let whole = travel.trunc();
        self.panels.review.view.wheel = travel - whole;
        let layout = self.review_view_layout();
        let whole = whole as isize;
        if contains(layout.files, self.logical_pointer()) {
            let files = view::files(&self.panels);
            let most = view::list_rows(&self.panels, &files)
                .len()
                .saturating_sub(layout.file_rows());
            let first = &mut self.panels.review.view.file_first;
            *first = first.saturating_add_signed(whole).min(most);
        } else {
            self.view_scroll(whole);
        }
        self.sync();
    }

    pub(in crate::app) fn review_view_accessible_click(&mut self, node: u64) {
        let Some(mut hit) = view::view_node(node, &self.panels) else {
            return;
        };
        if let ViewHit::Line(at, _) = hit {
            let (lines, _) = view::lines(&self.panels);
            let removed = lines.get(at).is_some_and(|l| l.0 == DiffKind::Del);
            hit = ViewHit::Line(at, !removed);
        }
        self.view_press(hit, false);
    }
}
