//! A held press on a diff line, in the side panel and the wide view: it follows the pointer
//! through the hunk, scrolls when the pointer is past the top or bottom edge, and on release
//! asks for a comment on the lines covered. Nothing here reaches a terminal, and nothing is
//! scheduled unless a press is held past an edge.

use super::super::super::panels::DIFF_LINE;
use super::super::super::panels::review_view::{self as view, Row};
use super::super::super::panels::{
    DiffKind, ReviewDrag, ReviewDragBefore, ReviewDragContext, ReviewDragOrigin, ReviewMode,
    SCROLL_EVERY, commentable, line_numbers, panel_layout, review_target_side, within_hunk,
};
use super::*;
use std::time::Instant;

/// Every this many points past the edge scrolls one more row a step, up to [`SCROLL_MOST`].
const SCROLL_REACH: f32 = 24.0;
const SCROLL_MOST: i32 = 4;

impl App {
    fn review_drag_context(&self, in_view: bool) -> Option<ReviewDragContext> {
        let (path, lines, split) = if in_view {
            if self.overlay != Overlay::ReviewView {
                return None;
            }
            let split = self.panels.review.view.split && self.review_view_layout().split_allowed;
            let path = view::shown_path(&self.panels)?;
            (path, view::lines(&self.panels).0, split)
        } else {
            if self.overlay != Overlay::None
                || self.geometry().right_panel.is_none()
                || !self.panels.review_here()
                || (self.panels.split_changes() && self.panels.shown_file().is_none())
                || self.panels.review.mode != ReviewMode::Normal
            {
                return None;
            }
            let path = self.panels.selected_file()?.path.clone();
            (path, self.panels.review_rows().0, false)
        };
        Some(ReviewDragContext {
            workspace: self.workspace.clone(),
            tab: self.tab.clone(),
            pane: self.focused.clone(),
            repo: self.panels.review.repo.clone(),
            tree: self.panels.review.tree.clone(),
            path,
            split,
            lines,
        })
    }

    /// Takes the press on line `at` as the start of a drag. False when the line takes no
    /// comment, so the press is only a click.
    pub(super) fn review_drag_begin(
        &mut self,
        in_view: bool,
        at: usize,
        right_side: bool,
        origin: ReviewDragOrigin,
        extend: bool,
        before: ReviewDragBefore,
    ) -> bool {
        let Some(context) = self.review_drag_context(in_view) else {
            return false;
        };
        let nos = line_numbers(&context.lines);
        if !nos.get(at).is_some_and(|&no| commentable(no))
            || (self.panels.review.tree.is_empty() && !self.panels.review.off)
        {
            return false;
        }
        // Shift starts from the selection that was there, and counts as dragged.
        let from = before
            .from()
            .filter(|&i| extend && nos.get(i).is_some_and(|&no| commentable(no)))
            .unwrap_or(at);
        let to = within_hunk(&nos, from, at);
        self.panels.review.drag = Some(ReviewDrag {
            view: in_view,
            origin,
            from,
            to,
            right_side,
            moved: from != to && origin != ReviewDragOrigin::Code,
            before,
            context,
            due: None,
        });
        self.force_dirty = true;
        true
    }

    /// The drag in progress, if what it was started in is still there.
    fn review_drag_live(&self) -> bool {
        let Some(drag) = &self.panels.review.drag else {
            return false;
        };
        self.review_drag_context(drag.view).as_ref() == Some(&drag.context)
    }

    /// Ends the drag without opening anything, putting the selection back where the lines are
    /// still the same.
    pub(in crate::app) fn review_drag_cancel(&mut self) -> bool {
        let Some(drag) = self.panels.review.drag.take() else {
            return false;
        };
        let lines = if drag.view {
            view::lines(&self.panels).0
        } else {
            self.panels.review_rows().0
        };
        if lines == drag.context.lines {
            match drag.before {
                ReviewDragBefore::View { anchor, cursor } => {
                    let review = &mut self.panels.review.view;
                    (review.anchor, review.cursor) = (anchor, cursor);
                }
                ReviewDragBefore::Panel(select) => self.panels.review.select = select,
            }
        }
        self.force_dirty = true;
        true
    }

