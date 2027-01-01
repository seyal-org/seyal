//! A chosen arrangement records one history entry, regardless of how many panes moved.

use super::*;

impl Runtime {
    pub(in crate::runtime) fn record_chosen_layout(&self, before: &Model, after: &Model) {
        if CALL_DEPTH.with(Cell::get) == 1 && self.edit_person() {
            self.push_edit(Edit::Move(Movement::between(
                MoveKind::Layout,
                before,
                after,
            )));
        }
    }

    pub(in crate::runtime) fn record_new_layout_tab(&self, tab: &str) {
        if CALL_DEPTH.with(Cell::get) == 1
            && self.edit_person()
            && let Some(close) = layout::Close::opened_layout(self, tab)
        {
            self.push_edit(Edit::OpenedLayout(close));
        }
    }
}

pub(super) fn new_tab_undo_question(
    edit: &Edit,
    undo: bool,
    params: &Value,
    revision: u64,
) -> Option<Value> {
    (undo && matches!(edit, Edit::OpenedLayout(_)) && params["confirm"] != true)
        .then(|| json!({"layout_close_confirmation":true, "revision":revision}))
}
