//! The context a plugin command receives: five environment variables, fixed in name, bounded in
//! size and redacted. Names are frozen once published (`docs/design/plugin-kinds.md`).
//!
//! | variable | from | bound |
//! |---|---|---|
//! | `SEYAL_CONTEXT_WORKSPACE` | `workspace` | 128 id characters |
//! | `SEYAL_CONTEXT_TAB` | `tab` | 128 id characters |
//! | `SEYAL_CONTEXT_PANE` | `pane` | 128 id characters |
//! | `SEYAL_CONTEXT_AGENT` | `agent` | 128 id characters |
//! | `SEYAL_CONTEXT_SELECTION` | `selection` | 4096 bytes, redacted |
//!
//! The values come only from what already reached the plugin: the event's data for a hook, the
//! caller's own parameters for an action, the pane the caller named for a pane program. Nothing is
//! looked up on the plugin's behalf, so no value is filled in that the caller could not read, and
//! a field that is absent, malformed, too long or that redaction would change (it looks like a
//! token) is omitted. The daemon's own environment, sockets and tokens are never part of it.

use serde_json::Value;

use crate::redact::redact;

/// Variable name for each source field, in a fixed order.
pub const VARS: [(&str, &str); 5] = [
    ("workspace", "SEYAL_CONTEXT_WORKSPACE"),
    ("tab", "SEYAL_CONTEXT_TAB"),
    ("pane", "SEYAL_CONTEXT_PANE"),
    ("agent", "SEYAL_CONTEXT_AGENT"),
    ("selection", "SEYAL_CONTEXT_SELECTION"),
];

pub const MAX_ID: usize = 128;
pub const MAX_SELECTION: usize = 4096;

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@".contains(c))
        && redact(s) == s
}

fn selection(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| *c != '\0').collect();
    let mut end = s.len().min(MAX_SELECTION);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let out = redact(&s[..end]);
    (!out.is_empty()).then_some(out)
}

/// The context variables for `source`, an event's data or an action's parameters.
pub fn from_value(source: &Value) -> Vec<(&'static str, String)> {
    VARS.iter()
        .filter_map(|(field, var)| {
            let v = source.get(*field)?.as_str()?;
            let v = if *field == "selection" {
                selection(v)?
            } else if id_ok(v) {
                v.to_string()
            } else {
                return None;
            };
            Some((*var, v))
        })
        .collect()
}

/// Adds or replaces one variable (the pane program's opener, for instance).
pub fn set(env: &mut Vec<(&'static str, String)>, field: &str, value: &str) {
    let Some((_, var)) = VARS.iter().find(|(f, _)| *f == field) else {
        return;
    };
    env.retain(|(k, _)| k != var);
    if id_ok(value) {
        env.push((var, value.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_known_well_formed_bounded_redacted_values_pass() {
        let long = "x".repeat(MAX_ID + 1);
        let v = json!({"workspace": "w1", "tab": "t-2", "pane": long, "agent": "tok=abc",
            "selection": format!("hello\0 password=hunter2 {}", "y".repeat(10_000)),
            "other": "ignored"});
        let env = from_value(&v);
        let get = |n: &str| env.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone());
        assert_eq!(get("SEYAL_CONTEXT_WORKSPACE").as_deref(), Some("w1"));
        assert_eq!(get("SEYAL_CONTEXT_TAB").as_deref(), Some("t-2"));
        assert_eq!(get("SEYAL_CONTEXT_PANE"), None, "too long is omitted");
        assert_eq!(
            get("SEYAL_CONTEXT_AGENT"),
            None,
            "a token-like id is omitted"
        );
        let sel = get("SEYAL_CONTEXT_SELECTION").unwrap();
        assert!(sel.len() <= MAX_SELECTION && !sel.contains("hunter2") && !sel.contains('\0'));
        assert!(env.iter().all(|(k, _)| k.starts_with("SEYAL_CONTEXT_")));
        // Absent fields give nothing; non-string fields give nothing.
        assert!(from_value(&json!({})).is_empty());
        assert!(from_value(&json!({"pane": 3})).is_empty());
    }

    #[test]
    fn set_replaces_and_refuses_bad_ids() {
        let mut env = from_value(&json!({"pane": "p1"}));
        set(&mut env, "pane", "p2");
        assert_eq!(env, vec![("SEYAL_CONTEXT_PANE", "p2".to_string())]);
        set(&mut env, "pane", "bad value\n");
        assert!(env.is_empty());
        set(&mut env, "nope", "x");
        assert!(env.is_empty());
    }
}
