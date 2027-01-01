//! The wide review view: where its parts sit, the rows of the diff (unified or old beside new)
//! with each comment under the lines it is about, what a point means and what a screen reader
//! hears. Pure; the drawing is in `review_view_draw.rs`, the keys and clicks in
//! `panel_ctl/review_view.rs`.
//!
//! Rows name lines by their index in the same [`PanelsState::review_rows`] the panel uses, so a
//! selection means the same thing here as in the panel.

use super::card::CardHit;
use super::diff_cache::FileRows;
use super::rows::orphan;
use super::strip::Strip;
use super::*;
use crate::app::kit;

#[path = "review_file_list.rs"]
mod file_list;
use file_list::{ListRow, file_contributor};
pub(in crate::app) use file_list::{file_list_row, file_step_order, list_rows};

#[cfg(test)]
pub(in crate::app) use super::rows::HOLDS;
pub(in crate::app) use super::rows::{ROW, Row, row_index};

#[path = "review_view_draw.rs"]
mod draw;
#[cfg(test)]
pub(in crate::app) use draw::empty_words;
pub(in crate::app) use draw::{draw, draw_sheet, hunk_undo_draw};

const HEAD: f32 = 40.0;
const FOOTER: f32 = 30.0;
const FILE_HEAD: f32 = 28.0;
/// The file list shows from this card width on.
const LIST_FROM: f32 = 720.0;
/// Old beside new needs this much for the diff column.
const SPLIT_FROM: f32 = 760.0;
/// Left of the text: the comment mark, the old number and the new one.
pub(in crate::app) const UNIFIED_GUTTER: f32 = 102.0;
/// Left of the text of one half: the comment mark and its number.
pub(in crate::app) const SPLIT_GUTTER: f32 = 58.0;
/// A comment's text is drawn inset by this much.
pub(in crate::app) const COMMENT_INSET: f32 = 24.0;
/// The longest part of a comment a screen reader gets in one node.
const SPOKEN_PART: usize = 500;

/// The view's own state; it goes with the checkout it was built for.
#[derive(Debug, Default)]
pub(in crate::app) struct ViewState {
    /// Old beside new, when the window is wide enough.
    pub split: bool,
    /// The first row of the diff column shown.
    pub first: usize,
    /// The first file of the list shown.
    pub file_first: usize,
    /// The line cursor: an index into the file's diff lines.
    pub cursor: usize,
    pub anchor: Option<usize>,
    /// Which half the cursor is on, side by side.
    pub right_side: bool,
    /// The comment the keys act on.
    pub comment: Option<u64>,
    /// Delete was pressed once on this comment.
    pub armed: Option<u64>,
    /// The shown file has comments but no changes now.
    pub orphan: Option<String>,
    pub hover: Option<ViewHit>,
    /// What is left of a wheel movement shorter than a row.
    pub wheel: f32,
}

