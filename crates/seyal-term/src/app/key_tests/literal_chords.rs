//! Fails when `keyboard.rs` gains a literal chord check. Chords are data in `keys`; what may stay
//! in `keyboard.rs` is listed here, with the reason. A new line that matches one of the patterns
//! below and is not in the list is a shortcut that belongs in the table (or, if it is not a
//! shortcut, a new entry here with its reason).

/// Text that marks a literal key or modifier check.
const PATTERNS: [&str; 7] = [
    "eq_ignore_ascii_case(",
    "NamedKey::",
    "to_lowercase()",
    ".super_key()",
    ".control_key()",
    "cfg!(target_os",
    "Character(",
];

/// (trimmed line prefix, how many times it may appear, why it is not a shortcut).
const ALLOWED: [(&str, usize, &str); 9] = [
    // Raw terminal encoding: the modifiers are forwarded to the program as they are.
    ("let option_as_alt =", 1, "terminal encoding: Option as Alt"),
    (
        "input::composed_option_text(press, cfg!(target_os",
        1,
        "terminal encoding",
    ),
    (
        "let mut params = json!({\"session\":session",
        1,
        "terminal encoding: modifiers forwarded",
    ),
    // The paste prompt: moves focus on any of these keys; any other key declines.
    (
        "NamedKey::Shift",
        1,
        "paste prompt: a modifier alone does nothing",
    ),
    (
        "| NamedKey::",
        11,
        "paste prompt: modifier and focus-move keys",
    ),
    (
        "NamedKey::Tab",
        1,
        "paste prompt focus move, and the key table's named-key map",
    ),
    // Converting a key for the table, and for a person's own [keys] bindings.
    (
        "WinitKey::Character(c) =>",
        2,
        "the key table's input, and the [keys] chord text",
    ),
    // Lists and forms: text entry of one surface (the Sessions arm asks the table).
    (
        "WinitKey::Character(ref text) if",
        3,
        "list filters: text entry; Sessions shortcut gate",
    ),
    ("WinitKey::Character(_)", 1, "Workspaces filter: text entry"),
];

fn counted(line: &str) -> bool {
    let line = line.trim();
    // Named keys of one surface's navigation: Escape, arrows, Enter, Backspace, Space.
    line.starts_with("WinitKey::Named(NamedKey::Escape)")
        || line.starts_with("WinitKey::Named(NamedKey::ArrowDown)")
        || line.starts_with("WinitKey::Named(NamedKey::ArrowUp)")
        || line.starts_with("WinitKey::Named(NamedKey::Enter)")
        || line.starts_with("WinitKey::Named(NamedKey::Backspace)")
        || line.starts_with("WinitKey::Named(NamedKey::Space) if input.text")
        // The key-to-chord-text map for a person's own bindings.
        || (line.starts_with("NamedKey::") && line.contains("=> \"") && line.contains(".into()"))
        // The key-to-table map.
        || (line.starts_with("NamedKey::") && line.contains("=> Named::"))
        // Text entry: a filter takes a key with no Ctrl, Command or Alt.
        || line.starts_with("if !self.modifiers.control_key()")
        || line.starts_with("&& !self.modifiers.")
        // The chord text of a person's own binding.
        || line.starts_with("if mods.")
        || line.starts_with("WinitKey::Character(c) => c.chars()")
}

#[test]
fn keyboard_rs_holds_no_literal_chord_check_outside_the_allowed_list() {
    let source = include_str!("../keyboard.rs");
    let mut found = Vec::new();
    for (number, line) in source.lines().enumerate() {
        let text = line.trim();
        if text.starts_with("//") || !PATTERNS.iter().any(|pattern| text.contains(pattern)) {
            continue;
        }
        if counted(text) {
            continue;
        }
        found.push((number + 1, text.to_owned()));
    }
    let mut left: Vec<usize> = ALLOWED.iter().map(|(_, count, _)| *count).collect();
    let mut stray = Vec::new();
    for (number, text) in found {
        let slot = ALLOWED
            .iter()
            .enumerate()
            .position(|(i, (prefix, _, _))| left[i] > 0 && text.starts_with(prefix));
        match slot {
            Some(i) => left[i] -= 1,
            None => stray.push(format!("keyboard.rs:{number}: {text}")),
        }
    }
    assert!(
        stray.is_empty(),
        "a literal chord check in keyboard.rs belongs in keys::window, or in the allowed list \
         with its reason:\n{}",
        stray.join("\n")
    );
}
