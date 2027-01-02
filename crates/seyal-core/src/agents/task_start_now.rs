//! Choices for a task that did not go through: start a waiting task now, try a failed one again.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{now_ms, req_str, task::is_terminal};
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// Statuses a person may try again: the task ended without a result and was not stopped on
/// purpose.
pub(super) const RETRYABLE: &[&str] = &["failed", "orphaned", "undelivered", "deadline"];

impl Runtime {
    /// What `agent.delegation` adds to a task's row so a client can offer the choices.
    pub(super) fn add_task_choices(&self, id: &str, status: &str, row: &mut Value) {
        let (ask_kept, task_kind, why, run_id, title) = self.x_team(|i| {
            let t = i.tasks.get(id);
            let e = t.and_then(|t| t.ext.as_ref());
            (
                e.is_some_and(|e| !e.ask.is_empty()),
                t.map(|t| t.kind),
                e.and_then(|e| e.close_note.as_ref())
                    .and_then(|n| n["why"].as_str().map(str::to_owned))
                    .or_else(|| {
                        (e?.cancel.as_ref()?["why"] == "deadline")
                            .then(|| "Its time limit ended before it finished".to_owned())
                    }),
                e.and_then(|e| e.run_id.clone()),
                e.and_then(|e| e.title.clone())
                    .or_else(|| t.map(|t| t.summary.clone()))
                    .filter(|s| !s.is_empty()),
            )
        });
        row["title"] = json!(title.map(|t| self.scrub_text(&t)));
        row["run_id"] = json!(run_id);
        row["retried_as"] = json!(self.x_team(|i| {
            i.tasks
                .get(id)
                .and_then(|t| t.ext.as_ref())
                .and_then(|e| e.retried_as.clone())
                .filter(|n| !n.is_empty())
        }));
        row["why"] = json!(why.map(|w| self.scrub_text(&w)));
        if status == "waiting" {
            let names = self.x_team(|i| {
                let after = i
                    .tasks
                    .get(id)
                    .and_then(|t| t.ext.as_ref())
                    .map(|e| e.after.clone());
                let mut names: Vec<String> = after
                    .into_iter()
                    .flatten()
                    .filter_map(|dep| i.tasks.get(&dep).map(|t| t.child.clone()))
                    .collect();
                names.dedup();
                names
            });
            row["waits_for"] = json!(names);
        }
        if RETRYABLE.contains(&status) {
            let (possible, reason) = match (task_kind, ask_kept) {
                (Some("task"), true) => (true, None),
                (Some("task"), false) => (
                    false,
                    Some(
                        "Seyal restarted and no longer has the text of this task. Turn on runs.save_text to keep it across restarts",
                    ),
                ),
                _ => (
                    false,
                    Some("only a task can be tried again; give it again instead"),
                ),
            };
            // A task from before a restart goes to the agent that has that name now.
            let child = self.x_team(|i| {
                i.tasks
                    .get(id)
                    .filter(|t| t.ext.as_ref().is_some_and(|e| e.cold_restored))
                    .map(|t| t.child.clone())
            });
            let (possible, reason) = match child {
                Some(child) if possible && !self.agents.locked().contains_key(&child) => (
                    false,
                    Some(
                        "The agent that had this task is not running since Seyal restarted; give it to another agent",
                    ),
                ),
                _ => (possible, reason),
            };
            row["retry"] = json!({"possible": possible, "why": reason});
            // The text goes only to a person, who may give it to another agent.
            if ask_kept && crate::access::acts_for_person(&crate::access::current()) {
                let ask = self.x_team(|i| {
                    i.tasks
                        .get(id)
                        .and_then(|t| t.ext.as_ref().map(|e| e.ask.clone()))
                });
                row["retry"]["text"] = json!(ask.map(|a| self.scrub_text(&a)));
            }
        }
        if is_terminal(status) && status != "done" {
            let holds = self.x_team(|i| {
                let mut held: Vec<_> = i
                    .tasks
                    .iter()
                    .filter(|(_, t)| {
                        matches!(t.status.as_str(), "waiting" | "dependency_failed")
                            && t.ext
                                .as_ref()
                                .is_some_and(|e| e.after.iter().any(|a| a == id))
                    })
                    .map(|(task, t)| {
                        let title = t
                            .ext
                            .as_ref()
                            .and_then(|e| e.title.clone())
                            .unwrap_or_else(|| t.summary.clone());
                        (
                            t.created_ms,
                            json!({"task": task, "status": t.status, "title": title,
                            "run_id": t.ext.as_ref().and_then(|e| e.run_id.clone())}),
                        )
                    })
                    .collect();
                held.sort_by_key(|(at, _)| *at);
                held.into_iter().take(8).map(|(_, v)| v).collect::<Vec<_>>()
            });
            row["holds"] = Value::Array(holds);
        }
    }

