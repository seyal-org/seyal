//! Which parameters an action takes, asked of the service once and remembered. The built-in
//! actions do not change while the program runs, so a key press or a window opening never waits
//! on the service for it.

use super::*;

/// The actions whose `config` parameter decides whether a preference is saved to the config file.
const PORTABLE_ACTIONS: [&str; 4] = [
    "settings.set",
    "settings.reset",
    "theme.apply",
    "workspace.defaults",
];

impl App {
    /// Fills the remembered answers at start, before any key or window needs them.
    pub(super) fn warm_param_cache(&self) {
        for method in PORTABLE_ACTIONS {
            self.action_accepts_param(method, "config");
        }
        self.is_portable_setting("");
    }

    /// Whether a setting is saved to the config file (a client setting), from one listing of the
    /// settings read at start.
    pub(super) fn is_portable_setting(&self, key: &str) -> bool {
        let mut keys = self
            .portable_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let keys = keys.get_or_insert_with(|| {
            self.rt
                .call("settings.list", json!({}))
                .ok()
                .and_then(|rows| {
                    Some(
                        rows.as_array()?
                            .iter()
                            .filter(|row| row["portable"] == true)
                            .filter_map(|row| row["key"].as_str().map(str::to_owned))
                            .collect(),
                    )
                })
                .unwrap_or_default()
        });
        keys.contains(key)
    }

    pub(super) fn action_accepts_param(&self, method: &str, param: &str) -> bool {
        let mut cache = self
            .param_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let names = cache.entry(method.to_owned()).or_insert_with(|| {
            self.rt
                .call("actions.search", json!({"query": method, "limit": 30}))
                .ok()
                .and_then(|found| {
                    found["results"]
                        .as_array()?
                        .iter()
                        .find(|action| action["id"] == method)?["args"]
                        .as_array()
                        .map(|args| {
                            args.iter()
                                .filter_map(|arg| arg["name"].as_str().map(str::to_owned))
                                .collect()
                        })
                })
                .unwrap_or_default()
        });
        names.iter().any(|name| name == param)
    }
}
