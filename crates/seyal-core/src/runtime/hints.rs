//! Hints: urls, paths and hashes found in terminal text, and path quoting for the shell.

use serde_json::{Value, json};

/// Kind of a hint token, if it is one: a web address, a path or a hash.
pub(super) fn hint_kind(token: &str) -> Option<&'static str> {
    if token.starts_with("https://") || token.starts_with("http://") {
        Some("url")
    } else if token.starts_with('/')
        || token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with("~/")
    {
        Some("path")
    } else if token.len() >= 7 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Some("hash")
    } else {
        None
    }
}

fn line_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Drops a numeric editor location on the final component of a local path.
pub(crate) fn strip_location(text: &str) -> &str {
    let name_start = text.rfind('/').map_or(0, |i| i + 1);
    let name = &text[name_start..];
    if let Some((base, lines)) = name.rsplit_once("#L")
        && !base.is_empty()
        && match lines.split_once("-L") {
            Some((first, last)) => line_number(first) && line_number(last),
            None => line_number(lines),
        }
    {
        return &text[..name_start + base.len()];
    }
    let mut bare = name;
    for _ in 0..2 {
        match bare.rsplit_once(':') {
            Some((base, n)) if !base.is_empty() && line_number(n) => bare = base,
            _ => break,
        }
    }
    &text[..name_start + bare.len()]
}

/// A bare relative file reference as agents print it: `src/lib.rs`, `crates/a/b.rs:42:7`,
/// It needs a `/` and a dotted last name (a location suffix is ignored), so
/// ordinary words and `and/or` are not offered. The caller keeps it only if the file exists.
fn bare_relative(token: &str) -> bool {
    if token.contains("://") || token.starts_with(['-', '@', '#']) || !token.contains('/') {
        return false;
    }
    if !token
        .chars()
        .all(|c| c.is_alphanumeric() || "/._-+@:#~,=".contains(c))
    {
        return false;
    }
    let name = token.split(['#', ':']).next().unwrap_or("");
    let last = name.rsplit('/').next().unwrap_or("");
    !last.is_empty() && last.trim_start_matches('.').contains('.') && !name.ends_with('/')
}

fn has_uri_scheme(token: &str) -> bool {
    token.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    })
}

const HINT_TRIM: &str = ",.;:()[]{}<>\"";
const MAX_HINT_BYTES: usize = 2048;

fn trim_leading(c: char) -> bool {
    // Keep the dot in ./ and ../. Removing it changes what file the token names.
    c != '.' && HINT_TRIM.contains(c)
}

/// Hints in plain text (no geometry): typed, bounded and deduplicated.
#[cfg(test)]
pub(super) fn extract_hints(text: &str) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for raw in text.split_whitespace() {
        let token = raw
            .trim_start_matches(trim_leading)
            .trim_end_matches(|c: char| HINT_TRIM.contains(c));
        if token.is_empty() || token.len() > MAX_HINT_BYTES {
            continue;
        }
        let Some(kind) = hint_kind(token) else {
            continue;
        };
        if seen.insert((kind, token.to_owned())) {
            let id = format!("h{}", items.len() + 1);
            items.push(json!({"id":id,"kind":kind,"text":token}));
            if items.len() >= 128 {
                break;
            }
        }
    }
    items
}

/// Letters a person types to pick a hint: one each up to 26 hints, then two each, so no label
/// is the start of another.
pub(super) fn hint_labels(n: usize) -> Vec<String> {
    const KEYS: &str = "asdfghjklqwertyuiopzxcvbnm";
    let k: Vec<char> = KEYS.chars().collect();
    if n <= k.len() {
        return k.iter().take(n).map(|c| c.to_string()).collect();
    }
    (0..n)
        .map(|i| format!("{}{}", k[(i / k.len()) % k.len()], k[i % k.len()]))
        .collect()
}

/// Hints on a screen with where each one is: soft-wrapped rows are joined first, so a path that
/// runs over a row break is one hint, shown as one rectangle per row it covers.
pub(super) fn screen_hints(screen: &crate::engine::api::Screen) -> Vec<Value> {
    screen_hints_in(screen, false)
}

/// Links under a pointer keep repeated occurrences and recognize the literal inline link syntax
/// printed by agents. The keyboard hint picker keeps its existing typed tokens.
pub(crate) fn screen_links(screen: &crate::engine::api::Screen) -> Vec<Value> {
    screen_hints_in(screen, true)
}

type CellText = (char, u16, u16);

/// A literal `[label](destination)`, with spaces allowed in the label and balanced parentheses in
/// an unquoted destination. The target and the complete visible span are separate ranges.
fn markdown_at(line: &[CellText], start: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let window = &line[start..line.len().min(start + MAX_HINT_BYTES)];
    if window.first()?.0 != '[' {
        return None;
    }
    let label_end = window
        .iter()
        .position(|cell| matches!(cell.0, ']' | '\n'))?;
    if label_end < 2 || window.get(label_end + 1)?.0 != '(' {
        return None;
    }
    let target_start = label_end + 2;
    let mut depth = 0;
    for (i, (c, _, _)) in window.iter().enumerate().skip(target_start) {
        match c {
            ')' if depth == 0 && i > target_start => {
                return Some((start + target_start..start + i, start + i + 1));
            }
            ')' if depth == 0 => return None,
            ')' => depth -= 1,
            '(' => depth += 1,
            c if c.is_control() || c.is_whitespace() => return None,
            _ => {}
        }
    }
    None
}

