//! What ⌘K offers on a row of the list: one list, used by the keys and the pointer alike. Its
//! items have the shape of the window's shared row menus (a title, whether it destroys), so the
//! list can move to that shared surface without a change in what it offers.

use super::model::Item;

/// One thing a row can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Choice {
    Run,
    Pin,
    Key,
    Copy,
    Delete,
}

impl Choice {
    pub(super) fn title(self, item: &Item) -> &'static str {
        match self {
            Choice::Run => "Run",
            Choice::Pin if item.pinned => "Unpin",
            Choice::Pin => "Pin",
            Choice::Key => "Give It a Key\u{2026}",
            Choice::Copy => "Copy Commands",
            Choice::Delete => "Delete",
        }
    }

    pub(super) fn destructive(self) -> bool {
        self == Choice::Delete
    }
}

/// Everything the row of `item` can do, in menu order.
pub(super) fn choices(item: &Item) -> Vec<(Choice, &'static str)> {
    [
        Choice::Run,
        Choice::Pin,
        Choice::Key,
        Choice::Copy,
        Choice::Delete,
    ]
    .into_iter()
    .map(|choice| (choice, choice.title(item)))
    .collect()
}
