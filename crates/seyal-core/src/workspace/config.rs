//! Config file (SCRIPT-012): a small versioned `key = value` format with `[section]` prefixes,
//! validated against the settings registry with line and field errors. Reload is all-or-nothing:
//! any error leaves the last good settings in place.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::settings::{DEFS, RETIRED, validate};

pub(crate) const MAX_BYTES: usize = 64 * 1024;
pub(crate) const VERSION: i64 = 1;

#[derive(Debug, PartialEq)]
pub struct Problem {
    pub line: usize,
    pub field: String,
    pub message: String,
}

impl Problem {
    pub fn json(&self) -> Value {
        json!({"line": self.line, "field": self.field, "message": self.message})
    }
}

/// A `[keys]` entry: the chord to bind to an action, or `None` to switch the action's default off.
#[derive(Debug, PartialEq)]
pub struct FileKey {
    pub name: String,
    pub chord: Option<String>,
    pub action: String,
    pub params: Value,
    pub line: usize,
}

pub struct Parsed {
    /// key -> (value, line)
    pub values: BTreeMap<String, (Value, usize)>,
    pub keys: Vec<FileKey>,
    pub workspace_colors: BTreeMap<String, String>,
    /// `[environments.<name>]` tables (CONN-004): labels, their groups and contexts.
    pub environments: BTreeMap<String, crate::remote::environments::Spec>,
    /// `[palette.scopes.<id>]` words, by scope; absent: the shipped words.
    pub scopes: BTreeMap<String, Vec<String>>,
    pub problems: Vec<Problem>,
    /// Nothing may be applied (a syntax error, or a legacy file with any problem).
    pub fatal: bool,
}

fn unquote(s: &str) -> Result<Value, String> {
    if let Some(inner) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut it = inner.chars();
        loop {
            match it.next() {
                None => return Err("unterminated string".into()),
                Some('"') => {
                    let rest: String = it.collect();
                    let rest = rest.trim();
                    return if rest.is_empty() || rest.starts_with('#') {
                        Ok(Value::String(out))
                    } else {
                        Err("unexpected text after string".into())
                    };
                }
                Some('\\') => match it.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(c @ ('"' | '\\')) => out.push(c),
                    _ => return Err("bad escape (use \\n \\t \\\\ \\\")".into()),
                },
                Some(c) => out.push(c),
            }
        }
    }
    let bare = s.split(" #").next().unwrap_or("").trim();
    Ok(match bare {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        w => match w.parse::<i64>() {
            Ok(n) => json!(n),
            Err(_) => Value::String(w.into()),
        },
    })
}

pub(crate) fn parse(text: &str) -> Parsed {
    let mut out = Parsed {
        values: BTreeMap::new(),
        keys: vec![],
        workspace_colors: BTreeMap::new(),
        environments: BTreeMap::new(),
        scopes: BTreeMap::new(),
        problems: vec![],
        fatal: false,
    };
    let mut section = String::new();
    let mut versioned = false;
    if text.len() > MAX_BYTES {
        out.problems.push(Problem {
            line: 0,
            field: String::new(),
            message: format!("config larger than {MAX_BYTES} bytes"),
        });
        return out;
    }
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(s) = l.strip_prefix('[') {
            match s.strip_suffix(']') {
                Some(name)
                    if !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') =>
                {
                    section = name.into()
                }
                _ => out.problems.push(Problem {
                    line: n,
                    field: l.into(),
                    message: "bad section header".into(),
                }),
            }
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            out.problems.push(Problem {
                line: n,
                field: l.chars().take(40).collect(),
                message: "expected key = value".into(),
            });
            continue;
        };
        let k = k.trim();
        let key = if section.is_empty() || k.contains('.') {
            k.to_string()
        } else {
            format!("{section}.{k}")
        };
        let v = match unquote(v.trim()) {
            Ok(v) => v,
            Err(e) => {
                out.problems.push(Problem {
                    line: n,
                    field: key,
                    message: e,
                });
                continue;
            }
        };
        if key == "version" {
            versioned = true;
            if v.as_i64() != Some(VERSION) {
                out.problems.push(Problem {
                    line: n,
                    field: key,
                    message: format!(
                        "unsupported config version {v}; this build reads version {VERSION}"
                    ),
                });
            }
            continue;
        }
        if RETIRED.contains(&key.as_str()) {
            continue;
        }
        let Some(def) = DEFS.iter().find(|d| d.key == key) else {
            let near: Vec<&str> = DEFS
                .iter()
                .map(|d| d.key)
                .filter(|d| d.split('.').next() == key.split('.').next())
                .take(4)
                .collect();
            out.problems.push(Problem {
                line: n,
                field: key,
                message: format!("unknown setting (similar: {near:?})"),
            });
            continue;
        };
        if let Err(m) = validate(def, &v) {
            out.problems.push(Problem {
                line: n,
                field: key,
                message: m,
            });
            continue;
        }
        if let Some((_, first)) = out.values.get(&key) {
            out.problems.push(Problem {
                line: n,
                field: key,
                message: format!("duplicate key (first set on line {first})"),
            });
            continue;
        }
        out.values.insert(key, (v, n));
    }
    if !versioned && !text.trim().is_empty() {
        out.problems.push(Problem {
            line: 1,
            field: "version".into(),
            message: format!("missing `version = {VERSION}`"),
        });
    }
    out.fatal = !out.problems.is_empty();
    out
}

/// Every setting with its default, as a config file.
pub(crate) fn defaults_text() -> String {
    let mut s = format!("# seyal config\nversion = {VERSION}\n");
    for d in DEFS {
        s.push_str(&format!(
            "# {}\n# {} = {}\n",
            d.description,
            d.key,
            (d.default)()
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_line_and_field_errors() {
        let p = parse(
            "version = 1\n[term]\nfont_size = 99999\nnope = 1\ncursor_style = \"bar\"\nfont_size = 12\nfont_size = 13\n[mux]\nundo_close_secs = abc # c\nbad line\n",
        );
        let msgs: Vec<(usize, &str)> = p
            .problems
            .iter()
            .map(|x| (x.line, x.field.as_str()))
            .collect();
        assert_eq!(
            msgs,
            [
                (3, "term.font_size"),
                (4, "term.nope"),
                (7, "term.font_size"),
                (9, "mux.undo_close_secs"),
                (10, "bad line")
            ]
        );
        assert_eq!(p.values["term.cursor_style"].0, json!("bar"));
        assert!(p.problems[2].message.contains("first set on line"));
    }

    #[test]
    fn version_is_required_and_checked() {
        assert!(
            parse("term.font_size = 12\n")
                .problems
                .iter()
                .any(|p| p.field == "version")
        );
        assert!(
            parse("version = 2\n").problems[0]
                .message
                .contains("unsupported")
        );
        assert!(parse("").problems.is_empty());
        assert!(
            parse(&defaults_text()).problems.is_empty(),
            "defaults file is valid"
        );
    }
}
