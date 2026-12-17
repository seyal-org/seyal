//! The one rule for text that comes from outside (folder, tab, workspace and program names,
//! file lines, pasted text) before it is drawn or spoken: characters that reorder, hide or
//! fake text are never shown as themselves. Cards, the strip, toasts, pane names and the
//! accessibility tree all use this, so there is one list to keep right.

/// A character that can reorder, hide or fake text, or break a line: controls, bidirectional
/// controls and isolates, the zero-width space, the byte-order mark, line and paragraph
/// separators, tag characters, other invisible format characters and fillers. Characters that
/// real names need are kept because they cannot reorder or hide anything: the zero-width joiner
/// and non-joiner (emoji families, Persian, Indic scripts) and variation selectors (emoji
/// presentation, Mongolian, ideographs). Tag characters are risky on their own (they can carry
/// an invisible message); `clean` keeps only the run that spells an emoji flag (see `flags`).
pub(crate) fn risky(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180e}' | '\u{200b}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e00ff}' | '\u{e01f0}'..='\u{e0fff}')
}

/// Each character with whether it must go. Tag characters stay only as one run that follows a
/// waving black flag (U+1F3F4) and ends with the cancel tag (U+E007F): the way a regional flag
/// such as England is spelled. Every other tag is risky.
pub(crate) fn flags(text: &str) -> Vec<(char, bool)> {
    let is_tag = |c: char| ('\u{e0020}'..='\u{e007f}').contains(&c);
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<(char, bool)> = chars.iter().map(|&c| (c, risky(c) || is_tag(c))).collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\u{1f3f4}' {
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && is_tag(chars[end]) {
                end += 1;
            }
            let run = &chars[start..end];
            if run.len() >= 2
                && run[run.len() - 1] == '\u{e007f}'
                && run[..run.len() - 1].iter().all(|&c| c != '\u{e007f}')
            {
                for item in &mut out[start..end] {
                    item.1 = false;
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// Whether `text` has anything `clean` would change (the cheap scan comes first).
pub(crate) fn needs_clean(text: &str) -> bool {
    text.chars()
        .any(|c| risky(c) || ('\u{e0020}'..='\u{e007f}').contains(&c))
        && flags(text).iter().any(|&(_, bad)| bad)
}

/// The text with every risky character removed; controls and line separators become a space so
/// words do not run together.
pub(crate) fn clean(text: &str) -> String {
    if !needs_clean(text) {
        return text.to_owned();
    }
    flags(text)
        .into_iter()
        .filter_map(|(c, bad)| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                Some(' ')
            } else if bad {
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
    fn tags_are_kept_only_as_a_finished_flag_run_and_never_smuggle_text() {
        let tags = |s: &str| -> String {
            s.chars()
                .map(|c| char::from_u32(0xe0000 + c as u32).unwrap())
                .collect()
        };
        let england = format!("\u{1f3f4}{}\u{e007f}", tags("gbeng"));
        assert_eq!(clean(&england), england, "a flag stays");
        assert_eq!(clean(&format!("x{england}y")), format!("x{england}y"));
        // Tags after a base that is not the flag: removed.
        assert_eq!(clean(&format!("build{}\u{e007f}", tags("HIDDEN"))), "build");
        assert_eq!(
            clean(&format!("a\u{1f600}{}\u{e007f}", tags("hi"))),
            "a\u{1f600}"
        );
        // An unfinished flag run: removed, the flag itself stays.
        assert_eq!(clean(&format!("\u{1f3f4}{}", tags("gbeng"))), "\u{1f3f4}");
        // A run with a cancel tag in the middle, and a bare cancel tag.
        assert_eq!(
            clean(&format!("\u{1f3f4}{}\u{e007f}{}", tags("gb"), tags("x"))),
            "\u{1f3f4}"
        );
        assert_eq!(clean("\u{1f3f4}\u{e007f}"), "\u{1f3f4}");
        assert!(needs_clean(&format!("build{}", tags("HIDDEN"))));
        assert!(!needs_clean(&england));
    }

    #[test]
    fn every_class_is_removed_and_words_stay_apart() {
        let out = clean(HOSTILE);
        assert!(!needs_clean(&out), "{out:?}");
        assert!(out.starts_with("abcde f"), "{out:?}");
        assert_eq!(clean("plain Ünïcode 日本"), "plain Ünïcode 日本");
    }
}
