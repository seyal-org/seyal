//! What the task driver does for a handover or a delegation. Their statuses and their result
//! handling stay what they were (the receiver mails its result back; `result_ready` and
//! `closed` are theirs), so the driver here only watches; it never completes or closes them.

use std::sync::Arc;

use crate::runtime::Runtime;

impl Runtime {
    /// One look at a handover or delegation. Returns true when there is nothing left to watch.
    pub(super) fn tick_borrowed(self: &Arc<Self>, id: &str) -> bool {
        self.x_inner(|i| {
            i.tasks.get(id).is_none_or(|t| {
                super::task::is_terminal(&t.status)
                    || matches!(t.status.as_str(), "closed" | "parent_closed")
            })
        })
    }
}
