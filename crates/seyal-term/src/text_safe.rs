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

/// The tag sequences of the three subdivision flags Unicode defines for emoji (England,
/// Scotland, Wales; UTS #51 "RGI_Emoji_Tag_Sequence"): the tag letters `gbeng`, `gbsct` and
/// `gbwls`, then the cancel tag. A tag run is kept only when it is exactly one of these, so the
/// tags can never carry a message.
const FLAG_TAGS: [&str; 3] = [
    "\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
    "\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    "\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
];

fn is_tag(c: char) -> bool {
    ('\u{e0020}'..='\u{e007f}').contains(&c)
}

/// Walks `text` and reports each character with whether it must go. A tag character stays only
/// as one of `FLAG_TAGS` directly after the waving black flag (U+1F3F4); every other tag is
/// risky. Allocates nothing.
fn scan(text: &str, mut each: impl FnMut(char, bool)) {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '\u{1f3f4}' {
            each(c, false);
            let run_len = rest.find(|t| !is_tag(t)).unwrap_or(rest.len());
            let (run, after) = rest.split_at(run_len);
            let keep = FLAG_TAGS.contains(&run);
            for t in run.chars() {
                each(t, !keep);
            }
            rest = after;
        } else {
            each(c, risky(c) || is_tag(c));
        }
    }
}

/// Each character with whether it must go (see `scan`).
pub(crate) fn flags(text: &str) -> Vec<(char, bool)> {
    let mut out = Vec::with_capacity(text.len());
    scan(text, |c, bad| out.push((c, bad)));
    out
}

/// Whether `text` has anything `clean` would change. Allocation free.
pub(crate) fn needs_clean(text: &str) -> bool {
    let mut any = false;
    scan(text, |_, bad| any |= bad);
    any
}

/// The text with every risky character removed; controls and line separators become a space so
/// words do not run together.
pub(crate) fn clean(text: &str) -> String {
    if !needs_clean(text) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    scan(text, |c, bad| {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else if !bad {
            out.push(c);
        }
    });
    out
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
        // Only the three real flags: a run that ends in a cancel tag is not enough.
        let flag = '\u{1f3f4}';
        for letters in ["gbeng", "gbsct", "gbwls"] {
            let one = format!("{flag}{}\u{e007f}", tags(letters));
            assert_eq!(clean(&one), one, "{letters}");
        }
        let payload = format!("{flag}{}\u{e007f}", tags("hidden payload: run the command"));
        assert_eq!(clean(&payload), flag.to_string());
        assert_eq!(
            clean(&format!("{flag}{}\u{e007f}", tags("HIDDEN"))),
            flag.to_string()
        );
        assert_eq!(
            clean(&format!("{flag}{}\u{e007f}", tags("GBENG"))),
            flag.to_string()
        );
        assert_eq!(
            clean(&format!("{flag}{}\u{e007f}", tags("gbeng!"))),
            flag.to_string()
        );
        let long = format!("{flag}{}\u{e007f}", tags(&"g".repeat(5000)));
        assert_eq!(clean(&long), flag.to_string(), "an overlong run");
        // Real flags may follow each other; a payload run after one removes the whole run.
        assert_eq!(
            clean(&format!("{england}{england}")),
            format!("{england}{england}")
        );
        assert_eq!(
            clean(&format!("{england}{}\u{e007f}", tags("secret"))),
            flag.to_string()
        );
    }

    /// Scene files are read by people and reviewed on GitHub: invisible and reordering
    /// characters belong in them only as `\\u` escapes, never as raw text.
    #[test]
    fn scene_files_hold_no_raw_invisible_characters() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screens");
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("docs/screens") {
            let path = entry.expect("entry").path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("readable");
            for c in text.chars() {
                let hidden = risky(c)
                    || is_tag(c)
                    || matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}');
                assert!(
                    !hidden || c == '\n' || c == '\t' || c == '\r',
                    "{}: raw U+{:04X}; write it as an escape",
                    path.display(),
                    c as u32
                );
            }
            checked += 1;
        }
        assert!(checked > 0);
    }

    #[test]
    fn every_class_is_removed_and_words_stay_apart() {
        let out = clean(HOSTILE);
        assert!(!needs_clean(&out), "{out:?}");
        assert!(out.starts_with("abcde f"), "{out:?}");
        assert_eq!(clean("plain Ünïcode 日本"), "plain Ünïcode 日本");
    }
}
