//! Validated settings. Every setting is declared once (key, type, default, description) so the CLI,
//! MCP and terminal settings UI all discover and validate the same way. Persisted as JSON.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};
use seyal_protocol::limits::SETTING_TEXT_BYTES;

use crate::runtime::{CallResult, Runtime, err, params};

#[derive(Clone, Copy)]
pub enum Kind {
    Bool,
    Int(i64, i64),
    Text,
    Color,
    ColorPalette,
    Choice(&'static [&'static str]),
}

pub struct Def {
    pub key: &'static str,
    pub kind: Kind,
    pub default: fn() -> Value,
    pub description: &'static str,
}

/// Settings only a person may change: the MCP grant; the two that let Seyal contact a host on its
/// own (the update check and where it asks); and every `timeline.*` key, because each changes
/// what is recorded or how long it is kept (turning snapshots on exposes past screens, turning
/// anything off or shrinking the age erases records); and every `packs.<id>` key, because a pack
/// is a group of actions only a person may switch (on or off). A caller without `approve` cannot
/// set or reset them.
pub(crate) const CONSENT_KEYS: [&str; 23] = [
    "runs.enabled",
    "runs.save_text",
    "runs.git_evidence",
    "runs.max_age_days",
    "runs.max_records",
    "runs.max_bytes",
    "mcp.grant",
    "agents.approval_rules",
    "update.auto_check",
    "update.release_source",
    "timeline.states",
    "timeline.snapshots",
    "timeline.scope",
    "timeline.snapshot_interval_secs",
    "timeline.pane_bytes",
    "timeline.total_bytes",
    "timeline.max_age_mins",
    "packs.review",
    "packs.remote",
    "packs.plugins",
    "packs.teamwork",
    "packs.automation",
    "packs.browser",
];

pub(crate) fn is_consent_key(key: &str) -> bool {
    CONSENT_KEYS.contains(&key)
}

/// Checks the caller before changing a protected setting.
fn require_setting_write(key: &str) -> Result<(), crate::proto::ErrorBody> {
    let caller = crate::access::current();
    if matches!(key, "agents.min_pane_columns" | "agents.min_pane_lines")
        && !crate::access::acts_for_person(&caller)
    {
        return Err(err("denied", format!("only a person may change {key}")));
    }
    if CONSENT_KEYS.contains(&key) && !caller.has("approve") {
        return Err(err(
            "denied",
            format!("{key} is the user's opt-in; changing it needs scope approve"),
        ));
    }
    Ok(())
}

mod defs;
pub use defs::DEFS;

/// Settings an older build had, that no longer exist. A config file or store that still sets one
/// loads without a problem; the value is dropped.
pub const RETIRED: &[&str] = &["palette.keep_advanced"];

/// Whether a setting is about how one client looks and feels (it may differ per client) or
/// about the shared session (it is the same for everyone).
pub fn scope_of(key: &str) -> &'static str {
    if key.starts_with("ui.")
        || key.starts_with("term.font_")
        || key.starts_with("term.theme")
        || key.starts_with("term.cursor_")
        || matches!(
            key,
            "term.line_height"
                | "term.copy_on_release"
                | "term.option_as_alt"
                | "term.reduced_motion"
                | "term.animations"
                | "term.focus_follows_pointer"
                | "term.bell"
        )
    {
        "client"
    } else {
        "shared"
    }
}

/// Most entries `palette.favorites` may hold.
pub const PALETTE_FAVORITES_MAX: usize = 20;

/// Most clients and settings per client that keep their own values.
pub(crate) const MAX_CLIENTS: usize = 32;

