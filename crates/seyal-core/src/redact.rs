//! Best-effort masking of secrets in text that is logged or listed. It reduces accidents; it is
//! not a guarantee, and nothing here claims captured terminal output is secret-free.

use std::sync::LazyLock;

use serde_json::Value;

/// Words that make a name a secret's name, in normalised form (lower case, `-` and space as `_`).
/// The one rule both redactors use: the text one (`redact_line`) and the JSON one
/// (`work::secret_key`), so `AWS_SECRET_ACCESS_KEY`, `x-api-key` and `--password x` are masked by both.
const KEY_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "bearer",
    "private_key",
];

/// Whether `name` (an environment variable, JSON key, flag or header) names a secret: it contains
/// one of [`KEY_WORDS`].
pub fn is_secret_key(name: &str) -> bool {
    let n: String = name
        .chars()
        .map(|c| match c {
            '-' | ' ' => '_',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    KEY_WORDS.iter().any(|w| n.contains(w))
}

/// Whether a bare option is treated as naming a secret in the following argument.
pub(crate) fn is_secret_flag(word: &str) -> bool {
    word.starts_with('-') && !word.contains('=') && is_secret_key(word.trim_start_matches('-'))
}

/// Where to cut `line` so a secret after a `name=` / `name:` or a bare `--flag value` is masked:
/// the earliest such place, just after the separator or the flag.
fn secret_cut(line: &str) -> Option<usize> {
    let mut cut: Option<usize> = None;
    let mut note = |at: usize| cut = Some(cut.map_or(at, |c: usize| c.min(at)));
    for (i, c) in line.char_indices() {
        if c != '=' && c != ':' {
            continue;
        }
        let name = line[..i].trim_end_matches([' ', '"', '\'']);
        // The char before the name may be multi-byte: step past the whole char, not one byte.
        let ident_start = name
            .char_indices()
            .rev()
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')))
            .map_or(0, |(p, ch)| p + ch.len_utf8());
        if is_secret_key(&name[ident_start..]) || name.to_ascii_lowercase().ends_with("private key")
        {
            note(i + 1);
        }
    }
    // `--password hunter2`: the value is the next word.
    let mut words = line.split_whitespace().peekable();
    let mut at = 0;
    while let Some(w) = words.next() {
        let pos = at + line[at..].find(w).unwrap_or(0);
        at = pos + w.len();
        if is_secret_flag(w) && words.peek().is_some() {
            note(at);
        }
    }
    cut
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

/// Whether `destination` carries a password in its user information: a `:`, plain or encoded,
/// before the last `@`. The one rule for every place that takes or records a machine.
pub(crate) fn carries_password(destination: &str) -> bool {
    let Some(at) = destination.rfind('@') else {
        return false;
    };
    let user = destination[..at].to_ascii_lowercase();
    let user = user.rfind("://").map_or(&user[..], |i| &user[i + 3..]);
    user.contains(':') || user.contains("%3a")
}

/// Masks every password that [`carries_password`] finds in the words of `text`.
pub(crate) fn mask_user_info(text: &str) -> String {
    let words = text.split_inclusive(char::is_whitespace);
    words.map(mask_user_info_word).collect()
}

fn mask_user_info_word(word: &str) -> String {
    if !carries_password(word) {
        return word.to_owned();
    }
    let at = word.rfind('@').unwrap_or_default();
    let scheme = word[..at].find("://").map_or(0, |i| i + 3);
    format!("{}***{}", &word[..scheme], &word[at..])
}

/// Strips control characters (keeping `\n` and `\t` only when `multiline`) and bounds length.
pub fn sanitize_text(s: &str, max: usize, multiline: bool) -> String {
    let mut out = String::new();
    // A remote URL in git's output or a reply never carries the user and token it was set up with.
    for c in crate::redact::strip_url_userinfo(s).chars() {
        let keep = !c.is_control() || (multiline && (c == '\n' || c == '\t'));
        if keep {
            if out.len() + c.len_utf8() > max {
                break;
            }
            out.push(c);
        }
    }
    out
}

/// Masks the value after `key=` / `key:` on each line, and any `syt_` token.
pub fn redact(text: &str) -> String {
    let text = &strip_url_userinfo(text);
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&redact_line(line));
    }
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub(crate) fn redact_line(line: &str) -> String {
    let line = &strip_url_userinfo(line);
    let cut = secret_cut(line);
    let mut s = match cut {
        Some(c) => format!("{} ***", &line[..c]),
        None => line.to_string(),
    };
    let mut from = 0;
    while let Some(i) = s[from..].find("syt_").map(|i| i + from) {
        let end = s[i..]
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .map_or(s.len(), |e| i + e);
        s.replace_range(i..end, "syt_***");
        from = i + "syt_***".len();
    }
    s
}

/// The patterns `privacy.config` names, for the panic hook (a process-wide copy: the hook cannot
/// reach a runtime). Kept current by the runtime that owns the configuration; with several
/// runtimes in one process the last to change its patterns wins.
static PANIC_LITERALS: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

/// Masks a process-level diagnostic with the last runtime's configured patterns. If that
/// configuration is unavailable, built-in credential masking still applies.
pub fn scrub_panic_text(text: &str) -> String {
    let literals = PANIC_LITERALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(literals) = literals else {
        return redact(text);
    };
    mask_literals(&redact(text), &literals, "***")
}

/// Sets the configured redaction patterns the panic hook masks besides the built-in shapes.
pub fn set_panic_literals(list: Vec<String>) {
    set_panic_configuration(Some(list));
}

pub(crate) fn set_panic_configuration(list: Option<Vec<String>>) {
    *PANIC_LITERALS.lock().unwrap_or_else(|e| e.into_inner()) = list;
}

pub fn panic_literals_loaded() -> bool {
    PANIC_LITERALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
}

/// The text of a panic as the daemon prints it: thread, place and message, with the message passed
/// through [`redact`] and the configured patterns (a panic message can carry a credential someone
/// formatted into it), then the backtrace when `RUST_BACKTRACE` asks for one.
pub fn panic_text(thread: &str, place: Option<(&str, u32)>, payload: &dyn std::any::Any) -> String {
    if !panic_literals_loaded() {
        return "thread '<omitted>' panicked: (payload and backtrace omitted; local redaction configuration unavailable)".into();
    }
    let msg = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(non-text panic payload)".into());
    let at = place.map_or(String::new(), |(f, l)| format!(" at {f}:{l}"));
    let thread = scrub_panic_text(thread);
    let at = scrub_panic_text(&at);
    let mut out = format!(
        "thread '{thread}' panicked{at}:\n{}",
        scrub_panic_text(&msg)
    );
    let bt = std::backtrace::Backtrace::capture();
    if bt.status() == std::backtrace::BacktraceStatus::Captured {
        out.push_str("\nstack backtrace:\n");
        out.push_str(&scrub_panic_text(&bt.to_string()));
    } else {
        out.push_str("\nnote: run with `RUST_BACKTRACE=1` for a backtrace");
    }
    out
}

/// Replaces the default panic hook with one that prints [`panic_text`] to stderr: the panic is still
/// reported where it happened, with the built-in credential shapes and the `privacy.config`
/// patterns masked (best effort: a credential in another shape is not recognised). Process entry
/// points of the daemon and its tools call this once; an embedding application keeps its own hook.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let t = std::thread::current();
        let place = info.location().map(|l| (l.file(), l.line()));
        eprintln!(
            "{}",
            panic_text(t.name().unwrap_or("<unnamed>"), place, info.payload())
        );
    }));
}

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

