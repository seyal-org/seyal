//! Keybinding registry (ACT-013): chord -> action, per context, with defaults, user overrides,
//! conflict detection and persistence. Clients (the terminal, remote UIs) read it with
//! `keys.list` and run the bound action; core never interprets key events itself here.

mod move_binding;

use crate::sync::LockExt;
use std::{collections::BTreeMap, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::policy::{self, Effect, Policy};
use crate::runtime::{ACTIONS, ActionSpec, CallResult, Runtime, err, params};

/// Families a person owns: anything in them that is not a plain read is refused, new actions
/// included.
const OWNED: &[&str] = &["settings.", "config.", "keys."];

/// Whether `action` may never be bound to a key, by a caller, the config file or the saved
/// bindings. A key runs its action with the window's own authority, so a binding would let
/// whoever wrote it run the action with values they chose.
pub(crate) fn key_refused(action: &str) -> bool {
    ACTIONS
        .iter()
        .find(|x| x.name == action)
        .is_none_or(|x| refused(x, policy::of(x)))
}

/// The rule behind [`key_refused`], read from the policy table so that a new action is covered
/// without being named here. An action with no policy is refused.
fn refused(spec: &ActionSpec, policy: Option<Policy>) -> bool {
    policy.is_none_or(|p| {
        p.effect == Effect::Authority
            || matches!(p.scope, "approve" | "admin")
            || (p.effect != Effect::Observe && OWNED.iter().any(|f| spec.name.starts_with(f)))
            // Dismissing a request settles it, and the table rates it an ordinary change.
            || spec.name == "request.cancel"
            // These need `approve` only for some manifests, which the person who presses it has.
            || matches!(spec.name, "agent.manifest_load" | "agent.manifest_rollback")
    })
}

const DEFAULTS: &[(&str, &str)] = &[
    ("ctrl+shift+t", "tab.create"),
    ("ctrl+shift+w", "pane.close"),
    ("ctrl+shift+d", "pane.split"),
    ("ctrl+shift+z", "pane.zoom"),
    ("ctrl+shift+f2", "pane.title"),
    ("ctrl+shift+f3", "tab.rename"),
    ("ctrl+shift+f4", "workspace.rename"),
];
const NAMED: &[&str] = &[
    "enter",
    "tab",
    "escape",
    "space",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "up",
    "down",
    "left",
    "right",
];
pub(crate) const MAX_USER: usize = 512;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Binding {
    pub action: String,
    #[serde(default)]
    pub params: Value,
    /// In a mode: stay in the mode after running. Elsewhere: the chord may be pressed again
    /// without its prefix for `keys.repeat_ms`.
    #[serde(default)]
    pub repeat: bool,
}

/// Where a binding came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Default,
    /// From the config file's `[keys]` table.
    Config,
    User,
    Preset(String),
}

impl Source {
    pub(crate) fn name(&self) -> String {
        match self {
            Source::Default => "default".into(),
            Source::Config => "config".into(),
            Source::User => "user".into(),
            Source::Preset(p) => format!("preset:{p}"),
        }
    }
}

/// Contexts that own the keyboard while active: plain keys are safe there.
pub(crate) const MODES: &[&str] = &["focus", "tab", "pane"];

/// Chord that starts prefixed sequences unless `keys.prefix` says otherwise.
pub(crate) const DEFAULT_PREFIX: &str = "ctrl+b";

/// An entry as applied: key chord, binding and where it came from.
pub(crate) type Effective = BTreeMap<(String, String), (Binding, Source)>;

#[derive(Serialize, Deserialize)]
struct Override {
    context: String,
    chord: String,
    /// None: a default removed on purpose.
    binding: Option<Binding>,
    /// A preset that installed it; absent for the user's own.
    #[serde(default)]
    preset: Option<String>,
}

/// Schema of `keybindings.json` (`store_schema`); schema 0 is the bare list written before it.
const STORE_SCHEMA: u32 = 1;

