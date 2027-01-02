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

/// One parameter of an action, as the service describes it.
#[derive(Clone, Debug)]
pub(super) struct Param {
    name: String,
    required: bool,
    kind: String,
}

/// The parameters of `method` in a list of action rows.
fn args_in(rows: &Value, method: &str) -> Option<Vec<Param>> {
    let args = rows
        .as_array()?
        .iter()
        .find(|action| action["id"] == method)?["args"]
        .as_array()?;
    Some(
        args.iter()
            .filter_map(|arg| {
                Some(Param {
                    name: arg["name"].as_str()?.to_owned(),
                    required: arg["required"] == true,
                    kind: arg["type"].as_str().unwrap_or_default().to_owned(),
                })
            })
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
    /// Asks for whatever is not known yet in one read of the action list, however many actions
    /// are bound. A failure leaves the answer unknown rather than "no", and is asked again.
    pub(super) fn warm_param_cache(&mut self) {
        let unknown = self.unknown_param_methods();
        if !unknown.is_empty() {
            match self.read_answer("actions.list", json!({})) {
                Some(listed) => {
                    let rows = listed.get("actions").unwrap_or(&listed);
                    for method in unknown {
                        self.remember_rows(&method, rows);
                    }
                }
                None => self.reread_failed(super::reread::what::BINDINGS),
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

    pub(super) fn params_unknown(&self, method: &str) -> bool {
        !self
            .param_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(method)
    }

    /// Takes in an `actions.search` reply about `method`.
    pub(super) fn remember_params(&self, method: &str, found: &Value) {
        self.remember_rows(method, &found["results"]);
    }

    fn remember_rows(&self, method: &str, rows: &Value) {
        if let Some(params) = args_in(rows, method) {
            self.param_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(method.to_owned(), params);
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
            .is_some_and(|params| params.iter().any(|p| p.name == param))
    }

    /// Whether `method` cannot run without `id`, a string naming what it acts on.
    pub(super) fn action_requires_id(&self, method: &str, id: &str) -> bool {
        self.param_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(method)
            .is_some_and(|params| {
                params.iter().any(|p| {
                    p.name == id && p.required && matches!(p.kind.as_str(), "string" | "any")
                })
            })
    }

    /// Whether choosing `row` would still ask for a value once the row's own values are in: a
    /// required parameter (or one the catalogue asks for) that nothing has filled. Unknown
    /// parameters read as nothing to ask, so an unknown row is never chosen for the person.
    pub(super) fn row_asks(&self, row: &Value) -> bool {
        let method = row["name"].as_str().unwrap_or("");
        let cache = self.param_cache.lock().unwrap_or_else(|e| e.into_inner());
        let Some(params) = cache.get(method) else {
            return false;
        };
        let listed = |key: &str, name: &str| {
            row[key]
                .as_array()
                .is_some_and(|names| names.iter().any(|n| n == name))
        };
        params.iter().any(|p| {
            (p.required || listed("require", &p.name) || listed("fields", &p.name))
                && !super::form_build::HIDDEN.contains(&p.name.as_str())
                && !matches!(
                    p.name.as_str(),
                    "pane" | "tab" | "workspace" | "session" | "agent"
                )
                && row["preset"]
                    .get(p.name.as_str())
                    .is_none_or(Value::is_null)
        })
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
