//! What one step of the wheel moves in a panel list.

use super::super::{
    App,
    panels::{ACT_LINE, DIFF_LINE, LIST_ROW, right_layout},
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
            let (layout, shown, _) = self.panels.activity_view_full(rect);
            if !shown.is_empty()
                && contains(
                    [rect[0], layout.activity[1], rect[2], layout.activity[3]],
                    point,
                )
            {
                return ACT_LINE;
            }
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
                None => ACT_LINE,
            };
        }
        if let Some(rect) = geometry.right_panel
            && contains(rect, point)
        {
            let layout = right_layout(rect, self.panels.mode, self.panels.list_len());
            return if contains(layout.body, point) {
                DIFF_LINE
            } else {
                LIST_ROW
            };
        }
        22.0
    }
}
