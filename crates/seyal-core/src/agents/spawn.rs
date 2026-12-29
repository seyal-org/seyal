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
    ("agent.mail_read", "agent"),
    ("agent.mail_ack", "agent"),
];

/// The parameter of `method` that names the agent or task [`Runtime::spawn_gate`] decides about,
/// when there is one.
pub(crate) fn target_param(method: &str) -> Option<&'static str> {
    match method {
        "agent.result" | "agent.delegation" | "agent.handovers" => Some("task"),
        "agent.wait" => Some("agents"),
        "agent.handover" | "agent.task" => Some("to"),
        "agent.await" => Some("tasks"),
        "agent.mail_read" | "agent.mail_ack" => Some("agent"),
        "agent.task_cancel" => Some("task"),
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
            | "agent.task"
            | "agent.await"
            | "agent.reply"
            | "agent.mail_read"
            | "agent.mail_ack"
            | "agent.task_cancel"
            | "agent.guide"
            | "agent.handovers"
            | "agent.result"
            | "agent.delegation"
            | "agent.wait"
            | "agent.mail_read"
            | "agent.mail_ack"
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
        // Whether this session gave the task. The pack that keeps tasks knows; none is nobody's.
        let gave = |t: &str| {
            let ends = self.packs.task_ends(self, t);
            ends.is_some_and(|(parent, _)| parent == session)
        };
        match method {
            "agent.mail_read" | "agent.mail_ack" => {
                let target = params["agent"].as_str().unwrap_or("");
                let owns_exact_session = target == me
                    && self
                        .agents
                        .locked()
                        .get(&me)
                        .is_some_and(|a| a.session == session);
                if owns_exact_session {
                    Some(Ok(()))
                } else {
                    denied(format!("{method}: a pane may access only its own mailbox"))
                }
            }
            "agent.guide" => Some(Ok(())),
            "agent.mail_read" | "agent.mail_ack" => {
                let named = params["agent"].as_str();
                let live = self.agents.locked().get(&me).is_some_and(|agent| {
                    agent.session == session && agent.pane.as_deref() == Some(pane)
                });
                if named == Some(me.as_str()) && live {
                    Some(Ok(()))
                } else {
                    denied(format!(
                        "{method}: an agent pane may access only its own mailbox"
                    ))
                }
            }
            "agent.await" | "agent.reply" | "agent.task_cancel" => {
                let ids: Vec<String> = match method {
                    "agent.await" => params["tasks"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default(),
                    "agent.reply" => params["task"]
                        .as_str()
                        .map(String::from)
                        .into_iter()
                        .collect(),
                    _ => params["task"]
                        .as_str()
                        .map(String::from)
                        .into_iter()
                        .collect(),
                };
                if !ids.is_empty() && ids.iter().all(|t| gave(t)) {
                    Some(Ok(()))
                } else {
                    denied(format!(
                        "{method}: only tasks you gave (acting as {me} on session {session})"
                    ))
                }
            }
            "agent.start" | "agent.handover" | "agent.task" => {
                let start = if method != "agent.start" {
                    if !params["new"].is_object()
                        && params["to"].is_null()
                        && params["thread"].is_null()
                    {
                        return Some(Err(err("invalid_params", "name `to`, `new` or `thread`")));
                    }
                    if let Some(t) = params["thread"].as_str()
                        && !gave(t)
                    {
                        return denied(format!(
                            "{method}: task {t} is not one you gave (or it ended and was forgotten)"
                        ));
                    }
                    for t in params["after"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .chain(
                            params["context"]["results"]
                                .as_array()
                                .into_iter()
                                .flatten(),
                        )
                        .filter_map(|t| t.as_str())
                    {
                        if !gave(t) {
                            return denied(format!(
                                "{method}: task {t} is not one you gave (or it ended and was forgotten)"
                            ));
                        }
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
                    if method != "agent.task"
                        && (params["context"]["files"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty())
                            || !params["context"]["git"].is_null())
                    {
                        return denied(format!(
                            "{method}: a pane token cannot attach files or repository context"
                        ));
                    }
                    if !params["new"].is_object() {
                        return Some(Ok(()));
                    }
                    &params["new"]
                } else {
                    params
                };
                if let Some(anchor) = start["anchor"].as_str()
                    && !self.anchor_in_tree(pane, session, Some(anchor))
                {
                    return denied(format!(
                        "{method}: anchor must be your own pane ({pane}) or a pane you started"
                    ));
                }
                for k in ["workspace", "host", "host_id", "worktree", "from", "resume"] {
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
                match self.packs.task_ends(self, task) {
                    Some((p, c))
                        if (method == "agent.result" && c == session)
                            || (method != "agent.result" && (p == session || c == session)) =>
                    {
                        Some(Ok(()))
                    }
                    Some((p, _)) if method == "agent.result" && p == session => denied(
                        "agent.result is how the receiver of a task reports; to read the result of a task you gave, use agent.handovers {task} (or agent.await)".into(),
                    ),
                    _ => denied(format!("{method}: not your task")),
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
                    denied(format!(
                        "agent.wait: only agents this pane started (acting as {me} on session {session}); name an agent from agent.list"
                    ))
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
                        "{method}: {target} is not one of your own agent's descendants (acting as {me} on session {session})"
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
