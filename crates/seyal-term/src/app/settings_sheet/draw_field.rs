use super::*;

impl Out<'_> {
    /// The content of a text field: what was typed, else its hint. A focused empty field shows
    /// the caret at the start with the dimmed hint after it; an unfocused one only the hint.
    pub(in crate::app::settings_sheet) fn field_text(
        &mut self,
        rect: UiRect,
        typed: &str,
        hint: &str,
        focused: bool,
        (color, hint_color): (UiColor, UiColor),
        size: f32,
    ) {
        let rect = self.aligned(rect);
        if !typed.is_empty() {
            if !focused || self.outside(rect) {
                self.text(rect, typed, color, size, false);
                return;
            }
            // A focused field shows its caret after what was typed.
            let color = self.faded(color);
            let clip = self
                .clip
                .filter(|_| self.clipped(rect))
                .map(|[t, b]| [rect[0], t, rect[2], b - t]);
            if let Some(scene) = self.scene.as_deref_mut() {
                scene.text(UiText {
                    clip,
                    rect,
                    text: crate::app::text_safe::clean(typed),
                    color,
                    size,
                    caret: true,
                    caret_index: Some(typed.len()),
                    ..Default::default()
                });
            }
            return;
        }
        if !focused {
            self.text(rect, hint, hint_color, size, false);
            return;
        }
        if self.outside(rect) {
            return;
        }
        let (color, hint_color) = (self.faded(color), self.faded(hint_color));
        let clip = self
            .clip
            .filter(|_| self.clipped(rect))
            .map(|[t, b]| [rect[0], t, rect[2], b - t]);
        if let Some(scene) = self.scene.as_deref_mut() {
            scene.caret_and_hint(
                UiText {
                    clip,
                    rect,
                    color,
                    size,
                    caret: true,
                    ..Default::default()
                },
                &crate::app::text_safe::clean(hint),
                hint_color,
            );
        }
    }
}
