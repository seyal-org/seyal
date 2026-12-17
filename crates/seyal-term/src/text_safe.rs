//! The one rule for text that comes from outside (folder, tab, workspace and program names,
//! file lines, pasted text) before it is drawn or spoken: characters that reorder, hide or
//! fake text are never shown as themselves. Cards, the strip, toasts, pane names and the
//! accessibility tree all use this, so there is one list to keep right.

/// A character that can reorder, hide or fake text, or break a line: controls, bidirectional
/// controls and isolates, the zero-width space, the byte-order mark, line and paragraph
/// separators, other invisible format characters and fillers. Characters that real names need
/// are kept because they cannot reorder anything: the zero-width joiner and non-joiner (emoji
/// families, Persian, Indic scripts), variation selectors (emoji presentation, Mongolian,
/// ideographs) and the tag characters that spell an emoji flag.
pub(crate) fn risky(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180e}' | '\u{200b}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
            // Tag characters other than the ones that spell an emoji flag, and the unused rest.
            | '\u{e0000}'..='\u{e001f}' | '\u{e0080}'..='\u{e00ff}' | '\u{e01f0}'..='\u{e0fff}')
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
        "a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{2028}f\u{180e}g\u{e0001}h\u{206a}i\u{7}j\u{61c}k";

    #[test]
    fn names_that_need_joiners_selectors_and_flags_are_left_alone() {
        for name in [
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} fam",
            "\u{2764}\u{fe0f} love",
            "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "\u{0645}\u{06cc}\u{200c}\u{062e}\u{0648}\u{0627}\u{0647}\u{0645}",
            "\u{0915}\u{094d}\u{200d}\u{0937}",
            "\u{0915}\u{094d}\u{0937}",
            "\u{182d}\u{180b}\u{1820}",
            "\u{8fba}\u{e0100}",
        ] {
            assert_eq!(clean(name), name, "{name:?}");
        }
    }

    #[test]
    fn every_class_is_removed_and_words_stay_apart() {
        let out = clean(HOSTILE);
        assert!(!out.chars().any(risky), "{out:?}");
        assert!(out.starts_with("abcde f"), "{out:?}");
        assert_eq!(clean("plain Ünïcode 日本"), "plain Ünïcode 日本");
    }
}
