//! Cancellation of task delivery and session-bound worker trees.

use std::{collections::HashSet, sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{now_ms, req_str, task::is_terminal};
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

#[derive(Clone)]
struct StopTarget {
    agent: String,
    session: String,
    run_id: String,
    generation: Option<u64>,
}

/// A claim made under the task lock. Clear it on all exits, including unwind.
pub(super) struct CancelClaim<'a>(pub(super) &'a Runtime, pub(super) &'a str);

impl Drop for CancelClaim<'_> {
    fn drop(&mut self) {
        let Self(rt, id) = *self;
        rt.x_team(|i| {
            if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                e.cancel_in_progress = false;
            }
        });
    }
}

impl Runtime {
    /// Validate the original task before walking descendants. A later turn may already
    /// have started its own children even when the worker name and session are unchanged.
    fn replaced_task_turn(&self, id: &str) -> Option<Value> {
        let (name, session, run, generation) = self.x_team(|i| {
            let task = i.tasks.get(id)?;
            let ext = task.ext.as_ref()?;
            Some((
                task.child.clone(),
                task.child_session.clone(),
                ext.run_id.clone()?,
                ext.submission?,
            ))
        })?;
        let current = self.agents.locked();
        let agent = current.get(&name)?;
        if agent.session == session
            && agent.run.id == run
            && agent.submission_generation == generation
        {
            return None;
        }
        Some(
            json!({"agent":name,"requested":false,"confirmed":false,"code":"turn_replaced",
            "error":"the original worker turn is no longer current","tasks":[id]}),
        )
    }

