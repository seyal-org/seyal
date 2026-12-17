//! The one rule for text that comes from outside (folder, tab, workspace and program names,
//! file lines, pasted text) before it is drawn or spoken: characters that reorder, hide or
//! fake text are never shown as themselves. Cards, the strip, toasts, pane names and the
//! accessibility tree all use this, so there is one list to keep right.

/// A character that can reorder, hide, join or fake text, or break a line: controls,
/// bidirectional controls and isolates, zero-width and format characters, line and paragraph
/// separators, variation selectors, tag characters, and the invisible fillers.
pub(crate) fn risky(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// The text with every risky character removed; controls and line separators become a space so
/// words do not run together.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                Some(' ')
            } else if risky(c) {
                None
            } else {
                Some(c)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One hostile string with a member of every class.
    pub(crate) const HOSTILE: &str =
        "a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{2028}f\u{fe0f}g\u{e0041}h\u{206a}i\u{7}j\u{61c}k";

    #[test]
    fn every_class_is_removed_and_words_stay_apart() {
        let out = clean(HOSTILE);
        assert!(!out.chars().any(risky), "{out:?}");
        assert!(out.starts_with("abcde f"), "{out:?}");
        assert_eq!(clean("plain Ünïcode 日本"), "plain Ünïcode 日本");
    }
}