    /// How far past an edge the pointer is, as rows per step: negative is up.
    fn review_drag_edge(&self) -> i32 {
        let Some(drag) = &self.panels.review.drag else {
            return 0;
        };
        let (top, bottom, can_up, can_down) = if drag.view {
            let layout = self.review_view_layout();
            let visible = layout.visible();
            let len = self.view_rows().len();
            let first = view::first_row(self.panels.review.view.first, len, visible);
            let top = layout.row(0)[1];
            (
                top,
                top + visible as f32 * view::ROW,
                first > 0,
                first + visible < len,
            )
        } else {
            let Some(rect) = self.geometry().right_panel else {
                return 0;
            };
            let layout = panel_layout(rect, &self.panels);
            let rows = layout.diff_rows();
            let top = layout.body[1] + layout.head;
            let first = self.panels.diff_first;
            (
                top,
                top + rows as f32 * DIFF_LINE,
                first > 0,
                first + rows < drag.context.lines.len(),
            )
        };
        let y = self.logical_pointer()[1];
        let past = |d: f32| ((d / SCROLL_REACH) as i32 + 1).min(SCROLL_MOST);
        if y < top && can_up {
            -past(top - y)
        } else if y >= bottom && can_down {
            past(y - bottom)
        } else {
            0
        }
    }

    /// The diff line the pointer stands for: the row under it, or the nearest one of the
    /// drag's half towards where it started, kept inside the hunk.
    fn review_drag_line(&self) -> Option<usize> {
        let drag = self.panels.review.drag.as_ref()?;
        let lines = &drag.context.lines;
        let nos = line_numbers(lines);
        let y = self.logical_pointer()[1];
        let at = if drag.view {
            let layout = self.review_view_layout();
            let rows = self.view_rows();
            let visible = layout.visible();
            if rows.is_empty() || visible == 0 {
                return None;
            }
            let first = view::first_row(self.panels.review.view.first, rows.len(), visible);
            let n = ((y - layout.row(0)[1]) / view::ROW).floor().max(0.0) as usize;
            let under = (first + n.min(visible - 1)).min(rows.len() - 1);
            let start = view::row_index(&rows, drag.from)?;
            let line = |row: &Row| match row {
                Row::Line { left, right } if drag.context.split => {
                    if drag.right_side {
                        *right
                    } else {
                        *left
                    }
                }
                Row::Line { left, right } => left.or(*right),
                _ => None,
            };
            if under >= start {
                rows[start..=under].iter().rev().find_map(line)?
            } else {
                rows[under..=start].iter().find_map(line)?
            }
        } else {
            let layout = panel_layout(self.geometry().right_panel?, &self.panels);
            let rows = layout.diff_rows();
            if rows == 0 || lines.is_empty() {
                return None;
            }
            let n = ((y - layout.body[1] - layout.head) / DIFF_LINE)
                .floor()
                .max(0.0) as usize;
            (self.panels.diff_first + n.min(rows - 1)).min(lines.len() - 1)
        };
        let mut at = within_hunk(&nos, drag.from, at);
        // The `@@` row and `\ No newline` take no comment: stop at the line beside them.
        while at != drag.from && (lines[at].0 == DiffKind::Hunk || !commentable(nos[at])) {
            at = if at > drag.from { at - 1 } else { at + 1 };
        }
        Some(at)
    }

    /// The pointer moved or the diff scrolled under it: the range follows.
    pub(in crate::app) fn review_drag_moved(&mut self) {
        if self.panels.review.drag.is_none() {
            return;
        }
        if !self.review_drag_live() {
            self.review_drag_cancel();
            self.sync();
            return;
        }
        let at = self.review_drag_line();
        let edge = self.review_drag_edge();
        let Some(drag) = self.panels.review.drag.as_mut() else {
            return;
        };
        if let Some(at) = at
            && at != drag.to
        {
            drag.to = at;
            drag.moved = true;
            self.force_dirty = true;
        }
        if edge == 0 {
            drag.due = None;
        } else if drag.due.is_none() {
            drag.due = Some(Instant::now() + SCROLL_EVERY);
        }
        if self.force_dirty {
            self.sync();
        }
    }

