use std::collections::BTreeMap;

use crate::settings::{self, DEFS, Def, Settings};

use super::{scripting::ConfigSource, *};

#[derive(Clone, PartialEq)]
struct Layer {
    value: Option<Value>,
    approved: Option<Value>,
    source: Option<ConfigSource>,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    reset: bool,
    bulk_reset: bool,
    client: Option<String>,
    layers: BTreeMap<&'static str, Layer>,
    file: Option<FileLayer>,
}

#[derive(Clone, PartialEq)]
struct FileLayer {
    key: &'static str,
    path: PathBuf,
    value: Option<Value>,
}

#[derive(Clone)]
pub(super) struct Change {
    pub(super) reset: bool,
    replaying_reset: bool,
    expected: Snapshot,
    restore: Snapshot,
}

fn read_layer(
    settings: &Settings,
    sources: &BTreeMap<String, ConfigSource>,
    client: Option<&str>,
    key: &str,
) -> Layer {
    match client {
        Some(client) => Layer {
            value: settings
                .per_client
                .get(client)
                .and_then(|values| values.get(key))
                .cloned(),
            approved: None,
            source: None,
        },
        None => Layer {
            value: settings.values.get(key).cloned(),
            approved: settings.consent.approved.get(key).cloned(),
            source: sources.get(key).cloned(),
        },
    }
}

impl FileLayer {
    fn read(rt: &Runtime, key: &'static str) -> Result<Self, ErrorBody> {
        let (path, _) = rt.config_path(&json!({}))?;
        let value = rt
            .config_text(&json!({}))?
            .map(|(text, _, is_toml)| {
                if !is_toml {
                    return Err(err(
                        "invalid_params",
                        "Edit history needs the active config.toml file.",
                    ));
                }
                let parsed = crate::userconfig::parse(&text);
                if parsed.fatal {
                    return Err(err(
                        "invalid_params",
                        "Repair config.toml before replaying this setting change.",
                    ));
                }
                Ok(parsed.values.get(key).map(|(value, _)| value.clone()))
            })
            .transpose()?
            .flatten();
        Ok(Self { key, path, value })
    }
}

