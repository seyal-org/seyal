use super::*;
use serde_json::json;

impl App {
    pub(super) fn launch_action(&mut self, name: String, params: Value) {
        if name == "tab.create" {
            self.create_tab(params);
            return;
        }
        if name == update::ACTION {
            self.start_update_check();
            return;
        }
        let (name, params) = self.window_action(name, params);
        self.note_worktree_remove(&name, &params);
        let Some(proxy) = self.proxy.clone() else {
            self.call_in_place(&name, params);
            return;
        };
        self.submit_action(name, params, move |name, host, result| {
            let _ = proxy.send_event(UserEvent::ActionComplete(name, host, result));
        });
    }

    pub(super) fn window_action(&self, name: String, mut params: Value) -> (String, Value) {
        // The legacy palette entry asks for a host. The pane request uses a distinct wire
        // action so an older service will reject it before opening SSH.
        let name = if name == "remote.session" {
            "remote.open_session".to_owned()
        } else {
            name
        };
        if name == "remote.open_session"
            && params["pane"].is_null()
            && let Some(fields) = params.as_object_mut()
        {
            fields.insert("pane".into(), json!(self.focused));
        }
        (name, params)
    }

    pub(super) fn submit_action(
        &mut self,
        name: String,
        params: Value,
        complete: impl FnOnce(String, Option<String>, Value) + Send + 'static,
    ) {
        let rt = self.rt.clone();
        let primary = !Backend::independent_action(&name);
        let change = match rt.begin_connection_change(&name) {
            Ok(change) => change,
            Err(error) => {
                self.toast(error.message);
                return;
            }
        };
        if self.action_dispatch.is_none() {
            self.action_dispatch = Dispatch::start(rt.clone(), "window-actions");
        }
        let host = if name == "host.connect" {
            params["host_id"].as_str().map(str::to_owned)
        } else {
            None
        };
        let completing_host = host.clone();
        if self.action_dispatch.as_ref().is_some_and(|queue| {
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
                complete(name, completing_host, result);
            })
        }) {
            if let Some(host) = host {
                *self.conn.connecting.entry(host).or_default() += 1;
                self.force_dirty = true;
            }
        } else {
            self.toast("Window action queue is full");
        }
    }
}
