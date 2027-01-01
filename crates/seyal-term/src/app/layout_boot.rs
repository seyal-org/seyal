//! The start-up layout bootstrap: read the layout, then create the first workspace and tab
//! (empty layout) or give panes without a live shell a fresh one. A service-backed window starts
//! it on a thread as soon as the connection exists, so it overlaps window and GPU start-up;
//! `setup_layout` then takes the result. One function decides, whoever runs it.

use super::*;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

/// How long `setup_layout` waits for the background bootstrap before it reports that the service is slow.
/// Generous: the bootstrap is a handful of local RPCs, so only a stuck service reaches it.
const BOOTSTRAP_DEADLINE: Duration = Duration::from_secs(10);

/// What the bootstrap decided and did.
#[derive(Debug, PartialEq)]
pub(super) enum Bootstrap {
    /// The layout could not be read; nothing was created. Carries the reason.
    Unreadable(String),
    /// No initial workspace id was returned. Carries the reason.
    CreateFailed(String),
    /// The service did not answer within the wait. Nothing is known about the layout (it is
    /// not "unreadable"), and the bootstrap thread may still finish.
    Slow,
    /// The layout was read; `created` is the id of the workspace made over an empty layout.
    Ready { created: Option<String> },
}

/// The one decision. `action` runs on the bootstrap connection.
pub(super) fn bootstrap_layout(
    action: &dyn Fn(&str, Value) -> backend::CallResult,
    remote: bool,
) -> Bootstrap {
    let call = |name: &str, params| reply_value(name, action(name, params));
    let l = call("layout.get", json!({}));
    // A layout that could not be read is not an empty one: nothing is created over it.
    if let Some(e) = l.get("error") {
        return Bootstrap::Unreadable(e.as_str().unwrap_or("error").to_owned());
    }
    if l["model"]["workspaces"]
        .as_array()
        .is_none_or(|a| a.is_empty())
    {
        let created = action(
            "workspace.create",
            json!({
                "name": DEFAULT_WORKSPACE_NAME,
                "suppress_initial_notice": notices::whats_new::NOTICE_ID,
            }),
        );
        let created = if remote
            && created.as_ref().is_err_and(|error| {
                error.code == "invalid_params"
                    && error.message.starts_with(
                        "workspace.create has no parameter \"suppress_initial_notice\";",
                    )
            }) {
            // An older registry rejected the parameter before dispatching the action.
            let _ = call("notice.claim", notices::whats_new::claim_args());
            action("workspace.create", json!({"name":DEFAULT_WORKSPACE_NAME}))
        } else {
            created
        };
        let created = match created {
            Ok(created) => created,
            Err(error) => return Bootstrap::CreateFailed(error.message),
        };
        let Some(workspace) = created["workspace"].as_str().filter(|id| !id.is_empty()) else {
            return Bootstrap::CreateFailed("the service did not return a workspace ID".into());
        };
        let _ = call("tab.create", json!({"workspace":workspace}));
        return Bootstrap::Ready {
            created: Some(workspace.to_owned()),
        };
    }
    // A service restored its shells itself; only panes without a live one get a fresh shell.
    restore_missing_panes(&call, remote, &l["model"]["panes"]);
    Bootstrap::Ready { created: None }
}

fn restore_missing_panes(call: &dyn Fn(&str, Value) -> Value, remote: bool, panes: &Value) {
    let inventory = if remote {
        call("session.list", json!({}))
    } else {
        json!([])
    };
    let Some(live) = inventory.as_array().and_then(|sessions| {
        sessions
            .iter()
            .map(|s| s["session"].as_str())
            .collect::<Option<HashSet<_>>>()
    }) else {
        return;
    };
    let missing = || {
        panes.as_array().into_iter().flatten().filter_map(|pane| {
            let session = pane["session"].as_str()?;
            (!live.contains(session)).then_some((pane["id"].as_str()?, session))
        })
    };
    if remote && missing().next().is_some() {
        // Older services may interpret pane.restore as an unconditional replacement.
        let schema = call("api.schema", json!({"action":"pane.restore"}));
        let supports_guard = schema["methods"].as_array().is_some_and(|methods| {
            methods.iter().any(|method| {
                method["name"] == "pane.restore"
                    && method["inputs"].as_array().is_some_and(|inputs| {
                        inputs
                            .iter()
                            .any(|arg| arg["name"] == "expected_missing_session")
                    })
            })
        });
        if !supports_guard {
            return;
        }
    }
    for (pane, session) in missing() {
        let _ = call(
            "pane.restore",
            json!({
                "pane":pane,"cols":80,"rows":24,"expected_missing_session":session
            }),
        );
    }
}

/// The running background bootstrap: the one owner of its result.
pub(super) struct Pending(Receiver<Bootstrap>);

impl Pending {
    /// Starts the bootstrap on its own connection, kept for all of its calls. If the window
    /// exits first, the thread finishes its RPCs and its result is dropped.
    pub(super) fn start(rt: Backend) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("layout-bootstrap".into())
            .spawn(move || {
                let remote = rt.is_remote();
                let conn = std::cell::RefCell::new(None);
                let call =
                    |n: &str, p: Value| rt.call_background_with(&mut conn.borrow_mut(), n, p);
                let _ = tx.send(bootstrap_layout(&call, remote));
            })
            .ok()
            .map(|_| Self(rx))
    }

    /// Waits up to `deadline`, counted from this call, for the result.
    pub(super) fn wait(self, deadline: Duration) -> Bootstrap {
        self.0.recv_timeout(deadline).unwrap_or_else(|e| match e {
            RecvTimeoutError::Timeout => Bootstrap::Slow,
            RecvTimeoutError::Disconnected => {
                Bootstrap::Unreadable("start-up thread failed".into())
            }
        })
    }
}

impl App {
    /// Service-backed windows begin the bootstrap now; the embedded runtime keeps its inline path.
    pub(super) fn start_layout_bootstrap(&mut self) {
        if self.rt.is_remote() {
            self.layout_boot = Pending::start(self.rt.clone());
        }
    }

    /// The bootstrap result: the background one if it was started, else run here.
    pub(super) fn take_bootstrap(&mut self) -> Bootstrap {
        match self.layout_boot.take() {
            Some(pending) => pending.wait(BOOTSTRAP_DEADLINE),
            None => {
                let remote = self.rt.is_remote();
                bootstrap_layout(&|n, p| self.rt.call(n, p), remote)
            }
        }
    }
}

#[cfg(test)]
#[path = "layout_boot_tests.rs"]
mod tests;
