//! Running a person's own key binding.
//!
//! The stored params are used as given (null or a non-object becomes `{}`), plus the ids the
//! action requires and the binding left out.

use super::*;

/// Whether stored params already say what the action acts on.
fn targeted(params: &serde_json::Map<String, Value>) -> bool {
    params.get("all") == Some(&Value::Bool(true))
        || [
            "pane",
            "tab",
            "workspace",
            "session",
            "anchor",
            "agent",
            "target",
        ]
        .iter()
        .any(|key| params.get(*key).is_some_and(Value::is_string))
}

impl App {
    /// Runs a person's custom keybinding (the `Exact` arm of key handling). Window flows that ask
    /// before they destroy run their own confirmation, unless the binding stores `confirm:true`.
    /// Rename actions open their inline field, as they do from the palette.
    pub(super) fn run_user_binding(&mut self, action: &str, params: &Value) {
        // A page tab holds no pane: what a binding would do to the pane behind it is not done.
        if self.window_tab_front()
            && (action.starts_with("pane.")
                || action.starts_with("session.")
                || action == "tab.close_others")
        {
            self.announce("Not available in this tab".to_owned());
            return;
        }
        if action == pick::recently_closed::REOPEN_LAST {
            self.reopen_last_closed();
            return;
        }
        if action == "session.find"
            && (params.is_null() || params.as_object().is_some_and(|params| params.is_empty()))
        {
            self.open_find();
            return;
        }
        if action == layout_picker::ACTION
            && (params.is_null() || params.as_object().is_some_and(|params| params.is_empty()))
        {
            self.open_layout_picker();
            return;
        }
        if matches!(action, "edit.undo" | "edit.redo" | "keys.mode") {
            self.launch_action(action.into(), self.fill_binding_scope(action, params));
            return;
        }
        if self.rename_focused(action, params) {
            return;
        }
        let asked = params["confirm"] == true;
        let own = match action {
            "pane.close" | "pane.terminate" | "pane.close_others" => {
                Some(("pane", self.focused.clone()))
            }
            "tab.close" | "tab.close_others" => Some(("tab", self.shown_tab_id().to_owned())),
            "workspace.close" | "tab.create" => Some(("workspace", self.workspace.clone())),
            _ => None,
        };
        let mut params = match &own {
            Some((key, value)) => self.binding_params(action, params, key, value),
            None => self.fill_binding_scope(action, params),
        };
        if action == "tab.broadcast"
            && let Some(params) = params.as_object_mut()
        {
            params.remove("confirm");
        }
        match action {
            "tab.broadcast" => self.launch_action(action.into(), params),
            "tab.create" => self.create_tab(params),
            "pane.close" | "pane.terminate" | "pane.close_others" | "tab.close"
            | "tab.close_others" | "workspace.close" | "app.quit_all"
                if !asked =>
            {
                self.open_confirm(action, params)
            }
            _ => self.action(action, params),
        }
    }

    /// The binding's params as an object, with each id the action requires (its pane, tab,
    /// workspace or session) filled from the window when the binding leaves that ID out.
    /// An optional one is left out, so the service's own default stands.
    pub(super) fn fill_binding_scope(&self, action: &str, params: &Value) -> Value {
        let mut object = params.as_object().cloned().unwrap_or_default();
        if object.get("all") != Some(&Value::Bool(true)) {
            let scope = self.palette_scope();
            for key in ["pane", "tab", "workspace", "session"] {
                if !object.contains_key(key)
                    && self.action_requires_id(action, key)
                    && let Some(value) = scope.get(key).filter(|v| v.as_str() != Some(""))
                {
                    object.insert(key.to_owned(), value.clone());
                }
            }
        }
        Value::Object(object)
    }

    /// Like `fill_binding_scope`, but also guarantees `key` carries `value` for a window flow that
    /// needs it.
    fn binding_params(&self, action: &str, params: &Value, key: &str, value: &str) -> Value {
        let mut filled = self.fill_binding_scope(action, params);
        if !value.is_empty()
            && let Some(object) = filled.as_object_mut()
            && !targeted(object)
        {
            object.insert(key.to_owned(), json!(value));
        }
        filled
    }
}
