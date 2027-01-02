//! Reading a file of someone else's keys (I10.1 to I10.3): a tmux file, or a TOML file with a
//! `[keys]` table. Pure parsing of untrusted text: bounded, nothing is run, followed or
//! expanded, and every line that is not brought over is listed with its reason. Deciding what a
//! key does in Seyal is `keyimport_map`; showing and applying the plan is `keyimport_plan`.

use serde_json::{Value, json};

use super::keyimport_map::{Mapped, map_command};

/// Largest file that is read, in bytes.
pub(crate) const MAX_BYTES: usize = 256 * 1024;
/// Most keys one file may bring; further ones are listed as left out.
pub(crate) const MAX_KEYS: usize = 512;
/// Longest piece of a line that is shown back.
const SHOWN: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Tmux,
    Toml,
}

impl Format {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Format::Tmux => "tmux",
            Format::Toml => "toml",
        }
    }
}

/// Where a key of the file lives: after the prefix, or pressed alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Prefix,
    Root,
}

/// What a key does in Seyal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub action: String,
    pub params: Value,
}

/// One key of the file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bind {
    pub line: usize,
    pub table: Table,
    /// The key as the file spells it.
    pub key: String,
    /// The key in Seyal's form, without the prefix; empty when it could not be read.
    pub chord: String,
    /// What it did, in words.
    pub did: String,
    /// What it does in Seyal, or why it is left out.
    pub target: Result<Target, String>,
    pub repeat: bool,
}

/// A line that brings no key, with the reason.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeftOut {
    pub line: usize,
    pub text: String,
    pub reason: String,
}

