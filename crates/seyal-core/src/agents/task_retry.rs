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
    ] {
        if !p[key].is_null() {
            keep.insert(key.into(), p[key].clone());
        }
    }
    Value::Object(keep)
}

/// Keeps in `context.results` only the tasks that finished: a retry must not wait again for one
/// that failed or is still unfinished.
pub(super) fn keep_done_results(keep: &mut Value, done: impl Fn(&str) -> bool) {
    if let Some(list) = keep["context"]["results"].as_array_mut() {
        list.retain(|id| id.as_str().is_some_and(&done));
    }
}

/// The new task starts the agent when the old one did (so `close: when_clean` still applies).
pub(super) fn carry_over(i: &mut TeamState, old: &str, new: &str) {
    let created = i
        .tasks
        .get(old)
        .and_then(|t| t.ext.as_ref())
        .is_some_and(|e| e.created);
    if let Some(e) = i.tasks.get_mut(new).and_then(|t| t.ext.as_mut()) {
        e.created |= created;
    }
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
                        "reserving"
                            | "waiting"
                            | "queued"
                            | "running"
                            | "blocked"
                            | "needs_attention"
                            | "cancel_requested"
                            | "uncertain"
                            | "suspended"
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

/// A held task that was changed: its id, whether it was revived, and the results it carries.
type Woken = (String, bool, Vec<String>);

impl Runtime {
    /// `agent.task_retry`: the same text, to the same agent, as a new task that takes the failed
    /// one's place: same giver, same limits; tasks held by it wait for the new one.
    pub(super) fn x_task_retry(self: &Arc<Self>, p: &Value) -> CallResult {
        let (id, run) = (req_str(p, "task")?, req_str(p, "run")?);
        // The agents table is taken before the team tables, as everywhere else.
        let agents = self.agents.locked();
        let info = self.x_team(|i| {
            let done: std::collections::HashSet<String> = i
                .tasks
                .iter()
                .filter(|(_, t)| t.status == "done")
                .map(|(k, _)| k.clone())
                .collect();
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
            let Some(mut keep) = e.keep.clone() else {
                return Err(gone());
            };
            keep_done_results(&mut keep, |r| done.contains(r));
            // The agent and the giver must still be the ones that had the task.
            // A task that came back from a restart has no live session to compare with: the
            // person chose Try Again on it, so it goes to the agent that has that name now, and
            // only if one lives.
            let restored = t.delivery == "restored";
            let same = |name: &str, session: &str| {
                agents
                    .get(name)
                    .is_some_and(|a| restored || a.session == session)
            };
            if !same(&t.child, &t.child_session)
                || (!restored
                    && e.run_id
                        .as_ref()
                        .is_some_and(|r| agents.get(&t.child).is_none_or(|a| &a.run.id != r)))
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
            e.retried_as = Some(String::new());
            Ok(Ok((
                t.child.clone(),
                t.parent.clone(),
                e.ask.clone(),
                e.after.clone(),
                keep,
            )))
        });
        drop(agents);
        let info = info?;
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
            if let Some(new) = &new {
                carry_over(i, id, new);
            }
        });
        let (Some(new), Ok(mut out)) = (new, started.clone()) else {
            return started;
        };
        let still_held = self.chain_held_tasks(id, &new);
        self.persist_task(id);
        out["retried"] = json!(id);
        out["still_held"] = json!(
            still_held
                .iter()
                .map(|(task, why)| json!({"task": task, "why": why}))
                .collect::<Vec<_>>()
        );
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

    /// Tasks held by `old` wait for `new` instead, and so does everything that waits on those.
    /// One that stopped only because something it waited for failed, and was never sent, waits
    /// again when it may hold its folder and place. Those that may not are answered with why.
    fn chain_held_tasks(self: &Arc<Self>, old: &str, new: &str) -> Vec<(String, String)> {
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let (changed, still_held): (Vec<Woken>, Vec<(String, String)>) = self.x_team(|i| {
            let mut out = Vec::new();
            let mut skipped = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut work = vec![old.to_string()];
            while let Some(cause) = work.pop() {
                let held: Vec<String> = i
                    .tasks
                    .iter()
                    .filter(|(id, t)| {
                        !seen.contains(*id)
                            && t.ext.as_ref().is_some_and(|e| e.after.contains(&cause))
                            && (t.status == "waiting"
                                || (t.status == "dependency_failed" && t.delivery == "waiting"))
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in held {
                    seen.insert(id.clone());
                    let revive = i.tasks[&id].status == "dependency_failed";
                    if revive && let Err(why) = can_hold_again(i, &id, max_parallel) {
                        skipped.push((id, why.message));
                        continue;
                    }
                    let Some(t) = i.tasks.get_mut(&id) else {
                        continue;
                    };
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
                        work.push(id.clone());
                    }
                    out.push((id, revive, e.results.clone()));
                }
            }
            (out, skipped)
        });
        for (id, revive, results) in changed {
            self.persist_task(&id);
            if revive {
                self.spawn_task_driver(id, results);
            }
        }
        still_held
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
            i.tasks
                .insert("t1".into(), mk(Some(("the answer".into(), 1))));
            i.tasks.insert("t2".into(), mk(None));
        });
        let text = rt.text_with_results("go", &["t1".to_string()]);
        assert!(text.contains("the answer"), "{text}");
    }

    fn synthetic(
        i: &mut crate::agents::team::TeamState,
        id: &str,
        status: &str,
        delivery: &str,
        after: &[&str],
    ) {
        i.tasks.insert(
            id.into(),
            crate::agents::team::Task {
                parent: "client".into(),
                child: "w".into(),
                parent_session: String::new(),
                child_session: "s".into(),
                depth: 1,
                status: status.into(),
                result: None,
                created_ms: 1,
                summary: id.into(),
                delivery: delivery.into(),
                kind: "task",
                ext: Some(Box::new(crate::agents::task::TaskExt {
                    run_id: Some("run-1".into()),
                    ask: "do it".into(),
                    keep: Some(json!({})),
                    after: after.iter().map(|a| (*a).into()).collect(),
                    created: true,
                    ..Default::default()
                })),
            },
        );
    }

    #[test]
    fn retries_and_the_other_lock_order_never_deadlock() {
        use crate::sync::LockExt;
        let rt = crate::runtime::Runtime::new();
        rt.x_team(|i| {
            for n in 0..300 {
                synthetic(i, &format!("r{n}"), "failed", "delivered", &[]);
            }
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let a = rt.clone();
        let t1 = std::thread::spawn(move || {
            for n in 0..300 {
                let _ = a.call(
                    "agent.task_retry",
                    json!({"task": format!("r{n}"), "run": "run-1"}),
                );
            }
            tx.send(()).ok();
        });
        let b = rt.clone();
        let t2 = std::thread::spawn(move || {
            // The order the rest of the service uses: agents first, then the team tables.
            for _ in 0..3000 {
                let _agents = b.agents.locked();
                b.x_team(|_| ());
            }
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_secs(20)).is_ok(),
            "retry and the agents-then-team order deadlocked"
        );
        t1.join().unwrap();
        t2.join().unwrap();
    }

    #[test]
    fn a_retry_does_not_ask_for_a_worktree_the_agent_already_has() {
        let k = keep_of(&json!({"worktree": true, "access": "read"}));
        assert!(k.get("worktree").is_none(), "{k}");
    }

    #[test]
    fn only_results_of_done_tasks_are_kept() {
        let mut keep = json!({"context": {"results": ["t1", "t2", "t9"], "notes": "n"}});
        super::keep_done_results(&mut keep, |id| id == "t2");
        assert_eq!(keep["context"]["results"], json!(["t2"]));
        assert_eq!(keep["context"]["notes"], "n");
    }

    #[test]
    fn a_retry_carries_over_that_the_task_started_its_agent() {
        let rt = crate::runtime::Runtime::new();
        rt.x_team(|i| {
            synthetic(i, "old", "failed", "delivered", &[]);
            synthetic(i, "new", "queued", "queued", &[]);
            i.tasks
                .get_mut("new")
                .unwrap()
                .ext
                .as_mut()
                .unwrap()
                .created = false;
            super::carry_over(i, "old", "new");
            assert!(i.tasks["new"].ext.as_ref().unwrap().created);
        });
    }

    #[test]
    fn a_chain_of_held_tasks_wakes_and_the_skipped_ones_say_why() {
        let rt = crate::runtime::Runtime::new();
        rt.x_team(|i| {
            synthetic(i, "a", "failed", "delivered", &[]);
            synthetic(i, "b", "dependency_failed", "waiting", &["a"]);
            synthetic(i, "c", "dependency_failed", "waiting", &["b"]);
            synthetic(i, "new", "queued", "queued", &[]);
            for (n, (id, folder)) in [("a", "/a"), ("b", "/b"), ("c", "/c"), ("new", "/n")]
                .into_iter()
                .enumerate()
            {
                let e = i.tasks.get_mut(id).unwrap().ext.as_mut().unwrap();
                e.folder = Some(folder.into());
                e.folder_identity = Some((1, n as u64));
            }
            i.tasks
                .get_mut("a")
                .unwrap()
                .ext
                .as_mut()
                .unwrap()
                .retried_as = Some("new".into());
        });
        let still = rt.chain_held_tasks("a", "new");
        assert!(still.is_empty(), "{still:?}");
        rt.x_team(|i| {
            assert_eq!(i.tasks["b"].status, "waiting");
            assert_eq!(i.tasks["b"].ext.as_ref().unwrap().after, ["new"]);
            assert_eq!(
                i.tasks["c"].status, "waiting",
                "the task held by a revived one wakes too"
            );
        });
    }
}
