//! `keys.import` and `keys.undo` (I10.1 to I10.9): read a file of keys, answer with what would
//! happen without changing anything, and apply exactly that plan (I10.3). The keys the person
//! had before come back with one Undo. The plan names a digest; applying sends the digest back
//! and is refused if the file or the keys changed since the person looked.

use std::io::Read;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::keyimport::{Bind, Format, MAX_BYTES, Parsed, Table, parse};
use super::keyimport_map::terminal_use;
use super::keys::{Binding, MAX_USER, UndoPoint, key_refused, normalize_in, parse_prefix_chord};
use crate::access;
use crate::runtime::{CallResult, Runtime, err, params, spec_of};
use crate::sync::LockExt;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct A {
    path: Option<String>,
    text: Option<String>,
    format: Option<String>,
    /// The digest of the plan the person saw; its presence applies the plan.
    plan: Option<String>,
    /// Lines of keys that are in use and that the person chose to take.
    #[serde(default)]
    take: Vec<usize>,
    /// The prefix keys to use instead of the plan's, comma separated.
    prefix: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Works,
    InUse,
    LeftOut,
}

struct Row {
    line: usize,
    file_key: String,
    did: String,
    /// The full chord in Seyal's form, empty when none.
    chord: String,
    does: String,
    action: String,
    params: Value,
    repeat: bool,
    status: Status,
    reason: String,
    /// The key already does this: nothing to write.
    unchanged: bool,
}

impl Row {
    fn json(&self) -> Value {
        let status = match self.status {
            Status::Works => "works",
            Status::InUse => "in_use",
            Status::LeftOut => "left_out",
        };
        json!({"line": self.line, "file_key": self.file_key, "did": self.did, "chord": self.chord,
            "does": self.does, "action": self.action, "status": status, "reason": self.reason,
            "unchanged": self.unchanged})
    }
}

struct Plan {
    format: Format,
    rows: Vec<Row>,
    left_out: Vec<Value>,
    from_file: Vec<String>,
    current: Vec<String>,
    result: Vec<String>,
}

impl Plan {
    fn count(&self, s: Status) -> usize {
        self.rows.iter().filter(|r| r.status == s).count()
    }

    fn body(&self) -> Value {
        json!({"format": self.format.name(),
            "prefix": {"from_file": self.from_file, "current": self.current, "result": self.result,
                "changes": self.result != self.current},
            "keys": self.rows.iter().map(Row::json).collect::<Vec<_>>(),
            "left_out": self.left_out,
            "counts": {"keys": self.rows.len(), "works": self.count(Status::Works),
                "in_use": self.count(Status::InUse), "left_out": self.count(Status::LeftOut)}})
    }

    fn digest(&self) -> String {
        let bytes = serde_json::to_vec(&self.body()).unwrap_or_default();
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

fn home_file(rel: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| std::path::PathBuf::from(h).join(rel))
}

/// The files a person is offered: their tmux files that exist.
fn candidates() -> Vec<Value> {
    let mut found = Vec::new();
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|h| !h.is_empty())
        .map(|h| std::path::PathBuf::from(h).join("tmux/tmux.conf"));
    for p in [
        home_file(".tmux.conf"),
        xdg,
        home_file(".config/tmux/tmux.conf"),
    ]
    .into_iter()
    .flatten()
    {
        if std::fs::metadata(&p).is_ok_and(|m| m.is_file())
            && !found
                .iter()
                .any(|f: &Value| f["path"] == p.to_string_lossy().as_ref())
        {
            found.push(json!({"path": p.to_string_lossy(), "format": "tmux"}));
        }
    }
    found
}

fn read_source(a: &A) -> Result<(Format, String, Value), crate::proto::ErrorBody> {
    let format = match a.format.as_deref() {
        Some("tmux") => Some(Format::Tmux),
        Some("toml") => Some(Format::Toml),
        Some(_) => return Err(err("invalid_params", "format is tmux or toml")),
        None => None,
    };
    match (&a.path, &a.text) {
        (Some(_), Some(_)) => Err(err("invalid_params", "give path or text, not both")),
        (None, Some(t)) => Ok((
            format.unwrap_or(Format::Tmux),
            t.clone(),
            json!({"bytes": t.len()}),
        )),
        (Some(p), None) => {
            if !access::acts_for_person(&access::current()) {
                return Err(err("denied", "only a person chooses a file to read"));
            }
            let path = match p.strip_prefix("~/") {
                Some(rest) => {
                    home_file(rest).ok_or_else(|| err("invalid_params", "no home folder for ~"))?
                }
                None => std::path::PathBuf::from(p),
            };
            let file = std::fs::File::open(&path)
                .map_err(|e| err("not_found", format!("{}: {:?}", path.display(), e.kind())))?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err(err("invalid_params", "not a regular file"));
            }
            let mut buf = Vec::new();
            file.take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut buf)
                .map_err(|e| err("read_failed", format!("{:?}", e.kind())))?;
            let text = String::from_utf8(buf)
                .map_err(|_| err("invalid_params", "the file is not text"))?;
            let format = format.unwrap_or(if crate::userconfig::is_toml(&path) {
                Format::Toml
            } else {
                Format::Tmux
            });
            let source = json!({"path": path.to_string_lossy(), "bytes": text.len()});
            Ok((format, text, source))
        }
        (None, None) => Err(err("invalid_params", "give path or text")),
    }
}