pub(crate) fn is_rgb_hex(value: &str) -> bool {
    value
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub(crate) fn validate(d: &Def, v: &Value) -> Result<(), String> {
    if d.key == "keys.prefix"
        && let Some(text) = v.as_str()
    {
        let (ok, bad) = crate::workspace::keys::parse_prefixes(text);
        if !bad.is_empty() || (ok.len() == 1 && text.trim().is_empty()) {
            return Err(format!("keys.prefix: {}", bad.join("; ")));
        }
    }
    if d.key == "env.refused_names"
        && let Some(text) = v.as_str()
    {
        let (ok, bad) = crate::childenv::parse_refused_extra(text);
        if let Some(b) = bad.first() {
            return Err(format!(
                "env.refused_names: {b:?} is not a variable name (letters, digits and _, not starting with a digit, optionally ending in *)"
            ));
        }
        if ok.len() > crate::childenv::MAX_EXTRA_REFUSED {
            return Err(format!(
                "env.refused_names: at most {} entries",
                crate::childenv::MAX_EXTRA_REFUSED
            ));
        }
    }
    if d.key == "palette.favorites"
        && let Some(text) = v.as_str()
    {
        let ids: Vec<&str> = text
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect();
        if ids.len() > PALETTE_FAVORITES_MAX {
            return Err(format!(
                "palette.favorites: at most {PALETTE_FAVORITES_MAX} entries"
            ));
        }
        if let Some(bad) = ids
            .iter()
            .find(|id| id.len() > 160 || id.chars().any(char::is_control))
        {
            return Err(format!("palette.favorites: {bad:?} is not an action id"));
        }
    }
    if matches!(d.key, "palette.favorite_key" | "palette.actions_key")
        && let Some(text) = v
            .as_str()
            .filter(|t| !(d.key == "palette.actions_key" && t.is_empty()))
    {
        let key = d.key;
        let modified = |c: &str| ["ctrl+", "alt+", "cmd+"].iter().any(|m| c.contains(m));
        match crate::workspace::keys::normalize_in("global", text) {
            // A plain key (Enter, Esc, an arrow) would take over the palette's own keys.
            Ok(chord) if !chord.contains(' ') && !modified(&chord) => {
                return Err(format!("{key}: the chord needs ctrl, alt or cmd"));
            }
            Ok(chord) if chord == text && !chord.contains(' ') => {}
            Ok(chord) if !chord.contains(' ') => {
                return Err(format!("{key}: write it as {chord}"));
            }
            Ok(_) => return Err(format!("{key}: one chord, not a sequence")),
            Err(e) => return Err(format!("{key}: {e}")),
        }
    }
    match d.kind {
        Kind::Color if v.as_str().is_some_and(|s| s.is_empty() || is_rgb_hex(s)) => Ok(()),
        Kind::Color => Err(format!("{} must be #RRGGBB or empty", d.key)),
        Kind::ColorPalette
            if v.as_str().is_some_and(|s| {
                s.len() <= 64
                    && s.split(',').count() == 4
                    && s.split(',').all(|c| is_rgb_hex(c.trim()))
            }) =>
        {
            Ok(())
        }
        Kind::ColorPalette => Err(format!(
            "{} must be four comma-separated #RRGGBB colours",
            d.key
        )),
        Kind::Bool if v.is_boolean() => Ok(()),
        Kind::Int(lo, hi) => match v.as_i64() {
            Some(n) if (lo..=hi).contains(&n) => Ok(()),
            _ => Err(format!("{} must be an integer in {lo}..={hi}", d.key)),
        },
        Kind::Text
            if v.as_str()
                .is_some_and(|s| s.len() <= SETTING_TEXT_BYTES && !s.contains('\0')) =>
        {
            Ok(())
        }
        Kind::Choice(c) if v.as_str().is_some_and(|s| c.contains(&s)) => Ok(()),
        Kind::Choice(c) => Err(format!("{} must be one of {c:?}", d.key)),
        Kind::Bool => Err(format!("{} must be true or false", d.key)),
        Kind::Text => Err(format!(
            "{} must be text without NUL (max {SETTING_TEXT_BYTES} bytes)",
            d.key
        )),
    }
}

#[derive(Default)]
pub struct Settings {
    pub values: BTreeMap<String, Value>,
    pub file: Option<PathBuf>,
    /// Values a client set for itself (client-scoped settings only); not persisted.
    pub per_client: BTreeMap<String, BTreeMap<String, Value>>,
    pub store: crate::store_schema::StoreStatus,
    /// Counts changes not yet written; shared with the runtime's writer (`store_writer`).
    pub(crate) dirty: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// What a person approved for each consent key, and what they declined (`consent.rs`).
    pub(crate) consent: crate::consent::Consent,
    /// Values an administrator's device policy forces (`device_policy`). They override what is
    /// stored without changing it, so removing the policy restores the person's own values.
    pub(crate) locks: BTreeMap<String, Value>,
}

/// On-disk schema of settings.json (0 was the bare map).
pub const STORE_SCHEMA: u32 = 1;

fn path_exists_or_unreadable(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

impl Settings {
    /// Load a settings store, treating any durable store file as an existing installation.
    pub fn load(file: Option<PathBuf>) -> Settings {
        let existing = file.as_ref().is_some_and(|f| path_exists_or_unreadable(f));
        Self::load_for_install(file, existing)
    }

    /// Loads settings using evidence captured before startup may create state files.
    pub(crate) fn load_for_install(file: Option<PathBuf>, existing_install: bool) -> Settings {
        let mut s = Settings {
            values: BTreeMap::new(),
            file,
            per_client: BTreeMap::new(),
            store: Default::default(),
            dirty: Default::default(),
            consent: Default::default(),
            locks: BTreeMap::new(),
        };
        let mut loaded: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(f) = &s.file {
            let (payload, st) = crate::store_schema::open_as::<BTreeMap<String, Value>>(
                f,
                STORE_SCHEMA,
                &|_, p| Some(p),
            );
            s.store = st;
            loaded = payload.unwrap_or_default();
        }
        let record = loaded.remove(crate::consent::STORE_KEY);
        let had_store = existing_install
            || s.file
                .as_ref()
                .is_some_and(|f| path_exists_or_unreadable(f))
            || record.is_some();
        // Unknown or invalid stored values are dropped, never trusted.
        for (k, v) in loaded {
            if DEFS
                .iter()
                .find(|d| d.key == k)
                .is_some_and(|d| validate(d, &v).is_ok())
            {
                s.values.insert(k, v);
            }
        }
        // The approved record comes from the store alone, never from the config file: a
        // missing or damaged store means the defaults, and the file is held against them. A
        // store from before the record existed (it holds values, no record) adopts the
        // consent values it already stores, once.
        s.consent = match record {
            Some(c) => crate::consent::Consent::from_store(&c, had_store),
            None => crate::consent::Consent::adopting(&s.values, had_store),
        };
        // Consent is the effective value when an older store had no explicit setting. Pin it
        // in the shared value map so `get` and runtime authorization cannot fall through to a
        // newer default after restart.
        if let Some(v) = s.consent.approved.get("mcp.grant") {
            s.values.insert("mcp.grant".into(), v.clone());
        }
        let stored = s.consent.opt_in.clone();
        s.renew_opt_in();
        // An id made here has to reach the store, or the next start would make another.
        s.consent.unsaved |= s.consent.opt_in.is_some() && s.consent.opt_in != stored;
        s
    }

    /// The value a client sees and where it comes from.
    pub fn get_for(&self, key: &str, client: Option<&str>) -> Option<(Value, &'static str)> {
        let d = DEFS.iter().find(|d| d.key == key)?;
        if let Some(v) = self.locks.get(key) {
            return Some((v.clone(), "policy"));
        }
        if let Some(v) = client
            .and_then(|c| self.per_client.get(c))
            .and_then(|m| m.get(key))
        {
            return Some((v.clone(), "client"));
        }
        Some(
            match self.values.get(key).or_else(|| {
                if key == "mcp.grant" {
                    self.consent.approved.get(key)
                } else {
                    None
                }
            }) {
                Some(v) => (v.clone(), "shared"),
                None => ((d.default)(), "default"),
            },
        )
    }

    /// Installs the device policy's forced values (once, at construction).
    pub(crate) fn install_locks(&mut self, locks: BTreeMap<String, Value>) {
        if locks.is_empty() {
            return;
        }
        self.locks = locks;
        self.renew_opt_in();
    }

    /// An integer setting, kept within the range its definition allows; None for a key that is
    /// not an integer setting.
    pub(crate) fn int(&self, key: &str) -> Option<i64> {
        let d = DEFS.iter().find(|d| d.key == key)?;
        let Kind::Int(lo, hi) = d.kind else {
            return None;
        };
        let v = self.get(key)?.as_i64().or_else(|| (d.default)().as_i64())?;
        Some(v.clamp(lo, hi))
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        let d = DEFS.iter().find(|d| d.key == key)?;
        if let Some(v) = self.locks.get(key) {
            return Some(v.clone());
        }
        Some(
            self.values
                .get(key)
                .cloned()
                .or_else(|| {
                    if key == "mcp.grant" {
                        self.consent.approved.get(key).cloned()
                    } else {
                        None
                    }
                })
                .unwrap_or_else(d.default),
        )
    }

    /// Records a change for the writer and returns its number (`Runtime::flush_settings` writes
    /// the file outside this lock and returns when a write covers it); a failed write is kept in
    /// `store.write_error` (see `core.health`) and the value stays in memory. 0 when nothing
    /// will be written: no file, or the store is frozen (the change is noted as dropped).
    pub(crate) fn save(&mut self) -> u64 {
        if self.file.is_none() {
            return 0;
        }
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return 0;
        }
        self.dirty.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// The copy step of a write, called under the lock (see `Store::snapshot`).
    pub(crate) fn snapshot(&mut self) -> crate::store_writer::Snap {
        use crate::store_writer::Snap;
        let seq = self.dirty.load(std::sync::atomic::Ordering::SeqCst);
        let Some(f) = self.file.clone() else {
            return Snap::Skip { seq };
        };
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return Snap::Skip { seq };
        }
        let mut stored = self.values.clone();
        if self.consent.initialised {
            stored.insert(
                crate::consent::STORE_KEY.to_owned(),
                self.consent.to_store(),
            );
        }
        match crate::store_schema::encode(STORE_SCHEMA, &stored) {
            Ok(bytes) => Snap::Write {
                seq,
                file: f,
                bytes,
            },
            Err(e) => Snap::Fail(e),
        }
    }
}

#[derive(Deserialize)]
struct Key {
    key: String,
    client: Option<String>,
    /// Adds the row's `presentation` object.
    #[serde(default)]
    presentation: bool,
}
#[derive(Deserialize)]
struct Set {
    key: String,
    value: Value,
    client: Option<String>,
    #[serde(default)]
    config: bool,
    /// Needed to turn a pack off while it holds live objects (running jobs, open browsers).
    #[serde(default)]
    confirm: bool,
}
#[derive(Deserialize, Default)]
struct Query {
    query: Option<String>,
    /// Matches the key's first part (`ui`, `term`, `timeline`), not `presentation.section`, which
    /// is the window's section.
    section: Option<String>,
    scope: Option<String>,
    #[serde(default)]
    changed: bool,
    client: Option<String>,
    /// Adds each row's `presentation` object (the window's section, label, help and control).
    #[serde(default)]
    presentation: bool,
    #[serde(default)]
    /// Skip this many matching rows, then return at most `limit`. There is no total or cursor:
    /// a page shorter than `limit` is the last. Not needed for size (the whole presented list is
    /// about 75 KB, well inside a listing reply).
    offset: usize,
    limit: Option<usize>,
}
#[derive(Deserialize, Default)]
struct Reset {
    key: Option<String>,
    section: Option<String>,
    #[serde(default)]
    all: bool,
    client: Option<String>,
    #[serde(default)]
    config: bool,
    #[serde(default)]
    confirm: bool,
}

pub(crate) fn client_ok(c: &str) -> bool {
    !c.is_empty() && c.len() <= 64 && !c.chars().any(char::is_control)
}

fn row(d: &Def, s: &Settings, client: Option<&str>, presentation: bool) -> Value {
    let (value, source) = s.get_for(d.key, client).unwrap_or((json!(null), "default"));
    let section = d.key.split('.').next().unwrap_or("");
    let mut v = json!({"key": d.key, "value": value, "default": (d.default)(), "description": d.description,
        "section": section, "scope": scope_of(d.key), "source": source, "portable": scope_of(d.key) == "client",
        "changed": value != (d.default)(), "deep_link": format!("settings:{}", d.key),
        "type": match d.kind { Kind::Bool => json!("bool"), Kind::Int(a, b) => json!({"int": [a, b]}), Kind::Text | Kind::Color | Kind::ColorPalette => json!("text"), Kind::Choice(c) => json!({"choice": c}) }});
    v["allowed"] = json!(allowed_text(d));
    v["example"] = json!(example_toml(d));
    if presentation {
        v["presentation"] = crate::settings_meta::presentation(d);
    }
    v
}

/// What a setting accepts, in a sentence an agent or a person can read without the code.
fn allowed_text(d: &Def) -> String {
    match d.kind {
        Kind::Bool => "true or false".to_owned(),
        Kind::Int(lo, hi) => format!("a whole number from {lo} to {hi}"),
        Kind::Choice(c) => format!("one of: {}", c.join(", ")),
        Kind::Color => "a colour as #RRGGBB, or empty for the default".to_owned(),
        Kind::ColorPalette => "four colours as #RRGGBB, separated by commas".to_owned(),
        Kind::Text => "text (see the description for its format)".to_owned(),
    }
}

/// A line of the config file that sets the key, valid for its type: a choice or switch shows a
/// value other than the default, so the example also shows what else is allowed.
fn example_toml(d: &Def) -> String {
    let default = (d.default)();
    let value = match d.kind {
        Kind::Bool => json!(!default.as_bool().unwrap_or(false)),
        Kind::Choice(c) => json!(c.iter().find(|v| default != **v).or(c.first()).copied()),
        Kind::Color if default == "" => json!("#2f6bff"),
        _ => default,
    };
    let (table, name) = d.key.split_once('.').unwrap_or(("", d.key));
    // JSON text of a string, number or bool is valid TOML; no setting holds anything else.
    format!("[{table}]\n{name} = {value}")
}

/// The row without its presentation, which reads the machine (shells, sounds, browsers) and so
/// is added after the settings lock is released and only for the rows a reply returns.
fn bare_row(d: &Def, s: &Settings, client: Option<&str>) -> Value {
    row(d, s, client, false)
}

/// A setting's value as a read shows it: a string that matches a secret rule (the key names a
/// secret, or the text looks like a credential) is masked. No setting is meant to hold one; this
/// keeps a pasted credential from being read back through `settings.get` or `config.print`.
pub(crate) fn shown_value(key: &str, v: Value) -> Value {
    match v {
        Value::String(s) if !s.is_empty() && crate::redact::is_secret_key(key) => {
            Value::String("[redacted]".into())
        }
        Value::String(s) => Value::String(crate::redact::scrub(&s, &[])),
        other => other,
    }
}

fn self_get(st: &Settings, key: &str) -> Value {
    st.get(key).unwrap_or(Value::Null)
}

pub(crate) fn portable_key<'a>(
    key: &'a str,
    client: Option<&str>,
) -> Result<(&'a str, &'a str), crate::proto::ErrorBody> {
    if client.is_some() || scope_of(key) != "client" {
        return Err(err(
            "invalid_params",
            "config:true saves a visual setting for all clients; omit client",
        ));
    }
    key.split_once('.')
        .ok_or_else(|| err("invalid_params", "expected a setting with a TOML section"))
}