    /// Called once per turn of the event loop: drops a drag whose ground is gone and takes an
    /// auto-scroll step that is due. Returns when to be woken next; `None` while nothing
    /// scrolls, so a held or absent press costs no frames.
    pub(in crate::app) fn review_drag_tick(&mut self, now: Instant) -> Option<Instant> {
        self.panels.review.drag.as_ref()?;
        if !self.review_drag_live() {
            self.review_drag_cancel();
            return None;
        }
        let edge = self.review_drag_edge();
        let drag = self.panels.review.drag.as_mut()?;
        if edge == 0 {
            drag.due = None;
            return None;
        }
        let due = *drag.due.get_or_insert(now + SCROLL_EVERY);
        if now < due {
            return Some(due);
        }
        if drag.view {
            self.view_scroll(edge as isize);
        } else if let Some(rect) = self.geometry().right_panel {
            let rows = panel_layout(rect, &self.panels).diff_rows();
            let most = self.panels.review_rows().0.len().saturating_sub(rows);
            self.panels.diff_first = self
                .panels
                .diff_first
                .saturating_add_signed(edge as isize)
                .min(most);
        }
        self.force_dirty = true;
        let next = (self.review_drag_edge() != 0).then(|| now + SCROLL_EVERY);
        if let Some(drag) = self.panels.review.drag.as_mut() {
            drag.due = next;
        }
        self.review_drag_moved();
        next
    }

    /// The button came up. True when a drag had the press.
    pub(in crate::app) fn review_drag_release(&mut self) -> bool {
        if self.panels.review.drag.is_none() {
            return false;
        }
        if !self.review_drag_live() {
            self.review_drag_cancel();
            self.sync();
            return true;
        }
        let Some(drag) = self.panels.review.drag.take() else {
            return false;
        };
        let side = drag.context.split.then_some(drag.right_side);
        if drag.moved {
            self.review_open_range(drag.view, drag.from, drag.to, side);
        } else if drag.origin != ReviewDragOrigin::Code {
            self.review_drag_clicked(&drag);
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The `+`, the dot or a number pressed and released on one line. The `+` inside a
    /// selection of several comments on all of it; the dot shows the comments.
    fn review_drag_clicked(&mut self, drag: &ReviewDrag) {
        let at = drag.from;
        let side = drag.context.split.then_some(drag.right_side);
        let mark = drag.origin == ReviewDragOrigin::Mark;
        let covering = drag
            .before
            .range()
            .filter(|&(a, b)| mark && a != b && at >= a.min(b) && at <= a.max(b));
        if let Some((a, b)) = covering {
            return self.review_open_range(drag.view, a, b, side);
        }
        if mark {
            if drag.view {
                self.view_line_press(at, drag.right_side, false);
                if let Some(found) = self.view_comment() {
                    let id = self.panels.review.comments[found].id;
                    return self.view_show_comment(id);
                }
            } else if let Some(index) = self.review_comment_at(at) {
                return self.review_show_list(index);
            }
        }
        self.review_open_range(drag.view, at, at, side);
    }

    /// A range of lines was chosen with the pointer: it shows as selected and the comment on it
    /// is asked for. An inline comment box takes the place of the form here.
    fn review_open_range(&mut self, in_view: bool, from: usize, to: usize, side: Option<bool>) {
        let (lines, nos) = if in_view {
            view::lines(&self.panels)
        } else {
            self.panels.review_rows()
        };
        let Some(target) = review_target_side(&lines, &nos, from, to, side) else {
            return;
        };
        if self.review_off() || self.panels.review.tree.is_empty() {
            return;
        }
        if in_view {
            let review = &mut self.panels.review.view;
            review.anchor = (from != to).then_some(from);
            review.cursor = to;
            review.comment = None;
        } else {
            self.panels.review.select = Some((from, to));
        }
        self.open_comment_form(target);
    }
}
