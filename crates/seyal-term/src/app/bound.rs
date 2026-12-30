//! Running a person's own key binding.
//!
//! The stored params are used as given (null or a non-object becomes `{}`), plus the ids the
//! action requires and the binding left out. A binding that moves focus or changes what typing
//! reaches holds the keys typed after it until the window has followed, so none lands in the pane
//! it was leaving.

use super::*;

/// How long typed keys are held for a bound action. Past it they are dropped rather than sent to
/// a pane the action may still move away from.
pub(super) const HOLD: Duration = Duration::from_secs(2);

/// A bound action whose reply the window is waiting for.
pub(super) struct Held {
    serial: u64,
    pub(super) until: Instant,
}

/// One reply of a held action: the action, its reply and the layout read after it.
pub(super) struct BoundReply {
    serial: u64,
    action: String,
    reply: Value,
    layout: Option<Value>,
}

/// The queue the replies come back on (bounded by the worker's own queue).
pub(super) struct Replies {
    tx: std::sync::mpsc::Sender<BoundReply>,
    rx: std::sync::mpsc::Receiver<BoundReply>,
}

impl Default for Replies {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Replies { tx, rx }
    }
}

/// Whether `action` can change the focused pane or what typed keys do.
fn moves_input(action: &str) -> bool {
    !action.ends_with(".wait")
        && ([
            "pane.",
            "tab.",
            "workspace.",
            "layout.",
            "session.",
            "copymode.",
        ]
        .iter()
        .any(|prefix| action.starts_with(prefix))
            || matches!(
                action,
                "attention.jump"
                    | "diff.view"
                    | "agent.start"
                    | "agent.start_preset"
                    | "remote.open_session"
                    | "remote.session"
                    | "kube.open_pane"
            ))
}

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
        // One after the other: the next acts on what the window shows once the first is done.
        if self.input_transition.pending {
            self.input_transition
                .push(DeferredInput::Bound(action.to_owned(), params.clone()));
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
        let params = match &own {
            Some((key, value)) => self.binding_params(action, params, key, value),
            None => self.fill_binding_scope(action, params),
        };
        match action {
            "tab.create" => self.create_tab(params),
            "pane.close" | "pane.terminate" | "pane.close_others" | "tab.close"
            | "tab.close_others" | "workspace.close" | "app.quit_all"
                if !asked =>
            {
                self.open_confirm(action, params)
            }
            _ => self.run_bound(action, params),
        }
    }

    fn run_bound(&mut self, action: &str, params: Value) {
        if !moves_input(action) {
            if self.proxy.is_some() {
                self.launch_bound(action.to_owned(), params);
            } else {
                self.action(action, params);
            }
            return;
        }
        if self.tab_dispatch.is_none() && self.proxy.is_some() {
            self.tab_dispatch = Dispatch::start(self.rt.clone(), "terminal-tabs");
        }
        let Some(worker) = &self.tab_dispatch else {
            // No event loop: run it here, in order.
            self.action(action, params);
            return;
        };
        let serial = self.bound_serial.wrapping_add(1);
        let (tx, proxy) = (self.bound_replies.tx.clone(), self.proxy.clone());
        let name = action.to_owned();
        let queued = worker.submit(move |worker| {
            // The worker's own connection: a slow action elsewhere does not make this one busy.
            let reply = worker
                .call(&name, params)
                .unwrap_or_else(|e| json!({"error":{"code":e.code,"message":e.message}}));
            let layout = worker.call("layout.get", json!({})).ok();
            let sent = tx.send(BoundReply {
                serial,
                action: name,
                reply,
                layout,
            });
            if sent.is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::BoundReady);
            }
        });
        if queued {
            self.bound_serial = serial;
            self.bound_held = Some(Held {
                serial,
                until: Instant::now() + HOLD,
            });
            self.input_transition.pending = true;
        } else {
            self.busy("Couldn\u{2019}t run the shortcut", "command_queue_full");
        }
    }

    /// Takes in the replies of held actions.
    pub(super) fn poll_bound(&mut self) {
        while let Ok(done) = self.bound_replies.rx.try_recv() {
            let current = self
                .bound_held
                .as_ref()
                .is_some_and(|held| held.serial == done.serial);
            let ok = done.reply.get("error").is_none() && done.layout.is_some();
            if current {
                self.bound_held = None;
                match done.layout {
                    Some(layout) => self.apply_layout(layout),
                    None => self.layout_dirty = true,
                }
            }
            self.action_answered(done.action, done.reply);
            if current {
                // A question the action raised is not answered by keys typed before it showed.
                self.complete_input_transition(ok && self.overlay == Overlay::None);
            } else {
                self.request_layout();
            }
        }
    }

    /// Gives up holding keys for an action that has not answered in time; returns when to look.
    pub(super) fn bound_tick(&mut self, now: Instant) -> Option<Instant> {
        if self
            .bound_held
            .as_ref()
            .is_some_and(|held| held.until <= now)
        {
            self.bound_held = None;
            if self.input_transition.has_events() {
                self.busy(
                    "Keys typed after the shortcut were dropped",
                    "bound_action_slow",
                );
            }
            self.complete_input_transition(false);
        }
        self.bound_held.as_ref().map(|held| held.until)
    }

    /// The binding's params as an object, with each id the action requires (its pane, tab,
    /// workspace or session) filled from the window unless the binding already names a target.
    /// An optional one is left out, so the service's own default stands.
    pub(super) fn fill_binding_scope(&self, action: &str, params: &Value) -> Value {
        let mut object = params.as_object().cloned().unwrap_or_default();
        if !targeted(&object) {
            let scope = self.palette_scope();
            for key in ["pane", "tab", "workspace", "session"] {
                if self.action_requires_id(action, key)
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
