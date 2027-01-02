use super::*;
use crate::app::field_editor::Line;

impl Out<'_> {
    pub(in crate::app::settings_sheet) fn field_text(
        &mut self,
        rect: UiRect,
        line: Line<'_>,
        hint: &str,
        size: f32,
    ) {
        let rect = self.aligned(rect);
        if self.outside(rect) {
            return;
        }
        let row_clip = self.clip.filter(|_| self.clipped(rect));
        let mut c = self.c;
        c.text = self.faded(c.text);
        if let Some(scene) = self.scene.as_deref_mut() {
            let start = scene.len();
            line.draw(scene, rect, size, hint, c);
            if let Some([top, bottom]) = row_clip {
                scene.clip_rows_from(start, [rect[0], top, rect[2], bottom - top]);
                if line.preedit.is_some()
                    && let Some([_, y, _, h]) = &mut scene.field_caret
                {
                    let end = (*y + *h).min(bottom);
                    *y = (*y).max(top);
                    *h = (end - *y).max(1.0);
                }
            }
        }
    }
}
