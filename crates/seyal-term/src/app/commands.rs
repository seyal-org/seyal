use super::*;
use serde_json::json;

impl App {
    /// Starts an action; false when it was refused before it ran (its answer will never come).
    pub(super) fn launch_action(&mut self, name: String, params: Value) -> bool {
        if name == "tab.create" {
            self.create_tab(params);
            return true;
        }
        if name == update::ACTION {
            self.start_update_check();
            return true;
        }
        self.note_worktree_remove(&name, &params);
        let Some(proxy) = self.proxy.clone() else {
            self.call_in_place(&name, params);
            return true;
        };
        let rt = self.rt.clone();
        let primary = !Backend::independent_action(&name);
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.toast(error.message);
                return false;
            }
        };
        if self.action_dispatch.is_none() {
            self.action_dispatch = Dispatch::start(rt.clone(), "window-actions");
        }
        // Where a new ssh session goes is decided now, not when its answer arrives.
        let target = (name == "remote.session").then(|| self.focused.clone());
        // A host action's answer names its request: the failure has no host id of its own.
        let asked = if name.starts_with("host.") {
            params.clone()
        } else {
            Value::Null
        };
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
                let _ = proxy.send_event(UserEvent::ActionComplete(name, asked, result));
            })
        }) {
            self.toast("Window action queue is full");
            return false;
        }
        if let Some(target) = target {
            self.conn.ssh_targets.push_back(target);
        }
        true
    }
}
