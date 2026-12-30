//! A press on a diff line that may become a drag over several: what was pressed, which lines it
//! covers now and what has to stay the same for it to still mean anything. Pure; the pointer and
//! the release are in `panel_ctl/review_drag.rs`.

use super::*;

/// Time between two auto-scroll steps.
pub(in crate::app) const SCROLL_EVERY: std::time::Duration = std::time::Duration::from_millis(60);

/// Where on the row the button went down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Origin {
    /// The comment dot or the `+`.
    Mark,
    /// A line number.
    Number,
    /// The code.
    Code,
}

/// What a drag was started in; any difference ends it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Context {
    pub workspace: String,
    pub tab: String,
    pub pane: String,
    pub repo: String,
    pub tree: String,
    pub path: String,
    pub split: bool,
    pub lines: Vec<(DiffKind, String)>,
}

/// The selection a press found, put back on cancel.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum Before {
    Panel(Option<(usize, usize)>),
    View {
        anchor: Option<usize>,
        cursor: usize,
    },
}

impl Before {
    /// The line a range would extend from.
    pub(in crate::app) fn from(self) -> Option<usize> {
        match self {
            Self::Panel(held) => held.map(|s| s.0),
            Self::View { anchor, cursor } => Some(anchor.unwrap_or(cursor)),
        }
    }

    /// The selected range, when there is one.
    pub(in crate::app) fn range(self) -> Option<(usize, usize)> {
        match self {
            Self::Panel(held) => held,
            Self::View { anchor, cursor } => anchor.map(|a| (a, cursor)),
        }
    }
}

#[derive(Debug)]
pub(in crate::app) struct Drag {
    /// In the wide view, else the side panel.
    pub view: bool,
    pub origin: Origin,
    /// The line pressed and the line the pointer stands for now (diff line indices).
    pub from: usize,
    pub to: usize,
    /// The half it started on, side by side.
    pub right_side: bool,
    /// It has left the line it started on.
    pub moved: bool,
    pub before: Before,
    pub context: Context,
    /// When the next auto-scroll step is due.
    pub due: Option<std::time::Instant>,
}

impl Drag {
    /// The lines covered, lowest first.
    pub(in crate::app) fn span(&self) -> (usize, usize) {
        (self.from.min(self.to), self.from.max(self.to))
    }

    /// Whether line `i` is under the drag, in the half given when side by side.
    pub(in crate::app) fn covers(&self, i: usize, right: bool) -> bool {
        let (a, b) = self.span();
        i >= a && i <= b && (!self.context.split || right == self.right_side)
    }
}

/// Room for the number column of the side panel's diff.
pub(in crate::app) fn number_width(nos: &[LineNo]) -> f32 {
    let digits = nos
        .iter()
        .filter_map(|no| no.new.max(no.old))
        .max()
        .map_or(1, |n| n.to_string().len());
    digits.max(2) as f32 * 6.5 + 4.0
}