impl LeftOut {
    pub(crate) fn json(&self) -> Value {
        json!({"line": self.line, "text": self.text, "reason": self.reason})
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Parsed {
    pub format: Format,
    /// Prefix chords in Seyal's form (at most three); empty when the file names none.
    pub prefixes: Vec<String>,
    pub binds: Vec<Bind>,
    pub left_out: Vec<LeftOut>,
}

impl Parsed {
    fn new(format: Format) -> Parsed {
        Parsed {
            format,
            prefixes: Vec::new(),
            binds: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn out(&mut self, line: usize, text: &str, reason: impl Into<String>) {
        self.left_out.push(LeftOut {
            line,
            text: shown(text),
            reason: reason.into(),
        });
    }

    fn add_prefix(&mut self, line: usize, text: &str, key: &str) {
        match tmux_key(key).and_then(|c| crate::workspace::keys::parse_prefix_chord(&c)) {
            Ok(_) if self.prefixes.len() >= 3 => {
                self.out(line, text, "Seyal takes at most three prefix keys");
            }
            Ok(c) => {
                if !self.prefixes.contains(&c) {
                    self.prefixes.push(c);
                }
            }
            Err(why) => self.out(line, text, format!("not usable as a prefix: {why}")),
        }
    }
}

fn shown(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.trim();
    match text.char_indices().nth(SHOWN) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// Most lines left out that are listed; the rest are counted.
pub(crate) const MAX_LEFT_OUT: usize = 200;

pub(crate) fn parse(format: Format, text: &str) -> Parsed {
    // A byte order mark is not part of the first line.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Parsed::new(format);
    if text.len() > MAX_BYTES {
        out.out(
            0,
            "",
            format!("the file is larger than {MAX_BYTES} bytes, so none of it was read"),
        );
        return out;
    }
    match format {
        Format::Tmux => parse_tmux(text, &mut out),
        Format::Toml => parse_toml(text, &mut out),
    }
    if out.binds.len() > MAX_KEYS {
        for extra in out.binds.split_off(MAX_KEYS) {
            out.left_out.push(LeftOut {
                line: extra.line,
                text: shown(&extra.key),
                reason: format!("more than {MAX_KEYS} keys: the rest are not read"),
            });
        }
    }
    if out.left_out.len() > MAX_LEFT_OUT {
        let more = out.left_out.len() - MAX_LEFT_OUT;
        out.left_out.truncate(MAX_LEFT_OUT);
        out.left_out.push(LeftOut {
            line: 0,
            text: String::new(),
            reason: format!("and {more} more lines that were left out"),
        });
    }
    out
}

// ---- tmux -------------------------------------------------------------------------------

/// A line of the file with its number; lines ending in `\` are joined to the next.
fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let mut carry: Option<(usize, String)> = None;
    for (i, raw) in text.lines().enumerate() {
        let (first, mut acc) = carry.take().unwrap_or((i + 1, String::new()));
        acc.push_str(raw);
        if raw.ends_with('\\') && !raw.ends_with("\\\\") {
            acc.pop();
            carry = Some((first, acc));
        } else {
            lines.push((first, acc));
        }
    }
    if let Some(last) = carry {
        lines.push(last);
    }
    lines
}

/// Splits a line into words the way the file does: quotes group, a backslash escapes, `#` at
/// the start of a word (not a format such as `#{...}`) begins a comment. An unquoted `\;` or `;`
/// stays as it is so the caller sees where one command ends and the next begins.
fn words(line: &str) -> Result<Vec<String>, &'static str> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        // A word that starts with `#` is a comment, unless it is a format (`#{...}`, `#(...)`, `#[...]`).
        if chars[i] == '#' && chars.get(i + 1).is_none_or(|c| !"{([#".contains(*c)) {
            break;
        }
        let mut word = String::new();
        let mut unquoted_only = true;
        while i < chars.len() && !chars[i].is_whitespace() {
            match chars[i] {
                q @ ('"' | '\'') => {
                    unquoted_only = false;
                    i += 1;
                    loop {
                        match chars.get(i) {
                            None => return Err("a quote is not closed"),
                            Some('\\') if q == '"' && i + 1 < chars.len() => {
                                word.push(chars[i + 1]);
                                i += 2;
                            }
                            Some(c) if *c == q => {
                                i += 1;
                                break;
                            }
                            Some(c) => {
                                word.push(*c);
                                i += 1;
                            }
                        }
                    }
                }
                '\\' if i + 1 < chars.len() => {
                    if chars[i + 1] == ';' && unquoted_only && word.is_empty() {
                        word.push_str("\\;");
                    } else {
                        word.push(chars[i + 1]);
                    }
                    i += 2;
                }
                c => {
                    word.push(c);
                    i += 1;
                }
            }
        }
        out.push(word);
    }
    Ok(out)
}

fn is_separator(word: &str) -> bool {
    word == "\\;" || word == ";"
}

/// The braces of a line that mean something: not inside quotes, not escaped, and not the `{` of
/// a format (`#{...}`). Returns how many open a block and how many close one, and where the first
/// one that opens is.
fn braces(line: &str) -> (usize, usize, Option<usize>) {
    let (mut opens, mut closes, mut first) = (0, 0, None);
    let (mut single, mut double, mut escaped) = (false, false, false);
    let mut prev = ' ';
    for (at, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && !single {
            escaped = true;
        } else if c == '\'' && !double {
            single = !single;
        } else if c == '"' && !single {
            double = !double;
        } else if !single && !double {
            match c {
                '{' if prev != '#' => {
                    opens += 1;
                    first.get_or_insert(at);
                }
                '}' => closes += 1,
                _ => {}
            }
        }
        prev = c;
    }
    (opens, closes, first)
}

/// What the file says about one key table, read in order like the program reads it: a later bind
/// replaces the earlier one (even when the later is left out), `unbind` removes one and
/// `unbind -a` empties the table. Only the end state becomes the plan.
fn parse_tmux(text: &str, out: &mut Parsed) {
    // `base-index` counts wherever it stands in the file: it is read before any key.
    let mut base_index: i64 = 0;
    let lines = logical_lines(text);
    // A condition that is never closed leaves out the rest of the file.
    let mut balance: i64 = 0;
    for (_, line) in &lines {
        let t = line.trim();
        if t.starts_with("%if") {
            balance += 1;
        } else if t.starts_with("%endif") {
            balance = (balance - 1).max(0);
        }
        if let Ok(words) = words(t)
            && matches!(
                words.first().map(String::as_str),
                Some("set" | "set-option" | "set-window-option" | "setw")
            )
            && let Some(at) = words.iter().position(|w| w == "base-index")
            && let Some(Ok(b)) = words.get(at + 1).map(|v| v.parse::<i64>())
            && (0..=1000).contains(&b)
        {
            base_index = b;
        }
    }
    let unclosed = balance > 0;
    let mut depth = 0usize;
    let mut iter = lines.into_iter();
    while let Some((n, line)) = iter.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Conditions are not followed: everything between %if and its %endif is left out.
        if trimmed.starts_with("%if") {
            depth += 1;
        }
        if depth > 0 || trimmed.starts_with('%') {
            let reason = if unclosed && depth > 0 {
                "inside a condition that is never closed (no %endif): the rest of the file is left out"
            } else if trimmed.starts_with("%endif") && depth == 0 {
                "an %endif without an %if"
            } else {
                "inside a condition (%if ... %endif): conditions are not followed"
            };
            out.out(n, trimmed, reason);
            if trimmed.starts_with("%endif") {
                depth = depth.saturating_sub(1);
            }
            // A block inside a condition is skipped whole as well.
            let (opens, closes, _) = braces(trimmed);
            if opens > closes {
                skip_block(&mut iter, n, opens - closes, out, reason);
            }
            continue;
        }
        let (opens, closes, first) = braces(trimmed);
        let block = opens > closes;
        // A bind whose command is a block is a bind of a key that Seyal does not bring; its head
        // is read, the block is skipped.
        let head = match (block, first) {
            (true, Some(at)) => &trimmed[..at],
            _ => trimmed,
        };
        let tokens = match words(head) {
            Ok(t) => t,
            Err(why) => {
                out.out(n, trimmed, format!("the line is broken: {why}"));
                if block {
                    skip_block(
                        &mut iter,
                        n,
                        opens - closes,
                        out,
                        "inside a block of commands",
                    );
                }
                continue;
            }
        };
        let Some(command) = tokens.first().map(String::as_str) else {
            continue;
        };
        let mut args: Vec<String> = tokens[1..].to_vec();
        if block {
            args.push("{".into());
        }
        match command {
            "bind" | "bind-key" => tmux_bind(n, trimmed, &args, base_index, out),
            "unbind" | "unbind-key" => tmux_unbind(n, trimmed, &args, out),
            _ if block => out.out(n, trimmed, "a block of commands: commands are not run"),
            "set" | "set-option" | "set-window-option" | "setw" => {
                tmux_set(n, trimmed, &args, &mut base_index, out)
            }
            "run" | "run-shell" | "if" | "if-shell" | "pipe-pane" => {
                out.out(n, trimmed, "Seyal does not run commands from a file")
            }
            "source" | "source-file" => out.out(n, trimmed, "Seyal does not follow other files"),
            _ => out.out(n, trimmed, "not a key line, so nothing comes over"),
        }
        if block {
            skip_block(
                &mut iter,
                n,
                opens - closes,
                out,
                "inside a block of commands",
            );
        }
    }
}

/// Leaves out the lines of a block of commands that started on line `from`, until it closes.
fn skip_block(
    iter: &mut impl Iterator<Item = (usize, String)>,
    from: usize,
    mut depth: usize,
    out: &mut Parsed,
    reason: &str,
) {
    while depth > 0 {
        let Some((m, more)) = iter.next() else {
            out.out(from, "", "a block of commands that is never closed");
            return;
        };
        let (opens, closes, _) = braces(&more);
        depth = (depth + opens).saturating_sub(closes);
        if !more.trim().is_empty() {
            out.out(m, more.trim(), reason);
        }
    }
}

/// Which table a `bind` or `unbind` names: the flags `-n` (root), `-T table` and, for unbind,
/// `-a` (all keys). Anything else is unknown.
struct TableFlags {
    table: Result<Table, String>,
    all: bool,
    rest: Vec<String>,
    unknown: Option<char>,
}

fn table_flags(args: &[String]) -> TableFlags {
    let mut f = TableFlags {
        table: Ok(Table::Prefix),
        all: false,
        rest: Vec::new(),
        unknown: None,
    };
    let mut i = 0;
    while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
        let flags = &args[i];
        i += 1;
        for c in flags.chars().skip(1) {
            match c {
                'n' => f.table = Ok(Table::Root),
                'a' => f.all = true,
                'T' => {
                    let arg = args.get(i).cloned().unwrap_or_default();
                    i += 1;
                    f.table = match arg.as_str() {
                        "prefix" => Ok(Table::Prefix),
                        "root" => Ok(Table::Root),
                        _ => Err(arg),
                    };
                }
                other => f.unknown = Some(other),
            }
        }
    }
    f.rest = args[i..].to_vec();
    f
}

