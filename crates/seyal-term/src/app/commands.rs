use super::*;
use serde_json::json;

#[cfg(test)]
thread_local! {
    /// The actions this thread's window launched, for tests that Return never acts at once.
    pub(in crate::app) static LAUNCHED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The actions Core refused this window's call for, with the code (tests only).
    pub(in crate::app) static REFUSED: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl App {
    pub(super) fn launch_action(&mut self, name: String, params: Value) {
        self.launch_asked(name, params, Value::Null);
    }

    /// [`App::launch_action`] for a request whose identity comes back on the reply
    /// (`cx::requests`): an answer is then never taken for another request's.
    pub(in crate::app) fn launch_asked(&mut self, name: String, params: Value, asked: Value) {
        #[cfg(test)]
        LAUNCHED.with(|log| log.borrow_mut().push(name.clone()));
        // The page leaves for what this window launched to show; a pane action is refused.
        if self.page_refuses(&name, &params) {
            return;
        }
        if self.cx_action(&name, &params)
            || self.window_tab_action(&name, &params)
            || self.review_action(&name, &params)
            || self.place_action(&name, &params)
        {
            return;
        }
        if name == "tab.create" {
            self.create_tab(params);
            return;
        }
        if name == "keys.mode" && params["mode"] == "pane" {
            self.arrange_panes();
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
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.launch_failed_asked(&name, "busy", error.message, &asked);
                return;
            }
        };
        let connect = self.cx.connects.launched(&name, &params);
        let queued_name = name.clone();
        let queued_asked = asked.clone();
        let queue = self.action_queue(&name, &params);
        if !queue.is_some_and(|queue| {
            queue.submit(move |worker| {
                let reply = run_action(&rt, worker, &name, params, change, connect);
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

    /// The queue a launched action waits in, its worker started on first use.
    pub(super) fn action_queue(&mut self, name: &str, params: &Value) -> Option<&Dispatch> {
        let (queue, label) = if Backend::read_queue_action(name, params) {
            (&mut self.read_dispatch, "window-reads")
        } else {
            (&mut self.action_dispatch, "window-actions")
        };
        if queue.is_none() {
            *queue = Dispatch::start(self.rt.clone(), label);
        }
        queue.as_ref()
    }

    /// The action never started. A task form or a worktree form that was waiting for it comes
    /// back, with what was typed, and shows the reason; otherwise the reason is a notice titled
    /// by the action. A close that never ran leaves no undo to offer.
    #[cfg(test)]
    pub(super) fn launch_failed(&mut self, name: &str, code: &str, message: String) {
        self.launch_failed_asked(name, code, message, &Value::Null);
    }

    pub(super) fn launch_failed_asked(
        &mut self,
        name: &str,
        code: &str,
        message: String,
        asked: &Value,
    ) {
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

/// A launched action's call, on the worker: on the worker's own connection, or the window's for
/// the commands that share its state.
pub(super) fn run_action(
    rt: &Backend,
    worker: &mut dispatch::ServiceWorker,
    name: &str,
    params: Value,
    change: Option<backend::ConnectionChange>,
    connect: Option<Arc<AtomicBool>>,
) -> backend::CallResult {
    if let Some(change) = change {
        change.call(name, params)
    } else if let Some(cancelled) = connect {
        cx::queued::connect(&cancelled, params, |name, params| worker.call(name, params))
    } else if name == pick::recently_closed::REOPEN_LAST {
        pick::recently_closed::reopen_last(|method, params| worker.call(method, params))
    } else if Backend::independent_action(name) {
        worker.call(name, params)
    } else {
        rt.call_on_window_connection(name, params)
    }
}