    /// `agent.task_start_now`: deliver a task that waits for others (or that stopped only because
    /// they failed) without waiting for them. The exact task and its run are named.
    pub(super) fn x_task_start_now(self: &Arc<Self>, p: &Value) -> CallResult {
        let (id, run) = (req_str(p, "task")?, req_str(p, "run")?);
        let max_parallel = self.setting_u64("agents.max_parallel_turns", 4) as usize;
        let (child, session, text, secs, revived, carried) = self.x_team(|i| {
            if i.tasks
                .get(id)
                .is_some_and(|t| t.status == "dependency_failed")
            {
                super::task_retry::can_hold_again(i, id, max_parallel)?;
            }
            let i_done: std::collections::HashSet<String> = i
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
            let revived = t.status == "dependency_failed" && t.delivery == "waiting";
            if !(t.status == "waiting" || revived)
                || e.close_pending.is_some()
                || e.cancel_in_progress
            {
                return Err(err(
                    "conflict",
                    format!(
                        "task {id} is {}; only a task that waits can start now",
                        t.status
                    ),
                ));
            }
            if e.text.is_empty() {
                return Err(err(
                    "task_text_gone",
                    "Seyal restarted and no longer has the text of this task",
                ));
            }
            t.status = "queued".into();
            t.delivery = "queued".into();
            // Results it was to carry: the ones that finished are attached as when it is released.
            let carried: Vec<String> = e
                .results
                .iter()
                .filter(|r| i_done.contains(*r))
                .cloned()
                .collect();
            e.after.clear();
            e.finished = false;
            e.close_note = None;
            Ok((
                t.child.clone(),
                t.child_session.clone(),
                e.text.clone(),
                e.delivery_secs,
                revived,
                carried,
            ))
        })?;
        self.persist_task(id);
        let text = self.text_with_results(&text, &carried);
        self.deliver_when_ready(&child, &session, &text, Some(id.to_string()), secs.max(1));
        if revived {
            self.spawn_task_driver(id.to_string(), Vec::new());
        }
        let mut out = json!({"task": id, "run": run, "status": "queued", "delivery": "queued",
            "started_ms": now_ms()});
        super::task::add_state_fields(&mut out);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::agents::team::Task;
    use crate::runtime::Runtime;
    use serde_json::json;

    fn put(rt: &Runtime, id: &str, status: &str, delivery: &str, ask: &str, after: &[&str]) {
        rt.x_team(|i| {
            let ext = crate::agents::task::TaskExt {
                run_id: Some("run-1".into()),
                ask: ask.into(),
                text: ask.into(),
                after: after.iter().map(|a| (*a).into()).collect(),
                ..Default::default()
            };
            i.tasks.insert(
                id.into(),
                Task {
                    parent: "boss".into(),
                    child: "w".into(),
                    parent_session: String::new(),
                    child_session: String::new(),
                    depth: 1,
                    status: status.into(),
                    result: None,
                    created_ms: 1,
                    summary: id.into(),
                    delivery: delivery.into(),
                    kind: "task",
                    ext: Some(Box::new(ext)),
                },
            );
        });
    }

    #[test]
    fn a_failed_task_says_what_it_offers_and_the_text_is_gone_after_a_restart() {
        let rt = Runtime::new();
        put(&rt, "t1", "failed", "delivered", "", &[]);
        put(&rt, "t2", "failed", "delivered", "do it", &[]);
        put(
            &rt,
            "t3",
            "dependency_failed",
            "waiting",
            "then this",
            &["t1"],
        );
        for (task, possible) in [("t1", false), ("t2", true)] {
            let mut row = json!({});
            rt.add_task_choices(task, "failed", &mut row);
            assert_eq!(row["retry"]["possible"], possible, "{row}");
            assert_eq!(row["run_id"], "run-1");
        }
        let mut row = json!({});
        rt.add_task_choices("t1", "failed", &mut row);
        assert!(row["retry"]["why"].as_str().unwrap().contains("restarted"));
        assert_eq!(row["holds"][0]["task"], "t3", "{row}");
        let gone = rt
            .call("agent.task_retry", json!({"task": "t1", "run": "run-1"}))
            .unwrap_err();
        assert_eq!(gone.code, "task_text_gone");
        let wrong = rt
            .call("agent.task_retry", json!({"task": "t2", "run": "other"}))
            .unwrap_err();
        assert_eq!(wrong.code, "target_changed");
        put(&rt, "t5", "waiting", "waiting", "x", &["t2"]);
        let mut row = json!({});
        rt.add_task_choices("t5", "waiting", &mut row);
        assert_eq!(row["waits_for"], json!(["w"]), "{row}");
        put(&rt, "t4", "running", "delivered", "x", &[]);
        for method in ["agent.task_retry", "agent.task_start_now"] {
            let busy = rt
                .call(method, json!({"task": "t4", "run": "run-1"}))
                .unwrap_err();
            assert_eq!(busy.code, "conflict", "{method}");
        }
    }

    #[test]
    fn start_now_refuses_a_task_whose_text_is_gone() {
        let rt = Runtime::new();
        put(&rt, "t3", "dependency_failed", "waiting", "", &["t1"]);
        let gone = rt
            .call(
                "agent.task_start_now",
                json!({"task": "t3", "run": "run-1"}),
            )
            .unwrap_err();
        assert_eq!(gone.code, "task_text_gone");
        assert_eq!(
            rt.x_team(|i| i.tasks["t3"].status.clone()),
            "dependency_failed"
        );
    }

    #[test]
    fn start_now_after_a_failure_is_refused_while_another_writer_holds_the_folder() {
        let rt = Runtime::new();
        put(&rt, "t3", "dependency_failed", "waiting", "then", &["t1"]);
        put(&rt, "t4", "running", "delivered", "x", &[]);
        rt.x_team(|i| {
            i.tasks.get_mut("t3").unwrap().ext.as_mut().unwrap().folder = Some("/w".into());
            i.tasks.get_mut("t4").unwrap().ext.as_mut().unwrap().folder = Some("/w".into());
        });
        let e = rt
            .call(
                "agent.task_start_now",
                json!({"task": "t3", "run": "run-1"}),
            )
            .unwrap_err();
        assert_eq!(e.code, "shared_writer");
        assert_eq!(
            rt.x_team(|i| i.tasks["t3"].status.clone()),
            "dependency_failed"
        );
    }

    #[test]
    fn a_retried_failed_writer_no_longer_holds_its_folder() {
        let rt = Runtime::new();
        put(&rt, "t1", "failed", "delivered", "x", &[]);
        let held = |rt: &Runtime| {
            rt.x_team(|i| crate::agents::task_table::writer_held("t1", &i.tasks["t1"]))
        };
        assert!(held(&rt));
        rt.x_team(|i| {
            i.tasks
                .get_mut("t1")
                .unwrap()
                .ext
                .as_mut()
                .unwrap()
                .retried_as = Some(String::new())
        });
        assert!(!held(&rt));
    }
}