/// Replaces every case-insensitive occurrence of any of `literals` in `text` with `with`. Each
/// pattern is matched in its own linear pass (one cached regex per pattern); the spans found are
/// merged where they overlap (back-to-back matches stay separate) and each merged span is replaced once, so `zabc` and
/// `abcdefgh` on `zabcdefgh` leave nothing of either, whatever their order or offsets. Hostile
/// near-miss text costs time proportional to its length times the number of patterns (at most
/// 32), not to the patterns' lengths. Falls back to one `replace_ci` per literal, longest first,
/// if a matcher cannot be built.
pub fn mask_literals(text: &str, literals: &[String], with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, end) in literal_ranges(text, literals) {
        out.push_str(&text[copied..start]);
        out.push_str(with);
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

fn literal_ranges(text: &str, literals: &[String]) -> Vec<(usize, usize)> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Cached = (Vec<String>, Option<Arc<Vec<regex::Regex>>>);
    static CACHE: OnceLock<Mutex<Cached>> = OnceLock::new();
    let mut lits: Vec<&String> = literals.iter().filter(|l| !l.is_empty()).collect();
    if lits.is_empty() {
        return Vec::new();
    }
    lits.sort_by(|a, b| {
        b.chars()
            .count()
            .cmp(&a.chars().count())
            .then_with(|| a.cmp(b))
    });
    lits.dedup();
    let key: Vec<String> = lits.iter().map(|s| (*s).clone()).collect();
    // The regex folds case one character at a time; a secret whose full lowercase form differs
    // in length (`\u{130}` becomes `i` and a combining dot) is also matched in that form.
    let mut pats = key.clone();
    for l in &key {
        let low = l.to_lowercase();
        if low != *l && !pats.contains(&low) {
            pats.push(low);
        }
    }
    let res = {
        let mut c = CACHE
            .get_or_init(|| Mutex::new((vec![], None)))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if c.0 != key || c.1.is_none() {
            c.1 = pats
                .iter()
                .map(|l| {
                    regex::RegexBuilder::new(&regex::escape(l))
                        .case_insensitive(true)
                        .size_limit(8 << 20)
                        .build()
                        .ok()
                })
                .collect::<Option<Vec<_>>>()
                .map(Arc::new);
            c.0 = key.clone();
        }
        c.1.clone()
    };
    // Every occurrence, overlapping ones included (`abab` in `ababab` covers all six characters;
    // a plain `find_iter` would skip the second one and leave `ab` of the secret behind).
    let mut spans: Vec<(usize, usize)> = vec![];
    if let Some(res) = res {
        for re in res.iter() {
            let mut at = 0;
            while let Some(m) = re.find_at(text, at) {
                spans.push((m.start(), m.end()));
                let step = text[m.start()..].chars().next().map_or(1, char::len_utf8);
                at = m.start() + step;
            }
        }
    } else {
        spans.extend(
            pats.iter()
                .flat_map(|literal| ranges_ci(text, literal, true)),
        );
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in spans {
        if let Some((_, end)) = merged.last_mut().filter(|(_, end)| s < *end) {
            *end = (*end).max(e);
        } else {
            merged.push((s, e));
        }
    }
    merged
}

/// Replaces every case-insensitive occurrence of `needle` in `text` with `with`.
///
/// Matching compares per-character Unicode lowercase forms while walking `char_indices`, so every
/// offset used to slice `text` is a char boundary even when lowercasing changes a text's length
/// (`İ`, `ß`, ...). A character whose lowercase form only partly overlaps the needle's end is not
/// a match. Never panics.
pub fn replace_ci(text: &str, needle: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, end) in ranges_ci(text, needle, false) {
        out.push_str(&text[copied..start]);
        out.push_str(with);
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

fn ranges_ci(text: &str, needle: &str, overlaps: bool) -> Vec<(usize, usize)> {
    let n: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if n.is_empty() {
        return Vec::new();
    }
    let at: Vec<(usize, char)> = text.char_indices().collect();
    // Index (into `at`) just past a match starting at `i`.
    let match_end = |i: usize| -> Option<usize> {
        let (mut k, mut j) = (0, i);
        while k < n.len() {
            let (_, c) = *at.get(j)?;
            for lc in c.to_lowercase() {
                if n.get(k) != Some(&lc) {
                    return None;
                }
                k += 1;
            }
            j += 1;
        }
        Some(j)
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i < at.len() {
        match match_end(i) {
            Some(end) => {
                found.push((at[i].0, at.get(end).map_or(text.len(), |x| x.0)));
                i = if overlaps { i + 1 } else { end };
            }
            None => i += 1,
        }
    }
    found
}

#[allow(
    clippy::expect_used,
    reason = "the pattern is a literal, compiled by every redaction test"
)]
static SECRETS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$))|\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16})\b|\b(password|passwd|secret|token|api[_-]?key|authorization)\b\s*[=:]\s*\S+",
    )
    .expect("static pattern")
});