#[derive(Default)]
pub struct Registry {
    /// Bindings from the config file (None: a default switched off). Not persisted; the file is
    /// the source. Sits between the defaults and the user's own overrides.
    pub(crate) config: BTreeMap<(String, String), Option<Binding>>,
    pub(crate) user: BTreeMap<(String, String), Option<Binding>>,
    pub(crate) presets: BTreeMap<(String, String), String>,
    file: Option<std::path::PathBuf>,
    /// Stored entries that could not be used, with why (reported by `keys.doctor`).
    pub(crate) dropped: Vec<(String, String, String)>,
    /// How the file loaded (migration, backup, set-aside), for `state.info`; `frozen` and
    /// `write_error` below are the live values.
    pub(crate) loaded: crate::store_schema::StoreStatus,
    /// The last save failed (error kind only); `core.health.write_failures` shows it.
    pub(crate) write_error: Option<String>,
    /// Saving is off (a panic left the bindings half-changed); the reason.
    pub(crate) frozen: Option<String>,
    /// A change was dropped because saving is off, and whether that was reported once.
    change_dropped: bool,
    drop_reported: bool,
}

/// A prefix chord in Seyal's form, or why it cannot be one.
pub(crate) fn parse_prefix_chord(raw: &str) -> Result<String, Box<str>> {
    normalize_chord(raw, false).map_err(Into::into)
}

#[cfg(test)]
fn normalize(chord: &str) -> Result<String, String> {
    normalize_in("global", chord)
}

/// Normalises a chord or sequence for a context. A plain character is accepted only where it
/// cannot steal typing: in a mode (which owns the keyboard) or after the first step of a
/// sequence (the first step is the prefix that was just pressed).
pub(crate) fn normalize_in(context: &str, chord: &str) -> Result<String, String> {
    let sequence: Vec<_> = chord.split_whitespace().collect();
    if sequence.is_empty() || sequence.len() > 4 {
        return Err("a key sequence must contain 1..4 chords".into());
    }
    let mode = MODES.contains(&context);
    sequence
        .into_iter()
        .enumerate()
        .map(|(i, c)| normalize_chord(c, mode || i > 0))
        .collect::<Result<Vec<_>, _>>()
        .map(|v| v.join(" "))
}

fn normalize_chord(chord: &str, plain_ok: bool) -> Result<String, String> {
    let parts: Vec<String> = chord.split('+').map(|p| p.trim().to_lowercase()).collect();
    let Some((key, mods)) = parts.split_last() else {
        return Err("empty chord".into());
    };
    let mut seen = [false; 4];
    for m in mods {
        let i = match m.as_str() {
            "ctrl" | "control" => 0,
            "alt" | "option" => 1,
            "shift" => 2,
            "cmd" | "command" | "super" | "meta" => 3,
            other => return Err(format!("unknown modifier {other:?}")),
        };
        seen[i] = true;
    }
    let function = key
        .strip_prefix('f')
        .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
    let named = NAMED.contains(&key.as_str()) || function;
    let single = key.chars().count() == 1 && !key.chars().any(char::is_control) && key != "+";
    if !named && !single {
        return Err(format!("unknown key {key:?}"));
    }
    if single && !plain_ok && !seen[0] && !seen[1] && !seen[3] {
        return Err(
            "a plain character chord needs ctrl, alt or cmd (it would steal typing)".into(),
        );
    }
    let mut out = String::new();
    for (i, n) in ["ctrl", "alt", "shift", "cmd"].iter().enumerate() {
        if seen[i] {
            out.push_str(n);
            out.push('+');
        }
    }
    out.push_str(key);
    Ok(out)
}

pub(super) fn context_ok(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 32
        && c.chars()
            .all(|x| x.is_ascii_alphanumeric() || "_.-".contains(x))
}

/// The prefix chords in `setting` (comma separated, at most three), and what was refused.
pub(crate) fn parse_prefixes(setting: &str) -> (Vec<String>, Vec<String>) {
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for raw in setting.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        match normalize_chord(raw, false) {
            Ok(c) if ok.len() < 3 && !ok.contains(&c) => ok.push(c),
            Ok(_) => bad.push(format!("{raw}: duplicate or more than three aliases")),
            Err(e) => bad.push(format!("{raw}: {e}")),
        }
    }
    if ok.is_empty() {
        ok.push(DEFAULT_PREFIX.into());
    }
    (ok, bad)
}

