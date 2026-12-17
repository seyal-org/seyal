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
            return match layout.rows.as_slice() {
                [first, second, ..] => (second.0[1] - first.0[1]).abs().max(1.0),
                [only] => only.0[3].max(1.0),
                [] => ACT_LINE,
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