fn screen_hints_in(screen: &crate::engine::api::Screen, links: bool) -> Vec<Value> {
    // Logical lines: each character with its screen position.
    let mut lines: Vec<Vec<CellText>> = Vec::new();
    let mut carry = false;
    for (y, row) in screen.rows.iter().enumerate() {
        let mut chars: Vec<CellText> = Vec::new();
        let mut skip = false;
        for (x, c) in row.iter().enumerate() {
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            skip = c.flags & crate::engine::api::WIDE != 0;
            match c.text.chars().next() {
                None => chars.push((' ', x as u16, y as u16)),
                Some(ch) => chars.push((ch, x as u16, y as u16)),
            }
        }
        if carry && let Some(last) = lines.last_mut() {
            last.extend(chars);
        } else {
            lines.push(chars);
        }
        carry = screen.wrapped.get(y).copied().unwrap_or(false);
    }
    let mut seen = std::collections::HashSet::new();
    let mut items: Vec<Value> = Vec::new();
    for line in &lines {
        let mut i = 0;
        while i < line.len() {
            if line[i].0.is_whitespace() {
                i += 1;
                continue;
            }
            let markdown = links.then(|| markdown_at(line, i)).flatten();
            let (target, s, e) = if let Some((target, end)) = &markdown {
                let start = i;
                i = *end;
                (target.clone(), start, i)
            } else {
                let start = i;
                while i < line.len() && !line[i].0.is_whitespace() {
                    i += 1;
                }
                let (mut s, mut e) = (start, i);
                while s < e && trim_leading(line[s].0) {
                    s += 1;
                }
                while e > s && HINT_TRIM.contains(line[e - 1].0) {
                    e -= 1;
                }
                (s..e, s, e)
            };
            let token: String = line[target].iter().map(|c| c.0).collect();
            if token.is_empty() || token.len() > MAX_HINT_BYTES {
                continue;
            }
            let (kind, source) = if markdown.is_some() {
                let bare = strip_location(&token);
                let editor_path = bare != token
                    && !bare.contains(':')
                    && bare
                        .rsplit('/')
                        .next()
                        .is_some_and(|name| name.trim_start_matches('.').contains('.'));
                let kind = hint_kind(&token).filter(|kind| *kind != "hash").unwrap_or(
                    if !editor_path && (has_uri_scheme(&token) || token.starts_with('#')) {
                        "url"
                    } else {
                        "path"
                    },
                );
                (kind, Some("markdown"))
            } else if links && token.starts_with("file://") {
                ("url", None)
            } else if let Some(kind) = hint_kind(&token) {
                (kind, None)
            } else if links && bare_relative(&token) {
                ("path", Some("bare"))
            } else {
                continue;
            };
            if !links && !seen.insert((kind, token.clone())) {
                continue;
            }
            // One rectangle per screen row the token touches.
            let mut spans: Vec<Value> = Vec::new();
            let mut j = s;
            while j < e {
                let (y, x0) = (line[j].2, line[j].1);
                let mut k = j;
                while k + 1 < e && line[k + 1].2 == y {
                    k += 1;
                }
                spans.push(json!({"x": x0, "y": y, "len": line[k].1 - x0 + 1}));
                j = k + 1;
            }
            let id = format!("h{}", items.len() + 1);
            let mut item = json!({"id": id, "kind": kind, "text": token, "wrapped": spans.len() > 1, "spans": spans});
            if let Some(source) = source {
                item["source"] = json!(source);
            }
            items.push(item);
            if items.len() >= 128 {
                break;
            }
        }
    }
    let labels = hint_labels(items.len());
    for (item, label) in items.iter_mut().zip(labels) {
        item["label"] = json!(label);
    }
    items
}

pub(super) fn shell_quote_path(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn bare_relative_paths_need_a_slash_and_an_extension() {
        for yes in ["src/lib.rs", "crates/a/b.rs:42:7", "docs/x.md#L3", "./a.rs"] {
            assert!(super::bare_relative(yes), "{yes}");
        }
        for no in [
            "and/or",
            "word",
            "a.rs",
            "https://a.b/c.d",
            "dir/",
            "-x/y.z",
            "12/05",
        ] {
            assert!(!super::bare_relative(no), "{no}");
        }
    }

    use super::{extract_hints, shell_quote_path};
    #[test]
    fn visible_hints_are_typed_bounded_and_deduplicated() {
        let hints = extract_hints(
            "Visit https://example.test/a. at /tmp/a, commit deadbee deadbee and ./relative",
        );
        assert_eq!(hints.len(), 4);
        assert_eq!(hints[0]["kind"], "url");
        assert_eq!(hints[0]["text"], "https://example.test/a");
        assert_eq!(hints[1]["kind"], "path");
        assert_eq!(hints[2]["kind"], "hash");
        assert_eq!(hints[3]["text"], "./relative");
    }

    #[test]
    fn shell_path_quoting_does_not_interpret_quotes_or_spaces() {
        assert_eq!(shell_quote_path("/tmp/with space"), "'/tmp/with space'");
        assert_eq!(shell_quote_path("/tmp/it's"), "'/tmp/it'\\''s'");
    }
}
