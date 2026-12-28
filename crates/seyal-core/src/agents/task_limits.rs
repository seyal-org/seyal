//! The per-root limits a task takes a place under (depth, children, parallel turns) and the
//! root of an agent tree.

use crate::sync::LockExt;
use std::sync::Arc;

use serde_json::Value;

use super::{now_ms, task::TaskExt, team::Task};
use crate::runtime::{Runtime, err};

impl Runtime {
    pub(super) fn root_of(&self, name: &str) -> String {
        let a = self.agents.locked();
        let mut cur = name.to_string();
        for _ in 0..32 {
            match a.get(&cur).and_then(|x| x.parent.clone()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur
    }

    /// Takes a place under the limits of the caller's root (AGT-070: depth, children and parallel
    /// turns, all per root) by inserting a placeholder record in the same step as the count, so
    /// two calls cannot both pass on the last free place. Waiting tasks count. Over a limit the
    /// answer is `approval_required` naming the request, unless a person's earlier yes for exactly
    /// this call is spent now. Returns the task id and the request whose yes was spent, if any.
    pub(super) fn reserve_task(
        self: &Arc<Self>,
        from: &str,
        from_session: &str,
        enforce: bool,
        creates: bool,
        depth: usize,
        p: &Value,
        request: Option<(&str, &str, &str)>,
    ) -> Result<(String, Option<String>, bool), crate::proto::ErrorBody> {
        let max_depth = self.setting_u64("agents.spawn_max_depth", 2) as usize;
        let max_children = self.setting_u64("agents.spawn_max_children", 4) as usize;
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let root = self.root_of(from);
        // A tool in a pane is already held to children and depth (and asked about them once) by
        // the pane-spawn gate that wraps its call; asking again would spend one yes twice.
        let creates_limits = creates && crate::pane_spawn::origin().is_none();
        let place = |rt: &Runtime,
                     check: Option<(usize, usize, usize)>|
         -> Result<(String, bool), String> {
            let agents = rt.agents.locked();
            rt.x_team(|i| {
                if let Some((request_id, scope, fingerprint)) = request {
                    if let Some((id, t)) = i.tasks.iter().find(|(_, t)| t.ext.as_ref().is_some_and(|e| {
                        e.request_id.as_deref() == Some(request_id) && e.request_scope.as_deref() == Some(scope)
                    })) {
                        let matches = t.ext.as_ref().and_then(|e| e.request_fingerprint.as_deref()) == Some(fingerprint);
                        return if matches { Ok((id.clone(), true)) } else {
                            Err(format!("request_id {request_id} was already used for different arguments"))
                        };
                    }
                }
                if i.tasks.len() >= super::orch::MAX_TASKS {
                    super::task_table::evict_finished(i);
                }
                if i.tasks.len() >= super::orch::MAX_TASKS {
                    return Err("busy: too many live tasks".to_string());
                }
                if let Some((max_depth, max_children, max_parallel)) = check {
                    let in_root = |t: &Task| t.ext.as_ref().is_some_and(|e| e.root == root);
                    let parallel = i
                        .tasks
                        .values()
                        .filter(|t| {
                            in_root(t)
                                && matches!(
                                    t.status.as_str(),
                                    "reserving" | "waiting" | "queued" | "running" | "blocked" | "needs_attention" | "cancel_requested"
                                        | "uncertain" | "suspended"
                                )
                        })
                        .count();
                    // Agents below the root (any depth), plus places reserved for ones being started.
                    let below = agents
                        .values()
                        .filter(|a| {
                            let mut cur = a.parent.clone();
                            for _ in 0..32 {
                                match cur {
                                    Some(c) if c == root => return true,
                                    Some(c) => cur = agents.get(&c).and_then(|x| x.parent.clone()),
                                    None => return false,
                                }
                            }
                            false
                        })
                        .count()
                        + i.tasks
                            .values()
                            .filter(|t| matches!(t.status.as_str(), "reserving" | "uncertain") && t.child.is_empty() && in_root(t) && t.ext.as_ref().is_some_and(|e| e.created))
                            .count();
                    if creates_limits && depth > max_depth {
                        return Err(format!("depth {depth} exceeds agents.spawn_max_depth ({max_depth})"));
                    }
                    if creates_limits && below >= max_children {
                        return Err(format!(
                            "{root} already has {below} agents below it (agents.spawn_max_children is {max_children})"
                        ));
                    }
                    if parallel >= max_parallel {
                        return Err(format!(
                            "{parallel} turns already run under {root} (agents.max_parallel_turns is {max_parallel})"
                        ));
                    }
                }
                i.next_task += 1;
                let id = format!("t{}", i.next_task);
                i.tasks.insert(
                    id.clone(),
                    Task {
                        parent: from.into(),
                        child: String::new(),
                        parent_session: from_session.into(),
                        child_session: String::new(),
                        depth,
                        status: "reserving".into(),
                        result: None,
                        created_ms: now_ms(),
                        summary: String::new(),
                        delivery: "reserving".into(),
                        kind: "task",
                        ext: Some(Box::new(TaskExt {
                            root: root.clone(),
                            created: creates,
                            request_id: request.map(|x| x.0.to_string()),
                            request_scope: request.map(|x| x.1.to_string()),
                            request_fingerprint: request.map(|x| x.2.to_string()),
                            requested_target: p["to"].as_str().map(String::from)
                                .or_else(|| p["thread"].as_str().map(|x| format!("thread:{x}")))
                                .or_else(|| p["new"].is_object().then(|| format!("new:{}:{}",
                                    p["new"]["kind"].as_str().or_else(|| p["new"]["name"].as_str()).unwrap_or("agent"),
                                    p["new"]["cwd"].as_str().unwrap_or("default cwd")))),
                            ..Default::default()
                        })),
                    },
                );
                Ok((id, false))
            })
        };
        // Inside a call a person's yes already covered (the pane-spawn gate asked and spent it), the
        // limits are not asked about a second time.
        let covered = crate::pane_spawn::call_was_approved();
        let limits = (enforce && !covered).then_some((max_depth, max_children, max_parallel));
        match place(self, limits) {
            // A yes the pane-spawn gate spent is given back by the gate itself.
            Ok((id, replay)) => Ok((id, None, replay)),
            Err(why) if why.starts_with("busy:") => Err(err("busy", why)),
            Err(why) if why.starts_with("request_id ") => Err(err("request_conflict", why)),
            Err(why) => match self.pane_spawn_approval_id("agent.task", p)? {
                crate::approvals::SpawnApproval::Spent(yes) => match place(self, None) {
                    Ok((id, replay)) => Ok((id, Some(yes), replay)),
                    Err(w) => {
                        // Nothing was taken: the yes is still the person's.
                        self.pane_spawn_refund(&yes);
                        Err(err("busy", w))
                    }
                },
                crate::approvals::SpawnApproval::Pending(request) => Err(err(
                    "approval_required",
                    format!(
                        "agent.task: {why}; ask the person to approve request {request}, then repeat the same call (it is not queued)"
                    ),
                )),
            },
        }.and_then(|(id, spent, replay)| {
            if replay { return Ok((id, spent, true)); }
            if let Err(why) = self.persist_task_checked(&id) {
                self.x_team(|i| { i.tasks.remove(&id); });
                if let Some(yes) = &spent { self.pane_spawn_refund(yes); }
                return Err(err("persistence_unavailable", format!("task was not admitted because durable intent could not be synced: {why}")));
            }
            Ok((id, spent, false))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uncertain_launch_keeps_its_parallel_reservation() {
        let rt = Runtime::new();
        rt.call("settings.set", json!({"key": "agents.max_parallel_turns", "value": 1, "confirm": true})).unwrap();
        let (id, _, replay) = rt.reserve_task("lead", "", true, true, 1, &json!({}), None).unwrap();
        assert!(!replay);
        rt.x_team(|i| {
            let t = i.tasks.get_mut(&id).unwrap();
            t.status = "uncertain".into();
            t.child = "possible-writer".into();
        });
        let denied = rt.reserve_task("lead", "", true, true, 1, &json!({}), None).unwrap_err();
        assert_eq!(denied.code, "approval_required", "{}", denied.message);
    }
}
