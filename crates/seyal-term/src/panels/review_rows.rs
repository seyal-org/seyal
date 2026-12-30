//! The rows of a file's diff as both the side panel and the wide view show them: lines, `@@`
//! rows, each comment in full under the lines it is about, and the box a comment is written in.
//! Rows name lines by their index in [`PanelsState::review_rows`]. Built in linear time.

use super::composer::{Composer, Place};
use super::*;
use crate::app::confirm::wrap_review_text;

/// A line of the diff, and of a comment's text.
pub(in crate::app) const ROW: f32 = 18.0;
/// A comment card's first row (space above, then the line) and its last (space below).
pub(in crate::app) const CARD_HEAD: f32 = 28.0;
pub(in crate::app) const CARD_FOOT: f32 = 14.0;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Row {
    Note(&'static str),
    /// A comment's first row: where it is, how it stands, and its buttons.
    Head(u64),
    /// One wrapped line of a comment's text.
    Body(u64, String),
    /// The end of a comment's card.
    Foot(u64),
    /// The box a comment is written in.
    Compose,
    /// The `@@` header, by diff line index.
    Hunk(usize),
    /// Diff line indices: unified rows hold the same index twice.
    Line {
        left: Option<usize>,
        right: Option<usize>,
    },
}

impl Row {
    /// The diff line the cursor stands on when it is on this row.
    pub(in crate::app) fn line(&self, right_side: bool) -> Option<usize> {
        match self {
            Self::Hunk(i) => Some(*i),
            Self::Line { left, right } => {
                if right_side {
                    right.or(*left)
                } else {
                    left.or(*right)
                }
            }
            _ => None,
        }
    }

    pub(in crate::app) fn holds(&self, line: usize) -> bool {
        #[cfg(test)]
        HOLDS.with(|n| n.set(n.get() + 1));
        match self {
            Self::Hunk(i) => *i == line,
            Self::Line { left, right } => *left == Some(line) || *right == Some(line),
            _ => false,
        }
    }

    /// The comment whose card this row is part of.
    pub(in crate::app) fn comment(&self) -> Option<u64> {
        match self {
            Self::Head(id) | Self::Body(id, _) | Self::Foot(id) => Some(*id),
            _ => None,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How often a row was asked whether it holds a line.
    pub(in crate::app) static HOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Above the comments that name no line of the diff (the wide view).
pub(in crate::app) const LOOSE: &str = "Not on a line of this diff";

/// The row holding diff line `line`.
pub(in crate::app) fn row_index(rows: &[Row], line: usize) -> Option<usize> {
    rows.iter().position(|r| r.holds(line))
}

/// The file that has comments but no changes, while it is the one chosen and still so.
pub(super) fn orphan(state: &PanelsState) -> Option<&String> {
    state.review.view.orphan.as_ref().filter(|path| {
        state.review.comments.iter().any(|c| c.file == **path)
            && !state.changes.files.iter().any(|f| f.path == **path)
    })
}

fn diff_part(lines: &[(DiffKind, String)], split: bool) -> Vec<Row> {
    let note = |i: usize| lines[i].0 == DiffKind::Context && lines[i].1.starts_with('\\');
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        match lines[i].0 {
            DiffKind::Hunk => out.push(Row::Hunk(i)),
            DiffKind::Del | DiffKind::Add if split => {
                // A removed run and the added run after it sit side by side, by position.
                let (mut old, mut new, mut notes) = (Vec::new(), Vec::new(), Vec::new());
                while i < lines.len() && (lines[i].0 == DiffKind::Del || note(i)) {
                    if note(i) {
                        notes.push(i);
                    } else {
                        old.push(i);
                    }
                    i += 1;
                }
                while i < lines.len() && (lines[i].0 == DiffKind::Add || note(i)) {
                    if note(i) {
                        notes.push(i);
                    } else {
                        new.push(i);
                    }
                    i += 1;
                }
                out.extend((0..old.len().max(new.len())).map(|k| Row::Line {
                    left: old.get(k).copied(),
                    right: new.get(k).copied(),
                }));
                out.extend(notes.into_iter().map(|n| Row::Line {
                    left: Some(n),
                    right: Some(n),
                }));
                continue;
            }
            _ => out.push(Row::Line {
                left: Some(i),
                right: Some(i),
            }),
        }
        i += 1;
    }
    out
}

/// Comment text inside its card: the card starts `inset` in and ends short of the edge.
pub(in crate::app) fn card_text_width(width: f32, inset: f32) -> f32 {
    (width - inset - 8.0 - 22.0).max(40.0)
}

/// A comment's card, or the box editing it.
fn card(out: &mut Vec<Row>, c: &Comment, width: f32, editing: Option<u64>) {
    if editing == Some(c.id) {
        out.push(Row::Compose);
        return;
    }
    out.push(Row::Head(c.id));
    for paragraph in c.text.split('\n') {
        out.extend(
            wrap_review_text(paragraph, width, 12.5)
                .into_iter()
                .map(|line| Row::Body(c.id, line)),
        );
    }
    out.push(Row::Foot(c.id));
}

/// The open box for the file `path`, when there is one.
fn composing<'a>(state: &'a PanelsState, path: &str) -> Option<&'a Composer> {
    state
        .review
        .composer
        .as_ref()
        .filter(|c| c.open && c.place.file() == path && c.repo == state.review.repo)
}

/// The rows of the file `path`: comments that name no line of this diff first, then the diff
/// with each comment (and the box) under the last row of its lines.
pub(in crate::app) fn rows(
    state: &PanelsState,
    path: &str,
    split: bool,
    width: f32,
    inset: f32,
) -> Vec<Row> {
    let held = if orphan(state).is_some_and(|o| o == path) {
        Default::default()
    } else {
        state.file_rows(path)
    };
    let (lines, nos) = &*held;
    let box_ = composing(state, path);
    let editing = box_.and_then(|b| match b.place {
        Place::Edit { id, .. } => Some(id),
        Place::New { .. } => None,
    });
    let width = card_text_width(width, inset);
    let mut under: Vec<(usize, &Comment)> = Vec::new();
    let mut loose = Vec::new();
    let ours = state.review_bound();
    for c in state
        .review
        .comments
        .iter()
        .filter(|c| ours && c.file == path)
    {
        match (0..lines.len()).rfind(|&i| marks(c, path, lines[i].0, nos[i])) {
            Some(i) => under.push((i, c)),
            None => loose.push(c),
        }
    }
    let new_at = box_.and_then(|b| match b.place {
        Place::New {
            new_side, end_line, ..
        } => Some((0..lines.len()).rfind(|&i| {
            let number = if new_side { nos[i].new } else { nos[i].old };
            number == Some(end_line)
        })),
        Place::Edit { .. } => None,
    });
    // The comment being rewritten is gone: the box stays, at the top.
    let orphaned = editing.is_some_and(|id| !state.review.comments.iter().any(|c| c.id == id));
    let mut out = Vec::new();
    if state.changes.files.is_empty() && state.review.show_since {
        out.push(Row::Note("Nothing changed since you sent"));
    }
    // Its lines are gone from this diff: the box is still here.
    if new_at == Some(None) || orphaned {
        out.push(Row::Compose);
    }
    if !loose.is_empty() {
        out.push(Row::Note(LOOSE));
        for c in loose {
            card(&mut out, c, width, editing);
        }
    }
    let body = diff_part(&lines, split);
    // The first row holding each diff line, found once: not once per row and comment.
    let mut row_of: Vec<Option<usize>> = vec![None; lines.len()];
    for (n, row) in body.iter().enumerate() {
        let indices = match row {
            Row::Hunk(i) => [Some(*i), None],
            Row::Line { left, right } => [*left, *right],
            _ => [None, None],
        };
        for i in indices.into_iter().flatten() {
            row_of[i].get_or_insert(n);
        }
    }
    let box_row = new_at.flatten().and_then(|i| row_of[i]);
    let mut after: Vec<(usize, &Comment)> = under
        .into_iter()
        .filter_map(|(at, c)| Some((row_of[at]?, c)))
        .collect();
    // Stable: comments under one row keep their order.
    after.sort_by_key(|(n, _)| *n);
    let mut after = after.into_iter().peekable();
    for (n, row) in body.into_iter().enumerate() {
        out.push(row);
        if box_row == Some(n) {
            out.push(Row::Compose);
        }
        while let Some((_, c)) = after.next_if(|(at, _)| *at == n) {
            card(&mut out, c, width, editing);
        }
    }
    if out.is_empty() {
        out.push(Row::Note("No text diff for this file"));
    }
    out
}

/// Where each row of a diff `width` wide sits.
pub(in crate::app) fn strip(state: &PanelsState, rows: &[Row], width: f32, inset: f32) -> Strip {
    Strip::new(rows.iter().map(|row| {
        match row {
            Row::Head(_) => CARD_HEAD,
            Row::Foot(_) => CARD_FOOT,
            Row::Compose => state
                .review
                .composer
                .as_ref()
                .map_or(ROW, |c| c.height(width, inset, &state.review.preedit)),
            _ => ROW,
        }
    }))
}