/// The key a bind stands for: its chord, or, when that could not be read, the words of the file.
fn same_key(b: &Bind, table: Table, chord: &str, key: &str) -> bool {
    b.table == table
        && if chord.is_empty() {
            b.chord.is_empty() && b.key == key
        } else {
            b.chord == chord
        }
}

fn tmux_unbind(n: usize, line: &str, args: &[String], out: &mut Parsed) {
    let f = table_flags(args);
    if let Some(c) = f.unknown {
        out.out(
            n,
            line,
            format!("the flag -{c} of unbind is not one Seyal understands"),
        );
        return;
    }
    let table = match f.table {
        Ok(t) => t,
        Err(other) => {
            out.out(
                n,
                line,
                format!("a key of the table {other:?}, which Seyal does not read"),
            );
            return;
        }
    };
    let mut removed = 0;
    if f.all {
        let mut keep = Vec::new();
        for b in std::mem::take(&mut out.binds) {
            if b.table == table {
                removed += 1;
                out.out(
                    b.line,
                    &b.key,
                    format!("removed by the unbind -a on line {n}"),
                );
            } else {
                keep.push(b);
            }
        }
        out.binds = keep;
    } else {
        let [key] = f.rest.as_slice() else {
            out.out(n, line, "no key, or more than one");
            return;
        };
        let chord = tmux_key(key).unwrap_or_default();
        let mut keep = Vec::new();
        for b in std::mem::take(&mut out.binds) {
            if same_key(&b, table, &chord, key) {
                removed += 1;
                out.out(b.line, &b.key, format!("removed by the unbind on line {n}"));
            } else {
                keep.push(b);
            }
        }
        out.binds = keep;
    }
    out.out(
        n,
        line,
        if removed > 0 {
            "takes a key away: the earlier bind of it is not brought"
        } else {
            "takes a key away: Seyal only adds the keys you bind"
        },
    );
}

