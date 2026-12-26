//! Which parameters an action takes, and which settings are saved to the config file, asked of
//! the service and remembered. The built-in actions do not change while the program runs, so a
//! key press or a window opening never waits on the service for it. Only an answer is stored: a
//! failed ask stores nothing and is made again by the palette's worker, never on a key path.

use super::*;

/// The actions whose `config` parameter decides whether a preference is saved to the config file.
const PORTABLE_ACTIONS: [&str; 4] = [
    "settings.set",
    "settings.reset",
    "theme.apply",
    "workspace.defaults",
];

/// The argument names of `method` in an `actions.search` reply.
fn args_in(found: &Value, method: &str) -> Option<Vec<String>> {
    let args = found["results"]
        .as_array()?
        .iter()
        .find(|action| action["id"] == method)?["args"]
        .as_array()?;
    Some(
        args.iter()
            .filter_map(|arg| arg["name"].as_str().map(str::to_owned))
            .collect(),
    )
}

/// The keys of a `settings.list` reply that are saved to the config file.
fn portable_in(rows: &Value) -> Option<std::collections::HashSet<String>> {
    Some(
        rows.as_array()?
            .iter()
            .filter(|row| row["portable"] == true)
            .filter_map(|row| row["key"].as_str().map(str::to_owned))
            .collect(),
    )
}

impl App {
    /// Asks, once, at start. A failure leaves the answer unknown rather than "no".
    pub(super) fn warm_param_cache(&self) {
        for method in self.unknown_param_methods() {
            if let Ok(found) = self
                .rt
                .call("actions.search", json!({"query": method, "limit": 30}))
            {
                self.remember_params(&method, &found);
            }
        }
        if self.portable_unknown()
            && let Ok(rows) = self.rt.call("settings.list", json!({}))
        {
            self.remember_portable(&rows);
        }
    }

    /// The methods whose parameters are not known yet: the portable settings actions, and the
    /// actions a person's own keybindings run (so a custom binding can have the pane, tab,
    /// workspace or session it declares filled in without a service call on the key path).
    pub(super) fn unknown_param_methods(&self) -> Vec<String> {
        let cache = self.param_cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut methods: Vec<String> = PORTABLE_ACTIONS.iter().map(|m| (*m).to_owned()).collect();
        for binding in &self.user_bindings {
            if binding["default"] == false
                && let Some(action) = binding["action"].as_str()
                && !methods.iter().any(|m| m == action)
            {
                methods.push(action.to_owned());
            }
        }
        methods.retain(|m| !cache.contains_key(m));
        methods
    }

    pub(super) fn portable_unknown(&self) -> bool {
        self.portable_keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
    }

    pub(super) fn remember_params(&self, method: &str, found: &Value) {
        if let Some(names) = args_in(found, method) {
            self.param_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(method.to_owned(), names);
        }
    }

    pub(super) fn remember_portable(&self, rows: &Value) {
        if let Some(keys) = portable_in(rows) {
            *self.portable_keys.lock().unwrap_or_else(|e| e.into_inner()) = Some(keys);
        }
    }

    /// Whether `method` takes `param`. Unknown (never answered) reads as no.
    pub(super) fn action_accepts_param(&self, method: &str, param: &str) -> bool {
        self.param_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(method)
            .is_some_and(|names| names.iter().any(|name| name == param))
    }

    /// Whether a setting is saved to the config file (a client setting).
    pub(super) fn is_portable_setting(&self, key: &str) -> bool {
        self.portable_keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|keys| keys.contains(key))
    }
}
