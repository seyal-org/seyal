use super::*;
use serde_json::json;

impl App {
    pub(super) fn launch_action(&mut self, name: String, params: Value) {
        self.launch(name, params, false);
    }

    /// `launch_action` for a key binding: it does not hold the window's connection, so the next
    /// chord is not refused as busy. Actions that share the connection's state still use it.
    pub(super) fn launch_bound(&mut self, name: String, params: Value) {
        let shares = ["core.", "buffer.", "events.", "clipboard."]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        self.launch(name, params, !shares);
    }

    fn launch(&mut self, name: String, params: Value, own_connection: bool) {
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
        let primary = !own_connection && !Backend::independent_action(&name);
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
