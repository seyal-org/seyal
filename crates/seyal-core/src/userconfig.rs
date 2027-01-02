//! The user's config file: one documented TOML file (`$SEYAL_CONFIG`, else
//! `~/.config/seyal/config.toml`) that is just another source for the settings registry.
//! `settings::DEFS` stays the single list of settings; this module only finds the file, parses it
//! with line and field errors, and maps `[keys]` onto key bindings. Applying it is
//! `config.reload` (runtime::scripting), so precedence is defaults < config file < runtime `settings.set`.
//! A mistake never stops startup: each bad entry becomes an issue and its default stays.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use toml::de::{DeTable, DeValue};

use crate::{
    settings::{DEFS, Kind, RETIRED, validate},
    workspace::config::{FileKey, MAX_BYTES, Parsed, Problem, VERSION},
    workspace::keys::normalize_in,
};

/// The config file location: `$SEYAL_CONFIG`, else `$XDG_CONFIG_HOME` or `~/.config` + `seyal/config.toml`.
pub fn path() -> Option<PathBuf> {
    configured_path().filter(|path| check_channel_path(path).is_ok())
}

pub(crate) fn check_configured_channel() -> Result<(), crate::proto::ErrorBody> {
    configured_path()
        .as_deref()
        .map_or(Ok(()), check_channel_path)
}

