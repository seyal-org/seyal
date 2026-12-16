//! Config actions: resolve a target, check, reload and report config problems.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use serde_json::{Value, json};

use crate::sync::LockExt;
use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, need},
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
    /// (`$SEYAL_CONFIG` or `~/.config/seyal/config.toml`), else a legacy `config.conf` in the
    /// state directory when that exists. The bool is true for a default location.
    pub(crate) fn config_path(&self, p: &Value) -> Result<(PathBuf, bool), ErrorBody> {
        match p["path"].as_str() {
            Some(s) if s.starts_with('/') => Ok((PathBuf::from(s), false)),
            Some(_) => Err(err("invalid_params", "path must be absolute")),
            None => {
                let user = crate::userconfig::path();
                let legacy = self.sx.dir.as_ref().map(|d| d.join("config.conf"));
                match (user, legacy) {
                    (Some(u), Some(l)) if !u.exists() && l.exists() => Ok((l, true)),
                    (Some(u), _) => Ok((u, true)),
                    (None, Some(l)) => Ok((l, true)),
                    (None, None) => Err(err("invalid_params", "no config location; pass path")),
                }
            }
        }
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
        std::io::Read::read_to_string(&mut file, &mut t)
            .map_err(|e| err("invalid_params", format!("{}: {e}", path.display())))?;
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

    pub(crate) fn edit_toml(
        &self,
        section: &str,
        key: &str,
        value: Option<toml_edit::Item>,
    ) -> Result<(), ErrorBody> {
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
        let edit = crate::userconfig_edit::write(&path, section, key, value)?;
        if edit.before.is_some() {
            let mut loaded = self.sx.config_stamp.locked();
            if *loaded == edit.before {
                // This was a targeted edit to the loaded file. A watcher reload would
                // reapply unrelated TOML keys over their in-memory overrides.
                *loaded = edit.after;
            }
        }
        let parsed = edit.parsed;
        if section == crate::userconfig_edit::WORKSPACE_COLORS {
            self.apply_workspace_colors(parsed.workspace_colors);
        } else {
            let full_key = format!("{section}.{key}");
            let mut keys = self.sx.config_keys.locked();
            if let Some((_, line)) = parsed.values.get(&full_key) {
                keys.insert(full_key, (path.display().to_string(), *line));
            } else {
                keys.remove(&full_key);
            }
        }
        Ok(())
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
                        json!({"ok": true, "missing": true, "errors": [], "values": {}, "note": "no config file; every default applies"}),
                    );
                };
                let r = parse(&t, toml);
                Ok(
                    json!({"ok": r.problems.is_empty(), "source": src, "errors": r.problems.iter().map(|x| x.json()).collect::<Vec<_>>(),
                    "values": r.values.iter().map(|(k, (v, l))| (k.clone(), json!({"value": v, "line": l}))).collect::<BTreeMap<_, _>>(),
                    "workspace_colors": r.workspace_colors,
                    "keys": r.keys.iter().map(|k| json!({"name": k.name, "chord": k.chord, "action": k.action, "line": k.line})).collect::<Vec<_>>()}),
                )
            }
            "config.issues" => {
                let issues = self.sx.config_issues.locked().clone();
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
                                Some((_, l)) => ("config", Some(*l)),
                                None if v == (d.default)() => ("default", None),
                                None => ("runtime", None),
                            };
                            Some(json!({"key": d.key, "value": v, "source": source, "line": line}))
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
            "config.reload" => {
                let _gate = crate::userconfig_edit::gate();
                let Some((t, src, toml)) = self.config_text(p)? else {
                    self.remember_issues("", &[]);
                    self.apply_workspace_colors(BTreeMap::new());
                    return Ok(json!({"applied": false, "missing": true, "changed": [],
                        "note": "no config file; defaults apply"}));
                };
                let r = parse(&t, toml);
                self.remember_issues(&src, &r.problems);
                let errors: Vec<Value> = r.problems.iter().map(|x| x.json()).collect();
                if r.fatal {
                    return Ok(json!({"applied": false, "source": src, "errors": errors,
                        "note": "nothing changed; last good settings are still active"}));
                }
                let mut changed = vec![];
                let prev: Vec<String> = self.sx.config_keys.locked().keys().cloned().collect();
                for (k, (v, line)) in &r.values {
                    let cur = self.settings.locked().get(k);
                    if cur.as_ref() != Some(v) {
                        self.call_core("settings.set", json!({"key": k, "value": v}))?;
                        changed.push(k.clone());
                    }
                    self.sx
                        .config_keys
                        .locked()
                        .insert(k.clone(), (src.clone(), *line));
                }
                // Keys the file no longer sets (or sets wrongly) go back to their defaults.
                for k in prev.into_iter().filter(|k| !r.values.contains_key(k)) {
                    self.call_core("settings.reset", json!({"key": k}))?;
                    self.sx.config_keys.locked().remove(&k);
                    changed.push(k);
                }
                let entries: Vec<_> = r
                    .keys
                    .iter()
                    .map(|k| (k.chord.clone(), k.action.clone(), k.params.clone()))
                    .collect();
                self.st
                    .keys
                    .locked()
                    .set_config(&entries, &self.key_prefixes());
                self.apply_workspace_colors(r.workspace_colors);
                self.emit("keys.changed", json!({"action": "config.reload"}));
                self.emit(
                    "config.reloaded",
                    json!({"source": src, "changed": changed, "issues": errors.len()}),
                );
                Ok(json!({"applied": true, "source": src, "changed": changed, "errors": errors}))
            }
            "config.reload_if_changed" => {
                let (wanted, default) = self.config_path(p)?;
                if !wanted.exists() {
                    return Ok(json!({"changed": false, "applied": false, "missing": true}));
                }
                let path = if default {
                    wanted
                } else {
                    self.authorize_read(&wanted.to_string_lossy())?
                };
                let Some(stamp) = crate::userconfig_edit::stamp(&path) else {
                    return Ok(json!({"changed": false, "applied": false, "missing": true}));
                };
                if self.sx.config_stamp.locked().as_ref() == Some(&stamp) {
                    return Ok(json!({"changed": false, "applied": false}));
                }
                // Record before reading: a write racing the read is seen on the next check.
                *self.sx.config_stamp.locked() = Some(stamp);
                // The default location is the user's own file (no roots check); an explicit path
                // was authorized above and is checked again by the reload.
                let again = if default {
                    json!({})
                } else {
                    json!({"path": path.display().to_string()})
                };
                let mut r = self.config_call("config.reload", &again)?;
                r["changed"] = json!(true);
                Ok(r)
            }
            "config.origin" => {
                let key = need(p, "key")?;
                let v = self
                    .settings
                    .locked()
                    .get(key)
                    .ok_or_else(|| err("not_found", format!("no setting {key}")))?;
                let from = self.sx.config_keys.locked().get(key).cloned();
                let default = crate::settings::DEFS
                    .iter()
                    .find(|d| d.key == key)
                    .map(|d| (d.default)());
                let origin = match (&from, default.as_ref() == Some(&v)) {
                    (Some((f, l)), _) => json!({"from": "config", "file": f, "line": l}),
                    (None, true) => json!({"from": "default"}),
                    (None, false) => json!({"from": "settings"}),
                };
                Ok(json!({"key": key, "value": v, "origin": origin}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    // ---- run, clear, reset -----------------------------------------------------------------
}