fn tmux_set(n: usize, line: &str, args: &[String], base_index: &mut i64, out: &mut Parsed) {
    // Flags first (-g -w -s -a -u -q -o -F, -t takes a target), then the name and the value.
    let mut i = 0;
    let mut unset = false;
    while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
        if args[i].contains('t') {
            i += 1;
        }
        unset |= args[i.min(args.len() - 1)].contains('u');
        i += 1;
    }
    let (Some(name), value) = (args.get(i), args.get(i + 1)) else {
        out.out(n, line, "a setting, not a key");
        return;
    };
    match (name.as_str(), value) {
        ("prefix" | "prefix2", Some(v)) if !unset && !v.eq_ignore_ascii_case("none") => {
            out.add_prefix(n, line, v)
        }
        ("prefix" | "prefix2", _) => out.out(
            n,
            line,
            "switches a prefix off: Seyal keeps its own prefix unless you change it",
        ),
        ("base-index", Some(v)) => match v.parse::<i64>() {
            Ok(b) if (0..=1000).contains(&b) => {
                *base_index = b;
                out.out(n, line, "a setting, not a key (used to number the windows)");
            }
            _ => out.out(n, line, "not a number"),
        },
        (name, _) if name.starts_with('@') => {
            out.out(n, line, "a plugin option: Seyal loads no plugins")
        }
        _ => out.out(n, line, "a setting, not a key"),
    }
}

fn tmux_bind(n: usize, line: &str, args: &[String], base_index: i64, out: &mut Parsed) {
    // `bind` also knows `-r` (repeat) and `-N note`; the table flags are shared with `unbind`.
    let mut i = 0;
    let mut repeat = false;
    let mut unknown: Option<char> = None;
    let mut kept: Vec<String> = Vec::new();
    while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
        let word = &args[i];
        i += 1;
        for c in word.chars().skip(1) {
            match c {
                'n' => kept.push("-n".into()),
                'r' => repeat = true,
                'T' => {
                    kept.push("-T".into());
                    kept.push(args.get(i).cloned().unwrap_or_default());
                    i += 1;
                }
                'N' => i += 1,
                other => unknown = Some(other),
            }
        }
    }
    let tf = table_flags(&kept);
    let Some(key) = args.get(i) else {
        out.out(n, line, "no key");
        return;
    };
    let command = &args[i + 1..];
    let table = match tf.table {
        Ok(t) => t,
        Err(t) => {
            out.out(
                n,
                line,
                format!("a key of the table {t:?}, which Seyal does not read"),
            );
            return;
        }
    };
    let chord = tmux_key(key);
    let parts: Vec<&[String]> = command
        .split(|w| is_separator(w))
        .filter(|p| !p.is_empty())
        .collect();
    let (did, target) = match parts.as_slice() {
        [] => ("Nothing".to_string(), Err("no command".to_string())),
        [[first, ..]] if first == "{" => (
            "A block of commands".to_string(),
            Err("a block of commands: commands are not run".to_string()),
        ),
        [one] => match map_command(one, base_index) {
            Mapped::Action {
                did,
                action,
                params,
            } => (did, Ok(Target { action, params })),
            Mapped::Left { did, reason } => (did, Err(reason)),
        },
        _ => (
            "Several commands".to_string(),
            Err("runs several commands in a row, which Seyal does not chain".to_string()),
        ),
    };
    let target = match unknown {
        Some(f) => Err(format!(
            "the flag -{f} of bind is not one Seyal understands"
        )),
        None => target,
    };
    let (chord, target) = match chord {
        Ok(c) => (c, target),
        Err(why) => (String::new(), Err(why.into())),
    };
    // A later bind of the same key replaces the earlier one, whatever either says.
    let mut keep = Vec::new();
    for b in std::mem::take(&mut out.binds) {
        if same_key(&b, table, &chord, key) {
            out.out(
                b.line,
                &b.key,
                format!("replaced by the bind of the same key on line {n}"),
            );
        } else {
            keep.push(b);
        }
    }
    out.binds = keep;
    out.binds.push(Bind {
        line: n,
        table,
        key: key.clone(),
        chord,
        did,
        target,
        repeat,
    });
}

const NAMED_KEYS: &[(&str, &str)] = &[
    ("up", "up"),
    ("down", "down"),
    ("left", "left"),
    ("right", "right"),
    ("home", "home"),
    ("end", "end"),
    ("pageup", "pageup"),
    ("ppage", "pageup"),
    ("pgup", "pageup"),
    ("pagedown", "pagedown"),
    ("npage", "pagedown"),
    ("pgdn", "pagedown"),
    ("space", "space"),
    ("tab", "tab"),
    ("enter", "enter"),
    ("escape", "escape"),
    ("bspace", "backspace"),
    ("dc", "delete"),
    ("ic", "insert"),
];

