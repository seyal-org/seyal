//! `keys.import` (I10.1 to I10.9): read a file of keys, answer with what would
//! happen without changing anything, and apply exactly that plan (I10.3). One Undo (`edit.undo`, see `runtime/edit_history/keys.rs`) brings
//! the keys from before back. The plan names a digest; applying sends the digest back
//! and is refused if the file or the keys changed since the person looked.

use std::io::Read;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::keyimport::{Bind, Format, MAX_BYTES, Parsed, Table, parse};
use super::keyimport_map::{describe, terminal_use};
use super::keys::{Binding, MAX_USER, key_refused, normalize_in, parse_prefix_chord};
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
    /// The keys that are in use and that the person chose to take, by the `id` of their row.
    #[serde(default)]
    take: Vec<String>,
    /// The prefix keys to use instead of the plan's, comma separated.
    prefix: Option<String>,
    /// Send the prefix to a server in panes on a server (`keys.prefix_on_server`).
    prefix_on_server: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Works,
    InUse,
    LeftOut,
}

struct Row {
    line: usize,
    /// The key by itself: `prefix:<key>` or `root:<chord>`. Names a key, not a line of the file.
    id: String,
    /// `prefix` (after the prefix key) or `root` (pressed alone).
    table: &'static str,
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
    /// A key in use that the person chose to take.
    taken: bool,
}

impl Row {
    /// Whether applying writes this key.
    fn writes(&self) -> bool {
        !self.unchanged
            && (self.status == Status::Works || (self.status == Status::InUse && self.taken))
    }

    fn json(&self) -> Value {
        let status = match self.status {
            Status::Works => "works",
            Status::InUse => "in_use",
            Status::LeftOut => "left_out",
        };
        json!({"line": self.line, "id": self.id, "table": self.table, "file_key": self.file_key, "did": self.did,
            "chord": self.chord, "does": self.does, "action": self.action, "params": self.params,
            "repeat": self.repeat, "status": status, "reason": self.reason,
            "unchanged": self.unchanged, "taken": self.taken})
    }
}

struct Plan {
    format: Format,
    rows: Vec<Row>,
    left_out: Vec<Value>,
    from_file: Vec<String>,
    current: Vec<String>,
    result: Vec<String>,
    choices: Choices,
}

/// What the person chose beside the file: the digest covers it, so what is applied is what was shown.
#[derive(Default)]
struct Choices {
    take: Vec<String>,
    prefix: Option<Vec<String>>,
    server: Option<bool>,
}

impl Plan {
    fn to_use(&self) -> usize {
        self.rows.iter().filter(|r| r.writes()).count()
    }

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
                "in_use": self.count(Status::InUse), "left_out": self.count(Status::LeftOut),
                "to_use": self.to_use(),
                "applies": self.to_use() > 0
                    || self.result != self.current
                    || self.choices.server.is_some()},
            "choices": {"take": self.choices.take, "prefix": self.choices.prefix,
                "prefix_on_server": self.choices.server}})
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
            // Without blocking: a pipe would otherwise wait for a writer while the edit gate is held.
            // Links are followed (dotfiles often are links); the type is checked after opening.
            use std::os::unix::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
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

/// What `action` with `params` does, in plain words.
fn says(action: &str, params: &Value) -> String {
    describe(action, params).unwrap_or_else(|| title_of(action))
}

fn title_of(action: &str) -> String {
    spec_of(action)
        .map(|s| crate::presentation::of(s).title)
        .unwrap_or_else(|| action.to_string())
}