fn binding(action: &str, params: &str) -> Binding {
    Binding {
        action: action.into(),
        params: serde_json::from_str(params).unwrap_or(Value::Null),
        repeat: false,
    }
}

/// The user's own bindings, where presets put them, and the stored ones that could not be used.
pub(crate) type Own = (
    BTreeMap<(String, String), Option<Binding>>,
    BTreeMap<(String, String), String>,
    Vec<(String, String, String)>,
);

impl Registry {
    /// What the `keys.*` actions change, to tell an edit from the same edit sent again.
    pub(crate) fn own(&self) -> Own {
        (
            self.user.clone(),
            self.presets.clone(),
            self.dropped.clone(),
        )
    }

    /// Puts back the bindings `own` read earlier (for an Undo or Redo).
    pub(crate) fn set_own(&mut self, own: Own) {
        (self.user, self.presets, self.dropped) = own;
    }

    pub fn load(dir: Option<&Path>) -> Registry {
        let file = dir.map(|d| d.join("keybindings.json"));
        // Through the versioned store: a bare list from before the envelope loads as schema 0, a
        // damaged file is set aside (listed by `core.health`), and an unreadable or newer one
        // freezes saving so the next change cannot replace it.
        let (loaded, status) = match &file {
            Some(f) => {
                let (items, st) =
                    crate::store_schema::open_as::<Vec<Override>>(f, STORE_SCHEMA, &|_, p| Some(p));
                (items.unwrap_or_default(), st)
            }
            None => Default::default(),
        };
        let items = loaded;
        let mut user = BTreeMap::new();
        let mut presets = BTreeMap::new();
        let mut dropped = Vec::new();
        if items.len() > MAX_USER {
            dropped.push((
                String::new(),
                String::new(),
                format!(
                    "{} entries past the limit of {MAX_USER}",
                    items.len() - MAX_USER
                ),
            ));
        }
        for o in items.into_iter().take(MAX_USER) {
            let why = if !context_ok(&o.context) {
                Some("invalid context".to_string())
            } else if !normalize_in(&o.context, &o.chord).is_ok_and(|c| c == o.chord) {
                Some(
                    normalize_in(&o.context, &o.chord)
                        .err()
                        .unwrap_or_else(|| "chord is not in normal form".into()),
                )
            } else if o
                .binding
                .as_ref()
                .is_some_and(|b| !ACTIONS.iter().any(|a| a.name == b.action))
            {
                Some("the action no longer exists".to_string())
            } else {
                o.binding
                    .as_ref()
                    .filter(|b| key_refused(&b.action))
                    .map(|b| {
                        format!(
                            "{} cannot be bound to a key: it changes settings, approvals or access",
                            b.action
                        )
                    })
            };
            match why {
                None => {
                    if let Some(p) = o.preset {
                        presets.insert((o.context.clone(), o.chord.clone()), p);
                    }
                    user.insert((o.context, o.chord), o.binding);
                }
                Some(why) => dropped.push((o.context, o.chord, why)),
            }
        }
        Registry {
            config: BTreeMap::new(),
            user,
            presets,
            file,
            dropped,
            write_error: None,
            frozen: status.frozen.clone(),
            loaded: status,
            change_dropped: false,
            drop_reported: false,
        }
    }

    /// Freezes saving when a panic poisoned the lock this registry sits behind.
    pub(super) fn freeze_if_poisoned(&mut self, poisoned: bool) {
        if poisoned {
            self.frozen
                .get_or_insert_with(|| crate::runtime::POISONED.into());
        }
    }

    /// The freeze reason, once, if a change was dropped and not yet reported.
    pub(crate) fn take_drop_report(&mut self) -> Option<String> {
        if self.change_dropped && !self.drop_reported {
            self.drop_reported = true;
            return self.frozen.clone();
        }
        None
    }

    /// Writes again what a failed save left only in memory (the 5 s retry).
    pub(crate) fn retry_save(&mut self) {
        if self.write_error.is_some() {
            self.save();
        }
    }