    /// Stops the work of a delivered task: what its agent started (children first, deepest first),
    /// then the agent. Only tasks given from inside that subtree, and the named one, are marked;
    /// tasks other callers gave the same agent are reported and left alone. Returns what was done
    /// per agent (requested versus confirmed) and what was left alone.
    pub(super) fn stop_work(self: &Arc<Self>, id: &str, tree: bool) -> (Vec<Value>, Vec<Value>) {
        let Some((child, child_session, child_run, child_generation)) = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.child.clone(),
                    t.child_session.clone(),
                    t.ext.as_ref().and_then(|e| e.run_id.clone()),
                    t.ext.as_ref().and_then(|e| e.submission),
                )
            })
        }) else {
            return (vec![], vec![]);
        };
        if let Some(refused) = self.replaced_task_turn(id) {
            return (vec![refused], vec![]);
        }
        let mut agents: Vec<StopTarget> = if tree {
            self.descendants_deepest_first(&child, &child_session)
                .into_iter()
                .map(|(agent, session, run_id, generation)| StopTarget {
                    agent,
                    session,
                    run_id,
                    generation: Some(generation),
                })
                .collect()
        } else {
            vec![]
        };
        let subtree: HashSet<String> = agents
            .iter()
            .map(|target| target.session.clone())
            .chain(std::iter::once(child_session.clone()))
            .collect();
        let Some(child_run) = child_run else {
            return (vec![], vec![]);
        };
        agents.push(StopTarget {
            agent: child,
            session: child_session.clone(),
            run_id: child_run,
            generation: child_generation,
        });
        let (mut order, mut left): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
        let task_ownership =
            |rt: &Runtime, session: &str, is_child: bool| {
                rt.x_team(|i| {
                    let (mut mine, mut others) = (vec![], vec![]);
                    for (task_id, task) in i.tasks.iter().filter(|(_, task)| {
                        task.child_session == session && !is_terminal(&task.status)
                    }) {
                        if task_id == id || (!is_child && subtree.contains(&task.parent_session)) {
                            mine.push(task_id.clone());
                        } else {
                            let occupies_worker =
                                !matches!(task.status.as_str(), "queued" | "waiting" | "reserving");
                            others.push((task_id.clone(), task.parent.clone(), occupies_worker));
                        }
                    }
                    (mine, others)
                })
            };
        for target in agents {
            let StopTarget {
                agent,
                session,
                run_id,
                generation: sampled_generation,
            } = target;
            if let Some(refused) = self.replaced_task_turn(id) {
                order.push(refused);
                break;
            }
            let is_child = session == child_session;
            let (_, others) = task_ownership(self, &session, is_child);
            let shared = others.iter().any(|(_, _, occupies)| !is_child || *occupies);
            if shared {
                left.extend(others.into_iter().map(|(task, from, occupies)| {
                    let why = if !is_child || occupies {
                        "another caller has work on this agent; it was not interrupted"
                    } else {
                        "given by someone else; left queued"
                    };
                    json!({"task": task, "from": from, "agent": agent, "why": why})
                }));
                continue;
            }
            let (mine, others) = task_ownership(self, &session, is_child);
            let shared = others.iter().any(|(_, _, occupies)| !is_child || *occupies);
            left.extend(others.into_iter().map(|(task, from, occupies)| {
                let why = if !is_child || occupies {
                    "another caller has work on this agent; it was not interrupted"
                } else {
                    "given by someone else; left queued"
                };
                json!({"task": task, "from": from, "agent": agent, "why": why})
            }));
            if shared {
                continue;
            }
            let generation = sampled_generation;
            self.discard_screen_reply(&session, generation);
            let r = self.interrupt_stop_target(&agent, &session, &run_id, generation);
            match r {
                Ok(v) => {
                    let confirmed = v["confirmed"] == true;
                    for t in &mine {
                        self.x_team(|i| {
                            if let Some(x) = i.tasks.get_mut(t)
                                && !is_terminal(&x.status)
                            {
                                x.status = if confirmed { "cancelled" } else { "cancel_requested" }.into();
                                if let Some(e) = x.ext.as_mut() {
                                    e.cancel = Some(json!({"requested_ms": now_ms(), "confirmed": confirmed, "submission": v["submission"]}));
                                }
                            }
                        });
                        self.persist_task(t);
                    }
                    order.push(json!({"agent": agent, "requested": true, "confirmed": confirmed,
                        "method": v["method"], "was_working": v["was_working"], "tasks": mine}));
                }
                Err(e) => order.push(json!({"agent": agent, "requested": false, "confirmed": false, "code": e.code, "error": e.message, "tasks": mine})),
            }
        }
        (order, left)
    }

    fn interrupt_stop_target(
        self: &Arc<Self>,
        agent: &str,
        session: &str,
        run_id: &str,
        generation: Option<u64>,
    ) -> CallResult {
        self.x_cancel_in_session(
            &json!({"agent": agent, "wait_ms": 1500}),
            Some(session),
            Some(run_id),
            generation,
        )
    }

    pub(super) fn x_task_cancel(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let tree = p["tree"] != false;
        enum Was {
            Ended(String),
            NotSent,
            LaunchPending,
            Delivering,
            Delivered,
            Requested,
            Cancelling,
        }
        // Decided and recorded in one step, so a delivery that is claiming the task meanwhile
        // either sees it cancelled (and does not send) or is waited for, for up to 5 s: while its text
        // is being written the agent is not stopped. An outlasting delivery remains in progress,
        // so that a cancellation cannot land before the text it was supposed to interrupt.
        let decide = || {
            self.x_team(|i| {
            let t = i.tasks.get_mut(id)?;
            Some(match t.status.as_str() {
                s if is_terminal(s) || matches!(s, "closed" | "parent_closed") => Was::Ended(s.to_string()),
                "waiting" | "queued" | "reserving" => {
                    let launch_claimed = t.ext.as_ref().is_some_and(|e| e.launch_claimed);
                    t.status = "cancelled".into();
                    if !launch_claimed {
                        t.delivery = "not_sent".into();
                    }
                    if let Some(e) = t.ext.as_mut() {
                        e.cancel = Some(json!({"requested_ms": now_ms(), "confirmed": !launch_claimed,
                            "why": if launch_claimed { "launch cleanup is still pending" } else { "it had not been delivered" }}));
                    }
                    if launch_claimed { Was::LaunchPending } else { Was::NotSent }
                }
                "running" if t.delivery == "delivering" => Was::Delivering,
                "cancel_requested" => Was::Requested,
                _ => {
                    let ext = t.ext.get_or_insert_with(Default::default);
                    if ext.cancel_in_progress {
                        Was::Cancelling
                    } else {
                        ext.cancel_in_progress = true;
                        Was::Delivered
                    }
                }
            })
        })
        };
        let mut was = decide();
        for _ in 0..50 {
            if !matches!(was, Some(Was::Delivering)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            was = decide();
        }
        let Some(was) = was else {
            return Err(err("not_found", format!("no task {id}")));
        };
        match was {
            Was::Ended(status) => {
                let order = if status == "orphaned" {
                    self.replaced_task_turn(id).into_iter().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                return Ok(
                    json!({"task": id, "status": status, "changed": false, "order": order, "left_alone": [],
                    "note": "the task had already ended; nothing was stopped"}),
                );
            }
            Was::NotSent => {
                self.persist_task(id);
                return Ok(
                    json!({"task": id, "status": "cancelled", "changed": true, "order": [], "left_alone": [],
                    "note": "the task had not been delivered, so it is simply not sent; the agent was not interrupted"}),
                );
            }
            Was::LaunchPending => {
                self.persist_task(id);
                return Ok(json!({"task": id, "status": "cancelled", "changed": true,
                    "confirmed": false, "cleanup_pending": true, "order": [], "left_alone": [],
                    "note": "the launch is stopping; its writer reservation stays held until cleanup is confirmed"}));
            }
            Was::Delivering => return Err(err("busy", "task delivery is still in progress")),
            Was::Cancelling => return Err(err("busy", "task cancellation is still in progress")),
            Was::Requested => {
                return Ok(json!({"task": id, "status": "cancel_requested",
                "changed": false, "order": [], "left_alone": [],
                "note": "the agent has already been asked to stop"}));
            }
            Was::Delivered => {}
        }
        let claim = CancelClaim(self, id);
        let (order, left) = self.stop_work(id, tree);
        drop(claim);
        let changed = order.iter().any(|outcome| outcome["requested"] == true);
        Ok(
            json!({"task": id, "order": order, "left_alone": left, "changed": changed,
            "status": self.shown_status(id),
            "note": "requested means the agent was asked to stop; confirmed means the same agent became idle or ended"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampled_stop_target_cannot_interrupt_a_successor_in_the_same_session() {
        let runtime = Runtime::new();
        let started = runtime
            .call(
                "agent.start",
                json!({"name":"same-session-cancel","kind":"shell",
                    "argv":["/bin/sh","-c","echo ready; sleep 60"],"placement":"tab"}),
            )
            .unwrap();
        let session = started["session"].as_str().unwrap().to_owned();
        let target = {
            let agents = runtime.agents.locked();
            let agent = agents.get("same-session-cancel").unwrap();
            StopTarget {
                agent: agent.name.clone(),
                session: agent.session.clone(),
                run_id: agent.run.id.clone(),
                generation: Some(agent.submission_generation),
            }
        };
        runtime
            .agents
            .locked()
            .get_mut("same-session-cancel")
            .unwrap()
            .run
            .id = "successor-run".into();
        let err = runtime
            .interrupt_stop_target(
                &target.agent,
                &target.session,
                &target.run_id,
                target.generation,
            )
            .unwrap_err();
        assert_eq!(err.code, "turn_replaced");
        assert_eq!(
            runtime
                .agents
                .locked()
                .get("same-session-cancel")
                .unwrap()
                .session,
            session,
            "the successor still occupies the same session"
        );
        runtime
            .call(
                "agent.close",
                json!({"agent":"same-session-cancel","confirm":true}),
            )
            .unwrap();
    }
}
