use super::*;
use serde_json::json;

impl App {
    /// Runs a person's custom keybinding (the `Exact` arm of key handling). The stored params are
    /// used as given, except: null or a non-object becomes an empty object; the pane, tab,
    /// workspace and session the action declares and the binding left unset are filled from the
    /// window's current scope (Core refuses parameters an action does not declare, so only the
    /// declared ones are added); and the window flows that ask before they destroy run their own
    /// confirmation. Rename actions open their inline field, as they do from the palette.
    pub(super) fn run_user_binding(&mut self, action: &str, params: &Value) {
        if self.rename_focused(action, params) {
            return;
        }
        match action {
            "pane.close" | "pane.terminate" | "pane.close_others" => {
                let params = self.binding_params(action, params, "pane", &self.focused.clone());
                self.open_confirm(action, params);
            }
            "tab.close" | "tab.close_others" => {
                let params = self.binding_params(action, params, "tab", &self.tab.clone());
                self.open_confirm(action, params);
            }
            "workspace.close" => {
                let params =
                    self.binding_params(action, params, "workspace", &self.workspace.clone());
                self.open_confirm(action, params);
            }
            "app.quit_all" => {
                let params = self.fill_binding_scope(action, params);
                self.open_confirm(action, params);
            }
            "tab.create" => {
                let params =
                    self.binding_params(action, params, "workspace", &self.workspace.clone());
                self.create_tab(params);
            }
            _ => {
                let params = self.fill_binding_scope(action, params);
                if self.proxy.is_some() {
                    self.launch_action(action.to_owned(), params);
                } else {
                    self.action(action, params);
                }
            }
        }
    }

    /// The binding's params as an object (null or non-object becomes `{}`), with every scope
    /// reference the action declares and the binding did not set filled from the current window.
    fn fill_binding_scope(&self, action: &str, params: &Value) -> Value {
        let mut object = params.as_object().cloned().unwrap_or_default();
        let scope = self.palette_scope();
        for key in ["pane", "tab", "workspace", "session"] {
            if !object.contains_key(key)
                && self.action_accepts_param(action, key)
                && let Some(value) = scope.get(key).filter(|v| v.as_str() != Some(""))
            {
                object.insert(key.to_owned(), value.clone());
            }
        }
        Value::Object(object)
    }

    /// Like `fill_binding_scope`, but also guarantees `key` carries `value` for a window flow that
    /// needs it even when the action's declared parameters were never fetched.
    fn binding_params(&self, action: &str, params: &Value, key: &str, value: &str) -> Value {
        let mut filled = self.fill_binding_scope(action, params);
        if !value.is_empty()
            && filled
                .get(key)
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            && let Some(object) = filled.as_object_mut()
        {
            object.insert(key.to_owned(), json!(value));
        }
        filled
    }

    pub(super) fn launch_action(&mut self, name: String, params: Value) {
        if name == "tab.create" {
            self.create_tab(params);
            return;
        }
        if name == update::ACTION {
            self.start_update_check();
            return;
        }
        self.settings_action_started(&name);
        if matches!(name.as_str(), "host.copy_to" | "host.copy_from") {
            self.run_one_transfer(&name, params);
            return;
        }
        self.note_worktree_remove(&name, &params);
        let Some(proxy) = self.proxy.clone() else {
            self.call_in_place(&name, params);
            return;
        };
        let rt = self.rt.clone();
        let primary = !Backend::independent_action(&name);
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.launch_failed(&name, "busy", error.message);
                return;
            }
        };
        if self.action_dispatch.is_none() {
            self.action_dispatch = Dispatch::start(rt.clone(), "window-actions");
        }
        let queued_name = name.clone();
        if !self.action_dispatch.as_ref().is_some_and(|queue| {
            queue.submit(move |worker| {
                let reply = if let Some(change) = change {
                    change.call(&name, params)
                } else if primary {
                    rt.call_on_window_connection(&name, params)
                } else {
                    worker.call(&name, params)
                };
                let result =
                    reply.unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
                let _ = proxy.send_event(UserEvent::ActionComplete(name, result));
            })
        }) {
            self.launch_failed(
                &queued_name,
                "queue_full",
                "Window action queue is full".into(),
            );
        }
    }

    /// The action never started. A task form or a worktree form that was waiting for it comes
    /// back, with what was typed, and shows the reason; otherwise the reason is a notice titled
    /// by the action. A close that never ran leaves no undo to offer.
    pub(super) fn launch_failed(&mut self, name: &str, code: &str, message: String) {
        let reply = json!({"error": {"code": code, "message": message}});
        if name == "sshkey.list" {
            // The Keys view would otherwise wait on its Loading state.
            self.keys_listed(&reply);
        }
        // A Settings page waiting for this action gets its answer, so it comes back.
        self.settings_action_done(name, &reply);
        if self.task_answered(name, &reply) || self.worktree_form_complete(name, &reply) {
            return;
        }
        if name == "pane.close" {
            self.pending_undo = None;
        }
        let title = self.failure_title(name);
        if code == "queue_full" {
            self.busy(&title, "window_action_queue_full");
        } else {
            self.failed(&title, &message);
        }
    }
}
