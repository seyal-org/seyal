//! The box a comment is written in, under the lines it is about: what it holds and where its
//! parts sit. One per checkout; closed with text in it, it is a draft kept for its place. The
//! keys, pointer and calls are in `panel_ctl/composer.rs`, the drawing in `review_card.rs`.

use super::*;
use crate::app::kit;
use crate::app::text_edit::{EditLayout, Face, TextEdit};
use std::cell::Cell;

/// The text's face, line height and the box's least and most lines.
pub(in crate::app) const FACE: Face = Face {
    size: 12.5,
    mono: false,
};
pub(in crate::app) const LINE: f32 = 18.0;
const LEAST_LINES: usize = 3;
const MOST_LINES: usize = 8;
pub(in crate::app) const ADD: &str = "Add comment";
pub(in crate::app) const SAVE: &str = "Save";
pub(in crate::app) const PLACEHOLDER: &str = "Leave a comment";

/// Where a new comment goes, or which one is rewritten.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Place {
    New {
        file: String,
        new_side: bool,
        line: u64,
        end_line: u64,
        /// What `review.comment` is called with, but for the text.
        params: serde_json::Map<String, Value>,
    },
    Edit {
        id: u64,
        file: String,
    },
}

impl Place {
    pub(in crate::app) fn file(&self) -> &str {
        match self {
            Self::New { file, .. } | Self::Edit { file, .. } => file,
        }
    }

    /// The same lines or the same comment.
    pub(in crate::app) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::New {
                    file,
                    new_side,
                    line,
                    end_line,
                    ..
                },
                Self::New {
                    file: f,
                    new_side: s,
                    line: l,
                    end_line: e,
                    ..
                },
            ) => (file, new_side, line, end_line) == (f, s, l, e),
            (Self::Edit { id, .. }, Self::Edit { id: other, .. }) => id == other,
            _ => false,
        }
    }
}

/// Which of the box's controls has the keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Control {
    #[default]
    Text,
    Cancel,
    Add,
}

#[derive(Debug)]
pub(in crate::app) struct Composer {
    pub place: Place,
    pub editor: TextEdit,
    /// The checkout it was opened in.
    pub repo: String,
    /// Shown; closed with text in it, it waits for its place to be chosen again.
    pub open: bool,
    /// It has the keys. Only what the person does takes them or gives them back: Escape, a
    /// press elsewhere, adding, Cancel, or going to another tab, pane or workspace.
    pub focused: bool,
    /// The diff lines it was opened on, to find them again after a change.
    pub quote: Vec<(DiffKind, String)>,
    /// Its place is gone (the code or the comment): it cannot be added as it is.
    pub stale: bool,
    /// The request on its way, while `busy`.
    pub ticket: Option<u64>,
    /// The person was told it is not on screen.
    pub told_hidden: bool,
    /// The comments there were when it was last added.
    pub known: Vec<u64>,
    /// Adding failed, after this request: it may have been saved all the same.
    pub failed_after: Option<u64>,
    pub control: Control,
    pub busy: bool,
    pub error: Option<String>,
    /// The first line of the text that shows.
    pub window: Cell<usize>,
    /// The wheel left the caret out of view: its byte and the text's length then. The lines
    /// that show stay until either changes.
    pub browsing: Cell<Option<(usize, usize)>>,
}

impl Composer {
    pub(in crate::app) fn new(place: Place, text: &str) -> Self {
        Self {
            place,
            editor: TextEdit::new(text, true, super::review::MAX_COMMENT_BYTES),
            repo: String::new(),
            open: true,
            focused: true,
            quote: Vec::new(),
            stale: false,
            ticket: None,
            told_hidden: false,
            known: Vec::new(),
            failed_after: None,
            control: Control::Text,
            busy: false,
            error: None,
            window: Cell::new(0),
            browsing: Cell::new(None),
        }
    }