/// Replaces likely credentials and any caller-supplied literal (case-insensitive) with `[redacted]`.
/// Best effort: a heuristic, not a guarantee.
pub fn scrub(text: &str, literals: &[String]) -> String {
    let s = SECRETS.replace_all(text, "[redacted]").into_owned();
    mask_literals(&s, literals, "[redacted]")
}

/// Replaces only the caller-supplied literals (case-insensitive) with `[redacted]`.
pub(crate) fn mask(text: &str, literals: &[String]) -> String {
    mask_literals(text, literals, "[redacted]")
}

/// Scrub one logical line whose spans belong to different sources. Text outside each match keeps
/// its source; the replacement belongs to the source where that match began.
pub(crate) fn scrub_spans<S: Copy>(
    parts: Vec<(S, String)>,
    literals: &[String],
) -> Vec<(S, String)> {
    let text = |spans: &[(S, String)]| {
        spans
            .iter()
            .map(|(_, part)| part.as_str())
            .collect::<String>()
    };
    let full = text(&parts);
    let parts = replace_spans(
        parts,
        SECRETS.find_iter(&full).map(|m| (m.start(), m.end())),
    );
    let ranges = literal_ranges(&text(&parts), literals);
    replace_spans(parts, ranges)
}

fn replace_spans<S: Copy>(
    parts: Vec<(S, String)>,
    ranges: impl IntoIterator<Item = (usize, usize)>,
) -> Vec<(S, String)> {
    let mut ranges = ranges.into_iter().peekable();
    let mut end = 0;
    let mut covered = 0;
    let mut out = Vec::new();
    for (source, part) in parts {
        let start = end;
        end += part.len();
        let mut pos = start.max(covered);
        while let Some((from, to)) = ranges.next_if(|(from, _)| *from < end) {
            if from > pos {
                out.push((source, part[pos - start..from - start].to_owned()));
            }
            out.push((source, "[redacted]".to_owned()));
            covered = to;
            pos = to;
        }
        if end > pos {
            out.push((source, part[pos - start..].to_owned()));
        }
    }
    out
}

