//! Config actions: resolve a target, check, reload and report config problems.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use serde_json::{Value, json};

use crate::sync::LockExt;
use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, need, scripting::ConfigSource},
    workspace::config,
};

impl Runtime {
    pub(crate) fn resolve_target(&self, t: &str) -> CallResult {
        if self.sessions.locked().contains_key(t) {
            return Ok(json!({"kind": "session", "session": t}));
        }
        let panes: Vec<(String, String, String)> = self
            .model
            .locked()
            .panes
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    p.session.clone(),
                    p.title_override.clone().unwrap_or_else(|| p.title.clone()),
                )
            })
            .collect();
        if let Some((id, s, _)) = panes.iter().find(|p| p.0 == t) {
            return Ok(json!({"kind": "pane", "pane": id, "session": s}));
        }
        if let Some(a) = self.agents.locked().get(t) {
            return Ok(json!({"kind": "agent", "agent": a.name, "session": a.session}));
        }
        let hits: Vec<&(String, String, String)> = panes.iter().filter(|p| p.2 == t).collect();
        match hits.len() {
            0 => Err(err(
                "not_found",
                format!(
                    "nothing is called {t}; use a session id (sN), pane id, agent name or exact pane title"
                ),
            )),
            1 => Ok(
                json!({"kind": "pane", "pane": hits[0].0, "session": hits[0].1, "matched": "title"}),
            ),
            _ => Err(err(
                "ambiguous",
                format!(
                    "{} panes are titled {t}: {:?}; use a pane or session id",
                    hits.len(),
                    hits.iter().map(|h| h.0.as_str()).collect::<Vec<_>>()
                ),
            )),
        }
    }

    // ---- config -------------------------------------------------------------------------

    /// The file a config action reads: an explicit absolute `path`, else the user's TOML config
    /// (`$SEYAL_CONFIG`, else `$XDG_CONFIG_HOME` or `~/.config` + `seyal/config.toml`), else a legacy `config.conf` in the
    /// state directory when that exists. The bool is true for a default location.
    pub(crate) fn config_path(&self, p: &Value) -> Result<(PathBuf, bool), ErrorBody> {
        let selected = match p["path"].as_str() {
            Some(s) if s.starts_with('/') => Ok((PathBuf::from(s), false)),
            Some(_) => Err(err("invalid_params", "path must be absolute")),
            None => {
                crate::userconfig::check_configured_channel()?;
                let user = crate::userconfig::path();
                let legacy = self.sx.dir.as_ref().map(|d| d.join("config.conf"));
                match (user, legacy) {
                    (Some(u), Some(l)) if !u.exists() && l.exists() => Ok((l, true)),
                    (Some(u), _) => Ok((u, true)),
                    (None, Some(l)) => Ok((l, true)),
                    (None, None) => Err(err("invalid_params", "no config location; pass path")),
                }
            }
        }?;
        crate::userconfig::check_channel_path(&selected.0)?;
        Ok(selected)
    }

    /// (text, source name, parsed). A missing default file is `None`.
    pub(crate) fn config_text(
        &self,
        p: &Value,
    ) -> Result<Option<(String, String, bool)>, ErrorBody> {
        if let Some(t) = p["text"].as_str() {
            let toml = p["format"].as_str() != Some("conf");
            return Ok(Some((t.to_string(), "<text>".into(), toml)));
        }
        let (path, default) = self.config_path(p)?;
        if default && !path.exists() {
            return Ok(None);
        }
        // The user's own default config is theirs to read; any other path is confined to the roots.
        let (mut file, path) = if default {
            let f = std::fs::File::open(&path)
                .map_err(|e| err("not_found", format!("{}: {e}", path.display())))?;
            (f, path)
        } else {
            (self.open_read(&path.to_string_lossy())?, path)
        };
        let meta = file
            .metadata()
            .map_err(|e| err("not_found", format!("{}: {e}", path.display())))?;
        if meta.len() as usize > config::MAX_BYTES {
            return Err(err("too_large", "config file too large"));
        }
        let mut t = String::new();
        std::io::Read::read_to_string(
            &mut std::io::Read::take(&mut file, config::MAX_BYTES as u64 + 1),
            &mut t,
        )
        .map_err(|e| err("invalid_params", format!("{}: {e}", path.display())))?;
        if t.len() > config::MAX_BYTES {
            return Err(err("too_large", "config file too large"));
        }
        Ok(Some((
            t,
            path.display().to_string(),
            crate::userconfig::is_toml(&path),
        )))
    }

    pub(crate) fn remember_issues(&self, source: &str, problems: &[config::Problem]) {
        *self.sx.config_issues.locked() = problems
            .iter()
            .map(|x| {
                let mut v = x.json();
                v["source"] = json!(source);
                v
            })
            .collect();
    }

    /// The config file a preference edit writes: the user's TOML, and only for a holder of
    /// `approve`.
    fn edit_target(&self) -> Result<std::path::PathBuf, ErrorBody> {
        if !crate::access::current().has("approve") {
            return Err(err(
                "denied",
                "writing the user's TOML preferences needs scope approve",
            ));
        }
        let (path, _) = self.config_path(&json!({}))?;
        if !crate::userconfig::is_toml(&path) {
            return Err(err(
                "invalid_params",
                "the active config.conf is legacy; migrate it to config.toml before saving appearance preferences",
            ));
        }
        Ok(path)
    }

    /// Records an edit to the loaded file (and creation of a previously missing one) so the
    /// watcher does not replay it, but still sees a later delete.
    fn note_edit(&self, edit: &crate::userconfig_edit::Edit) {
        let mut loaded = self.sx.config_stamp.locked();
        if *loaded == edit.before {
            *loaded = edit.after.clone();
        }
    }

    /// One edit of the `[environments]` tables of the config file as it is on disk now
    /// (`userconfig_edit::write_doc`), applied to the labels in force once written. The caller
    /// holds `userconfig_edit::gate()`.
    pub(crate) fn edit_environments(
        &self,
        adds: bool,
        edit: impl FnOnce(&mut toml_edit::DocumentMut, &config::Parsed) -> Result<(), ErrorBody>,
    ) -> Result<bool, ErrorBody> {
        let path = self.edit_target()?;
        let done = crate::userconfig_edit::write_doc(&path, adds, edit)?;
        self.note_edit(&done);
        self.apply_environments(done.parsed.environments);
        Ok(done.changed)
    }

    pub(crate) fn edit_toml(
        &self,
        section: &str,
        updates: &[(&str, Option<toml_edit::Item>)],
    ) -> Result<(), ErrorBody> {
        let path = self.edit_target()?;
        let edit = crate::userconfig_edit::write(&path, section, updates)?;
        self.note_edit(&edit);
        let parsed = edit.parsed;
        if section == crate::userconfig_edit::WORKSPACE_COLORS {
            self.apply_workspace_colors(parsed.workspace_colors);
        } else if section.starts_with(crate::userconfig::ENVIRONMENTS) {
            self.apply_environments(parsed.environments);
        } else {
            let mut keys = self.sx.config_keys.locked();
            for (key, _) in updates {
                let full_key = format!("{section}.{key}");
                if let Some((_, line)) = parsed.values.get(&full_key) {
                    keys.insert(
                        full_key,
                        ConfigSource::applied(path.display().to_string(), *line),
                    );
                } else {
                    keys.remove(&full_key);
                }
            }
        }
        Ok(())
    }

    fn apply_environments(&self, tables: BTreeMap<String, crate::remote::environments::Spec>) {
        // Pane badges and protection read the set live; `config.reloaded` tells clients.
        *self.sx.environments.locked() = tables;
    }

    fn apply_workspace_colors(&self, colors: BTreeMap<String, String>) {
        let mut current = self.sx.workspace_colors.locked();
        if *current != colors {
            *current = colors;
            drop(current);
            self.emit("workspace.changed", json!({"action": "config.reload"}));
        }
    }

    pub(crate) fn apply_workspace_color_view(&self, rows: &mut [Value]) {
        let colors = self.sx.workspace_colors.locked();
        if colors.is_empty() {
            return;
        }
        for row in rows {
            if row["color"].is_null()
                && let Some(color) = row["name"].as_str().and_then(|name| colors.get(name))
            {
                row["color"] = json!(color);
            }
        }
    }

    pub(crate) fn config_call(self: &Arc<Self>, m: &str, p: &Value) -> CallResult {
        let parse = |t: &str, toml: bool| {
            if toml {
                crate::userconfig::parse(t)
            } else {
                config::parse(t)
            }
        };
        match m {
            "config.defaults" => Ok(json!({"text": config::defaults_text()})),
            "config.path" => {
                let (path, default) = self.config_path(p)?;
                Ok(
                    json!({"path": path.display().to_string(), "exists": path.exists(),
                    "from": if std::env::var_os("SEYAL_CONFIG").is_some() && default { "SEYAL_CONFIG" } else if default { "default" } else { "path" }}),
                )
            }
            "config.init" => {
                // An explicit path must be inside the authorized roots; the default is the user's own.
                let explicit = p["path"].is_string();
                let path = if explicit {
                    self.authorize_write(&self.config_path(p)?.0)?
                } else {
                    crate::userconfig::path()
                        .ok_or_else(|| err("invalid_params", "no home directory; pass path"))?
                };
                if !crate::userconfig::is_toml(&path) {
                    return Err(err("invalid_params", "the config file is a .toml file"));
                }
                if path.exists() {
                    return Ok(
                        json!({"created": false, "path": path.display().to_string(), "note": "already exists; never overwritten"}),
                    );
                }
                if let Some(dir) = path.parent().filter(|_| !explicit) {
                    std::fs::create_dir_all(dir).map_err(|e| err("io", e.to_string()))?;
                }
                use std::io::Write;
                let mut f = if explicit {
                    self.open_write(&path, crate::roots::Create::New)?
                } else {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .map_err(|e| err("io", format!("{}: {e}", path.display())))?
                };
                f.write_all(crate::userconfig::starter_text().as_bytes())
                    .map_err(|e| err("io", format!("{}: {e}", path.display())))?;
                Ok(json!({"created": true, "path": path.display().to_string()}))
            }
            "config.validate" | "config.check" => {
                let Some((t, src, toml)) = self.config_text(p)? else {
                    return Ok(
                        json!({"ok": true, "missing": true, "errors": [], "values": {}, "note": "no config file",
                            "held": self.consent_preview("", &BTreeMap::new())}),
                    );
                };
                let r = parse(&t, toml);
                Ok(
                    json!({"ok": r.problems.is_empty(), "source": src, "errors": r.problems.iter().map(|x| x.json()).collect::<Vec<_>>(),
                    "values": r.values.iter().map(|(k, (v, l))| (k.clone(), json!({"value": v, "line": l}))).collect::<BTreeMap<_, _>>(),
                    "workspace_colors": r.workspace_colors,
                    "held": self.consent_preview(&src, &r.values),
                    "keys": r.keys.iter().map(|k| json!({"name": k.name, "chord": k.chord, "action": k.action, "line": k.line})).collect::<Vec<_>>()}),
                )
            }
            "config.issues" => {
                let mut issues = self.sx.config_issues.locked().clone();
                issues.extend(self.consent_issues());
                if let Err(why) = self.shell_program() {
                    issues.push(json!({"field": "shell.program",
                        "message": format!("shell.program is ignored, the login shell starts: {why}")}));
                }
                Ok(json!({"issues": issues, "count": issues.len()}))
            }
            "config.print" => {
                let rows: Vec<Value> = {
                    let s = self.settings.locked();
                    let from = self.sx.config_keys.locked();
                    crate::settings::DEFS
                        .iter()
                        .filter_map(|d| {
                            let v = s.get(d.key)?;
                            let (source, line) = match from.get(d.key) {
                                Some(entry) if entry.active => ("config", Some(entry.line)),
                                Some(_) if s.values.contains_key(d.key) => ("runtime", None),
                                _ if v == (d.default)() => ("default", None),
                                _ => ("runtime", None),
                            };
                            Some(json!({"key": d.key, "value": crate::settings::shown_value(d.key, v), "source": source, "line": line}))
                        })
                        .collect()
                };
                let keys: Vec<Value> = self
                    .st
                    .keys
                    .locked()
                    .export(&self.key_prefixes())
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|b| b["source"] != "default")
                    .collect();
                let (path, _) = self.config_path(&json!({}))?;
                let only = p["changed"] == true;
                let workspace_colors = self.sx.workspace_colors.locked().clone();
                Ok(
                    json!({"path": path.display().to_string(), "settings": rows.into_iter().filter(|r| !only || r["source"] != "default").collect::<Vec<_>>(), "keys": keys, "workspace_colors": workspace_colors}),
                )
            }
            "config.reload" | "config.reload_if_changed" => {
                let _gate = crate::userconfig_edit::gate();
                let watched = m == "config.reload_if_changed";
                let from_file = watched || !p["text"].is_string();
                // A key binding runs with the window's authority, not its writer's. Managed
                // callers may reload permitted settings, but may not install, replace or clear
                // the config-file key layer.
                let apply_keys = crate::access::ambient().is_none_or(|caller| !caller.is_grant());
                let stamp = if from_file {
                    let (wanted, default) = self.config_path(p)?;
                    let path = if default || !wanted.exists() {
                        wanted
                    } else {
                        self.authorize_read(&wanted.to_string_lossy())?
                    };
                    crate::userconfig_edit::stamp(&path)
                } else {
                    None
                };
                let keys_pending = *self.sx.config_keys_pending.locked();
                if watched
                    && *self.sx.config_stamp.locked() == stamp
                    && (!apply_keys || !keys_pending)
                {
                    return Ok(
                        json!({"changed": false, "applied": false, "missing": stamp.is_none(),
                        "keys_applied": false}),
                    );
                }
                let mut result = self.reload_config(p, apply_keys)?;
                if from_file && apply_keys {
                    // The person or watcher applied both layers. A concurrent external edit after
                    // this stat is seen on the next check.
                    *self.sx.config_stamp.locked() = stamp;
                    *self.sx.config_keys_pending.locked() = false;
                } else if from_file {
                    // Remember the settings reload to avoid repeating it, but leave the key layer
                    // pending for the person or service watcher. Fatal input changes nothing.
                    *self.sx.config_stamp.locked() = stamp;
                    *self.sx.config_keys_pending.locked() =
                        result["applied"].as_bool().unwrap_or(false)
                            || result["missing"].as_bool().unwrap_or(false);
                }
                if watched {
                    result["changed"] = json!(true);
                }
                Ok(result)
            }
            "config.origin" => {
                let key = need(p, "key")?;
                let settings = self.settings.locked();
                let v = settings
                    .get(key)
                    .ok_or_else(|| err("not_found", format!("no setting {key}")))?;
                let sources = self.sx.config_keys.locked();
                let from = sources.get(key);
                let default = crate::settings::DEFS
                    .iter()
                    .find(|d| d.key == key)
                    .map(|d| (d.default)());
                let origin = match (from, default.as_ref() == Some(&v)) {
                    (Some(entry), _) if entry.active => {
                        json!({"from": "config", "file": entry.file, "line": entry.line})
                    }
                    (Some(_), _) if settings.values.contains_key(key) => {
                        json!({"from": "settings"})
                    }
                    (_, true) => json!({"from": "default"}),
                    (_, false) => json!({"from": "settings"}),
                };
                Ok(json!({"key": key, "value": v, "origin": origin}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn reload_config(self: &Arc<Self>, p: &Value, apply_keys: bool) -> CallResult {
        let input = match self.config_text(p) {
            Ok(input) => input,
            Err(e) if e.code == "too_large" => {
                // Rejected before parsing, but still shown to clients through `config.issues`.
                let src = self
                    .config_path(p)
                    .map(|(path, _)| path.display().to_string());
                let problem = config::Problem {
                    line: 0,
                    field: String::new(),
                    message: format!("config larger than {} bytes", config::MAX_BYTES),
                };
                self.remember_issues(&src.unwrap_or_default(), &[problem]);
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        let (src, parsed) = match input {
            Some((text, src, true)) => (src, crate::userconfig::parse(&text)),
            Some((text, src, false)) => (src, config::parse(&text)),
            None => (String::new(), crate::userconfig::parse("")),
        };
        self.remember_issues(&src, &parsed.problems);
        let errors: Vec<Value> = parsed.problems.iter().map(|x| x.json()).collect();
        if parsed.fatal {
            return Ok(json!({"applied": false, "source": src, "errors": errors,
                "keys_applied": false,
                "note": "nothing changed; last good settings are still active"}));
        }
        let mut changed = Vec::new();
        let previous: Vec<_> = self.sx.config_keys.locked().keys().cloned().collect();
        // A consent setting is never applied from the file alone: a different value is held and
        // a person is asked (`consent.rs`). Every other setting applies as it always did.
        self.consent_reload(&src, &parsed.values);
        for (key, (value, line)) in &parsed.values {
            if crate::settings::is_consent_key(key) {
                continue;
            }
            let source = ConfigSource::applied(src.clone(), *line);
            let settings = self.settings.locked();
            if settings.get(key).as_ref() == Some(value) {
                self.sx.config_keys.locked().insert(key.clone(), source);
            } else {
                drop(settings);
                self.settings_call(
                    "settings.set",
                    json!({"key": key, "value": value}),
                    Some(source),
                )?;
                changed.push(key.clone());
            }
        }
        // A removed setting or the disappearance of the file releases its applied values.
        for key in previous
            .into_iter()
            .filter(|key| !parsed.values.contains_key(key) && !crate::settings::is_consent_key(key))
        {
            self.call_core("settings.reset", json!({"key": key}))?;
            self.sx.config_keys.locked().remove(&key);
            changed.push(key);
        }
        if apply_keys {
            let key_entries: Vec<_> = parsed
                .keys
                .into_iter()
                .map(|key| (key.chord, key.action, key.params))
                .collect();
            self.st
                .keys
                .locked()
                .set_config(&key_entries, &self.key_prefixes());
        }
        self.apply_workspace_colors(parsed.workspace_colors);
        self.apply_environments(parsed.environments);
        *self.palette_words.locked() = parsed.scopes;
        if apply_keys {
            self.emit("keys.changed", json!({"action": "config.reload"}));
        }
        self.emit(
            "config.reloaded",
            json!({"source": src, "changed": changed, "issues": errors.len()}),
        );
        if src.is_empty() {
            return Ok(
                json!({"applied": false, "missing": true, "changed": changed,
                "keys_applied": apply_keys,
                "note": "no config file; defaults apply"}),
            );
        }
        Ok(
            json!({"applied": true, "source": src, "changed": changed, "errors": errors,
            "keys_applied": apply_keys}),
        )
    }

    // ---- run, clear, reset -----------------------------------------------------------------
}
