//! Paste safety (CORE-011) and shared paste buffers (CORE-036).

use std::collections::{BTreeMap, VecDeque};

use serde_json::{Value, json};

use crate::redact::redact;

pub(crate) const MAX_PASTE: usize = 1024 * 1024;

/// Why a paste may be unsafe. Empty means safe to send without asking.
pub(crate) fn assess(text: &str) -> Vec<&'static str> {
    let mut r = vec![];
    if text.contains('\n') || text.contains('\r') {
        r.push("multiline");
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        r.push("control_characters");
    }
    if text.contains('\x1b') {
        r.push("escape_sequence");
    }
    r
}

/// A short, printable preview with control characters made visible.
pub(crate) fn preview(text: &str, max: usize) -> String {
    let mut s = String::new();
    for c in text.chars() {
        if s.chars().count() >= max {
            s.push('…');
            break;
        }
        match c {
            '\n' => s.push('⏎'),
            '\r' => s.push('↵'),
            '\t' => s.push('⇥'),
            c if c.is_control() => s.push('�'),
            c => s.push(c),
        }
    }
    s
}

const MAX_BUF: usize = 256 * 1024;
const MAX_NAMED: usize = 64;
const MAX_RING: usize = 20;
const MAX_TOTAL: usize = 4 * 1024 * 1024;
/// Longest owner (a connection's client name, or the name an in-process caller gives).
const MAX_OWNER: usize = 128;

pub(crate) struct Buf {
    pub text: String,
    pub owner: String,
    pub at_ms: u64,
}

#[derive(Default)]
pub(crate) struct Buffers {
    named: BTreeMap<String, Buf>,
    ring: VecDeque<(String, Buf)>,
    next: u64,
}

pub(crate) fn name_ok(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && n.len() <= 32
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-')
}

impl Buffers {
    fn total(&self) -> usize {
        self.named.values().map(|b| b.text.len()).sum::<usize>()
            + self.ring.iter().map(|(_, b)| b.text.len()).sum::<usize>()
    }

    /// Stores text under `name`, or in the rolling unnamed ring (returns its id).
    pub(crate) fn set(
        &mut self,
        name: Option<&str>,
        text: String,
        owner: &str,
        at_ms: u64,
        force: bool,
    ) -> Result<String, (String, String)> {
        if text.len() > MAX_BUF {
            return Err((
                "too_large".into(),
                format!("buffer larger than {MAX_BUF} bytes"),
            ));
        }
        // The owner is listed with every buffer, so it is bounded like the name.
        if owner.len() > MAX_OWNER {
            return Err((
                "invalid_params".into(),
                format!("owner longer than {MAX_OWNER} bytes"),
            ));
        }
        let buf = Buf {
            text,
            owner: owner.into(),
            at_ms,
        };
        match name {
            Some(n) => {
                if !name_ok(n) {
                    return Err((
                        "invalid_params".into(),
                        "name must match [a-z][a-z0-9_-]{0,31}".into(),
                    ));
                }
                if let Some(old) = self.named.get(n)
                    && old.owner != owner
                    && !force
                {
                    return Err((
                        "denied".into(),
                        format!(
                            "buffer {n} belongs to {}; pass force:true to replace it",
                            old.owner
                        ),
                    ));
                }
                if !self.named.contains_key(n) && self.named.len() >= MAX_NAMED {
                    return Err(("busy".into(), "too many named buffers".into()));
                }
                let old = self.named.get(n).map_or(0, |b| b.text.len());
                if self.total() - old + buf.text.len() > MAX_TOTAL {
                    return Err((
                        "busy".into(),
                        "paste buffer memory is full; delete some".into(),
                    ));
                }
                self.named.insert(n.into(), buf);
                Ok(n.into())
            }
            None => {
                self.next += 1;
                let id = format!("_{}", self.next);
                self.ring.push_back((id.clone(), buf));
                while self.ring.len() > MAX_RING || self.total() > MAX_TOTAL {
                    if self.ring.len() <= 1 {
                        break;
                    }
                    self.ring.pop_front();
                }
                Ok(id)
            }
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Buf> {
        self.named
            .get(name)
            .or_else(|| self.ring.iter().find(|(i, _)| i == name).map(|(_, b)| b))
    }

    pub(crate) fn delete(
        &mut self,
        name: &str,
        owner: &str,
        force: bool,
    ) -> Result<bool, (String, String)> {
        if let Some(b) = self.named.get(name) {
            if b.owner != owner && !force {
                return Err((
                    "denied".into(),
                    format!("buffer {name} belongs to {}; pass force:true", b.owner),
                ));
            }
            self.named.remove(name);
            return Ok(true);
        }
        let n = self.ring.len();
        self.ring.retain(|(i, _)| i != name);
        Ok(self.ring.len() != n)
    }

    /// Listing without content: sizes and a redacted, short preview.
    pub(crate) fn list(&self) -> Vec<Value> {
        let row = |id: &str, b: &Buf, named: bool| {
            json!({"name": id, "named": named, "bytes": b.text.len(), "owner": b.owner, "at_ms": b.at_ms,
                "preview": preview(&redact(&b.text), 40)})
        };
        self.named
            .iter()
            .map(|(k, b)| row(k, b, true))
            .chain(self.ring.iter().map(|(k, b)| row(k, b, false)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_flags_multiline_and_controls() {
        assert!(assess("ls -la").is_empty());
        assert_eq!(assess("a\nb"), ["multiline"]);
        assert_eq!(assess("a\x03b"), ["control_characters"]);
        assert!(assess("x\x1b[201~rm").contains(&"escape_sequence"));
        assert_eq!(preview("a\nb\x07", 10), "a⏎b�");
    }

    #[test]
    fn buffers_are_bounded_owned_and_redacted() {
        let mut b = Buffers::default();
        b.set(Some("note"), "token=abc123".into(), "me", 1, false)
            .unwrap();
        assert_eq!(
            b.set(Some("note"), "x".into(), "other", 2, false)
                .unwrap_err()
                .0,
            "denied"
        );
        b.set(Some("note"), "x".into(), "other", 2, true).unwrap();
        assert!(b.set(Some("Bad Name"), "x".into(), "me", 1, false).is_err());
        assert_eq!(
            b.set(None, "y".repeat(MAX_BUF + 1), "me", 1, false)
                .unwrap_err()
                .0,
            "too_large"
        );
        // The owner is listed with every buffer: exactly at its cap is kept, one byte over is not.
        b.set(Some("own"), "x".into(), &"o".repeat(MAX_OWNER), 1, false)
            .unwrap();
        assert_eq!(
            b.set(None, "x".into(), &"o".repeat(MAX_OWNER + 1), 1, false)
                .unwrap_err()
                .0,
            "invalid_params"
        );
        b.set(Some("sec"), "password: hunter2".into(), "me", 1, false)
            .unwrap();
        let listed = serde_json::to_string(&b.list()).unwrap();
        assert!(!listed.contains("hunter2"));
        for i in 0..30 {
            b.set(None, format!("r{i}"), "me", 1, false).unwrap();
        }
        assert_eq!(b.ring.len(), MAX_RING);
        assert_eq!(b.ring.back().unwrap().1.text, "r29");
        assert!(b.delete("note", "nobody", false).is_err());
        assert!(b.delete("note", "nobody", true).unwrap());
    }
}
