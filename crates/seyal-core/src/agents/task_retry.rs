//! `agent.task_retry`: a failed task given again as one new task that replaces it in the chain.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{req_str, task_start_now::RETRYABLE, team::TeamState};
use crate::proto::ErrorBody;
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// What the giver chose besides the text: kept beside `ask` so a retry gives it the same way.
pub(super) fn keep_of(p: &Value) -> Value {
    let mut keep = serde_json::Map::new();
    for key in [
        "title",
        "reply",
        "close",
        "deadline_secs",
        "delivery_timeout_secs",
        "wake",
        "verify",
        "context",
        "access",
        "share",
        "worktree",
    ] {
        if !p[key].is_null() {
            keep.insert(key.into(), p[key].clone());
        }
    }
    Value::Object(keep)
}

/// Whether a task that was stopped only because something it waited for failed may hold its
/// folder and a parallel place again. Called under the team lock, so nothing can take the place
/// between the check and the change.
pub(super) fn can_hold_again(
    i: &TeamState,
    id: &str,
    max_parallel: usize,
) -> Result<(), ErrorBody> {
    let Some(e) = i.tasks.get(id).and_then(|t| t.ext.as_ref()) else {
        return Ok(());
    };
    if !e.access_read && !e.shared_writer {
        let taken = i.tasks.iter().any(|(other, o)| {
            other != id
                && super::task_table::writer_held(other, o)
                && o.ext.as_ref().is_none_or(|x| {
                    super::task_limits::folders_overlap(
                        e.folder.as_deref(),
                        e.folder_identity,
                        x.folder.as_deref(),
                        x.folder_identity,
                    )
                })
        });
        if taken {
            return Err(err(
                "shared_writer",
                format!(
                    "another task may write in the folder of {id} now; wait for it, or give {id} again with read access"
                ),
            ));
        }
    }
    if !e.root.is_empty() {
        let parallel = i
            .tasks
            .values()
            .filter(|t| {
                t.ext.as_ref().is_some_and(|x| x.root == e.root)
                    && matches!(
                        t.status.as_str(),
                        "reserving" | "waiting" | "queued" | "running" | "blocked"
                            | "needs_attention" | "cancel_requested" | "uncertain" | "suspended"
                    )
            })
            .count();
        if parallel >= max_parallel {
            return Err(err(
                "conflict",
                format!(
                    "{parallel} turns already run under {} (agents.max_parallel_turns is {max_parallel}); wait for one to finish, then try again",
                    e.root
                ),
            ));
        }
    }
    Ok(())
}