/// A tmux key name in Seyal's form (`C-a` is `ctrl+a`, `M-Left` is `alt+left`). Upper-case
/// letters become `shift+letter`. Meta is the option key, never the command key.
pub(crate) fn tmux_key(key: &str) -> Result<String, Box<str>> {
    let mut rest = key;
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    loop {
        if let Some(r) = rest.strip_prefix("C-") {
            ctrl = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("M-") {
            alt = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("S-") {
            shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('^')
            && !r.is_empty()
            && !ctrl
        {
            ctrl = true;
            rest = r;
        } else {
            break;
        }
    }
    let name = if rest == "\\;" { ";" } else { rest };
    let lower = name.to_ascii_lowercase();
    let body = if let Some((_, n)) = NAMED_KEYS.iter().find(|(k, _)| *k == lower) {
        (*n).to_string()
    } else if lower == "btab" {
        shift = true;
        "tab".to_string()
    } else if lower
        .strip_prefix('f')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)))
    {
        lower
    } else if name.chars().count() == 1 && !name.chars().any(char::is_control) && name != "+" {
        if name.chars().all(|c| c.is_ascii_uppercase()) {
            shift = true;
            lower
        } else {
            name.to_string()
        }
    } else if lower.starts_with("mouse") || lower.starts_with("wheel") || lower == "any" {
        return Err("a mouse key, which Seyal does not read".into());
    } else {
        return Err(format!("{key:?} is not a key Seyal knows").into());
    };
    let mut chord = String::new();
    for (on, n) in [(ctrl, "ctrl"), (alt, "alt"), (shift, "shift")] {
        if on {
            chord.push_str(n);
            chord.push('+');
        }
    }
    chord.push_str(&body);
    Ok(chord)
}

// ---- TOML -------------------------------------------------------------------------------

