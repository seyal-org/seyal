use super::*;
use serde_json::json;

impl App {
    pub(super) fn launch_action(&mut self, name: String, params: Value) {
        self.launch_asked(name, params, Value::Null);
    }

    /// [`App::launch_action`] for a request whose identity comes back on the reply
    /// (`cx::requests`): an answer is then never taken for another request's.
    pub(in crate::app) fn launch_asked(&mut self, name: String, params: Value, asked: Value) {
        if self.cx_action(&name, &params) {
            return;
        }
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
            self.call_in_place(&name, params, &asked);
            return;
        };
        let rt = self.rt.clone();
        let primary = !Backend::independent_action(&name);
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.launch_failed_asked(&name, "busy", error.message, &asked);
                return;
            }
        };
        if self.action_dispatch.is_none() {
            self.action_dispatch = Dispatch::start(rt.clone(), "window-actions");
        }
        let connect = self.cx.connects.launched(&name, &params);
        let queued_name = name.clone();
        let queued_asked = asked.clone();
        if !self.action_dispatch.as_ref().is_some_and(|queue| {
            queue.submit(move |worker| {
                let reply = if let Some(change) = change {
                    change.call(&name, params)
                } else if let Some(cancelled) = connect {
                    cx::queued::connect(&cancelled, params, |name, params| {
                        worker.call(name, params)
                    })
                } else if primary {
                    rt.call_on_window_connection(&name, params)
                } else {
                    worker.call(&name, params)
                };
                let mut result =
                    reply.unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
                cx::requests::attach(&mut result, &asked);
                let _ = proxy.send_event(UserEvent::ActionComplete(name, result));
            })
        }) {
            self.launch_failed_asked(
                &queued_name,
                "queue_full",
                "Window action queue is full".into(),
                &queued_asked,
            );
        }
    }

    /// The action never started. A task form or a worktree form that was waiting for it comes
    /// back, with what was typed, and shows the reason; otherwise the reason is a notice titled
    /// by the action. A close that never ran leaves no undo to offer.
    #[cfg(test)]
    pub(super) fn launch_failed(&mut self, name: &str, code: &str, message: String) {
        self.launch_failed_asked(name, code, message, &Value::Null);
    }

    fn launch_failed_asked(&mut self, name: &str, code: &str, message: String, asked: &Value) {
        let mut reply = json!({"error": {"code": code, "message": message}});
        cx::requests::attach(&mut reply, asked);
        if self.cx_answered(name, &reply) {
            return;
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