    /// After a live handoff that did not happen, lifts a freeze this exact `reason` set. A change
    /// held back meanwhile (or by a failed save) is written now; with none, the file is left as
    /// it is, so an edit made to it on disk stays and no file appears that was not there.
    pub(crate) fn thaw(&mut self, reason: &str) {
        if self.frozen.as_deref() == Some(reason) {
            self.frozen = None;
            if self.change_dropped || self.write_error.is_some() {
                self.change_dropped = false;
                self.drop_reported = false;
                self.save();
            }
        }
    }

    // Whether the file reflects this state, even if the directory could not be synced.
    pub(super) fn save(&mut self) -> bool {
        let Some(f) = &self.file else { return true };
        if self.frozen.is_some() {
            self.change_dropped = true;
            return false;
        }
        let items: Vec<Override> = self
            .user
            .iter()
            .map(|((c, k), b)| Override {
                context: c.clone(),
                chord: k.clone(),
                binding: b.clone(),
                preset: self.presets.get(&(c.clone(), k.clone())).cloned(),
            })
            .collect();
        let result = crate::store_schema::write_value(f, STORE_SCHEMA, &items);
        let replaced = result.is_ok()
            || result
                .as_ref()
                .is_err_and(crate::private::written_not_durable);
        self.write_error = result.err().map(|e| format!("{:?}", e.kind()));
        replaced
    }

    pub fn export(&self, prefixes: &[String]) -> Value {
        json!(
            self.effective(prefixes)
                .iter()
                .map(view)
                .collect::<Vec<_>>()
        )
    }

    fn default(context: &str, chord: &str, prefixes: &[String]) -> Option<Binding> {
        if context != "global" {
            return None;
        }
        if let Some((_, a)) = DEFAULTS.iter().find(|(c, _)| *c == chord) {
            return Some(binding(a, "null"));
        }
        // Sequences are not defaults: the `prefix` preset installs them.
        let _ = prefixes;
        None
    }

    pub(super) fn effective(&self, _prefixes: &[String]) -> Effective {
        let mut m: Effective = DEFAULTS
            .iter()
            .map(|(c, a)| {
                (
                    ("global".to_string(), c.to_string()),
                    (binding(a, "null"), Source::Default),
                )
            })
            .collect();
        for (k, b) in &self.config {
            match b {
                Some(b) => {
                    m.insert(k.clone(), (b.clone(), Source::Config));
                }
                None => {
                    m.remove(k);
                }
            }
        }
        for (k, b) in &self.user {
            match b {
                Some(b) => {
                    let source = match self.presets.get(k) {
                        Some(p) => Source::Preset(p.clone()),
                        None => Source::User,
                    };
                    m.insert(k.clone(), (b.clone(), source));
                }
                None => {
                    m.remove(k);
                }
            }
        }
        m
    }

    /// Replaces the config-file layer: `(chord, action, params)` binds; a `None` chord switches
    /// off every default binding of that action (with those params).
    pub(crate) fn set_config(
        &mut self,
        entries: &[(Option<String>, String, Value)],
        prefixes: &[String],
    ) {
        let base = <Registry as Default>::default().effective(prefixes);
        let mut layer = BTreeMap::new();
        for (chord, action, params) in entries {
            match chord {
                Some(c) => {
                    let b = Binding {
                        action: action.clone(),
                        params: if params.is_null() {
                            json!({})
                        } else {
                            params.clone()
                        },
                        repeat: false,
                    };
                    layer.insert(("global".to_string(), c.clone()), Some(b));
                }
                None => {
                    for (k, (b, _)) in &base {
                        let same_action = b.action == *action
                            || (action == "pane.zoom_toggle" && b.action == "pane.zoom");
                        let same = same_action
                            && (params.as_object().is_none_or(|o| o.is_empty())
                                || b.params == *params);
                        if same {
                            layer.insert(k.clone(), None);
                        }
                    }
                }
            }
        }
        self.config = layer;
    }

    pub(super) fn get(&self, context: &str, chord: &str, prefixes: &[String]) -> Option<Binding> {
        self.effective(prefixes)
            .get(&(context.to_string(), chord.to_string()))
            .map(|(b, _)| b.clone())
    }