fn same_params(a: &Value, b: &Value) -> bool {
    let norm = |v: &Value| {
        if v.is_null() { json!({}) } else { v.clone() }
    };
    norm(a) == norm(b)
}

fn title_of(action: &str) -> String {
    spec_of(action)
        .map(|s| crate::presentation::of(s).title)
        .unwrap_or_else(|| action.to_string())
}

impl Runtime {
    fn build_plan(&self, parsed: Parsed, prefix_override: Option<&[String]>) -> Plan {
        let current = self.key_prefixes();
        let from_file = parsed.prefixes.clone();
        let result: Vec<String> = match prefix_override {
            Some(p) => p.to_vec(),
            None if from_file.is_empty() => current.clone(),
            None => {
                let mut r = from_file.clone();
                for c in &current {
                    if r.len() < 3 && !r.contains(c) {
                        r.push(c.clone());
                    }
                }
                r
            }
        };
        let first = result
            .first()
            .cloned()
            .unwrap_or_else(|| current[0].clone());
        let all = self.st.keys.locked().effective(&current);
        let mut rows: Vec<Row> = Vec::new();
        for b in &parsed.binds {
            let row = row_of(b, &first, &all);
            // A later line for the same key replaces an earlier one, as in the file itself.
            if !row.chord.is_empty()
                && let Some(prev) = rows
                    .iter_mut()
                    .find(|r| r.chord == row.chord && r.status != Status::LeftOut)
            {
                prev.status = Status::LeftOut;
                prev.reason = format!("replaced by line {}", b.line);
            }
            rows.push(row);
        }
        Plan {
            format: parsed.format,
            rows,
            left_out: parsed.left_out.iter().map(|l| l.json()).collect(),
            from_file,
            current,
            result,
        }
    }