/// Copy of `v` with every string scrubbed on its own (see [`scrub`]) and the value under a secret
/// key masked. Literals are matched against values, never against the serialized JSON text, where
/// a literal holding a quote or matching `true` would miss a value or break the document.
pub fn scrub_value(v: &Value, literals: &[String]) -> Value {
    match v {
        Value::String(s) => Value::String(scrub(s, literals)),
        Value::Array(a) => Value::Array(a.iter().map(|x| scrub_value(x, literals)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| {
                    let nv = if is_secret_key(k) && !x.is_null() && !x.is_boolean() {
                        Value::String("[redacted]".into())
                    } else {
                        scrub_value(x, literals)
                    };
                    (scrub(k, literals), nv)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// [`scrub_value`], serialized.
pub fn scrub_json(v: &Value, literals: &[String]) -> String {
    scrub_value(v, literals).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replace_ci_is_boundary_safe_on_odd_text() {
        assert_eq!(replace_ci("Hello HELLO hello", "HeLLo", "*"), "* * *");
        assert_eq!(replace_ci("straSSe STRASSE", "x", "*"), "straSSe STRASSE");
        // lowercasing İ changes its length; the match must still land on boundaries
        assert_eq!(replace_ci("aİb İ", "b", "*"), "aİ* İ");
        assert_eq!(replace_ci("İİ", "i\u{307}", "*"), "**");
        assert_eq!(
            replace_ci("xİ", "i", "*"),
            "xİ",
            "a partial overlap is not a match"
        );
        assert_eq!(replace_ci("Maße MASSE", "maße", "*"), "* MASSE");
        assert_eq!(replace_ci("a😀b😀", "😀", "*"), "a*b*");
        assert_eq!(replace_ci("e\u{301}x", "x", "*"), "e\u{301}*");
        assert_eq!(replace_ci("", "x", "*"), "");
        assert_eq!(replace_ci("abc", "", "*"), "abc");
    }

    #[test]
    fn masks_values_after_secret_keys() {
        assert_eq!(redact("PASSWORD=hunter2"), "PASSWORD= ***");
        assert_eq!(redact("api_key: abc"), "api_key: ***");
        assert_eq!(redact("Authorization: Bearer xyz"), "Authorization: ***");
        assert_eq!(redact("plain line"), "plain line");
        assert_eq!(redact("use syt_ab12cd now"), "use syt_*** now");
        assert_eq!(redact("a\npassword = x\nb\n"), "a\npassword = ***\nb\n");
    }

    #[test]
    fn one_key_rule_masks_env_names_and_bare_flags_in_text_and_json() {
        // SEC-04: the text redactor missed both shapes the JSON one handled.
        assert_eq!(
            redact("AWS_SECRET_ACCESS_KEY=abc123 next"),
            "AWS_SECRET_ACCESS_KEY= ***"
        );
        assert_eq!(redact("run --password hunter2 now"), "run --password ***");
        assert_eq!(redact("x-api-key: k1"), "x-api-key: ***");
        assert_eq!(redact("--password"), "--password");
        for k in [
            "AWS_SECRET_ACCESS_KEY",
            "x-api-key",
            "--password",
            "PRIVATE-KEY",
        ] {
            assert!(is_secret_key(k), "{k}");
        }
        assert!(!is_secret_key("session") && !is_secret_key("name"));
    }

    #[test]
    fn scrub_value_masks_each_string_not_the_json_text() {
        // ADD-05: a literal holding a quote, or `true`, no longer breaks or escapes the masking.
        let v = json!({"a": "say \"hi\" now", "n": true, "password": "p", "l": ["x true y"]});
        let lits = vec!["\"hi\"".to_string(), "true".to_string()];
        let out = scrub_value(&v, &lits);
        assert_eq!(out["a"], "say [redacted] now");
        assert_eq!(out["n"], true, "a boolean is not text");
        assert_eq!(out["password"], "[redacted]");
        assert_eq!(out["l"][0], "x [redacted] y");
        assert!(serde_json::from_str::<Value>(&scrub_json(&v, &lits)).is_ok());
    }
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn userinfo_of_every_url_is_masked_and_the_rest_kept() {
        let t = "fatal: https://alice:ghp_X1@github.com/o/r.git and ssh://git@host:22/x ok; plain https://example.com/a@b";
        let r = strip_url_userinfo(t);
        assert!(!r.contains("ghp_X1") && !r.contains("alice"), "{r}");
        assert!(r.contains("https://***@github.com/o/r.git"), "{r}");
        assert!(r.contains("ssh://***@host:22/x"), "{r}");
        assert!(
            r.contains("https://example.com/a@b"),
            "an @ in the path is not userinfo: {r}"
        );
        assert_eq!(strip_url_userinfo("no url here"), "no url here");
        assert_eq!(strip_url_userinfo("://"), "://");
        // The generic redaction does the same.
        assert!(!redact("remote https://u:tok@h/x").contains("tok"));
    }
}

#[cfg(test)]
mod multibyte_tests {
    use super::*;

    #[test]
    fn a_multibyte_char_before_a_secret_name_does_not_panic_and_still_masks() {
        let r = redact("héllo→password=hunter2 and ✓ token: abc");
        assert!(!r.contains("hunter2") && !r.contains("abc"), "{r}");
        assert!(!redact("é=1 ü:2").is_empty());
    }
}