impl ViewState {
    /// Another file or another reading: rows chosen before mean nothing.
    pub(in crate::app) fn file_changed(&mut self) {
        self.anchor = None;
        self.armed = None;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ViewLayout {
    pub card: Rect,
    pub title: Rect,
    pub close: Rect,
    pub send: Rect,
    /// Unified | Split.
    pub mode: Rect,
    /// All | Since sent; empty until something was sent.
    pub since: Rect,
    /// The file list; empty in a narrow window, where the file head steps through files.
    pub files: Rect,
    pub file_head: Rect,
    pub prev: Rect,
    pub next: Rect,
    pub diff: Rect,
    pub footer: Rect,
    pub split_allowed: bool,
}

impl ViewLayout {
    pub(in crate::app) fn visible(&self) -> usize {
        ((self.diff[3] - 8.0) / ROW).floor().max(0.0) as usize
    }

    /// The height the diff's rows have.
    pub(in crate::app) fn height(&self) -> f32 {
        (self.diff[3] - 8.0).max(0.0)
    }

    /// Where row `i` sits when the diff is scrolled to `first`.
    pub(in crate::app) fn place(&self, strip: &Strip, first: usize, i: usize) -> Rect {
        [
            self.diff[0],
            self.diff[1] + 4.0 + strip.offset(first, i),
            self.diff[2],
            strip.height(i),
        ]
    }

    pub(in crate::app) fn file_rows(&self) -> usize {
        (self.files[3] / super::super::right::LIST_ROW)
            .floor()
            .max(0.0) as usize
    }

    /// The footer's Undo.
    pub(in crate::app) fn undo(&self) -> Rect {
        let w = kit::button_width("Undo", None, true) - 6.0;
        [
            self.footer[0] + self.footer[2] - w,
            self.footer[1] + 3.0,
            w,
            24.0,
        ]
    }
}

/// The layout of the view inside `card`.
pub(in crate::app) fn view_layout(card: Rect, since: bool) -> ViewLayout {
    let [x, y, w, h] = card;
    let close = [x + w - 8.0 - 26.0, y + 7.0, 26.0, 26.0];
    let send_w = kit::button_width(&send_label(88), None, true) - 6.0;
    let send = [close[0] - 6.0 - send_w, y + 8.0, send_w, 24.0];
    let mode = [send[0] - 10.0 - 184.0, y + 8.0, 184.0, 24.0];
    let since_rect = if since {
        let w = since_width();
        [mode[0] - 10.0 - w, y + 8.0, w, 24.0]
    } else {
        [mode[0], y + 8.0, 0.0, 0.0]
    };
    let title_end = since_rect[0] - 10.0;
    let title = [x + 14.0, y, (title_end - x - 14.0).max(0.0), HEAD];
    let body_top = y + HEAD;
    let body_h = (h - HEAD - FOOTER).max(0.0);
    let list_w = if w >= LIST_FROM {
        (w * 0.22).clamp(180.0, 300.0)
    } else {
        0.0
    };
    let files = [x + 8.0, body_top, list_w, body_h];
    let dx = if list_w > 0.0 {
        files[0] + list_w + 8.0
    } else {
        x + 8.0
    };
    let dw = (x + w - 8.0 - dx).max(0.0);
    let file_head = [dx, body_top, dw, FILE_HEAD];
    let next = [dx + dw - 26.0, body_top + 3.0, 22.0, 22.0];
    let prev = [next[0] - 104.0, body_top + 3.0, 22.0, 22.0];
    let diff = [
        dx,
        body_top + FILE_HEAD,
        dw,
        (body_h - FILE_HEAD - 4.0).max(0.0),
    ];
    let footer = [x + 12.0, y + h - FOOTER, (w - 24.0).max(0.0), FOOTER];
    ViewLayout {
        card,
        title,
        close,
        send,
        mode,
        since: since_rect,
        files,
        file_head,
        prev,
        next,
        diff,
        footer,
        split_allowed: dw >= SPLIT_FROM,
    }
}

/// One file of the list: a changed one, or one that only has comments now.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct FileItem {
    pub path: String,
    pub status: Option<char>,
    pub comments: usize,
}

pub(in crate::app) fn files(state: &PanelsState) -> Vec<FileItem> {
    let count = |path: &str| {
        state
            .review
            .comments
            .iter()
            .filter(|c| c.file == path)
            .count()
    };
    let mut out: Vec<FileItem> = state
        .changes
        .files
        .iter()
        .map(|f| FileItem {
            path: f.path.clone(),
            status: Some(f.status),
            comments: count(&f.path),
        })
        .collect();
    for c in &state.review.comments {
        if !out.iter().any(|f| f.path == c.file) {
            out.push(FileItem {
                path: c.file.clone(),
                status: None,
                comments: count(&c.file),
            });
        }
    }
    out
}

/// The index in [`files`] of the file shown.
pub(in crate::app) fn current_file(state: &PanelsState, files: &[FileItem]) -> Option<usize> {
    if files.is_empty() {
        return None;
    }
    let wanted = orphan(state).and_then(|path| files.iter().position(|f| f.path == *path));
    let chosen = if state.selected < state.changes.files.len() {
        state.selected
    } else {
        0
    };
    Some(wanted.unwrap_or(chosen))
}

/// Where the rows of the wide view sit.
pub(in crate::app) fn strip(state: &PanelsState, rows: &[Row], layout: &ViewLayout) -> Strip {
    super::rows::strip(state, rows, layout.diff[2], COMMENT_INSET)
}

/// The first row shown: the scroll, kept inside what there is.
pub(in crate::app) fn first_row(first: usize, rows: usize, visible: usize) -> usize {
    first.min(rows.saturating_sub(visible))
}

/// The half the cursor ring is drawn on in a side-by-side row: the one holding the cursor's
/// line, and when both hold it, the side chosen.
pub(in crate::app) fn cursor_half(
    left: Option<usize>,
    right: Option<usize>,
    cursor: usize,
    right_side: bool,
) -> Option<bool> {
    match (left == Some(cursor), right == Some(cursor)) {
        (true, true) => Some(right_side),
        (true, false) => Some(false),
        (false, true) => Some(true),
        (false, false) => None,
    }
}

/// The same as [`lines`] without copying them, for drawing and hit testing.
pub(in crate::app) fn held_lines(state: &PanelsState) -> FileRows {
    state
        .selected_file()
        .filter(|_| orphan(state).is_none())
        .map_or_else(Default::default, |f| state.file_rows(&f.path))
}

/// The diff lines of the shown file (none for a file with no changes), numbered.
pub(in crate::app) fn lines(state: &PanelsState) -> (Vec<(DiffKind, String)>, Vec<LineNo>) {
    if orphan(state).is_some() {
        (Vec::new(), Vec::new())
    } else {
        state.review_rows()
    }
}

pub(in crate::app) fn shown_path(state: &PanelsState) -> Option<String> {
    orphan(state)
        .cloned()
        .or_else(|| state.selected_file().map(|f| f.path.clone()))
        // With nothing changed, the first file that has comments.
        .or_else(|| files(state).into_iter().next().map(|f| f.path))
}

/// The rows of the shown file.
pub(in crate::app) fn rows(state: &PanelsState, split: bool, width: f32) -> Vec<Row> {
    shown_path(state).map_or_else(Vec::new, |path| {
        super::rows::rows(state, &path, split, width, COMMENT_INSET)
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum ViewHit {
    Close,
    Send,
    Unified,
    Split,
    All,
    Since,
    Prev,
    Next,
    /// A file of the list.
    File(usize),
    /// A diff line: its index, and the half it is in side by side.
    Line(usize, bool),
    /// The box a comment is written in, and its buttons.
    Box(CardHit),
    /// The Send sheet, for a screen reader: a press on it is taken before the view.
    Sheet(super::sheet::SheetHit),
    /// The comment mark of a line: comments on it.
    Gutter(usize, bool),
    /// A line number.
    Number(usize, bool),
    UndoHunk(usize),
    Edit(u64),
    Resolve(u64),
    Delete(u64),
    Comment(u64),
    Undo,
}

/// What `point` means. Everything inside the view that is nothing else is `None`.
pub(in crate::app) fn view_hit(
    layout: &ViewLayout,
    state: &PanelsState,
    point: Point,
) -> Option<ViewHit> {
    if contains(layout.close, point) {
        return Some(ViewHit::Close);
    }
    if contains(layout.send, point) {
        return Some(ViewHit::Send);
    }
    if contains(layout.mode, point) {
        return if point[0] < layout.mode[0] + layout.mode[2] * 0.5 {
            Some(ViewHit::Unified)
        } else {
            layout.split_allowed.then_some(ViewHit::Split)
        };
    }
    if contains(layout.since, point) {
        return Some(if since_picks_sent(layout.since, point) {
            ViewHit::Since
        } else {
            ViewHit::All
        });
    }
    if state.review.undo.is_some() && contains(layout.undo(), point) {
        return Some(ViewHit::Undo);
    }
    let files = files(state);
    if contains(layout.files, point) {
        let n = ((point[1] - layout.files[1]) / super::super::right::LIST_ROW) as usize;
        let rows = list_rows(state, &files);
        let index = first_row(state.review.view.file_first, rows.len(), layout.file_rows()) + n;
        return match rows.get(index) {
            Some(ListRow::File(file)) if n < layout.file_rows() => Some(ViewHit::File(*file)),
            _ => None,
        };
    }
    if layout.files[2] <= 0.0 && files.len() > 1 {
        if contains(layout.prev, point) {
            return Some(ViewHit::Prev);
        }
        if contains(layout.next, point) {
            return Some(ViewHit::Next);
        }
    }
    if !contains(layout.diff, point) {
        return None;
    }
    let split = state.review.view.split && layout.split_allowed;
    let all = rows(state, split, layout.diff[2]);
    let strip = strip(state, &all, layout);
    let first = strip.first(state.review.view.first, layout.height());
    let n = strip.at(first, layout.height(), point[1] - layout.diff[1] - 4.0)?;
    let row = all.get(n)?;
    let rect = layout.place(&strip, first, n);
    match row {
        Row::Note(_) => None,
        Row::Head(_) | Row::Body(..) | Row::Foot(_) | Row::Compose => {
            Some(
                match super::card::hit(state, row, rect, COMMENT_INSET, point)? {
                    CardHit::Edit(id) => ViewHit::Edit(id),
                    CardHit::Resolve(id) => ViewHit::Resolve(id),
                    CardHit::Delete(id) => ViewHit::Delete(id),
                    CardHit::Comment(id) => ViewHit::Comment(id),
                    hit => ViewHit::Box(hit),
                },
            )
        }
        Row::Hunk(i) => {
            let diff = &held_lines(state).0;
            Some(
                if contains(hunk_undo_button(rect), point) && hunk_undoable(state, diff, *i) {
                    ViewHit::UndoHunk(*i)
                } else {
                    ViewHit::Line(*i, state.review.view.right_side)
                },
            )
        }
        Row::Line { left, right } => {
            let half = rect[2] * 0.5;
            let right_side = !split || point[0] >= rect[0] + half;
            let line = if !split {
                left.or(*right)
            } else if right_side {
                *right
            } else {
                *left
            }?;
            let start = if split && right_side {
                rect[0] + half
            } else {
                rect[0]
            };
            let numbers = if split { SPLIT_GUTTER } else { UNIFIED_GUTTER };
            Some(if point[0] < start + 16.0 {
                ViewHit::Gutter(line, right_side)
            } else if point[0] < start + numbers {
                ViewHit::Number(line, right_side)
            } else {
                ViewHit::Line(line, right_side)
            })
        }
    }
}

// ---------------------------------------------------------- accessibility

pub(in crate::app) const A11Y_WIDE: u64 = super::A11Y_REVIEW + 0x0100_0000;
const A11Y_FILES: u64 = A11Y_WIDE + 0x1000;
const A11Y_DIFF: u64 = A11Y_WIDE + 0x1_0000;
const A11Y_TEXT: u64 = A11Y_WIDE + 0x10_0000;
/// Ids per comment: its text parts, then its three actions.
const PER_COMMENT: u64 = 16;
const ACTIONS_FROM: u64 = 12;

/// Whether an accessibility panel is the view's, which holds the keyboard while it is up.
pub(in crate::app) fn view_owns(panel: u64) -> bool {
    panel == A11Y_WIDE
}

/// What pressing a node of the view does.
pub(in crate::app) fn view_node(node: u64, state: &PanelsState) -> Option<ViewHit> {
    if let Some(hit) = super::sheet_node(node) {
        return Some(ViewHit::Sheet(hit));
    }
    if let Some(hit) = super::box_node(node) {
        return Some(ViewHit::Box(hit));
    }
    let head = [
        ViewHit::Close,
        ViewHit::Send,
        ViewHit::Unified,
        ViewHit::Split,
        ViewHit::All,
        ViewHit::Since,
        ViewHit::Undo,
    ];
    if (A11Y_WIDE + 1..=A11Y_WIDE + head.len() as u64).contains(&node) {
        return head.get((node - A11Y_WIDE - 1) as usize).cloned();
    }
    if (A11Y_FILES..A11Y_DIFF).contains(&node) {
        let files = files(state);
        return match list_rows(state, &files).get((node - A11Y_FILES) as usize)? {
            ListRow::File(file) => Some(ViewHit::File(*file)),
            ListRow::Heading(_) => None,
        };
    }
    if (A11Y_DIFF..A11Y_TEXT).contains(&node) {
        let line = (node - A11Y_DIFF) as usize;
        return Some(ViewHit::Line(line, true));
    }
    let at = node.checked_sub(A11Y_TEXT)?;
    let id = state.review.comments.get((at / PER_COMMENT) as usize)?.id;
    Some(match (at % PER_COMMENT).checked_sub(ACTIONS_FROM) {
        Some(0) => ViewHit::Edit(id),
        Some(1) => ViewHit::Resolve(id),
        Some(_) => ViewHit::Delete(id),
        None => ViewHit::Comment(id),
    })
}

/// The view as a screen reader meets it: the header's controls, the files, the diff lines on
/// screen with their side, and every comment of the file with its whole text.
pub(in crate::app) fn accessible_view(state: &PanelsState, layout: &ViewLayout) -> AccessiblePanel {
    let view = &state.review.view;
    let split = view.split && layout.split_allowed;
    let mut out: Vec<(u64, String, bool)> = vec![
        (A11Y_WIDE + 1, "Close the review view".into(), false),
        (
            A11Y_WIDE + 2,
            format!("{} to an agent", send_label(state.review.sendable())),
            false,
        ),
        (A11Y_WIDE + 3, "Unified".into(), !split),
    ];
    if layout.split_allowed {
        out.push((A11Y_WIDE + 4, "Side by side".into(), split));
    }
    if state.since_known() {
        out.push((
            A11Y_WIDE + 5,
            "Show all changes".into(),
            !state.review.show_since,
        ));
        out.push((
            A11Y_WIDE + 6,
            "Show changes since you sent".into(),
            state.review.show_since,
        ));
    }
    if state.review.undo.is_some() {
        out.push((A11Y_WIDE + 7, "Undo the last undo".into(), false));
    }
    out.extend(super::accessible_sheet(state));
    out.extend(super::accessible_box(state));
    let files = files(state);
    let current = current_file(state, &files);
    let listed = list_rows(state, &files);
    let grouped = listed.len() != files.len();
    for (i, row) in listed
        .into_iter()
        .enumerate()
        .take((A11Y_DIFF - A11Y_FILES) as usize)
    {
        let file = match row {
            ListRow::Heading(name) => {
                out.push((A11Y_FILES + i as u64, name, false));
                continue;
            }
            ListRow::File(file) => file,
        };
        let f = &files[file];
        let status = f
            .status
            .map_or_else(|| "no changes".into(), |s| s.to_string());
        let mut label = format!("File {}, {status}, {} comments", f.path, f.comments);
        if grouped
            && layout.files[2] <= 0.0
            && let Some(contributor) = file_contributor(state, &f.path)
        {
            label.push_str(", ");
            label.push_str(contributor);
        }
        if grouped && let Some(evidence) = state.changes.attribution.get(&f.path) {
            for mark in evidence.marks() {
                label.push_str(", ");
                label.push_str(mark);
            }
        }
        out.push((A11Y_FILES + i as u64, label, current == Some(file)));
    }
    let held = held_lines(state);
    let (diff, nos) = &*held;
    let path = shown_path(state).unwrap_or_default();
    let all = rows(state, split, layout.diff[2]);
    let strip = strip(state, &all, layout);
    let first = strip.first(view.first, layout.height());
    for row in &all[strip.visible(first, layout.height())] {
        let halves: &[bool] = match row {
            Row::Line { left, right } if split && left != right => &[false, true],
            Row::Line { .. } | Row::Hunk(_) => &[true],
            _ => &[],
        };
        for &right in halves {
            let line = match row {
                Row::Line { left, right: r } if split && left != r => {
                    if right {
                        *r
                    } else {
                        *left
                    }
                }
                _ => row.line(right),
            };
            let Some(line) = line else { continue };
            let side = match (split, row) {
                (true, Row::Line { left, right: r }) if left != r => {
                    if right {
                        "new side, "
                    } else {
                        "old side, "
                    }
                }
                _ => "",
            };
            out.push((
                A11Y_DIFF + line as u64,
                format!(
                    "{side}{}",
                    row_words(diff, nos, line, &state.review.comments, &path)
                ),
                view.cursor == line,
            ));
        }
    }
    for (i, c) in state.review.comments.iter().enumerate() {
        if c.file != path {
            continue;
        }
        let base = A11Y_TEXT + i as u64 * PER_COMMENT;
        let chars: Vec<char> = c.text.chars().collect();
        let head = format!("{}.", c.spoken());
        for (k, part) in chars.chunks(SPOKEN_PART).enumerate().take(4) {
            let part: String = part.iter().collect();
            let words = if k == 0 {
                format!("Comment on {head} {part}")
            } else {
                format!("Comment continued: {part}")
            };
            out.push((base + k as u64, words, view.comment == Some(c.id)));
        }
        let buttons = super::card::buttons(
            [0.0, 0.0, 400.0, ROW],
            0.0,
            c.resolved.is_some(),
            view.armed == Some(c.id),
        );
        for (k, (_, label)) in buttons.iter().enumerate() {
            out.push((
                base + ACTIONS_FROM + k as u64,
                format!("{label} comment on {}", c.location()),
                false,
            ));
        }
    }
    AccessiblePanel {
        id: A11Y_WIDE,
        label: format!("Review. {}", state.review.summary()),
        rows: out,
    }
}
