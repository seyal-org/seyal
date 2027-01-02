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
        // A key bound to the set form of zoom has no value to set: it is the toggle, as it was meant
        // (the keys written by earlier builds say `pane.zoom` with no `on`).
        if action == "pane.zoom" && params.get("on").is_none() {
            return self.run_user_binding("pane.zoom_toggle", params);
        }
        // Focus goes round at the edge, as a prefix key `o` is meant to. The keys written by earlier
        // builds lack `wrap`; they are treated when they run, so nobody has to choose the style again.
        if action == "pane.cycle" && params.get("wrap").is_none() {
            let mut with = params.as_object().cloned().unwrap_or_default();
            with.insert("wrap".into(), json!(true));
            return self.run_user_binding(action, &Value::Object(with));
        }
        if action == pick::recently_closed::REOPEN_LAST {
            self.reopen_last_closed();
            return;
        }
        if action == "window.close" {
            self.close_this_window();
            return;
        }
        if action == "session.search"
            && (params.is_null() || params.as_object().is_some_and(|params| params.is_empty()))
        {
            self.open_pane_search();
            return;
        }
        if action == "copymode.enter" && params["session"].is_null() {
            self.start_copy_mode();
            return;
        }
        if action == "help.keys" {
            self.open_keymap();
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
            "tab.close" | "tab.close_others" => Some(("tab", self.tab.clone())),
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

    /// The window's copy mode on the focused pane (and the panes typed into with it): Core
    /// enters it for each session and the window takes the keys from then on.
    pub(super) fn start_copy_mode(&mut self) {
        self.copy_sessions =
            multifocus_copy_sessions(&self.last_layout, &self.views, &self.focused);
        for session in &self.copy_sessions {
            let _ = self.rt.call("copymode.enter", json!({"session":session}));
        }
        self.copy_mode = !self.copy_sessions.is_empty();
        self.force_dirty = true;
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