    /// Whether clearing a runtime binding would expose a file binding or a Core default.
    fn has_lower_binding(&self, key: &(String, String), prefixes: &[String]) -> bool {
        self.config.get(key).is_some_and(Option::is_some)
            || Self::default(&key.0, &key.1, prefixes).is_some()
    }
}

pub(super) fn view(((ctx, chord), (b, source)): (&(String, String), &(Binding, Source))) -> Value {
    json!({"context": ctx, "chord": chord, "action": b.action, "params": b.params, "repeat": b.repeat,
        "default": *source == Source::Default, "source": source.name(),
        "available": ACTIONS.iter().any(|a| a.name == b.action)})
}

/// Longest argv a command binding may carry.
const MAX_ARGV: usize = 32;

impl Runtime {
    /// The state of the person's own keys, as an edit history entry holds it.
    pub(crate) fn keys_state(&self) -> (Own, String) {
        (self.st.keys.locked().own(), self.setting_str("keys.prefix"))
    }

    /// Puts back the bindings of an earlier `keys_state` and saves them.
    pub(crate) fn restore_keys(&self, own: Own) {
        let mut reg = self.st.keys.locked();
        reg.set_own(own);
        reg.freeze_if_poisoned(self.st.keys.is_poisoned());
        reg.save();
        drop(reg);
        self.emit("keys.changed", json!({"action": "edit.undo"}));
    }

    /// The prefix chords in force.
    pub(crate) fn key_prefixes(&self) -> Vec<String> {
        parse_prefixes(&self.setting_str("keys.prefix")).0
    }