fn parse_toml(text: &str, out: &mut Parsed) {
    use crate::userconfig::{KEY_NAMES, line_of};
    use toml::de::{DeTable, DeValue};
    let (doc, errors) = DeTable::parse_recoverable(text);
    if !errors.is_empty() {
        for e in errors {
            let line = e.span().map_or(0, |s| line_of(text, s.start));
            out.out(
                line,
                "",
                format!("the file is not valid TOML: {}", e.message()),
            );
        }
        return;
    }
    let Some(value) = doc.get_ref().get("keys") else {
        out.out(0, "", "the file has no [keys] table");
        return;
    };
    let DeValue::Table(table) = value.get_ref() else {
        out.out(0, "keys", "keys is not a table");
        return;
    };
    for (key, value) in table.iter() {
        let name: &str = key.get_ref().as_ref();
        let line = line_of(text, key.span().start);
        let DeValue::String(value) = value.get_ref() else {
            out.out(line, name, "expected a key written as text");
            continue;
        };
        let value: &str = value.as_ref();
        let spelled = format!("{name} = \"{value}\"");
        if name == "prefix" {
            for one in value.split(',') {
                match crate::workspace::keys::parse_prefix_chord(one.trim()) {
                    Ok(c) if out.prefixes.len() < 3 => {
                        if !out.prefixes.contains(&c) {
                            out.prefixes.push(c);
                        }
                    }
                    Ok(_) => out.out(line, &spelled, "Seyal takes at most three prefix keys"),
                    Err(why) => out.out(line, &spelled, format!("not usable as a prefix: {why}")),
                }
            }
            continue;
        }
        let known = KEY_NAMES.iter().find(|(n, _, _)| *n == name);
        let target = match known {
            Some((_, a, p)) => {
                let mut params: Value = serde_json::from_str(p).unwrap_or(json!({}));
                // A key that goes to the next pane goes round at the edge, as the built-in keys do.
                if *a == "pane.cycle" {
                    params = serde_json::from_str(if params["direction"] == "previous" {
                        crate::userconfig::PANE_PREVIOUS
                    } else {
                        crate::userconfig::PANE_NEXT
                    })
                    .unwrap_or(params);
                }
                Ok(Target {
                    action: (*a).to_string(),
                    params,
                })
            }
            None if crate::runtime::spec_of(name).is_some() => {
                // Only what the palette offers a person is a key for a person: an action made for
                // scripts and agents has no effect a person can see.
                let offered = crate::runtime::spec_of(name)
                    .map(|s| crate::presentation::of(s).visibility != "automation")
                    .unwrap_or(false);
                if offered {
                    Ok(Target {
                        action: name.to_string(),
                        params: json!({}),
                    })
                } else {
                    Err(
                        "a command for scripts and agents, with no effect a person sees"
                            .to_string(),
                    )
                }
            }
            None if crate::settings::DEFS
                .iter()
                .any(|d| d.key == format!("keys.{name}")) =>
            {
                out.out(line, &spelled, "a setting, not a key");
                continue;
            }
            None => Err("Seyal has no command with this name".to_string()),
        };
        let did = name.replace('_', " ");
        if value.trim().eq_ignore_ascii_case("none") {
            out.out(line, &spelled, "switches a key off: Seyal only adds keys");
            continue;
        }
        let (table, chord) = match value.trim().strip_prefix("prefix") {
            Some(rest) => {
                let rest = rest.trim_start_matches(['+', ' ']);
                (Table::Prefix, rest.to_string())
            }
            None => (Table::Root, value.trim().to_string()),
        };
        // After the prefix a plain character is allowed, so it is judged as a second step.
        let chord = match table {
            Table::Prefix => {
                crate::workspace::keys::normalize_in("global", &format!("ctrl+b {chord}")).map(
                    |c| {
                        c.split_once(' ')
                            .map(|x| x.1.to_string())
                            .unwrap_or_default()
                    },
                )
            }
            Table::Root => crate::workspace::keys::normalize_in("global", &chord),
        };
        let (chord, target) = match (chord, target) {
            (Ok(c), t) => (c, t),
            (Err(why), _) => (String::new(), Err(why)),
        };
        out.binds.push(Bind {
            line,
            table,
            key: value.to_string(),
            chord,
            did,
            target,
            repeat: false,
        });
    }
    out.binds.sort_by_key(|b| b.line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmux(text: &str) -> Parsed {
        parse(Format::Tmux, text)
    }

    #[test]
    fn a_bind_line_is_read_with_its_prefix_and_key() {
        let p = tmux(
            "set -g prefix C-a\nbind c new-window\nbind % split-window -h\nbind '\"' split-window -v\n",
        );
        assert_eq!(p.prefixes, ["ctrl+a"]);
        assert_eq!(p.binds.len(), 3);
        let chords: Vec<_> = p.binds.iter().map(|b| b.chord.as_str()).collect();
        assert_eq!(chords, ["c", "%", "\""]);
        assert_eq!(p.binds[1].target.as_ref().unwrap().params["dir"], "right");
        assert_eq!(p.binds[2].target.as_ref().unwrap().params["dir"], "down");
        assert_eq!(p.binds[0].did, "New window");
    }

    #[test]
    fn nothing_is_run_or_followed_and_each_line_says_why() {
        let p = tmux(
            "run-shell 'echo hello'\nif-shell 'test -f x' 'bind z zoom'\nsource-file ~/.other\nset -g @plugin 'tmux-plugins/tpm'\nrun '~/.tmux/plugins/tpm/tpm'\nbind r run-shell 'date'\nbind R source-file ~/.tmux.conf\n",
        );
        assert!(p.prefixes.is_empty());
        assert_eq!(p.left_out.len(), 5, "{:?}", p.left_out);
        assert!(
            p.left_out
                .iter()
                .all(|l| !l.reason.is_empty() && l.line > 0)
        );
        assert!(p.binds.iter().all(|b| b.target.is_err()));
        assert!(
            p.binds[0]
                .target
                .as_ref()
                .unwrap_err()
                .contains("does not run")
        );
        assert!(
            p.binds[1]
                .target
                .as_ref()
                .unwrap_err()
                .contains("does not follow")
        );
    }

    #[test]
    fn a_key_without_the_prefix_and_named_keys_are_read() {
        let p = tmux(
            "bind -n M-Left select-pane -L\nbind -n C-c copy-mode\nbind -r Up select-pane -U\n",
        );
        assert_eq!(p.binds[0].table, Table::Root);
        assert_eq!(p.binds[0].chord, "alt+left");
        assert_eq!(p.binds[1].chord, "ctrl+c");
        assert_eq!(p.binds[2].table, Table::Prefix);
        assert!(p.binds[2].repeat);
        assert_eq!(p.binds[2].chord, "up");
    }

    #[test]
    fn chained_commands_and_blocks_are_left_out() {
        let p = tmux(
            "bind x split-window -h \\; select-pane -L\nbind y {\n  new-window\n}\nbind z new-window\n",
        );
        assert_eq!(p.binds.len(), 3, "{:?}", p.binds);
        assert!(p.binds[0].target.as_ref().unwrap_err().contains("several"));
        assert!(p.binds[1].target.as_ref().unwrap_err().contains("block"));
        assert!(p.left_out.iter().all(|l| l.reason.contains("block")));
        assert!(p.binds[2].target.is_ok(), "the line after a block is read");
    }

    #[test]
    fn a_broken_or_empty_file_gives_reasons_and_no_keys() {
        assert_eq!(tmux("").binds.len(), 0);
        let p = tmux("bind c 'new-window\n# comment\n");
        assert_eq!(p.binds.len(), 0);
        assert_eq!(p.left_out.len(), 1);
        assert!(p.left_out[0].reason.contains("quote"));
        let big = parse(Format::Tmux, &"#".repeat(MAX_BYTES + 1));
        assert_eq!(big.left_out.len(), 1);
        assert_eq!(big.binds.len(), 0);
    }

    #[test]
    fn keys_beyond_the_limit_are_listed_not_dropped() {
        let text: String = (0..MAX_KEYS + 3)
            .map(|i| {
                format!(
                    "bind {} new-window\n",
                    char::from_u32(0x4e00 + i as u32).unwrap()
                )
            })
            .collect();
        let p = tmux(&text);
        assert_eq!(p.binds.len(), MAX_KEYS);
        assert_eq!(p.left_out.len(), 3);
    }

    #[test]
    fn meta_is_alt_and_capitals_are_shifted_and_no_key_is_cmd() {
        assert_eq!(tmux_key("M-a").unwrap(), "alt+a");
        assert_eq!(tmux_key("C-M-x").unwrap(), "ctrl+alt+x");
        assert_eq!(tmux_key("C").unwrap(), "shift+c");
        assert_eq!(tmux_key("S-Left").unwrap(), "shift+left");
        assert_eq!(tmux_key("\\;").unwrap(), ";");
        assert_eq!(tmux_key("F5").unwrap(), "f5");
        assert!(tmux_key("MouseDown1Pane").is_err());
        assert!(tmux_key("Nonsense").is_err());
        assert!(!tmux_key("M-s").unwrap().contains("cmd"));
    }

    #[test]
    fn base_index_shifts_window_numbers() {
        let p = tmux("set -g base-index 1\nbind 3 select-window -t :3\n");
        assert_eq!(p.binds[0].target.as_ref().unwrap().params["index"], 2);
    }

    #[test]
    fn a_toml_file_reads_names_and_prefix_values() {
        let p = parse(
            Format::Toml,
            "[keys]\nprefix = \"ctrl+a\"\nsplit_right = \"prefix+%\"\nnew_tab = \"ctrl+alt+t\"\nbogus = \"prefix+x\"\nzoom_pane = \"none\"\n",
        );
        assert_eq!(p.prefixes, ["ctrl+a"]);
        assert_eq!(p.binds.len(), 3);
        assert_eq!(p.binds[0].table, Table::Prefix);
        assert_eq!(p.binds[1].table, Table::Root);
        assert_eq!(p.binds[0].chord, "%");
        assert!(p.binds[2].target.is_err(), "unknown name is left out");
        assert_eq!(p.left_out.len(), 1);
        let broken = parse(Format::Toml, "[keys\nx =");
        assert!(!broken.left_out.is_empty());
        assert!(
            parse(Format::Toml, "a = 1\n").left_out[0]
                .reason
                .contains("[keys]")
        );
    }

    #[test]
    fn base_index_counts_wherever_it_stands_and_relative_windows_are_next_and_previous() {
        let p = tmux(
            "bind 3 select-window -t :3\nset -g base-index 1\nbind g select-window -t +1\nbind h select-window -t -1\n",
        );
        assert_eq!(p.binds[0].target.as_ref().unwrap().params["index"], 2);
        assert_eq!(
            p.binds[1].target.as_ref().unwrap().params["direction"],
            "next"
        );
        assert_eq!(
            p.binds[2].target.as_ref().unwrap().params["direction"],
            "previous"
        );
    }

    #[test]
    fn a_command_with_an_explicit_target_or_for_the_other_clients_is_left_out() {
        let p = tmux(
            "bind a detach-client -a\nbind b kill-window -t 3\nbind c kill-pane -t :.2\nbind d split-window -t :1\nbind e new-window -t 2\nbind f kill-pane\n",
        );
        for bind in &p.binds[..5] {
            assert!(bind.target.is_err(), "{:?} is left out", bind.key);
        }
        assert!(
            p.binds[0]
                .target
                .as_ref()
                .unwrap_err()
                .contains("understand")
        );
        assert!(
            p.binds[1]
                .target
                .as_ref()
                .unwrap_err()
                .contains("understand")
        );
        assert!(
            p.binds[5].target.is_ok(),
            "a command for the current pane is mapped"
        );
    }

    #[test]
    fn next_layout_sends_its_direction_and_panes_go_round() {
        let p = tmux("bind a next-layout\nbind b select-pane -t :.+\nbind c select-pane -t :.-\n");
        assert_eq!(
            p.binds[0].target.as_ref().unwrap().params["direction"],
            "next"
        );
        assert_eq!(p.binds[1].target.as_ref().unwrap().params["wrap"], true);
        assert_eq!(p.binds[2].target.as_ref().unwrap().params["wrap"], true);
    }

    // ---- the file as a whole -------------------------------------------------------------

    /// The final keys of a file as the program keeps them: by key, whether it works.
    fn keys_of(text: &str) -> std::collections::BTreeMap<String, bool> {
        tmux(text)
            .binds
            .iter()
            .map(|b| (b.chord.clone(), b.target.is_ok()))
            .collect()
    }

    #[test]
    fn a_later_bind_replaces_an_earlier_one_even_when_it_is_left_out() {
        let k = keys_of(
            "bind x new-window\nbind x run-shell 'date'\nbind y kill-pane\nbind y new-window\n",
        );
        assert!(!k["x"], "the last word about x is left out");
        assert!(k["y"]);
        assert!(
            !keys_of(
                "bind C-x new-window
bind ^x run-shell 'a'
"
            )["ctrl+x"]
        );
    }

    #[test]
    fn unbind_removes_a_key_and_unbind_a_empties_the_table_it_names() {
        let k = keys_of("bind x new-window\nbind y new-window\nunbind x\n");
        assert!(!k.contains_key("x") && k["y"]);
        let k = keys_of("bind x new-window\nbind -n F5 new-window\nunbind -a\nbind z new-window\n");
        assert!(
            !k.contains_key("x") && k.contains_key("f5") && k["z"],
            "{k:?}"
        );
        let k = keys_of("bind x new-window\nbind -n F5 new-window\nunbind -a -T root\n");
        assert!(k.contains_key("x") && !k.contains_key("f5"), "{k:?}");
        let k = keys_of("bind -n F5 new-window\nunbind -n F5\nbind -n F5 kill-pane\n");
        assert!(k["f5"]);
    }

    #[test]
    fn everything_in_a_condition_is_left_out_and_a_missing_endif_leaves_out_the_rest() {
        let p = tmux(
            "bind a new-window\n%if '#{m:*x*,#{host}}'\nbind b new-window\n%if 1\nbind c new-window\n%endif\nbind d new-window\n%endif\nbind e new-window\n",
        );
        let keys: Vec<&str> = p.binds.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, ["a", "e"]);
        assert!(p.left_out.iter().all(|l| !l.reason.is_empty()));
        assert!(
            p.left_out.iter().any(|l| l.text.contains("bind d")),
            "nested lines are named"
        );
        let p = tmux("bind a new-window\n%if 1\nbind b new-window\nbind c new-window\n");
        let keys: Vec<&str> = p.binds.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, ["a"]);
        assert!(p.left_out.iter().any(|l| l.reason.contains("never closed")));
        assert!(tmux("%endif\n").left_out[0].reason.contains("without"));
    }

    #[test]
    fn only_an_unquoted_brace_opens_a_block() {
        let p = tmux(
            "bind '{' new-window\nbind \"{\" kill-pane\nbind \\{ next-window\nbind '}' previous-window\n",
        );
        // All four are keys: the last bind of `{` (the third) and the bind of `}`.
        assert_eq!(p.binds.len(), 2, "{:?}", p.binds);
        assert_eq!(p.binds[0].chord, "{");
        assert_eq!(p.binds[0].line, 3);
        assert!(p.binds.iter().all(|b| b.target.is_ok()));
        // A format is not a block, and a quoted brace inside a block does not end it.
        let p = tmux(
            "bind x rename-window '#{window_name}'\nbind y {\n  display 'a } b'\n}\nbind z new-window\n",
        );
        assert_eq!(p.binds.len(), 3);
        assert!(p.binds[1].target.is_err() && p.binds[2].target.is_ok());
    }

    #[test]
    fn a_comment_right_after_a_word_starts_at_the_hash() {
        let p = tmux("bind x kill-pane #side\nbind y kill-pane #{foo}\n");
        assert!(p.binds[0].target.is_ok(), "{:?}", p.binds[0].target);
    }

    // A small generator with a fixed seed, and a second, plain reading of the same text that is
    // written only for this test. They must agree on every key of every file.

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
            &xs[(self.next() % xs.len() as u64) as usize]
        }
    }

    /// (spelling in the file, the key it is)
    const SPELLINGS: &[(&str, &str)] = &[
        ("a", "a"),
        ("b", "b"),
        ("C-x", "ctrl+x"),
        ("^x", "ctrl+x"),
        ("M-y", "alt+y"),
        ("'{'", "{"),
        ("\"{\"", "{"),
        ("\\{", "{"),
    ];

    fn file(rng: &mut Rng) -> String {
        let mut out = String::new();
        for _ in 0..(rng.next() % 24 + 3) {
            let (spell, _) = *rng.pick(SPELLINGS);
            match rng.next() % 12 {
                0..=2 => out += &format!("bind {spell} new-window\n"),
                3 => out += &format!("bind {spell} kill-pane #side\n"),
                4 => out += &format!("bind {spell} run-shell 'x'\n"),
                5 => out += &format!("unbind {spell}\n"),
                6 if rng.next().is_multiple_of(4) => out += "unbind -a\n",
                7 => out += "%if '#{==:1,1}'\n",
                8 => out += "%endif\n",
                9 => out += &format!("bind {spell} {{\n  new-window\n  display 'x }}'\n}}\n"),
                10 => out += "# bind a new-window\n",
                _ => out += &format!("bind {spell} next-window\n"),
            }
        }
        out
    }

    /// The plain reading: line by line, no tokenizer.
    fn plain(text: &str) -> std::collections::BTreeMap<String, bool> {
        let key_of = |word: &str| {
            SPELLINGS
                .iter()
                .find(|(s, _)| *s == word)
                .map(|(_, k)| (*k).to_owned())
        };
        let mut keys = std::collections::BTreeMap::new();
        let (mut depth, mut in_block) = (0usize, false);
        for line in text.lines() {
            let t = line.trim();
            if in_block {
                in_block = t != "}";
                continue;
            }
            if t.starts_with("%if") {
                depth += 1;
                continue;
            }
            if t.starts_with("%endif") {
                depth = depth.saturating_sub(1);
                continue;
            }
            if depth > 0 || t.is_empty() || t.starts_with('#') {
                continue;
            }
            let w: Vec<&str> = t.split_whitespace().collect();
            match (w[0], w.get(1).copied()) {
                ("bind", Some(k)) => {
                    let k = key_of(k).unwrap();
                    let works = matches!(
                        w.get(2).copied(),
                        Some("new-window" | "kill-pane" | "next-window")
                    );
                    if w.last() == Some(&"{") {
                        in_block = true;
                        keys.insert(k, false);
                    } else {
                        keys.insert(k, works);
                    }
                }
                ("unbind", Some("-a")) => keys.clear(),
                ("unbind", Some(k)) => {
                    keys.remove(&key_of(k).unwrap());
                }
                _ => {}
            }
        }
        keys
    }

    #[test]
    fn random_files_are_read_like_the_program_reads_them() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for n in 0..400 {
            let text = file(&mut rng);
            assert_eq!(keys_of(&text), plain(&text), "file {n}:\n{text}");
        }
    }
}