impl Runtime {
    fn build_plan(&self, parsed: Parsed, choices: Choices) -> Plan {
        let prefix_override = choices.prefix.clone();
        let current = self.key_prefixes();
        let from_file = parsed.prefixes.clone();
        let result: Vec<String> = match prefix_override {
            Some(p) => p,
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
        let terminal = self.setting_str("keys.terminal_keys");
        let mut rows: Vec<Row> = Vec::new();
        for b in &parsed.binds {
            let row = row_of(b, &first, &all, &terminal);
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
        let mut choices = choices;
        for r in &mut rows {
            r.taken = r.status == Status::InUse && choices.take.contains(&r.id);
        }
        // Only keys that are in use can be taken: anything else named is not part of the plan.
        choices.take = rows
            .iter()
            .filter(|r| r.taken)
            .map(|r| r.id.clone())
            .collect();
        choices.take.sort();
        if choices.server == Some(self.setting_bool("keys.prefix_on_server")) {
            choices.server = None;
        }
        Plan {
            format: parsed.format,
            rows,
            left_out: parsed.left_out.iter().map(|l| l.json()).collect(),
            from_file,
            current,
            result,
            choices,
        }
    }

    fn choices_of(a: &A) -> Result<Choices, crate::proto::ErrorBody> {
        let prefix = match &a.prefix {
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
        Ok(Choices {
            take: a.take.clone(),
            prefix,
            server: a.prefix_on_server,
        })
    }

    pub(crate) fn keys_import(self: &std::sync::Arc<Self>, p: &Value) -> CallResult {
        let a: A = params(p.clone())?;
        if a.path.is_none() && a.text.is_none() {
            let person = access::acts_for_person(&access::current());
            return Ok(json!({"candidates": if person { candidates() } else { vec![] }}));
        }
        let (format, text, source) = read_source(&a)?;
        let plan = self.build_plan(parse(format, &text), Self::choices_of(&a)?);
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
        let chosen = plan;
        let take: Vec<&Row> = chosen.rows.iter().filter(|r| r.writes()).collect();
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
        if let Some(on) = chosen.choices.server {
            self.call(
                "settings.set",
                json!({"key": "keys.prefix_on_server", "value": on}),
            )?;
        }
        let mut reg = self.st.keys.locked();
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
        if let Some(why) = unsaved {
            out["persisted"] = json!(false);
            out["persist_error"] = json!(why);
        }
        Ok(out)
    }
}

fn row_of(b: &Bind, first: &str, all: &super::keys::Effective, terminal: &str) -> Row {
    let mut row = Row {
        line: b.line,
        id: format!(
            "{}:{}",
            if b.table == Table::Prefix {
                "prefix"
            } else {
                "root"
            },
            if b.chord.is_empty() { &b.key } else { &b.chord }
        ),
        table: match b.table {
            Table::Prefix => "prefix",
            Table::Root => "root",
        },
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
        taken: false,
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
    // A key gives no values of its own. The window fills in the pane, tab, workspace or session
    // the key was pressed in; anything else the action needs cannot come from a key.
    if let Some(missing) = missing_required(&target.action, &target.params) {
        row.reason = format!("needs a value ({missing}) that a key cannot give");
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
    row.does = says(&target.action, &target.params);
    row.action = target.action.clone();
    row.params = target.params.clone();
    row.status = Status::Works;
    if let Some((bound, _)) = all.get(&("global".to_string(), chord.clone())) {
        if bound.action == target.action && same_params(&bound.params, &target.params) {
            row.unchanged = true;
        } else {
            row.status = Status::InUse;
            row.reason = format!("Already runs {}", says(&bound.action, &bound.params));
        }
    } else if b.table == Table::Root
        && let Some(note) = terminal_use(terminal, &chord)
    {
        row.status = Status::InUse;
        row.reason = note;
    } else if b.table == Table::Root && typing_key(&chord) {
        row.status = Status::InUse;
        row.reason = "You type with it".into();
    }
    row.chord = chord;
    row
}

/// A key pressed alone (or with Shift) that a person types with: Enter, Space, the arrows,
/// Tab, Backspace, Escape and the like. Function keys are not typing keys.
fn typing_key(chord: &str) -> bool {
    let (mods, key) = chord.rsplit_once('+').unwrap_or(("", chord));
    let only_shift = mods.split('+').all(|m| m.is_empty() || m == "shift");
    let named =
        !(key.chars().count() == 1 || key.starts_with('f') && key[1..].parse::<u8>().is_ok());
    only_shift && named
}

/// The first required parameter of `action` that `params` lacks, other than the ones the window
/// fills in from where the key is pressed.
fn missing_required(action: &str, params: &Value) -> Option<String> {
    // The window asks for the value itself (a name, a layout, a search) when a key gives none:
    // `app/bound.rs` runs these through its own flow. The window test presses each of them.
    const ASKS_ITSELF: &[&str] = &[
        "tab.rename",
        "workspace.rename",
        "pane.title",
        "layout.choose",
        "session.find",
        "session.search",
        "copymode.enter",
    ];
    if ASKS_ITSELF.contains(&action) {
        return None;
    }
    let spec = spec_of(action)?;
    crate::schema::parse(spec.params)
        .into_iter()
        .find(|a| {
            a.required
                && !matches!(a.name.as_str(), "pane" | "tab" | "workspace" | "session")
                && params.get(a.name.as_str()).is_none_or(Value::is_null)
        })
        .map(|a| a.name)
}
