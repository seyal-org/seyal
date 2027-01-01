use super::*;

impl UiScene {
    /// An empty text field's content: the caret at the start of `text.rect` (when `text.caret`)
    /// and `hint` after it in `hint_color`, so the hint never reads as typed text. The hint is
    /// drawn without a caret; every other property comes from `text`.
    pub(crate) fn caret_and_hint(&mut self, text: UiText, hint: &str, hint_color: UiColor) {
        let shift = CARET_ADVANCE.min(text.rect[2]);
        if text.caret {
            self.text(UiText {
                text: String::new(),
                ..text.clone()
            });
        }
        self.text(UiText {
            rect: [
                text.rect[0] + shift,
                text.rect[1],
                text.rect[2] - shift,
                text.rect[3],
            ],
            text: hint.to_owned(),
            color: hint_color,
            caret: false,
            caret_index: None,
            ..text
        });
    }
}