impl Runtime {
    /// For `privacy.delete {what:["settings"]}`, which resets every stored value: each consent
    /// key with a stored value is checked as `settings.reset` would, before anything is deleted.
    pub(crate) fn require_consent_for_stored_settings(
        &self,
    ) -> Result<(), crate::proto::ErrorBody> {
        let stored: Vec<String> = self.settings.locked().values.keys().cloned().collect();
        stored.iter().try_for_each(|k| require_setting_write(k))
    }

    /// Validates a stored value against the current setting definition and caller authority.
    pub(crate) fn check_setting_value(
        &self,
        definition: &Def,
        value: &Value,
    ) -> Result<(), crate::proto::ErrorBody> {
        validate(definition, value).map_err(|why| err("invalid_params", why))?;
        require_setting_write(definition.key)?;
        if let Some(refusal) = self.device_policy.refusal(definition.key, definition.key) {
            return Err(refusal);
        }
        Ok(())
    }

    pub(crate) fn settings_call(
        self: &Arc<Self>,
        method: &str,
        p: Value,
        file_origin: Option<crate::runtime::scripting::ConfigSource>,
    ) -> CallResult {
        match method {
            "settings.list" => {
                let q: Query = params(p)?;
                if let Some(c) = &q.client
                    && !client_ok(c)
                {
                    return Err(err(
                        "invalid_params",
                        "client is 1..64 characters without controls",
                    ));
                }
                if q.scope
                    .as_deref()
                    .is_some_and(|s| !matches!(s, "client" | "shared"))
                {
                    return Err(err("invalid_params", "scope is client or shared"));
                }
                let s = self.settings.locked();
                let mut rows: Vec<(usize, Value, &'static Def)> = DEFS
                    .iter()
                    .filter(|d| {
                        q.section
                            .as_deref()
                            .is_none_or(|x| d.key.split('.').next() == Some(x))
                    })
                    .filter(|d| q.scope.as_deref().is_none_or(|x| scope_of(d.key) == x))
                    .filter_map(|d| {
                        let query = q.query.as_deref().unwrap_or("");
                        let (label, help) = crate::settings_meta::search_text(d);
                        // Free text matches only as words or substrings: a loose
                        // letters-in-order match on a long sentence finds almost everything.
                        // Colour and color are one word, as are their derived forms.
                        let fold = |s: &str| s.to_lowercase().replace("colour", "color");
                        let query = fold(query);
                        let strict = |text: &str, bonus: usize| {
                            crate::schema::rank(&fold(text), &query)
                                .filter(|r| *r < 1000)
                                .map(|r| r + bonus)
                        };
                        let rank = strict(d.key, 0)
                            .or_else(|| strict(&label, 5))
                            .or_else(|| strict(help, 20))
                            .or_else(|| strict(d.description, 20))?;
                        let v = bare_row(d, &s, q.client.as_deref());
                        (!q.changed || v["changed"] == true).then_some((rank, v, d))
                    })
                    .collect();
                drop(s);
                if q.query.is_some() {
                    rows.sort_by_key(|r| r.0);
                }
                Ok(json!(
                    rows.into_iter()
                        .skip(q.offset)
                        .take(q.limit.unwrap_or(usize::MAX))
                        .map(|(_, mut v, d)| {
                            if q.presentation {
                                v["presentation"] = crate::settings_meta::presentation(d);
                            }
                            v
                        })
                        .collect::<Vec<_>>()
                ))
            }
            "font.resolve" => {
                // One answer for "which font does the terminal use": the user's own setting wins,
                // then the terminal config they already use (Ghostty), then documented defaults.
                let st = self.settings.locked();
                let explicit = |k: &str| st.values.get(k).cloned();
                let list = |v: &str| -> Vec<String> {
                    v.split(',')
                        .map(|x| x.trim().trim_matches('"').to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                };
                let cfg = crate::system_theme::ghostty_font_settings();
                let (families, family_source) = match explicit("term.font_family")
                    .and_then(|v| v.as_str().map(str::to_owned))
                {
                    Some(f) if !f.trim().is_empty() && f != "monospace" && f != "auto" => {
                        (list(&f), "settings")
                    }
                    _ if !cfg.families.is_empty() => (cfg.families.clone(), "terminal-config"),
                    _ => (vec![], "default"),
                };
                let mut fallbacks =
                    list(self_get(&st, "term.font_fallbacks").as_str().unwrap_or(""));
                // `term.font_fallback`: one more family, after the chain.
                for extra in list(self_get(&st, "term.font_fallback").as_str().unwrap_or("")) {
                    if !fallbacks.contains(&extra) {
                        fallbacks.push(extra);
                    }
                }
                let (size, size_source) = match explicit("term.font_size").and_then(|v| v.as_f64())
                {
                    Some(n) => (n, "settings"),
                    None => match cfg.size {
                        Some(n) => (n as f64, "terminal-config"),
                        None => (
                            self_get(&st, "term.font_size").as_f64().unwrap_or(14.0),
                            "default",
                        ),
                    },
                };
                Ok(
                    json!({"families": families, "fallbacks": fallbacks, "size": size,
                    "adjust_cell_height": cfg.adjust_cell_height, "thicken": cfg.font_thicken,
                    "source": {"family": family_source, "size": size_source}}),
                )
            }
            "settings.get" => {
                let a: Key = params(p)?;
                let s = self.settings.locked();
                let d = DEFS
                    .iter()
                    .find(|d| d.key == a.key)
                    .ok_or_else(|| err("not_found", format!("no setting {}", a.key)))?;
                let mut v = bare_row(d, &s, a.client.as_deref());
                drop(s);
                if a.presentation {
                    v["presentation"] = crate::settings_meta::presentation(d);
                }
                v["key"] = json!(a.key);
                v["value"] = shown_value(&a.key, v["value"].take());
                Ok(v)
            }
            "settings.set" => {
                let a: Set = params(p)?;
                let d = DEFS
                    .iter()
                    .find(|d| d.key == a.key)
                    .ok_or_else(|| err("not_found", format!("no setting {}", a.key)))?;
                self.check_setting_value(d, &a.value)?;
                if let Some(new) = a.value.as_str() {
                    self.pack_switch_allowed(d.key, new, a.confirm)?;
                }
                let _config_gate = a.config.then(crate::userconfig_edit::gate);
                let (changed, seq) = {
                    let mut s = self.settings.locked();
                    crate::runtime::refuse_if_handed_off(&s.store.frozen)?;
                    if a.config {
                        // Portable settings are global. Keep the settings lock through the edit
                        // so handoff cannot freeze the store before the live value is applied.
                        let (section, key) = portable_key(d.key, a.client.as_deref())?;
                        self.edit_toml(
                            section,
                            &[(key, Some(crate::userconfig_edit::setting_value(&a.value)?))],
                        )?;
                    }
                    match &a.client {
                        Some(c) => {
                            if scope_of(d.key) != "client" {
                                return Err(err(
                                    "invalid_params",
                                    format!(
                                        "{} is shared by every client; omit client to change it",
                                        d.key
                                    ),
                                ));
                            }
                            if !client_ok(c) {
                                return Err(err(
                                    "invalid_params",
                                    "client is 1..64 characters without controls",
                                ));
                            }
                            if !s.per_client.contains_key(c) && s.per_client.len() >= MAX_CLIENTS {
                                return Err(err(
                                    "busy",
                                    "too many clients with their own settings",
                                ));
                            }
                            let old = s
                                .per_client
                                .entry(c.clone())
                                .or_default()
                                .insert(a.key.clone(), a.value.clone());
                            (old.as_ref() != Some(&a.value), 0)
                        }
                        None => {
                            let old = s.values.insert(a.key.clone(), a.value.clone());
                            if !a.config {
                                let mut sources = self.sx.config_keys.locked();
                                if let Some(origin) = file_origin {
                                    sources.insert(a.key.clone(), origin);
                                } else if let Some(entry) = sources.get_mut(&a.key) {
                                    entry.active = false;
                                }
                            }
                            // A person's own change is the new approved value.
                            s.consent.approve(d.key, &a.value);
                            s.renew_opt_in();
                            (old.as_ref() != Some(&a.value), s.save())
                        }
                    }
                };
                // The reply follows a write that covers this change (see `store_writer`).
                self.acknowledge_settings(seq)?;
                if changed {
                    self.agent_wait.publish_all();
                    self.emit(
                        "settings.changed",
                        json!({"key": a.key, "value": a.value, "scope": scope_of(&a.key), "client": a.client}),
                    );
                }
                if changed && a.client.is_none() {
                    self.pack_setting_changed(&a.key);
                }
                if is_consent_key(&a.key) {
                    self.consent_settle();
                }
                // Turning the opt-in off stops what opted-in adapters started, now (F09).
                if a.key == "mcp.grant" {
                    self.opt_in_changed();
                }
                Ok(Value::Null)
            }
            "settings.reset" => {
                let a: Reset = params(p)?;
                let keys: Vec<&'static str> = match (&a.key, &a.section, a.all) {
                    (Some(k), None, false) => vec![
                        DEFS.iter()
                            .find(|d| d.key == *k)
                            .ok_or_else(|| err("not_found", format!("no setting {k}")))?
                            .key,
                    ],
                    (None, Some(sec), false) => {
                        let v: Vec<_> = DEFS
                            .iter()
                            .filter(|d| d.key.split('.').next() == Some(sec.as_str()))
                            // Resetting one section keeps the recorded zoom base: the
                            // interface must not shrink while the terminal font stays large.
                            .filter(|d| d.key != "ui.zoom_base_font")
                            .map(|d| d.key)
                            .collect();
                        if v.is_empty() {
                            return Err(err("not_found", format!("no settings section {sec}")));
                        }
                        v
                    }
                    (None, None, true) => DEFS.iter().map(|d| d.key).collect(),
                    _ => {
                        return Err(err(
                            "invalid_params",
                            "give exactly one of key, section or all",
                        ));
                    }
                };
                for k in &keys {
                    require_setting_write(k)?;
                }
                // A named key that the device policy locks is refused; a section or `all` leaves
                // the locked keys alone (their stored values stay, the lock still applies).
                let keys: Vec<&'static str> = if a.key.is_some() {
                    if let Some(e) = keys.iter().find_map(|k| self.device_policy.refusal(k, k)) {
                        return Err(e);
                    }
                    keys
                } else {
                    keys.into_iter()
                        .filter(|k| self.device_policy.lock(k).is_none())
                        .collect()
                };
                for k in &keys {
                    if let Some(d) = DEFS.iter().find(|d| d.key == *k) {
                        self.pack_switch_allowed(
                            k,
                            (d.default)().as_str().unwrap_or(""),
                            a.confirm,
                        )?;
                    }
                }
                if keys.len() > 1 && !a.confirm {
                    return Err(err(
                        "confirmation_required",
                        format!(
                            "this resets {} settings; repeat with confirm:true",
                            keys.len()
                        ),
                    ));
                }
                let _config_gate = if a.config {
                    let [full_key] = keys.as_slice() else {
                        return Err(err(
                            "invalid_params",
                            "config:true resets one visual setting at a time",
                        ));
                    };
                    let (section, key) = portable_key(full_key, a.client.as_deref())?;
                    let gate = crate::userconfig_edit::gate();
                    crate::runtime::refuse_if_handed_off(&self.settings.locked().store.frozen)?;
                    self.edit_toml(section, &[(key, None)])?;
                    Some(gate)
                } else {
                    None
                };
                let mut changed = vec![];
                let seq = {
                    let mut s = self.settings.locked();
                    crate::runtime::refuse_if_handed_off(&s.store.frozen)?;
                    let mcp_grant_before = keys
                        .contains(&"mcp.grant")
                        .then(|| s.get_for("mcp.grant", None).map(|(value, _)| value));
                    for k in &keys {
                        match &a.client {
                            Some(c) => {
                                if let Some(m) = s.per_client.get_mut(c)
                                    && m.remove(*k).is_some()
                                {
                                    changed.push(*k);
                                }
                            }
                            None => {
                                if let Some(entry) = self.sx.config_keys.locked().get_mut(*k) {
                                    entry.active = false;
                                }
                                if s.values.remove(*k).is_some() {
                                    changed.push(*k);
                                }
                                if let Some(d) = DEFS.iter().find(|d| d.key == *k) {
                                    s.consent.approve(k, &(d.default)());
                                }
                            }
                        }
                    }
                    if let Some(before) = mcp_grant_before
                        && before != s.get_for("mcp.grant", None).map(|(value, _)| value)
                        && !changed.contains(&"mcp.grant")
                    {
                        changed.push("mcp.grant");
                    }
                    s.renew_opt_in();
                    if a.client.is_none() { s.save() } else { 0 }
                };
                self.acknowledge_settings(seq)?;
                for k in &changed {
                    self.agent_wait.publish_all();
                    self.emit(
                        "settings.changed",
                        json!({"key": k, "reset": true, "client": a.client}),
                    );
                }
                for k in &changed {
                    self.pack_setting_changed(k);
                }
                if keys.iter().any(|k| is_consent_key(k)) {
                    self.consent_settle();
                }
                if keys.contains(&"mcp.grant") {
                    self.opt_in_changed();
                }
                Ok(json!({"reset": keys}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