fn configured_path() -> Option<PathBuf> {
    path_from(
        std::env::var_os("SEYAL_CONFIG"),
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

fn path_from(
    explicit: Option<std::ffi::OsString>,
    xdg: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let abs = |v: Option<std::ffi::OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(p) = abs(explicit) {
        return Some(p);
    }
    let base = abs(xdg).or_else(|| abs(home).map(|h| h.join(".config")))?;
    Some(base.join(seyal_client::channel::DIR).join("config.toml"))
}

/// Protect the other apps' managed configuration directories, including through symlinks.
pub(crate) fn check_channel_path(path: &Path) -> Result<(), crate::proto::ErrorBody> {
    let resolved = seyal_client::channel::resolve_profile_path(path).map_err(|error| {
        crate::proto::ErrorBody::new(
            "invalid_config_path",
            format!("{}: {error}", path.display()),
        )
    })?;
    let spelled = std::path::absolute(path).map_err(|error| {
        crate::proto::ErrorBody::new(
            "invalid_config_path",
            format!("{}: {error}", path.display()),
        )
    })?;
    let roots = [
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")),
    ];
    for base in roots
        .into_iter()
        .flatten()
        .filter(|path| path.is_absolute())
    {
        for channel in ["seyal", "seyal-beta", "seyal-dev"] {
            let root = base.join(channel);
            if channel != seyal_client::channel::DIR
                && [&resolved, &spelled]
                    .into_iter()
                    .any(|path| seyal_client::channel::profile_contains(path, &root))
            {
                return Err(crate::proto::ErrorBody::new(
                    "foreign_channel",
                    format!(
                        "{} belongs to {channel}; choose a separate config file for this Seyal channel",
                        path.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

pub fn is_toml(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()) == Some("toml")
}

/// The parameters of "next pane" and "previous pane": one source for the built-in keys and the
/// keys read from a file, in either format. Focus goes round at the edge. (The names of the config
/// file keep the parameters they had in 1.0.0; the window adds `wrap` to any `pane.cycle` key when
/// it runs.)
pub(crate) const PANE_NEXT: &str = r#"{"direction":"next","wrap":true}"#;
pub(crate) const PANE_PREVIOUS: &str = r#"{"direction":"previous","wrap":true}"#;

/// Short names for the bindings people change most. Any registered action id also works.
pub const KEY_NAMES: &[(&str, &str, &str)] = &[
    ("new_tab", "tab.create", "{}"),
    ("next_tab", "tab.navigate", r#"{"direction":"next"}"#),
    (
        "previous_tab",
        "tab.navigate",
        r#"{"direction":"previous"}"#,
    ),
    ("split_right", "pane.split", r#"{"dir":"right"}"#),
    ("split_down", "pane.split", r#"{"dir":"down"}"#),
    ("close_pane", "pane.close", "{}"),
    ("zoom_pane", "pane.zoom_toggle", "{}"),
    ("balance_panes", "pane.balance", "{}"),
    ("next_pane", "pane.cycle", r#"{"direction":"next"}"#),
    (
        "focus_left",
        "pane.focus_directional",
        r#"{"direction":"left"}"#,
    ),
    (
        "focus_right",
        "pane.focus_directional",
        r#"{"direction":"right"}"#,
    ),
    (
        "focus_up",
        "pane.focus_directional",
        r#"{"direction":"up"}"#,
    ),
    (
        "focus_down",
        "pane.focus_directional",
        r#"{"direction":"down"}"#,
    ),
];

pub(crate) fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
        + 1
}

pub(crate) fn problem(
    line: usize,
    field: impl Into<String>,
    message: impl Into<String>,
) -> Problem {
    Problem {
        line,
        field: field.into(),
        message: message.into(),
    }
}

fn to_json(v: &DeValue<'_>) -> Result<Value, &'static str> {
    Ok(match v {
        DeValue::String(s) => Value::String(s.as_ref().to_string()),
        DeValue::Integer(i) => {
            json!(i64::from_str_radix(i.as_str(), i.radix()).map_err(|_| "integer out of range")?)
        }
        DeValue::Boolean(b) => json!(b),
        _ => return Err("expected a string, integer or true/false"),
    })
}

/// Flattens `[section]` and `[section.sub]` tables into `(dotted key, value, line)`.
fn flatten<'a>(
    text: &str,
    prefix: &str,
    table: &'a DeTable<'a>,
    out: &mut Vec<(String, &'a DeValue<'a>, usize)>,
    depth: usize,
) {
    for (k, v) in table.iter() {
        if prefix.is_empty()
            && matches!(
                k.get_ref().as_ref(),
                crate::userconfig_edit::WORKSPACE_COLORS
                    | crate::presentation::USER_TABLE
                    | ENVIRONMENTS
            )
        {
            continue;
        }
        // Read by `workspace::scopes`, not as a setting.
        if prefix == "palette" && k.get_ref().as_ref() == "scopes" {
            continue;
        }
        let key = if prefix.is_empty() {
            k.get_ref().as_ref().to_string()
        } else {
            format!("{prefix}.{}", k.get_ref().as_ref())
        };
        match v.get_ref() {
            DeValue::Table(t) if depth < 3 => flatten(text, &key, t, out, depth + 1),
            other => out.push((key, other, line_of(text, k.span().start))),
        }
    }
}

fn key_binding(
    name: &str,
    value: &str,
    line: usize,
    seen: &mut BTreeMap<String, usize>,
    out: &mut Parsed,
) {
    let field = format!("keys.{name}");
    let (action, params) = match KEY_NAMES.iter().find(|(n, _, _)| *n == name) {
        Some((_, a, p)) => (a.to_string(), serde_json::from_str(p).unwrap_or(json!({}))),
        None if crate::runtime::ACTIONS.iter().any(|a| a.name == name) => {
            (name.to_string(), json!({}))
        }
        None => {
            let names: Vec<&str> = KEY_NAMES.iter().map(|(n, _, _)| *n).collect();
            out.problems.push(problem(
                line,
                field,
                format!("unknown key name (use an action id or one of {names:?})"),
            ));
            return;
        }
    };
    if value.trim().eq_ignore_ascii_case("none") {
        out.keys.push(FileKey {
            name: name.into(),
            chord: None,
            action,
            params,
            line,
        });
        return;
    }
    if crate::workspace::keys::key_refused(&action) {
        out.problems.push(problem(
            line,
            field,
            format!(
                "not allowed in the config file: {action} changes settings, approvals or access, which a person makes from Seyal itself"
            ),
        ));
        return;
    }
    match normalize_in("global", value) {
        Err(e) => out.problems.push(problem(line, field, e)),
        Ok(chord) => {
            if let Some(first) = seen.get(&chord) {
                out.problems.push(problem(
                    line,
                    field,
                    format!("{chord} is already used on line {first}"),
                ));
                return;
            }
            seen.insert(chord.clone(), line);
            out.keys.push(FileKey {
                name: name.into(),
                chord: Some(chord),
                action,
                params,
                line,
            });
        }
    }
}

/// The top-level table of environment labels (CONN-004).
pub(crate) const ENVIRONMENTS: &str = "environments";

/// `[environments.<name>]`: each table is checked field by field; a table with any bad field is
/// reported and left out whole, so a label is never half applied.
fn environments(text: &str, value: &toml::Spanned<DeValue<'_>>, out: &mut Parsed) {
    use crate::remote::environments as env;
    let DeValue::Table(table) = value.get_ref() else {
        out.problems.push(problem(
            line_of(text, value.span().start),
            ENVIRONMENTS,
            "expected tables named by label, such as [environments.prod]",
        ));
        return;
    };
    for (key, value) in table.iter() {
        let name: &str = key.get_ref().as_ref();
        let line = line_of(text, key.span().start);
        let field = format!("{ENVIRONMENTS}.{name}");
        if !env::valid_name(name) {
            out.problems.push(problem(
                line,
                field,
                "a label name is 1..32 lower-case letters, digits, - or _",
            ));
            continue;
        }
        let DeValue::Table(fields) = value.get_ref() else {
            out.problems
                .push(problem(line, field, "expected a table of label fields"));
            continue;
        };
        let mut checked = BTreeMap::new();
        let mut ok = true;
        for (k, v) in fields.iter() {
            let k: &str = k.get_ref().as_ref();
            let v = match plain_json(v.get_ref()) {
                Some(v) => v,
                None => Value::Null,
            };
            if let Some(m) = env::check_field(k, &v) {
                out.problems.push(problem(line, format!("{field}.{k}"), m));
                ok = false;
            } else {
                checked.insert(k.to_owned(), v);
            }
        }
        if ok && out.environments.len() < env::MAX_LABELS {
            out.environments
                .insert(name.to_owned(), env::spec_of(&checked));
        } else if ok {
            out.problems.push(problem(
                line,
                field,
                format!("at most {} labels", env::MAX_LABELS),
            ));
        }
    }
}

/// A TOML string, boolean or array of strings as JSON; anything else is `None`.
fn plain_json(v: &DeValue<'_>) -> Option<Value> {
    Some(match v {
        DeValue::String(s) => Value::String(s.as_ref().to_owned()),
        DeValue::Boolean(b) => Value::Bool(*b),
        DeValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|i| plain_json(i.get_ref()))
                .collect::<Option<Vec<_>>>()?,
        ),
        _ => return None,
    })
}

/// Parses config text. Syntax errors apply nothing (`problems` only); a bad setting is reported
/// and skipped while the rest stand.
pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed {
        values: BTreeMap::new(),
        keys: vec![],
        workspace_colors: BTreeMap::new(),
        environments: BTreeMap::new(),
        scopes: BTreeMap::new(),
        problems: vec![],
        fatal: false,
    };
    if text.len() > MAX_BYTES {
        out.fatal = true;
        out.problems.push(problem(
            0,
            "",
            format!("config larger than {MAX_BYTES} bytes"),
        ));
        return out;
    }
    let (doc, errors) = DeTable::parse_recoverable(text);
    if !errors.is_empty() {
        out.fatal = true;
        for e in errors {
            let line = e.span().map_or(0, |s| line_of(text, s.start));
            out.problems
                .push(problem(line, "", e.message().to_string()));
        }
        return out;
    }
    use crate::userconfig_edit::WORKSPACE_COLORS;
    for (key, value) in doc.get_ref().iter() {
        if key.get_ref().as_ref() != WORKSPACE_COLORS {
            continue;
        }
        let DeValue::Table(table) = value.get_ref() else {
            out.problems.push(problem(
                line_of(text, key.span().start),
                WORKSPACE_COLORS,
                "expected a table of workspace names and hex colours",
            ));
            continue;
        };
        for (key, value) in table.iter() {
            let name: &str = key.get_ref().as_ref();
            let valid_name = crate::layout::check_name(name).is_ok();
            if let DeValue::String(color) = value.get_ref()
                && valid_name
                && crate::settings::is_rgb_hex(color.as_ref())
            {
                out.workspace_colors
                    .insert(name.to_owned(), color.as_ref().to_owned());
            } else {
                out.problems.push(problem(
                    line_of(text, key.span().start),
                    format!("{WORKSPACE_COLORS}.{name}"),
                    "expected a workspace name and a #RRGGBB colour",
                ));
            }
        }
    }
    if let Some(value) = doc.get_ref().get(ENVIRONMENTS) {
        environments(text, value, &mut out);
    }
    if let Some(value) = doc.get_ref().get("palette")
        && let DeValue::Table(palette) = value.get_ref()
        && let Some(value) = palette.get("scopes")
    {
        crate::workspace::scopes::parse(text, value, &mut out);
    }
    if let Some(value) = doc.get_ref().get(crate::presentation::USER_TABLE) {
        match value.get_ref() {
            DeValue::Table(table) => {
                for (field, at, message) in crate::presentation::user_problems(table) {
                    out.problems
                        .push(problem(line_of(text, at), field, message));
                }
            }
            _ => out.problems.push(problem(
                0,
                crate::presentation::USER_TABLE,
                "expected tables named by action id",
            )),
        }
    }
    let mut entries = vec![];
    flatten(text, "", doc.get_ref(), &mut entries, 0);
    // The table iterates by key; the file's own order decides which duplicate chord loses.
    entries.sort_by_key(|e| e.2);
    let mut seen_chords = BTreeMap::new();
    for (key, value, line) in entries {
        if key == "version" {
            match to_json(value) {
                Ok(v) if v.as_i64() == Some(VERSION) => {}
                _ => {
                    out.fatal = true;
                    out.problems.push(problem(
                        line,
                        "version",
                        format!("unsupported config version; this build reads version {VERSION}"),
                    ));
                }
            }
            continue;
        }
        let known = DEFS.iter().find(|d| d.key == key);
        if known.is_none()
            && let Some(name) = key.strip_prefix("keys.")
        {
            match value {
                DeValue::String(s) => {
                    key_binding(name, s.as_ref(), line, &mut seen_chords, &mut out)
                }
                _ => out.problems.push(problem(
                    line,
                    key,
                    "a key binding is a chord string such as \"cmd+d\", or \"none\"",
                )),
            }
            continue;
        }
        if known.is_none() && RETIRED.contains(&key.as_str()) {
            continue;
        }
        let Some(def) = known else {
            let section = key.split('.').next().unwrap_or("");
            let near: Vec<&str> = DEFS
                .iter()
                .map(|d| d.key)
                .filter(|d| d.split('.').next() == Some(section))
                .take(4)
                .collect();
            out.problems.push(problem(
                line,
                key,
                format!("unknown setting (similar: {near:?})"),
            ));
            continue;
        };
        let v = match to_json(value) {
            Ok(v) => v,
            Err(m) => {
                out.problems.push(problem(line, key, m));
                continue;
            }
        };
        match validate(def, &v) {
            Ok(()) => {
                out.values.insert(key, (v, line));
            }
            Err(m) => out.problems.push(problem(line, key, m)),
        }
    }
    out.problems.sort_by_key(|p| p.line);
    out
}

fn kind_hint(k: &Kind) -> String {
    match k {
        Kind::Bool => "true or false".into(),
        Kind::Int(a, b) => format!("whole number {a} to {b}"),
        Kind::Text => "text".into(),
        Kind::Color => "an RGB hex colour or empty text".into(),
        Kind::ColorPalette => "four comma-separated RGB hex colours".into(),
        Kind::Choice(c) => format!("one of {}", c.join(", ")),
    }
}

fn toml_literal(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{s:?}"),
        other => other.to_string(),
    }
}

/// Settings Seyal writes itself (read-only records): they are not file entries.
const RECORDS: [&str; 2] = [
    "integrations.auto_register_status",
    "update.last_check_status",
];

/// The documented starter file: every setting commented out at its default. `docs/config.example.toml`
/// is this text (a test keeps them equal).
pub fn starter_text() -> String {
    let mut s = String::from(
        "# Seyal configuration (TOML).\n\
         # Uncomment a line to change it. A mistake never stops Seyal: the entry is reported\n\
         # (`seyal --ctl config check` lists every problem) and its default is used.\n\
         # Precedence: built-in default < this file < a setting changed at runtime (settings.set).\n\
         # Reload without restarting: run \"Reload configuration\" from the action palette.\n\n",
    );
    s.push_str(&format!("version = {VERSION}\n"));
    let mut sections: Vec<&str> = vec![];
    for d in DEFS {
        let sec = d.key.split('.').next().unwrap_or("");
        if !sections.contains(&sec) {
            sections.push(sec);
        }
    }
    for sec in sections {
        s.push_str(&format!("\n[{sec}]\n"));
        for d in DEFS
            .iter()
            .filter(|d| d.key.split('.').next() == Some(sec) && !RECORDS.contains(&d.key))
        {
            let name = d.key.split_once('.').map_or(d.key, |(_, n)| n);
            s.push_str(&format!(
                "# {} ({})\n# {name} = {}\n",
                d.description,
                kind_hint(&d.kind),
                toml_literal(&(d.default)())
            ));
        }
        if sec == "palette" {
            s.push_str(
                "#\n# Scope words: typing one narrows the palette to SSH, Kubernetes or Forward.\n\
                 # Each list replaces the shipped words of its scope; words = [] switches them off.\n\
                 # [palette.scopes.ssh]\n#   words = [\"ssh\", \"host\", \"box\"]\n",
            );
        }
        if sec == "connections" {
            s.push_str(
                "#\n# Environment labels: one [environments.<name>] table each, over the shipped dev, staging\n\
                 # and prod (only prod protected). A saved host's own environment wins over its group.\n\
                 # [environments.prod]\n#   display = \"Production\"\n#   color = \"#C8463D\"\n#   protected = true\n\
                 #   groups = [\"Production\"]\n#   contexts = [\"prod-eu\"]\n",
            );
        }
        if sec == "keys" {
            s.push_str(
                "#\n# Key bindings share this table: name = \"chord\" (ctrl, alt, shift, cmd + a key; a space\n\
                 # separates the steps of a sequence), or \"none\" to switch the name's default off.\n\
                 # A name is an action id (for example \"pane.zoom\") or one of:\n",
            );
            for (n, a, _) in KEY_NAMES {
                s.push_str(&format!("#   {n} -> {a}\n"));
            }
            s.push_str(
                "# split_right = \"cmd+d\"\n# split_down = \"cmd+shift+d\"\n# zoom_pane = \"none\"\n",
            );
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_client::channel::DIR;

    #[test]
    fn scope_words_load_and_bad_ones_are_reported_with_lines() {
        let long = "a".repeat(25);
        let text = format!(
            "version = 1\n\
             [palette.scopes.ssh]\n\
             words = [\"SSH\", \"box\", \"{long}\", \"a b\"]\n\
             [palette.scopes.kubernetes]\n\
             words = [\"box\", \"k\", \"host\"]\n\
             [palette.scopes.forward]\n\
             words = []\n\
             [palette.scopes.files]\n\
             words = [\"f\"]\n"
        );
        let p = parse(&text);
        assert_eq!(p.scopes["ssh"], ["ssh", "box"]);
        assert_eq!(p.scopes["kubernetes"], ["k", "host"]);
        assert!(p.scopes["forward"].is_empty());
        assert_eq!(p.scopes.len(), 3);
        let said: Vec<(usize, &str)> = p
            .problems
            .iter()
            .map(|x| (x.line, x.field.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (3, "palette.scopes.ssh.words"),
                (3, "palette.scopes.ssh.words"),
                (5, "palette.scopes.kubernetes.words"),
                (8, "palette.scopes.files"),
            ],
            "{:?}",
            p.problems.iter().map(|x| &x.message).collect::<Vec<_>>()
        );
        for bad in [
            "words = \"ssh\"",
            "words = [\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]",
        ] {
            let p = parse(&format!("version = 1\n[palette.scopes.ssh]\n{bad}\n"));
            assert!(p.scopes.is_empty(), "{bad}");
            assert_eq!((p.problems.len(), p.problems[0].line), (1, 3), "{bad}");
        }
    }

    #[test]
    fn a_palette_setting_next_to_a_scopes_table_still_loads() {
        let p = parse(
            "version = 1\n[palette]\nfavorite_key = \"ctrl+f\"\n[palette.scopes.ssh]\nwords = [\"box\"]\n",
        );
        assert!(p.problems.is_empty(), "{}", p.problems.len());
        assert_eq!(p.values["palette.favorite_key"].0, "ctrl+f");
        assert_eq!(p.scopes["ssh"], ["box"]);
    }

    #[test]
    fn path_prefers_explicit_then_xdg_then_home() {
        let o = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(
            path_from(o("/x/c.toml"), o("/xdg"), o("/h")),
            Some("/x/c.toml".into())
        );
        assert_eq!(
            path_from(None, o("/xdg"), o("/h")),
            Some(format!("/xdg/{DIR}/config.toml").into())
        );
        assert_eq!(
            path_from(None, None, o("/h")),
            Some(format!("/h/.config/{DIR}/config.toml").into())
        );
        assert_eq!(path_from(o("rel"), None, None), None);
    }

    #[test]
    fn a_retired_setting_in_an_old_config_file_is_ignored_without_a_problem() {
        let p = parse("version = 1\n[palette]\nkeep_advanced = true\n");
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        assert!(p.values.is_empty());
        let p = parse("version = 1\n[palette]\nno_such_key = true\n");
        assert_eq!(
            p.problems.len(),
            1,
            "a key that never existed is still reported"
        );
    }

    #[test]
    fn p08c_v1_key_names_keep_their_actions_and_parameters() {
        // Every short name shipped in 1.0.0, with distinct chords as in a config file.
        let cases: &[(&str, &str, &str, Value)] = &[
            ("new_tab", "cmd+1", "tab.create", json!({})),
            (
                "next_tab",
                "cmd+2",
                "tab.navigate",
                json!({"direction":"next"}),
            ),
            (
                "previous_tab",
                "cmd+3",
                "tab.navigate",
                json!({"direction":"previous"}),
            ),
            ("split_right", "cmd+4", "pane.split", json!({"dir":"right"})),
            ("split_down", "cmd+5", "pane.split", json!({"dir":"down"})),
            ("close_pane", "cmd+6", "pane.close", json!({})),
            ("zoom_pane", "cmd+z", "pane.zoom_toggle", json!({})),
            ("balance_panes", "cmd+7", "pane.balance", json!({})),
            (
                "next_pane",
                "cmd+8",
                "pane.cycle",
                json!({"direction":"next"}),
            ),
            (
                "focus_left",
                "cmd+left",
                "pane.focus_directional",
                json!({"direction":"left"}),
            ),
            (
                "focus_right",
                "cmd+right",
                "pane.focus_directional",
                json!({"direction":"right"}),
            ),
            (
                "focus_up",
                "cmd+up",
                "pane.focus_directional",
                json!({"direction":"up"}),
            ),
            (
                "focus_down",
                "cmd+down",
                "pane.focus_directional",
                json!({"direction":"down"}),
            ),
        ];
        let mut config = String::from("version = 1\n[keys]\n");
        for &(name, chord, _, _) in cases {
            config.push_str(&format!("{name} = {chord:?}\n"));
        }
        let parsed = parse(&config);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.keys.len(), cases.len());
        for &(name, chord, action, ref params) in cases {
            assert!(
                parsed.keys.iter().any(|key| key.name == name
                    && key.chord.as_deref() == Some(chord)
                    && key.action == action
                    && key.params == *params),
                "lost {name}"
            );
        }
    }

    #[test]
    fn starter_is_valid_sets_nothing_and_matches_the_documented_file() {
        let p = parse(&starter_text());
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        assert!(p.values.is_empty() && p.keys.is_empty());
        let doc = include_str!("../../../docs/config.example.toml");
        assert_eq!(doc, starter_text(), "regenerate docs/config.example.toml");
        let every: String = starter_text()
            .lines()
            .map(|l| {
                let body = l.strip_prefix("# ").unwrap_or("");
                let ident = body.split(" = ").next().unwrap_or("");
                let is_setting = body.contains(" = ")
                    && !ident.is_empty()
                    && ident.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                if is_setting { body } else { l }
            })
            .collect::<Vec<_>>()
            .join("\n");
        // Uncommenting every default is also a valid file (no unknown or out-of-range default).
        let q = parse(&every);
        assert!(q.problems.is_empty(), "{:?}", q.problems);
    }

    #[test]
    fn bad_entries_are_reported_with_lines_and_the_rest_stand() {
        let p = parse(
            "version = 1\n[term]\nfont_size = 99999\nnope = 1\ncursor_style = \"bar\"\nfont_family = 3\n[keys]\nsplit_right = \"cmd+d\"\nzoom_pane = \"none\"\nnew_tab = \"cmd+d\"\nbogus = \"cmd+x\"\nclose_pane = \"q\"\n",
        );
        let at: Vec<(usize, &str)> = p
            .problems
            .iter()
            .map(|x| (x.line, x.field.as_str()))
            .collect();
        assert_eq!(
            at,
            [
                (3, "term.font_size"),
                (4, "term.nope"),
                (6, "term.font_family"),
                (10, "keys.new_tab"),
                (11, "keys.bogus"),
                (12, "keys.close_pane"),
            ]
        );
        assert_eq!(p.values["term.cursor_style"].0, json!("bar"));
        assert_eq!(p.keys.len(), 2);
        assert_eq!(p.keys[0].chord.as_deref(), Some("cmd+d"));
        assert_eq!(p.keys[0].params, json!({"dir": "right"}));
        assert_eq!(p.keys[1].chord, None);
    }

    #[test]
    fn syntax_errors_apply_nothing_and_version_is_checked() {
        let p = parse("[term\nfont_size = 12\n");
        assert!(!p.problems.is_empty() && p.values.is_empty());
        assert_eq!(p.problems[0].line, 1);
        assert!(
            parse("version = 2\n").problems[0]
                .message
                .contains("unsupported")
        );
        assert!(parse("").problems.is_empty());
        let dup = parse("[term]\nfont_size = 12\nfont_size = 13\n");
        assert_eq!(dup.problems.len(), 1);
    }

    #[test]
    fn keys_table_also_carries_the_keys_settings_and_action_ids() {
        let p = parse("[keys]\nprefix = \"ctrl+a\"\n\"pane.zoom_toggle\" = \"ctrl+alt+z\"\n");
        assert_eq!(p.values["keys.prefix"].0, json!("ctrl+a"));
        assert_eq!(p.keys[0].action, "pane.zoom_toggle");
        assert!(p.problems.is_empty(), "{:?}", p.problems);
    }

    #[test]
    fn every_sidebar_depth_loads_from_a_config_file() {
        for depth in ["tabs", "panes", "workspaces"] {
            let p = parse(&format!("[ui]\nsidebar_mode = \"{depth}\"\n"));
            assert!(p.problems.is_empty(), "{depth}: {:?}", p.problems);
            assert_eq!(p.values["ui.sidebar_mode"].0, json!(depth));
        }
    }
}
