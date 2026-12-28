//! What one step of the wheel moves in a panel list.

use super::super::{
    App,
    panels::{ACT_ROW, DIFF_LINE, LIST_ROW, RightMode, right_layout},
    scene::contains,
};

impl App {
    /// Height in logical points of one row of the list under the pointer: what one step of the
    /// wheel moves, so a trackpad scrolls the list as far as the fingers move.
    pub(in crate::app) fn panel_wheel_unit(&self) -> f32 {
        let point = self.logical_pointer();
        let geometry = self.geometry();
        if let Some(rect) = geometry.left_panel
            && contains(rect, point)
        {
            let layout = self.panels.sidebar_view(rect);
            // The row under the pointer: its height plus the gap to the next (the rows are
            // laid out on one pitch, so this is also how far the list moves per row).
            let rows = layout.rows.as_slice();
            let at = rows
                .iter()
                .position(|(r, _)| point[1] >= r[1] && point[1] < r[1] + r[3])
                .or(if rows.is_empty() { None } else { Some(0) });
            return match at {
                Some(i) if i + 1 < rows.len() => (rows[i + 1].0[1] - rows[i].0[1]).abs().max(1.0),
                Some(i) if i > 0 => (rows[i].0[1] - rows[i - 1].0[1]).abs().max(1.0),
                Some(i) => rows[i].0[3].max(1.0),
                None => 32.0,
            };
        }
        if let Some(rect) = geometry.right_panel
            && contains(rect, point)
        {
            let layout = right_layout(rect, self.panels.content_mode(), self.panels.list_len());
            return if contains(layout.body, point) {
                DIFF_LINE
            } else if layout.mode == RightMode::Activity {
                ACT_ROW
            } else {
                LIST_ROW
            };
        }
        22.0
    }

    /// The wheel over the inbox: it moves by whole entries. True when the inbox took it.
    pub(in crate::app) fn bell_wheel(&mut self, rows: isize) -> bool {
        let [_, _, width, height] = self.geometry().viewport;
        let entries = self.inbox_entries();
        let layout = crate::app::panels::inbox_layout(width, height, &entries, self.inbox_first);
        if !crate::app::scene::contains(layout.frame, self.logical_pointer()) {
            return false;
        }
        let first = crate::app::panels::inbox_wheel(height, &entries, self.inbox_first, rows);
        self.inbox_first = first;
        // Enter acts on the selected entry: it stays one of those that show.
        let shows =
            |at: usize| crate::app::panels::inbox_first(height, &entries, at, first) == first;
        let mut lit = self.selected.max(first);
        while lit > first && !shows(lit) {
            lit -= 1;
        }
        if lit != self.selected {
            (self.selected, self.inbox_act) = (lit, 0);
        }
        // The person's own scroll: the lit entry is no change to wait out (`rules`).
        self.list_is_mine();
        self.force_dirty = true;
        self.sync();
        true
    }
}