    pub(crate) fn keys_import(self: &std::sync::Arc<Self>, p: &Value) -> CallResult {
        let a: A = params(p.clone())?;
        if a.path.is_none() && a.text.is_none() {
            let person = access::acts_for_person(&access::current());
            return Ok(json!({"candidates": if person { candidates() } else { vec![] }}));
        }
        let (format, text, source) = read_source(&a)?;
        let plan = self.build_plan(parse(format, &text), None);
        let digest = plan.digest();
        let Some(seen) = &a.plan else {
            let mut out = plan.body();
            out["source"] = source;
            out["plan"] = json!(digest);
            out["applied"] = json!(false);
            return Ok(out);
        };
        if !access::acts_for_person(&access::current()) {
            return Err(err(
                "denied",
                "only a person changes their keys from a file",
            ));
        }
        if *seen != digest {
            return Err(err(
                "changed",
                "the file or your keys changed since the plan was made; look at the plan again",
            ));
        }
        let override_prefix = match &a.prefix {
            None => None,
            Some(raw) => {
                let mut list = Vec::new();
                for one in raw.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                    let c = parse_prefix_chord(one).map_err(|e| err("invalid_params", e))?;
                    if !list.contains(&c) {
                        list.push(c);
                    }
                }
                if list.is_empty() || list.len() > 3 {
                    return Err(err("invalid_params", "give one to three prefix keys"));
                }
                Some(list)
            }
        };
        let chosen = match &override_prefix {
            None => plan,
            Some(list) => self.build_plan(parse(format, &text), Some(list)),
        };
        let take: Vec<&Row> = chosen
            .rows
            .iter()
            .filter(|r| {
                !r.unchanged
                    && (r.status == Status::Works
                        || (r.status == Status::InUse && a.take.contains(&r.line)))
            })
            .collect();
        let old_prefix = self.setting_str("keys.prefix");
        let new_prefix = chosen.result.join(",");
        let prefix_changes = chosen.result != chosen.current;
        {
            let reg = self.st.keys.locked();
            let new = take
                .iter()
                .filter(|r| {
                    !reg.user
                        .contains_key(&("global".to_string(), r.chord.clone()))
                })
                .count();
            if reg.user.len() + new > MAX_USER {
                return Err(err("busy", "too many custom bindings"));
            }
        }
        if prefix_changes {
            self.call(
                "settings.set",
                json!({"key": "keys.prefix", "value": new_prefix}),
            )?;
        }
        let mut reg = self.st.keys.locked();
        let undo = UndoPoint {
            own: reg.own(),
            prefix: prefix_changes.then_some(old_prefix),
        };
        let mut done = Vec::new();
        for r in &take {
            let key = ("global".to_string(), r.chord.clone());
            reg.presets.remove(&key);
            reg.user.insert(
                key,
                Some(Binding {
                    action: r.action.clone(),
                    params: r.params.clone(),
                    repeat: r.repeat,
                }),
            );
            done.push(json!({"line": r.line, "chord": r.chord, "action": r.action}));
        }
        let changed = !done.is_empty();
        if changed || prefix_changes {
            reg.undo = Some(undo);
        }
        reg.freeze_if_poisoned(self.st.keys.is_poisoned());
        reg.save();
        let unsaved = reg.write_error.clone();
        drop(reg);
        if changed || prefix_changes {
            self.emit("keys.changed", json!({"action": "keys.import"}));
        }
        let mut out = chosen.body();
        out["source"] = source;
        out["applied"] = json!(true);
        out["written"] = json!(done);
        out["undo"] = json!(changed || prefix_changes);
        if let Some(why) = unsaved {
            out["persisted"] = json!(false);
            out["persist_error"] = json!(why);
        }
        Ok(out)
    }

    /// One Undo: the keys (and the prefix) from before the last import or reset.
    pub(crate) fn keys_undo(self: &std::sync::Arc<Self>) -> CallResult {
        let point = self.st.keys.locked().undo.take();
        let Some(point) = point else {
            return Err(err("not_found", "there is nothing to undo"));
        };
        if let Some(prefix) = &point.prefix {
            self.call(
                "settings.set",
                json!({"key": "keys.prefix", "value": prefix}),
            )?;
        }
        let mut reg = self.st.keys.locked();
        (reg.user, reg.presets, reg.dropped) = point.own;
        reg.freeze_if_poisoned(self.st.keys.is_poisoned());
        reg.save();
        let unsaved = reg.write_error.clone();
        drop(reg);
        self.emit("keys.changed", json!({"action": "keys.undo"}));
        let mut out = json!({"undone": true, "prefix_restored": point.prefix});
        if let Some(why) = unsaved {
            out["persisted"] = json!(false);
            out["persist_error"] = json!(why);
        }
        Ok(out)
    }
}

fn row_of(b: &Bind, first: &str, all: &super::keys::Effective) -> Row {
    let mut row = Row {
        line: b.line,
        file_key: b.key.clone(),
        did: b.did.clone(),
        chord: String::new(),
        does: "Nothing".into(),
        action: String::new(),
        params: Value::Null,
        repeat: b.repeat,
        status: Status::LeftOut,
        reason: String::new(),
        unchanged: false,
    };
    let target = match &b.target {
        Ok(t) => t,
        Err(why) => {
            row.reason = why.clone();
            return row;
        }
    };
    if spec_of(&target.action).is_none() {
        row.reason = "Seyal has no key for this yet".into();
        return row;
    }
    if key_refused(&target.action) {
        row.reason = "a person sets this up from Seyal itself, not from a key".into();
        return row;
    }
    let full = match b.table {
        Table::Prefix => format!("{first} {}", b.chord),
        Table::Root => b.chord.clone(),
    };
    let chord = match normalize_in("global", &full) {
        Ok(c) => c,
        Err(why) => {
            row.reason = why;
            return row;
        }
    };
    // A key from a file is never put on a command key, whatever the file says.
    // (The prefix itself may be a command key: the person chooses it.)
    if b.chord.split('+').any(|m| m == "cmd") {
        row.reason = "the ⌘ keys stay as they are".into();
        return row;
    }
    row.does = title_of(&target.action);
    row.action = target.action.clone();
    row.params = target.params.clone();
    row.status = Status::Works;
    if let Some((bound, _)) = all.get(&("global".to_string(), chord.clone())) {
        if bound.action == target.action && same_params(&bound.params, &target.params) {
            row.unchanged = true;
        } else {
            row.status = Status::InUse;
            row.reason = format!("Already runs {}", title_of(&bound.action));
        }
    } else if b.table == Table::Root
        && let Some(note) = terminal_use(&chord)
    {
        row.status = Status::InUse;
        row.reason = note.into();
    }
    row.chord = chord;
    row
}