impl Snapshot {
    pub(super) fn before(rt: &Runtime, method: &str, params: &Value) -> Option<Self> {
        let reset = method == "settings.reset";
        let client = params["client"].as_str().map(str::to_owned);
        let visible_keys = DEFS.iter().filter(|def| {
            // The window records this one by itself; it is nobody's edit to undo.
            if def.key == "ui.zoom_base_font" {
                return false;
            }
            if let Some(key) = params["key"].as_str() {
                return key == def.key;
            }
            reset
                && (params["all"] == true
                    || params["section"].as_str().is_some_and(|section| {
                        def.key
                            .split_once('.')
                            .is_some_and(|(group, _)| section == group)
                    }))
                && rt.device_policy.lock(def.key).is_none()
        });
        let layers = {
            let settings = rt.settings.locked();
            let sources = rt.sx.config_keys.locked();
            visible_keys
                .map(|def| {
                    (
                        def.key,
                        read_layer(&settings, &sources, client.as_deref(), def.key),
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        if layers.is_empty() {
            return None;
        }
        let file = if params["config"] == true {
            Some(FileLayer::read(rt, layers.first_key_value()?.0).ok()?)
        } else {
            None
        };
        Some(Self {
            reset,
            bulk_reset: reset && layers.len() > 1,
            client,
            layers,
            file,
        })
    }

    fn reread(&self, rt: &Runtime) -> Result<Self, ErrorBody> {
        let layers = {
            let settings = rt.settings.locked();
            let sources = rt.sx.config_keys.locked();
            self.layers
                .keys()
                .map(|&key| {
                    (
                        key,
                        read_layer(&settings, &sources, self.client.as_deref(), key),
                    )
                })
                .collect()
        };
        let file = self
            .file
            .as_ref()
            .map(|file| FileLayer::read(rt, file.key))
            .transpose()?;
        Ok(Self {
            layers,
            file,
            reset: self.reset,
            bulk_reset: self.bulk_reset,
            client: self.client.clone(),
        })
    }

    pub(super) fn inverse(mut self, rt: &Runtime) -> Option<Change> {
        let mut expected = self.reread(rt).ok()?;
        let file_key = self.file.as_ref().map(|file| file.key);
        self.layers
            .retain(|key, old| Some(*key) == file_key || expected.layers.get(key) != Some(old));
        expected
            .layers
            .retain(|key, _| self.layers.contains_key(key));
        if self.layers == expected.layers && self.file == expected.file {
            return None;
        }
        Some(Change {
            reset: self.reset,
            replaying_reset: false,
            expected,
            restore: self,
        })
    }
}

impl Change {
    fn validate(
        &self,
        rt: &Runtime,
        confirm: bool,
    ) -> Result<Vec<(&'static str, Value)>, ErrorBody> {
        let mut updates = Vec::new();
        for (&key, desired) in &self.restore.layers {
            let def = DEFS
                .iter()
                .find(|def| def.key == key)
                .ok_or_else(|| stale("The setting"))?;
            let value = effective(def, desired);
            let caller = crate::access::current();
            let mut params = json!({"key": key, "client": self.restore.client});
            let action = if let Some(value) = &desired.value {
                params["value"] = value.clone();
                "settings.set"
            } else {
                "settings.reset"
            };
            rt.gate(&caller, action, &params)?;
            rt.pack_gate(action)?;
            rt.check_setting_value(def, &value)?;
            if key == "connections.protection" && value == false && rt.protection_on() {
                return Err(err(
                    "denied",
                    "Undo would turn off connection protection. Review the protection setting and change it directly.",
                ));
            }
            // Raising a consent setting asks first wherever a person does it; a replay cannot ask.
            // (`packs.*` ask through `check_pack_switch` below, with `confirm`.)
            if self.restore.client.is_none()
                && settings::is_consent_key(key)
                && !key.starts_with("packs.")
                && value != false
                && value != "off"
                && self
                    .expected
                    .layers
                    .get(key)
                    .is_none_or(|now| effective(def, now) != value)
            {
                return Err(err(
                    "denied",
                    format!(
                        "Undo or redo would change {key} to a value that asks for your consent. Change it in Settings, where it asks first."
                    ),
                ));
            }
            if let Some(client) = self.restore.client.as_deref() {
                if settings::scope_of(key) != "client" || !settings::client_ok(client) {
                    return Err(stale("The client setting"));
                }
            } else if let Some(value) = value.as_str() {
                rt.check_pack_switch(key, value, confirm)?;
            }
            updates.push((key, value));
        }
        Ok(updates)
    }

    pub(super) fn apply(mut self, rt: &Arc<Runtime>, confirm: bool) -> Result<Self, ErrorBody> {
        let _config_gate = self
            .restore
            .file
            .is_some()
            .then(crate::userconfig_edit::gate);
        let current = self.expected.reread(rt)?;
        if current.layers != self.expected.layers || current.file != self.expected.file {
            return Err(stale("The setting"));
        }
        if self.replaying_reset && self.restore.bulk_reset && !confirm {
            return Err(err(
                "confirmation_required",
                "Redo resets more than one setting. Review the change and confirm to continue.",
            ));
        }
        let updates = self.validate(rt, confirm)?;
        // Run the fresh-action preflight and apply the batch as one store change. In particular,
        // a later locked or invalid setting must not leave the earlier ones changed.
        let sequence = {
            let mut settings = rt.settings.locked();
            crate::runtime::refuse_if_handed_off(&settings.store.frozen)?;
            {
                let sources = rt.sx.config_keys.locked();
                if self.expected.layers.iter().any(|(&key, value)| {
                    read_layer(&settings, &sources, self.restore.client.as_deref(), key) != *value
                }) {
                    return Err(stale("The setting"));
                }
            }
            if let Some(file) = &self.restore.file {
                let (section, key) =
                    settings::portable_key(file.key, self.restore.client.as_deref())?;
                let item = file
                    .value
                    .as_ref()
                    .map(crate::userconfig_edit::setting_value)
                    .transpose()?;
                rt.edit_toml(section, &[(key, item)])?;
            }
            if let Some(client) = self.restore.client.as_deref() {
                let missing_client = !settings.per_client.contains_key(client);
                if missing_client
                    && settings.per_client.len() >= settings::MAX_CLIENTS
                    && self
                        .restore
                        .layers
                        .values()
                        .any(|layer| layer.value.is_some())
                {
                    return Err(err(
                        "busy",
                        "Too many clients have settings of their own. Close an unused client and retry.",
                    ));
                }
                for (&key, layer) in &self.restore.layers {
                    if let Some(value) = &layer.value {
                        settings
                            .per_client
                            .entry(client.into())
                            .or_default()
                            .insert(key.into(), value.clone());
                    } else if let Some(values) = settings.per_client.get_mut(client) {
                        values.remove(key);
                    }
                }
                0
            } else {
                let mut sources = rt.sx.config_keys.locked();
                for (key, value) in &updates {
                    let layer = &self.restore.layers[key];
                    if let Some(value) = &layer.value {
                        settings.values.insert((*key).into(), value.clone());
                    } else {
                        settings.values.remove(*key);
                    }
                    if let Some(source) = &layer.source {
                        // A portable edit may move the key's line while recreating it. Preserve
                        // the restored layer's active state and the file's new line number.
                        if let Some(current) = sources.get_mut(*key)
                            && self.restore.file.is_some()
                            && current.file == source.file
                        {
                            current.active = source.active;
                        } else {
                            sources.insert((*key).into(), source.clone());
                        }
                    } else {
                        sources.remove(*key);
                    }
                    settings
                        .consent
                        .approve(key, layer.approved.as_ref().unwrap_or(value));
                }
                settings.renew_opt_in();
                settings.save()
            }
        };
        // This is normally done during a confirmed pack switch. All validation above is pure,
        // so a rejected group edit can never suspend unrelated tasks.
        if confirm
            && updates
                .iter()
                .any(|(key, value)| *key == "packs.teamwork" && value == "off")
        {
            rt.suspend_teamwork_tasks();
        }
        rt.acknowledge_settings(sequence)?;
        for (key, value) in updates {
            rt.agent_wait.publish_all();
            rt.emit(
                "settings.changed",
                json!({
                    "key": key,
                    "value": settings::shown_value(key, value),
                    "scope": settings::scope_of(key),
                    "client": self.restore.client,
                }),
            );
            if self.restore.client.is_none() {
                rt.pack_setting_changed(key);
            }
            if settings::is_consent_key(key) {
                rt.consent_settle();
            }
            if key == "mcp.grant" {
                rt.opt_in_changed();
            }
        }
        self.expected = self.restore.reread(rt)?;
        self.restore = current;
        self.replaying_reset = self.reset && !self.replaying_reset;
        Ok(self)
    }
}

fn effective(def: &Def, layer: &Layer) -> Value {
    layer
        .value
        .clone()
        .or_else(|| {
            (def.key == "mcp.grant")
                .then(|| layer.approved.clone())
                .flatten()
        })
        .unwrap_or_else(def.default)
}