    pub(crate) fn keys_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        #[derive(Deserialize)]
        struct A {
            chord: Option<String>,
            #[serde(rename = "move")]
            move_from: Option<move_binding::MoveBinding>,
            disable_default: Option<String>,
            #[serde(default)]
            include_disabled: bool,
            action: Option<String>,
            #[serde(default)]
            params: Value,
            context: Option<String>,
            #[serde(default)]
            replace: bool,
            #[serde(default)]
            repeat: bool,
            /// Run a program in a new tab: argv, never a shell string.
            command: Option<Vec<String>>,
            #[serde(default)]
            unavailable: bool,
        }
        if m != "keys.list"
            && m != "keys.conflicts"
            && let Some(r) = self.keymap_call(m, &p)
        {
            return r;
        }
        let a: A = params(p)?;
        let context = a.context.clone().unwrap_or_else(|| "global".into());
        if !context_ok(&context) {
            return Err(err(
                "invalid_params",
                "context must be 1..32 of [a-z0-9_.-]",
            ));
        }
        let disable_default = m == "keys.unbind" && a.disable_default.is_some();
        if disable_default && a.chord.is_some() {
            return Err(err(
                "invalid_params",
                "give chord or disable_default, not both",
            ));
        }
        let chord = (if disable_default {
            &a.disable_default
        } else {
            &a.chord
        })
        .as_deref()
        .map(|c| normalize_in(&context, c))
        .transpose()
        .map_err(|e| err("invalid_params", e))?;
        let need = || {
            chord
                .clone()
                .ok_or_else(|| err("invalid_params", "missing chord"))
        };
        let prefixes = self.key_prefixes();
        // Entries of the config file's `[keys]` table that were not applied, read before the
        // key registry is locked.
        let file_problems: Vec<Value> = if m == "keys.conflicts" {
            self.sx
                .config_issues
                .locked()
                .iter()
                // `keys.*` also names settings (`keys.prefix`, `keys.repeat_ms`): those are setting
                // problems, not shortcuts, and `config.issues` reports them.
                .filter(|i| {
                    i["field"].as_str().is_some_and(|f| {
                        f.starts_with("keys.") && !crate::settings::DEFS.iter().any(|d| d.key == f)
                    })
                })
                .map(|i| {
                    json!({"source": "config", "line": i["line"], "field": i["field"],
                        "message": i["message"]})
                })
                .collect()
        } else {
            Vec::new()
        };
        let favorite_key =
            (m == "keys.conflicts").then(|| self.setting_str("palette.favorite_key"));
        let actions_key = (m == "keys.conflicts").then(|| {
            let set = self.setting_str("palette.actions_key");
            if !set.is_empty() {
                set
            } else if cfg!(target_os = "macos") {
                "cmd+k".to_owned()
            } else {
                "ctrl+k".to_owned()
            }
        });
        let mut reg = self.st.keys.locked();
        let before = reg.own();
        let moving = m == "keys.bind" && a.move_from.is_some();
        let out = match m {
            "keys.list" => {
                let all = reg.effective(&prefixes);
                let mut items: Vec<Value> = all
                    .iter()
                    .filter(|((c, _), _)| a.context.is_none() || *c == context)
                    .map(view)
                    .filter(|v| !a.unavailable || v["available"] == false)
                    .collect();
                if a.include_disabled && !a.unavailable {
                    items.extend(
                        reg.user.iter()
                            .filter(|((ctx, _), binding)| binding.is_none() && (a.context.is_none() || *ctx == context))
                            .map(|((ctx, chord), _)| json!({"context": ctx, "chord": chord, "disabled": true}))
                    );
                }
                return Ok(json!({"bindings": items, "prefixes": prefixes,
                    "sequence_timeout_ms": self.setting_int("keys.sequence_timeout_ms"),
                    "repeat_ms": self.setting_int("keys.repeat_ms"), "modes": MODES}));
            }
            "keys.conflicts" => {
                let all = reg.effective(&prefixes);
                let mut out = vec![];
                for ((c, k), (b, _)) in &all {
                    if c != "global"
                        && let Some((g, _)) = all.get(&("global".to_string(), k.clone()))
                    {
                        out.push(json!({"chord": k, "context": c, "action": b.action, "shadows_global": g.action}));
                    }
                }
                // What the saved bindings file or the config file asked for and did not get,
                // so a client can tell the person instead of the key silently doing nothing.
                let mut problems = file_problems;
                // The palette handles its favorite key before any binding in its context, so a
                // binding on the same chord there would never run.
                if let Some(chord) = favorite_key.as_deref() {
                    for ((c, k), (b, _)) in &all {
                        if c == "palette" && k == chord {
                            problems.push(json!({"source": "setting", "field": "palette.favorite_key",
                                "context": c, "chord": k, "message": format!(
                                    "the palette's favorite key takes this chord, so {} never runs there",
                                    b.action)}));
                        }
                    }
                }
                // The row-actions key is handled first, so it also beats a palette binding and,
                // if the chords are equal, the favorite key.
                if let Some(chord) = actions_key.as_deref() {
                    for ((c, k), (b, _)) in &all {
                        if c == "palette" && k == chord {
                            problems.push(json!({"source": "setting", "field": "palette.actions_key",
                                "context": c, "chord": k, "message": format!(
                                    "the palette's row-actions key takes this chord, so {} never runs there",
                                    b.action)}));
                        }
                    }
                    if favorite_key.as_deref() == Some(chord) {
                        problems.push(json!({"source": "setting", "field": "palette.actions_key",
                            "context": "palette", "chord": chord, "message":
                            "the row-actions key and the favorite key are the same chord, so the favorite key never runs"}));
                    }
                }
                problems.extend(reg.dropped.iter().map(|(c, k, why)| {
                    json!({"source": "keybindings", "context": c, "chord": k, "message": why})
                }));
                return Ok(json!({"conflicts": out, "problems": problems}));
            }
            "keys.bind" => {
                let chord = need()?;
                let (action, params, repeat) = match (a.action, a.command, &a.move_from) {
                    (None, None, Some(source)) => (
                        source.binding.action.clone(),
                        source.binding.params.clone(),
                        source.binding.repeat,
                    ),
                    (Some(_), Some(_), None) => {
                        return Err(err("invalid_params", "give action or command, not both"));
                    }
                    (_, _, Some(_)) => {
                        return Err(err("invalid_params", "give move without action or command"));
                    }
                    (None, Some(argv), None) => {
                        if argv.is_empty()
                            || argv.len() > MAX_ARGV
                            || argv.iter().any(|x| x.len() > 1024 || x.contains('\0'))
                        {
                            return Err(err(
                                "invalid_params",
                                "command is 1..=32 arguments of at most 1024 bytes each, without NUL",
                            ));
                        }
                        ("tab.create".to_string(), json!({"argv": argv}), a.repeat)
                    }
                    (Some(action), None, None) => (action, a.params, a.repeat),
                    (None, None, None) => return Err(err("invalid_params", "missing action")),
                };
                if !ACTIONS.iter().any(|x| x.name == action) {
                    return Err(err("not_found", format!("no action {action}")));
                }
                if key_refused(&action) {
                    return Err(err(
                        "denied",
                        format!(
                            "{action} cannot be bound to a key: it changes settings, approvals or access, which a person makes from Seyal itself; a key can open it but not run it with preset values"
                        ),
                    ));
                }
                if !params.is_null() && !params.is_object() {
                    return Err(err("invalid_params", "params must be an object"));
                }
                if params.to_string().len() > 4096 {
                    return Err(err("invalid_params", "params are limited to 4 KiB"));
                }
                if let Some(source) = a.move_from {
                    let moved = reg.move_binding(&context, &chord, source, &prefixes)?;
                    if !moved {
                        let mut reply = json!({"chord": chord, "context": context});
                        if let Some(why) = &reg.write_error {
                            reply["persisted"] = json!(false);
                            reply["persist_error"] = json!(why);
                        }
                        return Ok(reply);
                    }
                    json!({"chord": chord, "context": context})
                } else {
                    let new = Binding {
                        action,
                        params,
                        repeat,
                    };
                    if let Some(old) = reg.get(&context, &chord, &prefixes)
                        && old != new
                        && !a.replace
                    {
                        return Err(err(
                            "conflict",
                            format!(
                                "{chord} in {context} is already bound to {}; pass replace:true to take it",
                                old.action
                            ),
                        ));
                    }
                    if reg.user.len() >= MAX_USER
                        && !reg.user.contains_key(&(context.clone(), chord.clone()))
                    {
                        return Err(err("busy", "too many custom bindings"));
                    }
                    let shadows = (context != "global")
                        .then(|| reg.get("global", &chord, &prefixes))
                        .flatten()
                        .map(|b| b.action);
                    reg.presets.remove(&(context.clone(), chord.clone()));
                    reg.user.insert((context.clone(), chord.clone()), Some(new));
                    json!({"chord": chord, "context": context, "shadows_global": shadows})
                }
            }
            "keys.unbind" => {
                let chord = need()?;
                if !disable_default && reg.get(&context, &chord, &prefixes).is_none() {
                    return Err(err(
                        "not_found",
                        format!("{chord} is not bound in {context}"),
                    ));
                }
                let key = (context.clone(), chord.clone());
                let keep_removal = disable_default || reg.has_lower_binding(&key, &prefixes);
                if keep_removal && reg.user.len() >= MAX_USER && !reg.user.contains_key(&key) {
                    return Err(err("busy", "too many custom bindings"));
                }
                reg.presets.remove(&key);
                if keep_removal {
                    reg.user.insert((context.clone(), chord.clone()), None);
                } else {
                    reg.user.remove(&(context.clone(), chord.clone()));
                }
                json!({"chord": chord, "context": context})
            }
            _ => {
                // keys.reset
                match chord {
                    Some(chord) => {
                        reg.user.remove(&(context.clone(), chord.clone()));
                        reg.presets.remove(&(context.clone(), chord.clone()));
                        json!({"chord": chord, "context": context, "binding": reg.get(&context, &chord, &prefixes)})
                    }
                    None => {
                        reg.user.clear();
                        reg.presets.clear();
                        reg.dropped.clear();
                        json!({"reset": "all"})
                    }
                }
            }
        };
        let changed = reg.own() != before;
        reg.freeze_if_poisoned(self.st.keys.is_poisoned());
        // A move rolls back only when the store has not replaced the file. After the rename,
        // keep memory aligned with disk and report a durability error like other key changes.
        let saved = (!moving || reg.frozen.is_none()) && reg.save();
        if moving && !saved {
            (reg.user, reg.presets, reg.dropped) = before;
            return Err(err("write_failed", "could not save the shortcut move"));
        }
        let unsaved = reg.write_error.clone();
        drop(reg);
        if changed {
            self.emit("keys.changed", json!({"action": m}));
        }
        let mut out = out;
        if let (Some(why), Some(o)) = (unsaved, out.as_object_mut()) {
            o.insert("persisted".into(), false.into());
            o.insert("persist_error".into(), why.into());
        }
        Ok(out)
    }

    pub(crate) fn setting_int(&self, key: &str) -> i64 {
        self.settings
            .locked()
            .get(key)
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new action is judged by its policy alone: nothing here names these.
    #[test]
    fn a_new_action_is_refused_by_its_policy_not_by_name() {
        let judge = |name: &'static str, scope: &'static str, effect: Option<Effect>| {
            let spec = ActionSpec {
                name,
                description: "new",
                scope,
                params: "{}",
            };
            refused(
                &spec,
                effect.map(|effect| Policy {
                    effect,
                    ..Policy::dynamic(scope)
                }),
            )
        };
        assert!(judge("brand.trust", "control", Some(Effect::Authority)));
        assert!(judge("brand.wipe", "admin", Some(Effect::Destroy)));
        assert!(judge("settings.import", "control", Some(Effect::Mutate)));
        assert!(judge("brand.unrated", "control", None));
        assert!(!judge("settings.history", "read", Some(Effect::Observe)));
        assert!(!judge("brand.tidy", "control", Some(Effect::Mutate)));
    }

    #[test]
    fn sequences_are_bounded_and_each_step_is_safe() {
        assert_eq!(normalize("ctrl+k ctrl+c").unwrap(), "ctrl+k ctrl+c");
        assert!(normalize("ctrl+k ctrl+c alt+x cmd+d shift+f").is_err());
        // After a first step the next ones may be plain; the first step never is.
        assert_eq!(normalize("ctrl+k x").unwrap(), "ctrl+k x");
        assert!(normalize("x ctrl+k").is_err());
        assert!(normalize_in("global", "j").is_err());
        assert_eq!(normalize_in("focus", "J").unwrap(), "j");
        assert_eq!(
            parse_prefixes("Ctrl+A, ctrl+b,,ctrl+a").0,
            ["ctrl+a", "ctrl+b"]
        );
        assert_eq!(parse_prefixes("zzz").0, [DEFAULT_PREFIX]);
    }

    #[test]
    fn chords_normalise_and_reject_typing_keys() {
        assert_eq!(normalize("Shift+Ctrl+K").unwrap(), "ctrl+shift+k");
        assert_eq!(normalize("Command+Option+F5").unwrap(), "alt+cmd+f5");
        assert!(normalize("k").is_err());
        assert!(normalize("ctrl+nope").is_err());
        assert!(normalize("hyper+k").is_err());
        assert_eq!(normalize("f3").unwrap(), "f3");
    }

    /// A handoff that did not happen leaves the file alone unless a change was held back.
    #[cfg(feature = "runtime")]
    #[test]
    fn an_aborted_handoff_writes_bindings_only_when_one_was_held_back() {
        let d = crate::test_support::unique_dir("keys-thaw");
        let rt = Runtime::with_state(Some(d.join("layout.json")));
        let file = d.join("keybindings.json");
        let abort = || {
            rt.release_state_lock();
            rt.retake_state_lock();
        };
        abort();
        assert!(!file.exists(), "no bindings: no file appears");
        assert!(!d.join("usage.json").exists(), "no usage: no file appears");
        let bind = |chord: &str| {
            rt.call("keys.bind", json!({"chord": chord, "action": "pane.zoom"}))
                .unwrap();
        };
        bind("ctrl+g z");
        let edited = std::fs::read_to_string(&file)
            .unwrap()
            .replace("ctrl+g z", "ctrl+g y");
        std::fs::write(&file, &edited).unwrap();
        abort();
        abort();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        // A change accepted while handed off is written when the handoff does not happen.
        rt.release_state_lock();
        bind("ctrl+g x");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        rt.retake_state_lock();
        assert!(std::fs::read_to_string(&file).unwrap().contains("ctrl+g x"));
    }
}
