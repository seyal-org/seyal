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

const HINT_TRIM: &str = ",.;:()[]{}<>\"";

/// Hints in plain text (no geometry): typed, bounded and deduplicated.
#[cfg(test)]
pub(super) fn extract_hints(text: &str) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for raw in text.split_whitespace() {
        let token = raw.trim_matches(|c: char| HINT_TRIM.contains(c));
        if token.is_empty() || token.len() > 2048 {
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
    screen_hints_in(screen, true)
}

/// `screen_hints`, optionally keeping every occurrence of a repeated token (to find the one
/// under a given cell).
pub(crate) fn screen_hints_in(screen: &crate::engine::api::Screen, dedup: bool) -> Vec<Value> {
    // Logical lines: each character with its screen position.
    let mut lines: Vec<Vec<(char, u16, u16)>> = Vec::new();
    let mut carry = false;
    for (y, row) in screen.rows.iter().enumerate() {
        let mut chars: Vec<(char, u16, u16)> = Vec::new();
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
            let start = i;
            while i < line.len() && !line[i].0.is_whitespace() {
                i += 1;
            }
            // Trim punctuation off both ends, as text hints do.
            let (mut s, mut e) = (start, i);
            while s < e && HINT_TRIM.contains(line[s].0) {
                s += 1;
            }
            while e > s && HINT_TRIM.contains(line[e - 1].0) {
                e -= 1;
            }
            let token: String = line[s..e].iter().map(|c| c.0).collect();
            if token.is_empty() || token.len() > 2048 {
                continue;
            }
            let Some(kind) = hint_kind(&token) else {
                continue;
            };
            if dedup && !seen.insert((kind, token.clone())) {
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
            items.push(json!({"id": id, "kind": kind, "text": token, "wrapped": spans.len() > 1, "spans": spans}));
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
    }

    #[test]
    fn shell_path_quoting_does_not_interpret_quotes_or_spaces() {
        assert_eq!(shell_quote_path("/tmp/with space"), "'/tmp/with space'");
        assert_eq!(shell_quote_path("/tmp/it's"), "'/tmp/it'\\''s'");
    }
}