    pub(in crate::app) fn title(&self) -> String {
        match &self.place {
            Place::New {
                new_side,
                line,
                end_line,
                ..
            } => {
                let removed = if *new_side { "" } else { " (removed)" };
                if end_line > line {
                    format!("Comment on lines {line}\u{2013}{end_line}{removed}")
                } else {
                    format!("Comment on line {line}{removed}")
                }
            }
            Place::Edit { .. } => "Edit comment".into(),
        }
    }

    pub(in crate::app) fn submit_label(&self) -> &'static str {
        match self.place {
            Place::New { .. } => ADD,
            Place::Edit { .. } => SAVE,
        }
    }

    /// The text with an input method's unfinished text at the caret, and the caret's byte.
    pub(in crate::app) fn shown(&self, preedit: &str) -> (String, usize) {
        let mut text = self.editor.text().to_owned();
        let mut caret = self.editor.caret();
        if self.focused && !preedit.is_empty() {
            text.insert_str(caret, preedit);
            caret += preedit.len();
        }
        (text, caret)
    }

    /// The wrapped lines for a box `parts` wide, scrolled so the caret shows, unless the wheel
    /// scrolled it away since the caret last moved.
    pub(in crate::app) fn layout(&self, width: f32, preedit: &str) -> (EditLayout, usize) {
        let (text, caret) = self.shown(preedit);
        let mut layout = EditLayout::new(&text, Some(width), LINE, FACE);
        let rows = layout.line_count().clamp(LEAST_LINES, MOST_LINES);
        layout.page_rows = rows;
        let line = layout.line_of(caret, self.editor.upstream());
        let still = preedit.is_empty() && self.browsing.get() == Some(self.place_of_caret());
        let first = if still {
            self.window
                .get()
                .min(layout.line_count().saturating_sub(rows))
        } else {
            self.browsing.set(None);
            layout.first_visible(self.window.get(), line, rows)
        };
        self.window.set(first);
        (layout, first)
    }

    /// What [`Composer::browsing`] keeps of the caret.
    pub(in crate::app) fn place_of_caret(&self) -> (usize, usize) {
        (self.editor.caret(), self.editor.text().len())
    }

    /// The height of its row in a diff `width` wide, inset by `inset`.
    pub(in crate::app) fn height(&self, width: f32, inset: f32, preedit: &str) -> f32 {
        let parts = parts([0.0, 0.0, width, 0.0], inset, 0, false);
        let rows = self.layout(parts.text[2], preedit).0.page_rows;
        let error = if self.error.is_some() { 18.0 } else { 0.0 };
        6.0 + 30.0 + (rows as f32 * LINE + 12.0) + error + 8.0 + 26.0 + 8.0 + 8.0
    }
}

/// Where the box's parts are, in its row.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Parts {
    pub card: Rect,
    pub title: Rect,
    /// The bordered box, and the text inside it.
    pub area: Rect,
    pub text: Rect,
    pub error: Rect,
    pub cancel: Rect,
    pub add: Rect,
}

pub(in crate::app) fn parts(row: Rect, inset: f32, lines: usize, error: bool) -> Parts {
    let x = row[0] + inset;
    let w = (row[2] - inset - 8.0).max(60.0);
    let y = row[1] + 6.0;
    let box_h = lines as f32 * LINE + 12.0;
    let area = [x + 10.0, y + 30.0, w - 20.0, box_h];
    let under = area[1] + box_h;
    let error_h = if error { 18.0 } else { 0.0 };
    let at = under + error_h + 8.0;
    let add_w = kit::button_width(ADD, None, true);
    let cancel_w = kit::button_width("Cancel", None, true);
    let add = [x + w - 10.0 - add_w, at, add_w, 26.0];
    Parts {
        card: [x, y, w, at + 26.0 + 8.0 - y],
        title: [x + 10.0, y + 6.0, w - 20.0, 18.0],
        area,
        text: [area[0] + 8.0, area[1] + 6.0, area[2] - 16.0, box_h - 12.0],
        error: [x + 10.0, under + 2.0, w - 20.0, error_h],
        cancel: [add[0] - 8.0 - cancel_w, at, cancel_w, 26.0],
        add,
    }
}
