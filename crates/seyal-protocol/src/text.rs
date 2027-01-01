//! Text rules both the service and a window apply to what a person reads back: the one list of
//! invisible characters and the one rule for a password in a remote URL. They live here so a
//! client that does not link the runtime (a service-only window) shows exactly what Core would.

/// Characters that draw as nothing or reorder what is around them (zero-width, bidirectional
/// controls, line and paragraph separators, soft hyphen): never part of a name, a version or a
/// secret pattern, and refused where a person reads the text.
pub fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}'
        | '\u{FEFF}' | '\u{2028}' | '\u{2029}' | '\u{00AD}' | '\u{061C}' | '\u{180E}'
        // Tag characters and the supplementary variation selectors carry text no one sees.
        | '\u{E0000}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Replaces the user and password of every `scheme://user:password@host` in `text` with `***`
/// (a remote URL a person pasted with a token in it must never be shown back). The rest of the
/// URL is kept. Text without `://` is returned unchanged.
pub fn strip_url_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        // The authority ends at the first `/`, `?`, `#` or whitespace; userinfo is before its last `@`.
        let end = tail
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***");
                out.push_str(&tail[at..end]);
            }
            None => out.push_str(&tail[..end]),
        }
        // `end` is a char boundary (a found delimiter or the end); each pass consumes `://`.
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}
