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
    ("thread.get", "agent"),
    ("thread.transcript", "agent"),
];

/// The parameter of `method` that names the agent or task [`Runtime::spawn_gate`] decides about,
/// when there is one.
pub(crate) fn target_param(method: &str) -> Option<&'static str> {
    match method {
        "agent.result" | "agent.delegation" | "agent.handovers" => Some("task"),
        "agent.wait" => Some("agents"),
        "agent.handover" => Some("to"),
        _ => ON_DESCENDANT
            .iter()
            .find(|(m, _)| *m == method)
            .map(|d| d.1),
    }
}

/// Whether [`Runtime::spawn_gate`] decides `method` for a pane's own agent.
pub(crate) fn decided_by_spawn(method: &str) -> bool {
    matches!(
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
    ) || ON_DESCENDANT.iter().any(|(m, _)| *m == method)
}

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
        if !decided_by_spawn(method) {
            return None;
        }
        let denied = |m: String| Some(Err(err("denied", m)));
        if let Some(scope) = self.action_scope(method)
            && matches!(scope.as_str(), "read" | "input")
            && !caller.has(&scope)
        {
            return denied(format!("{method} needs scope {scope}"));
        }
        // Asking creates nothing; only a start or a handover that goes ahead makes the record.
        let me = self.pane_agent_name(pane, session);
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
                        | "thread.get"
                        | "thread.transcript"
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

/// One agent record: the session it occupies and when the record was made.
pub(crate) type Occupant = (String, std::time::Instant);

impl Runtime {
    /// The record `name` names now, if the ambient caller may reach it; `Ok(None)` when no
    /// agent has the name. `spawn_gate` decided for the name before the handler ran. This
    /// decides the same lineage rule again for the exact record the handler will read, so a
    /// rename or a reused name in between cannot redirect the read. Callers that are not pane
    /// tokens are left to the gate.
    pub(crate) fn reachable_occupant(&self, name: &str) -> Result<Option<Occupant>, ErrorBody> {
        let Some(occupant) = self
            .agents
            .locked()
            .get(name)
            .map(|a| (a.session.clone(), a.created))
        else {
            return Ok(None);
        };
        let caller = crate::access::current();
        if let Some((_, own)) = crate::access::spawn_source(&caller)
            && own != occupant.0
            && !self.pane_tree.locked().owns(own, &occupant.0)
        {
            return Err(err(
                "denied",
                format!("{name} is not your own agent or one of its descendants"),
            ));
        }
        Ok(Some(occupant))
    }

    /// Runs `f` on the record `name` names, under the agents lock, only while it is still the
    /// record `occupant` identified. Keep `f` short: it runs with the lock held.
    pub(crate) fn with_occupant<T>(
        &self,
        name: &str,
        occupant: &Occupant,
        f: impl FnOnce(&mut crate::agent::Agent) -> T,
    ) -> Result<T, ErrorBody> {
        let mut agents = self.agents.locked();
        let agent = agents
            .get_mut(name)
            .filter(|a| a.session == occupant.0 && a.created == occupant.1)
            .ok_or_else(|| {
                err(
                    "agent_replaced",
                    format!("agent {name} changed while it was read; ask again"),
                )
            })?;
        Ok(f(agent))
    }
}
