//! Agent actions available to the authenticated pane. The session tree also tracks plain panes.

use serde_json::Value;

use crate::{
    access::Caller,
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};

/// Actions that act on one named agent, and the parameter that names it.
const ON_DESCENDANT: &[(&str, &str)] = &[
    ("agent.get", "agent"),
    ("agent.read", "agent"),
    ("agent.prompt", "agent"),
    ("agent.interrupt", "agent"),
    ("agent.cancel", "agent"),
    ("agent.close", "agent"),
    ("agent.close_impact", "agent"),
    ("agent.children", "agent"),
    ("agent.describe", "agent"),
    ("agent.explain", "agent"),
    ("agent.focus", "agent"),
];

impl Runtime {
    fn owns_agent(&self, session: &str, name: &str) -> bool {
        let child = self.agents.locked().get(name).map(|a| a.session.clone());
        child.is_some_and(|child| self.pane_tree.locked().owns(session, &child))
    }

    /// The caller's answer for `method` when it holds `spawn`: `Some` decides, `None` leaves the
    /// ordinary gate to decide (which, for a target-restricted caller, denies by default).
    pub(crate) fn spawn_gate(
        &self,
        caller: &Caller,
        method: &str,
        params: &Value,
    ) -> Option<Result<(), ErrorBody>> {
        let (pane, session) = crate::access::spawn_source(caller)?;
        let handled = matches!(
            method,
            "agent.start"
                | "agent.handover"
                | "agent.handovers"
                | "agent.result"
                | "agent.delegation"
                | "agent.wait"
                | "agent.await"
                | "approval.request"
                | "approval.status"
                | "approval.run"
        ) || ON_DESCENDANT.iter().any(|(m, _)| *m == method);
        if !handled {
            return None;
        }
        let denied = |m: String| Some(Err(err("denied", m)));
        if let Some(scope) = self.action_scope(method)
            && matches!(scope.as_str(), "read" | "input")
            && !caller.has(&scope)
        {
            return denied(format!("{method} needs scope {scope}"));
        }
        // A pane with no agent record gets one, as it would for pane.report.
        let me = self.register_pane_agent(pane, session);
        match method {
            "agent.start" | "agent.handover" => {
                let start = if method == "agent.handover" {
                    if !params["new"].is_object() && params["to"].is_null() {
                        return Some(Err(err("invalid_params", "name `to` or `new`")));
                    }
                    if let Some(f) = params["from"].as_str()
                        && f != me
                    {
                        return denied(format!("{method}: from must be your own agent ({me})"));
                    }
                    if let Some(to) = params["to"].as_str()
                        && to != me
                        && !self.owns_agent(session, to)
                    {
                        return denied(format!(
                            "{method}: a tool in a pane may hand over to its own agent's descendants only"
                        ));
                    }
                    if params["context"]["files"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                        || !params["context"]["git"].is_null()
                    {
                        return denied("agent.handover: a pane token cannot attach files or repository context".into());
                    }
                    if !params["new"].is_object() {
                        return Some(Ok(()));
                    }
                    &params["new"]
                } else {
                    params
                };
                for k in [
                    "workspace",
                    "host",
                    "host_id",
                    "anchor",
                    "worktree",
                    "from",
                    "resume",
                ] {
                    if !start[k].is_null() {
                        return denied(format!(
                            "{method}: {k} cannot be chosen from inside a pane"
                        ));
                    }
                }
                if let Some(par) = start["parent"].as_str()
                    && par != me
                {
                    return denied(format!(
                        "{method}: parent must be your own agent ({me}); children of other agents are not yours to create"
                    ));
                }
                Some(Ok(()))
            }
            "agent.result" | "agent.delegation" | "agent.handovers" => {
                // The task's receiver reports; either end may look at the task.
                let task = params["task"].as_str().unwrap_or("");
                let ends = self.x_inner(|i| {
                    i.tasks
                        .get(task)
                        .map(|t| (t.parent_session.clone(), t.child_session.clone()))
                });
                match ends {
                    Some((p, c))
                        if (method == "agent.result" && c == session)
                            || (method != "agent.result" && (p == session || c == session)) =>
                    {
                        Some(Ok(()))
                    }
                    _ => denied(format!("{method}: not your task")),
                }
            }
            "agent.await" => {
                // A pane awaits only the tasks it sent.
                let ids = params["tasks"].as_array().cloned().unwrap_or_default();
                let mine = !ids.is_empty()
                    && ids.iter().all(|t| {
                        t.as_str().is_some_and(|t| {
                            self.x_inner(|i| {
                                i.tasks.get(t).is_some_and(|k| k.parent_session == session)
                            })
                        })
                    });
                if mine {
                    Some(Ok(()))
                } else {
                    denied("agent.await: only tasks you handed over".into())
                }
            }
            "agent.wait" => {
                let names = params["agents"].as_array().cloned().unwrap_or_default();
                let ok = !names.is_empty()
                    && names.iter().all(|n| {
                        n.as_str()
                            .is_some_and(|n| n == me || self.owns_agent(session, n))
                    });
                if ok {
                    Some(Ok(()))
                } else {
                    denied("agent.wait: only your own agent and its descendants".into())
                }
            }
            "approval.request" => {
                let a = params["action"].as_str().unwrap_or("");
                if matches!(a, "agent.start" | "agent.handover") {
                    self.spawn_gate(caller, a, &params["params"])
                } else {
                    denied(
                        "approval.request: a pane may ask only for agent.start or agent.handover"
                            .into(),
                    )
                }
            }
            "approval.status" => Some(Ok(())),
            "approval.run" => {
                let a = params["action"].as_str().unwrap_or("");
                if matches!(a, "agent.start" | "agent.handover") {
                    self.spawn_gate(caller, a, &params["params"])
                } else {
                    denied(
                        "approval.run: a pane may redeem only agent.start or agent.handover".into(),
                    )
                }
            }
            _ => {
                let key = ON_DESCENDANT.iter().find(|(m, _)| *m == method)?.1;
                let target = params[key].as_str().unwrap_or("");
                let read_only = matches!(
                    method,
                    "agent.get"
                        | "agent.read"
                        | "agent.describe"
                        | "agent.explain"
                        | "agent.close_impact"
                        | "agent.children"
                );
                if self.owns_agent(session, target) || (read_only && target == me) {
                    Some(Ok(()))
                } else {
                    denied(format!(
                        "{method}: {target} is not one of your own agent's descendants"
                    ))
                }
            }
        }
    }
}
