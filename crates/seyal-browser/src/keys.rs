//! Key names an agent writes ("Enter", "Control+a", "Shift+Tab") → browser key events.

use serde_json::{Value, json};

/// (name, code, virtual key code, text on key down)
const NAMED: &[(&str, &str, i64, &str)] = &[
    ("Enter", "Enter", 13, "\r"),
    ("Tab", "Tab", 9, ""),
    ("Escape", "Escape", 27, ""),
    ("Backspace", "Backspace", 8, ""),
    ("Delete", "Delete", 46, ""),
    ("Space", "Space", 32, " "),
    ("ArrowUp", "ArrowUp", 38, ""),
    ("ArrowDown", "ArrowDown", 40, ""),
    ("ArrowLeft", "ArrowLeft", 37, ""),
    ("ArrowRight", "ArrowRight", 39, ""),
    ("Home", "Home", 36, ""),
    ("End", "End", 35, ""),
    ("PageUp", "PageUp", 33, ""),
    ("PageDown", "PageDown", 34, ""),
];
const MODIFIERS: &[(&str, i64)] = &[("Alt", 1), ("Control", 2), ("Meta", 4), ("Shift", 8)];

/// Why a key name was not understood (the message says what is accepted).
#[derive(Debug)]
pub(crate) struct KeyError(String);

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Key down and key up parameters for `spec`, or why it is not a key.
pub(crate) fn events(spec: &str) -> Result<(Value, Value), KeyError> {
    let (head, key) = if spec == "+" {
        ("", "+")
    } else if let Some(h) = spec.strip_suffix("++") {
        (h, "+")
    } else {
        spec.rsplit_once('+').unwrap_or(("", spec))
    };
    if key.is_empty() {
        return Err(KeyError("empty key".into()));
    }
    let mods: Vec<&str> = if head.is_empty() {
        vec![]
    } else {
        head.split('+').collect()
    };
    let mut modifiers = 0;
    for m in mods.iter().copied() {
        let alias = match m {
            "Ctrl" => "Control",
            "Cmd" | "Command" => "Meta",
            "Option" => "Alt",
            other => other,
        };
        let bit = MODIFIERS
            .iter()
            .find(|(n, _)| *n == alias)
            .map(|(_, b)| *b)
            .ok_or_else(|| {
                KeyError(format!(
                    "unknown modifier {m} (use Alt, Control, Meta, Shift)"
                ))
            })?;
        modifiers |= bit;
    }
    let alias = match key {
        "Return" => "Enter",
        "Esc" => "Escape",
        "Up" => "ArrowUp",
        "Down" => "ArrowDown",
        "Left" => "ArrowLeft",
        "Right" => "ArrowRight",
        other => other,
    };
    let (key, code, vk, text) = if let Some((n, c, vk, t)) =
        NAMED.iter().find(|(n, ..)| *n == alias)
    {
        (n.to_string(), c.to_string(), *vk, t.to_string())
    } else {
        let mut chars = key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(KeyError(format!(
                "unknown key {key}: use one character or a name like Enter, Tab, Escape, ArrowDown"
            )));
        };
        let upper = c.to_ascii_uppercase();
        let code = if c.is_ascii_alphabetic() {
            format!("Key{upper}")
        } else if c.is_ascii_digit() {
            format!("Digit{c}")
        } else {
            String::new()
        };
        let vk = if c.is_ascii_alphanumeric() {
            upper as i64
        } else {
            0
        };
        (c.to_string(), code, vk, c.to_string())
    };
    // A shortcut (Control/Alt/Meta held) types nothing.
    let text = if modifiers & 7 != 0 {
        String::new()
    } else {
        text
    };
    let mut down = json!({"type": if text.is_empty() { "rawKeyDown" } else { "keyDown" },
        "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers});
    if !text.is_empty() {
        down["text"] = json!(text);
    }
    let up = json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers});
    Ok((down, up))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_chars_and_modifiers() {
        let (d, _) = events("Enter").unwrap();
        assert_eq!(
            (d["text"].as_str(), d["windowsVirtualKeyCode"].as_i64()),
            (Some("\r"), Some(13))
        );
        let (d, _) = events("Ctrl+a").unwrap();
        assert_eq!(
            (d["modifiers"].as_i64(), d["code"].as_str()),
            (Some(2), Some("KeyA"))
        );
        assert!(d.get("text").is_none());
        assert!(events("Hyper+x").is_err());
        assert!(events("Enterr").is_err());
        assert_eq!(events("Shift++").unwrap().0["key"], "+");
    }
}