impl Runtime {
    /// `agent.task_retry`: the same text, to the same agent, as a new task that takes the failed
    /// one's place: same giver, same limits; tasks held by it wait for the new one.
    pub(super) fn x_task_retry(self: &Arc<Self>, p: &Value) -> CallResult {
        let (id, run) = (req_str(p, "task")?, req_str(p, "run")?);
        let info = self.x_team(|i| {
            let t = i
                .tasks
                .get_mut(id)
                .ok_or_else(|| err("not_found", format!("no task {id}")))?;
            let e = t.ext.get_or_insert_with(Default::default);
            if t.kind != "task" || e.run_id.as_deref() != Some(run) {
                return Err(err(
                    "target_changed",
                    format!("{id} is not that run's task"),
                ));
            }
            if let Some(new) = e.retried_as.clone() {
                return Ok(Err(new));
            }
            if !RETRYABLE.contains(&t.status.as_str()) {
                return Err(err(
                    "conflict",
                    format!(
                        "task {id} is {}; only a task that failed can be tried again",
                        t.status
                    ),
                ));
            }
            let gone = || {
                err(
                    "task_text_gone",
                    "Seyal restarted and no longer has the text of this task; give the task again as a new one",
                )
            };
            if e.ask.is_empty() {
                return Err(gone());
            }
            let Some(keep) = e.keep.clone() else {
                return Err(gone());
            };
            // The agent and the giver must still be the ones that had the task.
            let agents = self.agents.locked();
            let same = |name: &str, session: &str| {
                agents.get(name).is_some_and(|a| a.session == session)
            };
            if !same(&t.child, &t.child_session)
                || e.run_id
                    .as_ref()
                    .is_some_and(|r| agents.get(&t.child).is_none_or(|a| &a.run.id != r))
            {
                return Err(err(
                    "agent_replaced",
                    format!(
                        "{} is not the agent that had this task any more; give the task to an agent again as a new one",
                        t.child
                    ),
                ));
            }
            if t.parent != "client" && !same(&t.parent, &t.parent_session) {
                return Err(err(
                    "agent_replaced",
                    format!(
                        "{} is not the agent that gave this task any more; give the task again as a new one",
                        t.parent
                    ),
                ));
            }
            drop(agents);
            e.retried_as = Some(String::new());
            Ok(Ok((
                t.child.clone(),
                t.parent.clone(),
                e.ask.clone(),
                e.after.clone(),
                keep,
            )))
        })?;
        let (child, parent, ask, after, keep) = match info {
            Ok(x) => x,
            Err(new) if new.is_empty() => {
                return Err(err(
                    "conflict",
                    format!("task {id} is being tried again; ask again in a moment"),
                ));
            }
            Err(new) => return Ok(self.retry_answer(id, &new, true)),
        };
        let mut params = keep;
        params["to"] = json!(child);
        params["task"] = json!(ask);
        if !after.is_empty() {
            params["after"] = json!(after);
        }
        if parent != "client" {
            params["from"] = json!(parent);
        }
        let started = self.start_task(&params, super::task_shape::Shape::Task);
        let new = match &started {
            Ok(v) => v["task"].as_str().map(String::from),
            Err(_) => None,
        };
        self.x_team(|i| {
            if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                e.retried_as = new.clone();
            }
        });
        let (Some(new), Ok(mut out)) = (new, started.clone()) else {
            return started;
        };
        self.chain_held_tasks(id, &new);
        self.persist_task(id);
        out["retried"] = json!(id);
        Ok(out)
    }

    fn retry_answer(&self, old: &str, new: &str, replayed: bool) -> Value {
        let mut out = json!({"task": new, "retried": old, "replayed": replayed,
            "next": "agent.await {tasks:[task]} returns the new task; no effect was repeated"});
        if let Some(status) = self.x_team(|i| i.tasks.get(new).map(|t| t.status.clone())) {
            out["status"] = json!(status);
        }
        super::task::add_state_fields(&mut out);
        out
    }

    /// Tasks held by `old` wait for `new` instead. One that stopped only because `old` failed and
    /// was never sent waits again when it may hold its folder and place.
    fn chain_held_tasks(self: &Arc<Self>, old: &str, new: &str) {
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let changed: Vec<(String, bool, Vec<String>)> = self.x_team(|i| {
            let held: Vec<String> = i
                .tasks
                .iter()
                .filter(|(_, t)| {
                    t.ext.as_ref().is_some_and(|e| e.after.iter().any(|a| a == old))
                        && (t.status == "waiting"
                            || (t.status == "dependency_failed" && t.delivery == "waiting"))
                })
                .map(|(id, _)| id.clone())
                .collect();
            let mut out = Vec::new();
            for id in held {
                let revive = i.tasks[&id].status == "dependency_failed";
                if revive && can_hold_again(i, &id, max_parallel).is_err() {
                    continue;
                }
                let Some(t) = i.tasks.get_mut(&id) else { continue };
                let Some(e) = t.ext.as_mut() else { continue };
                for dep in e.after.iter_mut().chain(e.results.iter_mut()) {
                    if dep == old {
                        *dep = new.to_string();
                    }
                }
                if revive {
                    t.status = "waiting".into();
                    e.finished = false;
                    e.close_note = None;
                }
                out.push((id, revive, e.results.clone()));
            }
            out
        });
        for (id, revive, results) in changed {
            self.persist_task(&id);
            if revive {
                self.spawn_task_driver(id, results);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keep_of;
    use serde_json::json;

    #[test]
    fn a_retry_keeps_what_the_giver_chose() {
        let p = json!({"task": "x", "to": "w", "deadline_secs": 60, "close": "when_clean",
            "verify": {"command": "true"}, "context": {"notes": "n", "files": ["a"]}, "access": "read"});
        let k = keep_of(&p);
        assert_eq!(k["deadline_secs"], 60);
        assert_eq!(k["close"], "when_clean");
        assert_eq!(k["verify"]["command"], "true");
        assert_eq!(k["context"]["files"][0], "a");
        assert!(k.get("task").is_none() && k.get("to").is_none());
    }

    #[test]
    fn start_now_carries_the_results_that_finished() {
        let rt = crate::runtime::Runtime::new();
        rt.x_team(|i| {
            let mk = |result: Option<(String, u64)>| crate::agents::team::Task {
                parent: "p".into(),
                child: "c".into(),
                parent_session: String::new(),
                child_session: String::new(),
                depth: 1,
                status: "done".into(),
                result,
                created_ms: 1,
                summary: String::new(),
                delivery: "delivered".into(),
                kind: "task",
                ext: None,
            };
            i.tasks.insert("t1".into(), mk(Some(("the answer".into(), 1))));
            i.tasks.insert("t2".into(), mk(None));
        });
        let text = rt.text_with_results("go", &["t1".to_string()]);
        assert!(text.contains("the answer"), "{text}");
    }
}
