//! Structural spans for settings already validated by serde_json.
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde_json::Value;

use super::{ErrorBody, err};

pub(crate) type Removals = HashMap<Vec<String>, Vec<usize>>;

struct Node {
    start: usize,
    end: usize,
    members: Vec<Member>,
}

struct Member {
    key: Option<String>,
    start: usize,
    comma: Option<usize>,
    value: Node,
}

struct Scan<'a> {
    text: &'a str,
    pos: usize,
}

impl Scan<'_> {
    fn peek(&self) -> u8 {
        self.text.as_bytes().get(self.pos).copied().unwrap_or(0)
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), b' ' | b'\r' | b'\n' | b'\t') {
            self.pos += 1;
        }
    }

    fn string(&mut self) -> &str {
        let start = self.pos;
        self.pos += 1;
        loop {
            let byte = self.peek();
            self.pos += 1;
            match byte {
                b'"' => return &self.text[start..self.pos],
                b'\\' => self.pos += 1,
                _ => {}
            }
        }
    }

    fn node(&mut self) -> Result<Node, ErrorBody> {
        self.whitespace();
        let start = self.pos;
        let mut members = Vec::new();
        match self.peek() {
            open @ (b'{' | b'[') => {
                self.pos += 1;
                self.whitespace();
                let mut keys = HashSet::new();
                while !matches!(self.peek(), b'}' | b']') {
                    let start = self.pos;
                    let key = if open == b'{' {
                        let key: String = serde_json::from_str(self.string())
                            .map_err(|e| err("refused", format!("invalid JSON key: {e}")))?;
                        if !keys.insert(key.clone()) {
                            return Err(err("refused", format!("duplicate JSON key {key:?}")));
                        }
                        self.whitespace();
                        self.pos += 1; // colon
                        Some(key)
                    } else {
                        None
                    };
                    let value = self.node()?;
                    self.whitespace();
                    let comma = (self.peek() == b',').then_some(self.pos);
                    members.push(Member {
                        key,
                        start,
                        comma,
                        value,
                    });
                    if comma.is_some() {
                        self.pos += 1;
                        self.whitespace();
                    }
                }
                self.pos += 1;
            }
            b'"' => {
                self.string();
            }
            _ => {
                while !matches!(
                    self.peek(),
                    0 | b' ' | b'\r' | b'\n' | b'\t' | b',' | b']' | b'}'
                ) {
                    self.pos += 1;
                }
            }
        }
        Ok(Node {
            start,
            end: self.pos,
            members,
        })
    }
}

type Edits = Vec<(Range<usize>, String)>;

impl Node {
    fn edits(
        &self,
        after: &Value,
        removals: &Removals,
        path: &mut Vec<String>,
        replace: &HashSet<&str>,
        edits: &mut Edits,
    ) -> Result<(), ErrorBody> {
        let mut survivor = None;
        let mut array_index = 0;
        let removed = removals.get(path).map_or(&[][..], Vec::as_slice);
        for (index, member) in self.members.iter().enumerate() {
            let next = match &member.key {
                Some(key) => after.as_object().and_then(|obj| obj.get(key)),
                None if removed.binary_search(&index).is_ok() => None,
                None => {
                    array_index += 1;
                    after.get(array_index - 1)
                }
            };
            if let Some(next) = next {
                if let Some(ref key) = member.key {
                    path.push(key.clone());
                } else {
                    path.push(index.to_string());
                }
                if path.len() == 1
                    && member
                        .key
                        .as_deref()
                        .is_some_and(|key| replace.contains(key))
                {
                    edits.push((member.value.start..member.value.end, next.to_string()));
                } else {
                    member.value.edits(next, removals, path, replace, edits)?;
                }
                path.pop();
                survivor = Some(member);
            } else {
                edits.push((member.start..member.value.end, String::new()));
                if let Some(comma) = member.comma {
                    edits.push((comma..comma + 1, String::new()));
                }
            }
        }
        let mut added = Vec::new();
        if let Some(object) = after.as_object() {
            let existing: HashSet<_> = self
                .members
                .iter()
                .filter_map(|m| m.key.as_deref())
                .collect();
            for (key, value) in object {
                if !existing.contains(key.as_str()) {
                    let key = serde_json::to_string(key)
                        .map_err(|e| err("refused", format!("could not encode JSON key: {e}")))?;
                    added.push(format!("{key}:{value}"));
                }
            }
        } else if let Some(array) = after.as_array() {
            added.extend(array.iter().skip(array_index).map(Value::to_string));
        }
        if let Some(comma) = survivor.and_then(|m| m.comma) {
            edits.push((comma..comma + 1, String::new()));
        }
        if !added.is_empty() {
            let (at, prefix) = survivor.map_or((self.start + 1, ""), |m| (m.value.end, ","));
            edits.push((at..at, prefix.to_owned() + &added.join(",")));
        }
        Ok(())
    }
}

pub(super) fn rewrite(
    original: &str,
    before: &Value,
    after: &Value,
    removals: &Removals,
    final_newline: bool,
    shape: super::HookShape,
) -> Result<String, ErrorBody> {
    let tree = Scan {
        text: original,
        pos: 0,
    }
    .node()?;
    let proposed = if before == after {
        original.to_owned()
    } else if &original[tree.start..tree.end] == "{}" {
        let pretty = serde_json::to_string_pretty(after)
            .map_err(|e| err("refused", format!("could not encode hook settings: {e}")))?;
        let newline = if final_newline && tree.end == original.len() {
            "\n"
        } else {
            ""
        };
        format!(
            "{}{pretty}{newline}{}",
            &original[..tree.start],
            &original[tree.end..]
        )
    } else {
        let mut edits = Vec::new();
        // A named entry is managed as a whole. Other top-level values still retain their bytes.
        let replace = if shape == super::HookShape::Named {
            before
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(key, value)| after.get(*key).is_some_and(|next| next != *value))
                .map(|(key, _)| key.as_str())
                .collect()
        } else {
            HashSet::new()
        };
        tree.edits(after, removals, &mut Vec::new(), &replace, &mut edits)?;
        edits.sort_unstable_by_key(|(span, _)| (span.start, span.end));
        let mut out = String::new();
        let mut cursor = 0;
        for (span, replacement) in edits {
            out.push_str(&original[cursor..span.start]);
            out.push_str(&replacement);
            cursor = span.end;
        }
        out.push_str(&original[cursor..]);
        out
    };
    super::check_output_size(&proposed, super::MAX_FILE)?;
    let parsed = super::parse_json_settings(Some(&proposed))?;
    super::validate_json_hooks(&parsed, shape)?;
    if parsed != *after {
        return Err(err("refused", "proposed JSON does not match the hook edit"));
    }
    Ok(proposed)
}
