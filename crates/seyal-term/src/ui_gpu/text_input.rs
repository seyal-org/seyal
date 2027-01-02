use std::borrow::Cow;

/// Bound shaping work while keeping an editable line's caret and nearby text in the input.
pub(super) fn text_for_shaping(text: &str, caret: Option<usize>) -> (Cow<'_, str>, Option<usize>) {
    use super::super::super::text_safe::{clean, needs_clean};

    use super::super::text_measure::MAX_CHARS;
    let limit = |line: &str| {
        line.char_indices()
            .nth(MAX_CHARS)
            .map_or(line.len(), |(index, _)| index)
    };
    let caret = caret.map(|at| text.floor_char_boundary(at.min(text.len())));
    let start = caret.map_or(0, |at| {
        text[..at]
            .char_indices()
            .nth_back(MAX_CHARS / 2)
            .map_or(0, |(index, ch)| index + ch.len_utf8())
    });
    let mut line = &text[start..];
    let caret = caret.map(|at| at - start);
    if caret.is_some() {
        line = &line[..limit(line)];
    }
    if needs_clean(line) {
        let caret = caret.map(|at| clean(&line[..at]).len());
        let mut normalized = clean(line);
        normalized.truncate(limit(&normalized));
        (Cow::Owned(normalized), caret)
    } else {
        (Cow::Borrowed(&line[..limit(line)]), caret)
    }
}
