//! The palette's scope words: a word that narrows the palette to one kind of thing. The shipped
//! words are a default; `[palette.scopes.<id>] words = [..]` in the config file replaces them,
//! and `palette.scopes` says which apply.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use toml::de::DeValue;

use crate::runtime::Runtime;
use crate::sync::LockExt;
use crate::userconfig::{line_of, problem};
use crate::workspace::config::Parsed;

/// `(id, title, shipped words)`, in the order that decides who keeps a word two scopes name.
const SCOPES: [(&str, &str, &[&str]); 3] = [
    ("ssh", "SSH", &["ssh", "host"]),
    ("kubernetes", "Kubernetes", &["k8s", "kube", "kubectl"]),
    ("forward", "Forward", &["forward", "fwd"]),
];
const MAX_WORDS: usize = 8;
const MAX_WORD: usize = 24;
const FIELD: &str = "palette.scopes";

/// The words each scope has, given the configured ones: a word an earlier scope has is left out.
fn effective(configured: &BTreeMap<String, Vec<String>>) -> Vec<Vec<String>> {
    let mut taken: Vec<String> = Vec::new();
    SCOPES
        .iter()
        .map(|(id, _, shipped)| {
            let own = configured
                .get(*id)
                .cloned()
                .unwrap_or_else(|| shipped.iter().map(|w| (*w).to_owned()).collect());
            let words: Vec<String> = own.into_iter().filter(|w| !taken.contains(w)).collect();
            taken.extend(words.iter().cloned());
            words
        })
        .collect()
}

/// Reads the `[palette.scopes]` tables. A bad word is reported and dropped; a scope whose `words`
/// is not a short list keeps its shipped words.
pub(crate) fn parse(text: &str, value: &toml::Spanned<DeValue<'_>>, out: &mut Parsed) {
    let line = |at: usize| line_of(text, at);
    let DeValue::Table(table) = value.get_ref() else {
        out.problems.push(problem(
            line(value.span().start),
            FIELD,
            "expected tables named by scope, such as [palette.scopes.ssh]",
        ));
        return;
    };
    // Words as written, checked one by one, with the line each scope's `words` is on.
    let mut lines = BTreeMap::new();
    for (key, value) in table.iter() {
        let id: &str = key.get_ref().as_ref();
        let field = format!("{FIELD}.{id}");
        let at = line(key.span().start);
        if !SCOPES.iter().any(|s| s.0 == id) {
            out.problems.push(problem(
                at,
                field,
                "unknown scope; scopes are ssh, kubernetes, forward",
            ));
            continue;
        }
        let DeValue::Table(fields) = value.get_ref() else {
            out.problems
                .push(problem(at, field, "expected a table with words = [..]"));
            continue;
        };
        for (k, v) in fields.iter() {
            let name: &str = k.get_ref().as_ref();
            let at = line(k.span().start);
            let field = format!("{field}.{name}");
            if name != "words" {
                out.problems
                    .push(problem(at, field, "unknown field (words)"));
                continue;
            }
            let items = match v.get_ref() {
                DeValue::Array(a) if a.len() <= MAX_WORDS => a,
                _ => {
                    out.problems.push(problem(
                        at,
                        field,
                        format!("words is a list of at most {MAX_WORDS} words"),
                    ));
                    continue;
                }
            };
            let mut words: Vec<String> = Vec::new();
            for item in items.iter() {
                let word = match item.get_ref() {
                    DeValue::String(s) => Some(s.to_ascii_lowercase()),
                    _ => None,
                }
                .filter(|w| {
                    (1..=MAX_WORD).contains(&w.len())
                        && w.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                });
                match word {
                    Some(w) if !words.contains(&w) => words.push(w),
                    Some(_) => {}
                    None => out.problems.push(problem(
                        at,
                        field.clone(),
                        format!("a word is 1..{MAX_WORD} letters, digits or -"),
                    )),
                }
            }
            lines.insert(id.to_owned(), at);
            out.scopes.insert(id.to_owned(), words);
        }
    }
    let kept = effective(&out.scopes);
    for ((id, _, _), kept) in SCOPES.iter().zip(kept) {
        let Some(words) = out.scopes.get_mut(*id) else {
            continue;
        };
        for word in words.iter().filter(|w| !kept.contains(w)) {
            out.problems.push(problem(
                lines.get(*id).copied().unwrap_or(0),
                format!("{FIELD}.{id}.words"),
                format!("{word} is already a word of an earlier scope"),
            ));
        }
        words.retain(|w| kept.contains(w));
    }
}

impl Runtime {
    /// `palette.scopes`: the scopes and the words that apply now.
    pub(crate) fn palette_scopes(&self) -> Value {
        let configured = self.palette_words.locked().clone();
        let scopes: Vec<Value> = SCOPES
            .iter()
            .zip(effective(&configured))
            .map(|((id, title, _), words)| {
                json!({"id": id, "title": title, "words": words,
                    "custom": configured.contains_key(*id)})
            })
            .collect();
        json!({"scopes": scopes})
    }
}
