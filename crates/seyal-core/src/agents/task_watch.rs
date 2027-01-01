//! What the task driver does for a handover or a delegation, and how a turn that settled with no
//! report becomes an inferred result.
//!
//! A handover's mail can arrive while the worker is still busy. The mailbox exposes the
//! claim immediately, and the driver settles its turn before callers can rely on it.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    now_ms,
    task::{Attention, Inferred, TaskExt, bounded, is_terminal},
};
use crate::runtime::Runtime;
use crate::sync::LockExt;

impl Runtime {
    /// An explicit result proves the worker participated. Only the current driver's
    /// correlated settlement can turn it into a completed task or release verification.
    pub(super) fn resolve_task_turn(
        self: &Arc<Self>,
        id: &str,
        ext: &TaskExt,
        view: &Value,
        has_result: bool,
        status: &str,
    ) -> bool {
        let Some(generation) = ext.submission else {
            return false;
        };
        if view["submission"]["generation"] != generation
            || view["run_id"].as_str() != ext.run_id.as_deref()
        {
            self.set_status(
                id,
                "orphaned",
                Some("the original worker turn is no longer available"),
            );
            return true;
        }
        if view["driver"] != "acp" {
            if view["submission_settled"] == true && view["lifecycle_state"] == "failed" {
                if has_result {
                    self.complete(id, "done", "result");
                } else {
                    self.set_status(id, "failed", Some("the worker reported a failed turn"));
                }
                return true;
            }
            if !has_result {
                return false;
            }
            if view["submission_settled"] == true
                && matches!(
                    view["lifecycle_state"].as_str(),
                    Some("done" | "idle" | "failed")
                )
            {
                if view["lifecycle_state"] == "failed" {
                    self.set_status(id, "failed", Some("the worker reported a failed turn"));
                } else {
                    self.complete(id, "done", "result");
                }
                return true;
            }
            return false;
        }
        let state = view["lifecycle_state"].as_str().unwrap_or("unknown");
        if view["submission_settled"] == true {
            match view["stop_reason"].as_str() {
                Some("cancelled") => self.set_status(id, "cancelled", None),
                Some("end_turn") => {
                    let text = view["reply"]["text"].as_str().unwrap_or_default();
                    self.x_team(|i| {
                        if let Some(t) = i
                            .tasks
                            .get_mut(id)
                            .filter(|t| !is_terminal(&t.status) && t.status != "cancel_requested")
                        {
                            t.result = Some((bounded(text), now_ms()));
                        }
                    });
                    self.complete(id, "done", "acp");
                }
                _ => self.set_status(
                    id,
                    "failed",
                    Some("the structured turn did not complete normally"),
                ),
            }
        } else if super::ended(view) {
            self.set_status(
                id,
                "orphaned",
                Some("adapter exited without a terminal response"),
            );
        } else if state == "blocked" && status != "blocked" {
            self.set_status(id, "blocked", None);
        } else if state != "blocked" && status == "blocked" {
            self.set_status(id, "running", None);
        }
        true
    }

    /// One look at a handover or delegation. Returns true when there is nothing left to watch.
    pub(super) fn tick_borrowed(self: &Arc<Self>, id: &str) -> bool {
        let Some((status, child, session, ext, reported)) = self.x_team(|i| {
            i.tasks.get(id).map(|t| {
                (
                    t.status.clone(),
                    t.child.clone(),
                    t.child_session.clone(),
                    t.ext.clone().unwrap_or_default(),
                    t.result.is_some(),
                )
            })
        }) else {
            return true;
        };
        if ext.close_pending.is_some() {
            return self.finalize_pending_task_close(id);
        }
        if super::task::is_terminal(&status)
            || matches!(status.as_str(), "closed" | "parent_closed")
        {
            // Nothing left to watch. A handover or delegation never runs `finish_task`, so mark it
            // finished here: otherwise its row — and this polling thread's slot — would sit in the
            // shared 256-entry task table until a restart, since `evict_finished` only reclaims
            // tasks whose closing steps are done. Its result, if any, was already mailed back to the
            // parent, so reclaiming the row loses no reported work.
            self.x_team(|i| {
                if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                    e.finished = true;
                }
            });
            return true;
        }
        if !matches!(status.as_str(), "running" | "blocked" | "result_ready") {
            return false;
        }
        let view = match self.x_state_in_session(&child, Some(&session)) {
            Ok((view, _)) => view,
            Err(e) if super::transient_state_error(&e) => return false,
            Err(_) => {
                self.set_status(id, "orphaned", Some("the recipient is gone"));
                return true;
            }
        };
        if reported
            && let Some(generation) = ext.submission
            && view["submission"]["generation"].as_u64() != Some(generation)
            && let Some(run_id) = ext.run_id.as_deref()
            && self.successful_turn_receipt(run_id, &session, generation)
        {
            let receipt = json!({
                "run_id": run_id,
                "driver": "pty",
                "submission": {"generation": generation},
                "submission_settled": true,
                "lifecycle_state": "idle"
            });
            if self.resolve_task_turn(id, &ext, &receipt, true, &status) {
                return self.x_team(|i| {
                    let Some(task) = i.tasks.get_mut(id) else {
                        return true;
                    };
                    if is_terminal(&task.status) {
                        if let Some(ext) = task.ext.as_mut() {
                            ext.finished = true;
                        }
                        true
                    } else {
                        false
                    }
                });
            }
            // A verified result can remain in flight after its exact turn settled. Do not use
            // the later live view to resolve it while that verification is pending.
            return false;
        }
        if self.resolve_task_turn(id, &ext, &view, reported, &status) {
            if self.x_team(|i| {
                let Some(t) = i.tasks.get_mut(id) else {
                    return true;
                };
                if !is_terminal(&t.status) {
                    return false;
                }
                if let Some(e) = t.ext.as_mut() {
                    e.finished = true;
                }
                true
            }) {
                return true;
            }
        } else if super::ended(&view) {
            self.set_status(id, "orphaned", Some("the recipient ended without settling"));
            return true;
        }
        self.track_attention(id, &ext, &view, false);
        if !reported && ext.inferred.is_none() {
            self.note_inferred(id, &child, &session, &ext, &view);
        }
        false
    }

    /// A startup decision may hold up delivery itself. Only explicit observed reasons are
    /// carried here, so a queued task never inherits a rate limit from an earlier submission.
    pub(super) fn track_queued_attention(self: &Arc<Self>, id: &str, view: &Value) {
        let Some(ext) = self.x_team(|team| {
            team.tasks
                .get(id)
                .filter(|task| task.status == "queued")?
                .ext
                .clone()
        }) else {
            return;
        };
        if view["state"] == "blocked" && observed_reason(&view["wait"]).is_some() {
            self.track_attention(id, &ext, view, false);
        } else if ext.attention.is_some() {
            self.track_attention(id, &ext, &Value::Null, false);
        }
    }

    /// Records, and raises once, that the child needs a person: a question or approval (a wait of
    /// kind input or approval) or a rate limit (a failed turn whose error wait names one). The
    /// task row shows `needs_attention` with the kind and reason; a task of its own kind also
    /// reads `needs_attention` for a rate limit (a question keeps its `blocked`). It clears when
    /// the child goes on. The person is told through the events that already carry it
    /// (`agent.state` blocked or failed raises the notification and the sidebar mark); the
    /// task adds `agent.task_attention` and, to an idle orchestrating agent, a one-line notice.
    pub(super) fn track_attention(
        self: &Arc<Self>,
        id: &str,
        ext: &super::task::TaskExt,
        view: &Value,
        own_status: bool,
    ) {
        let now = attention_of(view).or_else(|| {
            (view["submission_input_pending"] == true
                && ext.submission.is_some()
                && view["submission"]["generation"].as_u64() == ext.submission)
                .then(|| {
                    (
                        "input_pending",
                        "prompt is still in the agent's input".into(),
                    )
                })
        });
        match (&ext.attention, &now) {
            (None, None) => {}
            (Some(a), Some((kind, _))) if a.kind == *kind => {}
            (Some(_), None) => {
                self.x_team(|i| {
                    if let Some(t) = i.tasks.get_mut(id) {
                        if let Some(e) = t.ext.as_mut() {
                            e.attention = None;
                        }
                        if own_status && t.status == "needs_attention" {
                            t.status = "running".into();
                        }
                    }
                });
                self.persist_task(id);
            }
            (_, Some((kind, reason))) => {
                let (child, parent, parent_session, wake) = self.x_team(|i| {
                    i.tasks.get_mut(id).map_or_else(Default::default, |t| {
                        if let Some(e) = t.ext.as_mut() {
                            e.attention = Some(Attention {
                                kind,
                                reason: reason.clone(),
                                since_ms: now_ms(),
                            });
                        }
                        if own_status && *kind == "rate_limited" && t.status == "running" {
                            t.status = "needs_attention".into();
                        }
                        (
                            t.child.clone(),
                            t.parent.clone(),
                            t.parent_session.clone(),
                            t.ext.as_ref().is_some_and(|e| e.wake),
                        )
                    })
                });
                self.persist_task(id);
                self.emit(
                    "agent.task_attention",
                    json!({"task": id, "agent": child, "kind": kind, "reason": reason}),
                );
                let live = !parent_session.is_empty()
                    && self
                        .agents
                        .locked()
                        .get(&parent)
                        .is_some_and(|a| a.session == parent_session);
                if wake && live {
                    let line = format!(
                        "Seyal: task {id} needs a person ({kind}). Read it with agent.await {{\"tasks\":[\"{id}\"]}}. This notice carries no result text."
                    );
                    self.deliver_when_ready(&parent, &parent_session, &line, None, 120);
                }
            }
        }
    }

    /// True when the task's turn settled without a report and the system inferred a result.
    pub(super) fn has_inferred(&self, id: &str) -> bool {
        self.x_team(|i| {
            i.tasks.get(id).is_some_and(|t| {
                t.result.is_none()
                    && t.ext.as_ref().is_some_and(|e| {
                        // `reply=result` callers may inspect the inference as an early
                        // diagnostic. A `reply=turn` task still requires the watcher to claim,
                        // verify, and complete the exact settled turn before await calls it done.
                        e.reply == "result" && e.inferred.is_some()
                    })
            })
        })
    }

    /// When the child's turn for this task settled and no report came, records what the system
    /// saw as an inferred result (never the task's reported result) and returns it. The turn is
    /// the one the task's text went in under: if another prompt was submitted since, nothing is
    /// inferred, so a later turn's screen is never read as this task's answer.
    pub(super) fn note_inferred(
        self: &Arc<Self>,
        id: &str,
        child: &str,
        session: &str,
        ext: &super::task::TaskExt,
        view: &Value,
    ) -> Option<Inferred> {
        if let Some(x) = &ext.inferred {
            return Some(x.clone());
        }
        let generation = ext.submission?;
        if view["submission_settled"] != true
            || !matches!(view["lifecycle_state"].as_str(), Some("idle" | "done"))
            || view["submission"]["generation"].as_u64() != Some(generation)
        {
            return None;
        }
        if self.hook_join_wait(child, session, generation) {
            return None;
        }
        let (text, source) = self.settled_evidence(id, child, session, generation);
        let found = Inferred {
            text: super::task::bounded(&text),
            source,
            at_ms: now_ms(),
        };
        let stored = self.x_team(|i| {
            let Some(task) = i.tasks.get_mut(id) else {
                return false;
            };
            if task.child != child
                || task.child_session != session
                || task.result.is_some()
                || task.status == "cancel_requested"
                || is_terminal(&task.status)
            {
                return false;
            }
            let Some(e) = task.ext.as_mut() else {
                return false;
            };
            if e.submission != Some(generation) || e.inference_claimed {
                return false;
            }
            e.inferred.get_or_insert_with(|| found.clone());
            true
        });
        if !stored {
            return None;
        }
        self.persist_task(id);
        Some(found)
    }

    /// Only a provider reply joined to this exact submission is eligible as reply evidence.
    /// Transcript tails and screen tails do not establish turn boundaries.
    fn settled_evidence(
        &self,
        task_id: &str,
        child: &str,
        session: &str,
        generation: u64,
    ) -> (String, &'static str) {
        let kind = {
            let agents = self.agents.locked();
            match agents
                .get(child)
                .filter(|a| a.session == session && a.submission_generation == generation)
            {
                Some(a) => a.kind.clone(),
                None => return (String::new(), "unavailable"),
            }
        };
        let correlated_profile = self.x_inner(|i| {
            i.manifest
                .active
                .kind(&kind)
                .and_then(|k| k.hooks.as_ref())
                .and_then(|h| h.correlation.as_ref())
                .is_some()
        });
        if correlated_profile
            && let Some(r) = self
                .take_hook_join_reply(child, session, generation)
                .filter(|r| !r.trim().is_empty())
        {
            self.discard_screen_reply(session, Some(generation));
            return (r, "hook");
        }
        if let Some((provider_session, provider_turn, cursor)) =
            self.hook_join_provider_identity(child, session, task_id, generation)
        {
            let named = self
                .agents
                .locked()
                .get(child)
                .filter(|a| {
                    a.session == session
                        && a.submission_generation == generation
                        && a.provider_session.as_deref() == Some(&provider_session)
                })
                .and_then(|a| a.transcript.clone());
            if let Some(named) = named {
                let profile = self.x_inner(|i| {
                    i.manifest
                        .active
                        .kind(&kind)
                        .and_then(|k| k.transcript.clone())
                });
                if let Some(profile) = profile {
                    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                    if let Ok(Some(text)) = super::transcript::read_bound_reply_after(
                        &named.path,
                        &profile,
                        home.as_deref(),
                        &cursor,
                        &provider_session,
                        &provider_turn,
                        &self.redactions(),
                    ) {
                        let still_named = self.agents.locked().get(child).is_some_and(|a| {
                            a.session == session
                                && a.submission_generation == generation
                                && a.provider_session.as_deref() == Some(&provider_session)
                                && a.transcript.as_ref().is_some_and(|current| {
                                    current.path == named.path && current.kind == named.kind
                                })
                        });
                        let still_bound = self
                            .hook_join_provider_identity(child, session, task_id, generation)
                            == Some((
                                provider_session.clone(),
                                provider_turn.clone(),
                                cursor.clone(),
                            ));
                        if still_named && still_bound {
                            self.discard_screen_reply(session, Some(generation));
                            return (text, "transcript");
                        }
                    }
                }
            }
        }
        let run_id = self
            .agents
            .locked()
            .get(child)
            .filter(|a| a.session == session && a.submission_generation == generation)
            .map(|a| a.run.id.clone());
        if let Some(run_id) = run_id
            && let Some(text) = self.take_screen_reply(task_id, child, &run_id, session, generation)
            && !text.trim().is_empty()
        {
            return (text, "screen");
        }
        (String::new(), "unavailable")
    }

    /// Claims the inferred reply only while the exact occupant and task turn remain current.
    /// Agent lock then Teamwork lock matches explicit result admission in `orch.rs`.
    pub(super) fn claim_inferred_result(
        &self,
        id: &str,
        child: &str,
        session: &str,
        ext: &TaskExt,
        view: &Value,
        found: &Inferred,
    ) -> bool {
        let agents = self.agents.locked();
        let live = agents.get(child).is_some_and(|agent| {
            agent.session == session
                && ext.run_id.as_deref() == Some(agent.run.id.as_str())
                && ext.submission == Some(agent.submission_generation)
        });
        if !live {
            return false;
        }
        let claimed = self.x_team(|state| {
            let Some(task) = state.tasks.get_mut(id) else {
                return false;
            };
            if task.child != child
                || task.child_session != session
                || task.result.is_some()
                || !matches!(task.status.as_str(), "running" | "queued")
            {
                return false;
            }
            let Some(current) = task.ext.as_ref() else {
                return false;
            };
            if current.run_id != ext.run_id
                || current.submission != ext.submission
                || current.inference_claimed
                || view["run_id"].as_str() != ext.run_id.as_deref()
                || view["submission"]["generation"].as_u64() != ext.submission
            {
                return false;
            }
            if found.source != "unavailable" {
                task.result = Some((bounded(&found.text), now_ms()));
            }
            if let Some(ext) = task.ext.as_mut() {
                ext.inference_claimed = true;
            } else {
                return false;
            }
            true
        });
        drop(agents);
        claimed
    }
}

/// Why a person is needed, from one state view: the kind and a short reason.
fn attention_of(view: &Value) -> Option<(&'static str, String)> {
    let wait = &view["wait"];
    // A failed turn reads idle in the lifecycle (the agent can take text again) but `state` keeps
    // the failure and its error wait; a question or approval is blocked in both.
    let state = match (view["state"].as_str()?, view["lifecycle_state"].as_str()?) {
        ("failed", _) => "failed",
        (_, "blocked") | ("blocked", _) => "blocked",
        (_, other) => other,
    };
    match (state, wait["kind"].as_str()) {
        ("blocked", Some("approval")) => Some((
            "approval",
            observed_reason(wait).unwrap_or_else(|| "waiting for an approval".into()),
        )),
        ("blocked", _) => Some(("input", "waiting for an answer".into())),
        ("failed", Some("error")) => {
            let detail = wait["detail"].as_str().unwrap_or("");
            let lower = detail.to_lowercase();
            [
                "rate_limit",
                "rate limit",
                "429",
                "usage limit",
                "quota",
                "too many requests",
            ]
            .iter()
            .any(|m| lower.contains(m))
            .then(|| {
                (
                    "rate_limited",
                    observed_reason(wait).unwrap_or_else(|| super::sanitize(detail, 120, false)),
                )
            })
        }
        _ => None,
    }
}

fn observed_reason(wait: &Value) -> Option<String> {
    (wait["source"] == "observed")
        .then(|| wait["detail"].as_str())
        .flatten()
        .map(str::to_owned)
}

#[cfg(test)]
mod claim_tests {
    use super::*;
    use serde_json::json;

    fn seed(rt: &Arc<Runtime>, has_explicit: bool) -> (TaskExt, Value) {
        rt.start_agent_pty(json!({"name":"worker","kind":"generic","argv":["/bin/sh","-c","while :; do sleep 1; done"]}), None, None).unwrap();
        let (run_id, child_session, generation) = rt
            .agents
            .locked()
            .get("worker")
            .map(|agent| {
                (
                    agent.run.id.clone(),
                    agent.session.clone(),
                    agent.submission_generation,
                )
            })
            .unwrap();
        let ext = TaskExt {
            run_id: Some(run_id.clone()),
            submission: Some(generation),
            ..Default::default()
        };
        rt.x_team(|team| {
            team.tasks.insert(
                "t1".into(),
                super::super::team::Task {
                    parent: "boss".into(),
                    child: "worker".into(),
                    parent_session: "p1".into(),
                    child_session: child_session.clone(),
                    depth: 1,
                    status: "running".into(),
                    result: has_explicit.then(|| ("explicit".into(), now_ms())),
                    created_ms: now_ms(),
                    summary: "test".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(ext.clone())),
                },
            );
        });
        let view = json!({"run_id":run_id,"submission":{"generation":generation}});
        (ext, view)
    }

    #[test]
    fn an_orphaned_borrowed_task_is_finished_before_its_watcher_exits() {
        let rt = Runtime::new();
        seed(&rt, false);
        rt.x_team(|team| {
            let task = team.tasks.get_mut("t1").unwrap();
            task.kind = "handover";
            task.child = "gone".into();
            task.ext.as_mut().unwrap().access_read = true;
        });

        assert!(rt.tick_borrowed("t1"));
        rt.x_team(|team| {
            let task = &team.tasks["t1"];
            assert_eq!(task.status, "orphaned");
            assert!(task.ext.as_ref().unwrap().finished);
            assert!(!super::super::task_table::writer_held("t1", task));
        });
    }

    #[test]
    fn explicit_result_wins_in_extraction_to_claim_gap() {
        let rt = Runtime::new();
        let (ext, view) = seed(&rt, true);
        let found = Inferred {
            text: "screen answer".into(),
            source: "screen",
            at_ms: now_ms(),
        };
        assert!(!rt.claim_inferred_result(
            "t1",
            "worker",
            &rt.x_team(|t| t.tasks["t1"].child_session.clone()),
            &ext,
            &view,
            &found
        ));
        assert_eq!(
            rt.x_team(|t| t.tasks["t1"].result.as_ref().unwrap().0.clone()),
            "explicit"
        );
    }

    #[test]
    fn settled_failed_worker_without_a_result_fails_and_holds_its_dependant() {
        let rt = Runtime::new();
        let started = rt.call("agent.start", json!({
            "name":"worker", "kind":"generic", "argv":["/bin/sh","-c","stty -echo; read trigger; while :; do sleep 1; done"],
        })).unwrap();
        let session = started["session"].as_str().unwrap().to_owned();
        let submitted = rt
            .call("agent.prompt", json!({"agent":"worker", "text":"work"}))
            .unwrap();
        let submission: crate::agent::Submission =
            serde_json::from_value(submitted["submission"].clone()).unwrap();
        let run_id = rt.agents.locked().get("worker").unwrap().run.id.clone();
        rt.x_team(|team| {
            team.tasks.insert(
                "t1".into(),
                super::super::team::Task {
                    parent: "boss".into(),
                    child: "worker".into(),
                    parent_session: "p1".into(),
                    child_session: session.clone(),
                    depth: 1,
                    status: "running".into(),
                    result: None,
                    created_ms: now_ms(),
                    summary: "test".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(TaskExt {
                        run_id: Some(run_id),
                        submission: Some(submission.generation),
                        ..Default::default()
                    })),
                },
            );
        });
        rt.call(
            "agent.report",
            json!({
                "agent":"worker", "state":"failed", "seq":1, "submission":submission,
            }),
        )
        .unwrap();
        assert_eq!(
            rt.agents
                .locked()
                .get("worker")
                .unwrap()
                .submission_report
                .as_ref()
                .unwrap()
                .state,
            crate::agent::State::Failed
        );
        rt.tick_task("t1", &[]);
        rt.x_team(|team| {
            team.tasks.insert(
                "t2".into(),
                super::super::team::Task {
                    parent: "boss".into(),
                    child: "next-worker".into(),
                    parent_session: "p1".into(),
                    child_session: "s-next".into(),
                    depth: 1,
                    status: "waiting".into(),
                    result: None,
                    created_ms: now_ms(),
                    summary: "follow-up".into(),
                    delivery: "waiting".into(),
                    kind: "task",
                    ext: Some(Box::new(TaskExt {
                        after: vec!["t1".into()],
                        ..Default::default()
                    })),
                },
            );
        });
        rt.tick_task("t2", &[]);
        assert_eq!(rt.x_team(|team| team.tasks["t1"].status.clone()), "failed");
        assert_eq!(
            rt.x_team(|team| team.tasks["t2"].status.clone()),
            "dependency_failed"
        );
        let result = rt
            .call(
                "agent.await",
                json!({"tasks":["t1", "t2"], "mode":"all", "timeout_ms":1000}),
            )
            .unwrap();
        assert_eq!(result["done"].as_array().unwrap().len(), 2);
        assert_eq!(result["done"][0]["state_word"], "Failed");
        assert_eq!(result["done"][1]["state_word"], "On hold");
    }

    #[test]
    fn exited_worker_without_a_result_ends_as_failed_and_await_returns() {
        let rt = Runtime::new();
        rt.start_agent_pty(
            json!({"name":"exited-worker","kind":"generic","argv":["/bin/sh","-c","exit 7"]}),
            None,
            None,
        )
        .unwrap();
        let (session, run_id) = rt
            .agents
            .locked()
            .get("exited-worker")
            .map(|agent| (agent.session.clone(), agent.run.id.clone()))
            .unwrap();
        let live = rt.get(&session).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !live.has_exited() {
            assert!(std::time::Instant::now() < deadline, "worker did not exit");
            live.wait_change(live.generation(), std::time::Duration::from_millis(20));
        }
        rt.x_team(|team| {
            team.tasks.insert(
                "t-exit".into(),
                super::super::team::Task {
                    parent: "boss".into(),
                    child: "exited-worker".into(),
                    parent_session: "p1".into(),
                    child_session: session.clone(),
                    depth: 1,
                    status: "running".into(),
                    result: None,
                    created_ms: now_ms(),
                    summary: "worker exits".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::new(TaskExt {
                        run_id: Some(run_id.clone()),
                        ..Default::default()
                    })),
                },
            );
        });
        rt.tick_task("t-exit", &[]);
        assert_eq!(
            rt.x_team(|team| team.tasks["t-exit"].status.clone()),
            "orphaned",
            "the raw status stays as scripts know it"
        );
        let result = rt
            .call(
                "agent.await",
                json!({"tasks":["t-exit"], "timeout_ms":1000}),
            )
            .unwrap();
        assert_eq!(result["done"][0]["state_word"], "Failed");
    }

    #[test]
    fn unavailable_claim_stays_live_until_verification_settles() {
        let rt = Runtime::new();
        let (ext, view) = seed(&rt, false);
        let found = Inferred {
            text: String::new(),
            source: "unavailable",
            at_ms: now_ms(),
        };
        let session = rt.x_team(|t| t.tasks["t1"].child_session.clone());
        assert!(rt.claim_inferred_result("t1", "worker", &session, &ext, &view, &found));
        assert!(!rt.task_stopped("t1"));
        assert!(rt.x_team(|t| t.tasks["t1"].ext.as_ref().unwrap().inference_claimed));
        assert!(!rt.claim_inferred_result("t1", "worker", &session, &ext, &view, &found));
    }

    #[test]
    fn borrowed_result_uses_its_exact_receipt_after_the_next_generation_starts() {
        let rt = Runtime::new();
        let (ext, _) = seed(&rt, true);
        let (session, agent) = rt.x_team(|team| {
            let task = team.tasks.get_mut("t1").unwrap();
            task.kind = "handover";
            (task.child_session.clone(), task.child.clone())
        });
        {
            let mut agents = rt.agents.locked();
            let child = agents.get_mut(&agent).unwrap();
            rt.run_prompt(child, None);
            rt.project_run_state(
                child,
                crate::agent::State::Idle,
                crate::agent::Source::Reported,
                true,
                true,
            );
            child.submission_generation = ext.submission.unwrap() + 1;
        }
        assert!(rt.successful_turn_receipt(
            ext.run_id.as_deref().unwrap(),
            &session,
            ext.submission.unwrap()
        ));
        assert!(!rt.successful_turn_receipt(
            ext.run_id.as_deref().unwrap(),
            "replacement-session",
            ext.submission.unwrap()
        ));
        assert!(!rt.successful_turn_receipt(
            ext.run_id.as_deref().unwrap(),
            &session,
            ext.submission.unwrap() + 1
        ));

        assert!(rt.tick_borrowed("t1"));
        let (status, result, child_session) = rt.x_team(|team| {
            let task = &team.tasks["t1"];
            (
                task.status.clone(),
                task.result.as_ref().unwrap().0.clone(),
                task.child_session.clone(),
            )
        });
        assert_eq!(status, "done");
        assert_eq!(result, "explicit");
        assert_eq!(child_session, session);
    }

    #[test]
    fn failed_turn_does_not_prove_a_borrowed_result() {
        let rt = Runtime::new();
        let (ext, _) = seed(&rt, true);
        let child_name = rt.x_team(|team| team.tasks["t1"].child.clone());
        {
            let mut agents = rt.agents.locked();
            let child = agents.get_mut(&child_name).unwrap();
            rt.run_prompt(child, None);
            rt.project_run_state(
                child,
                crate::agent::State::Failed,
                crate::agent::Source::Reported,
                true,
                true,
            );
        }
        assert!(!rt.successful_turn_receipt(
            ext.run_id.as_deref().unwrap(),
            &rt.x_team(|team| team.tasks["t1"].child_session.clone()),
            ext.submission.unwrap()
        ));
    }

    #[test]
    fn delivered_result_wins_over_later_failed_turn() {
        {
            let rt = Runtime::new();
            let (ext, _) = seed(&rt, false);
            let session = rt.x_team(|team| team.tasks["t1"].child_session.clone());
            {
                let mut agents = rt.agents.locked();
                let child = agents.get_mut("worker").unwrap();
                rt.run_prompt(child, None);
                let _ = child;
            }
            let submission = rt
                .agents
                .locked()
                .get("worker")
                .unwrap()
                .submission_generation;
            let view = json!({"run_id":ext.run_id,"submission":{"generation":submission},"driver":"pty",
                "submission_settled":true,"lifecycle_state":"failed","state":"failed"});
            rt.x_team(|team| {
                team.tasks.get_mut("t1").unwrap().result = Some(("delivered".into(), now_ms()))
            });
            rt.resolve_task_turn("t1", &ext, &view, true, "running");
            assert_eq!(rt.x_team(|team| team.tasks["t1"].status.clone()), "done");
            assert_eq!(
                rt.x_team(|team| team.tasks["t1"].result.as_ref().unwrap().0.clone()),
                "delivered"
            );
            assert_eq!(
                session,
                rt.x_team(|team| team.tasks["t1"].child_session.clone())
            );
        }
    }

    #[test]
    fn turn_inference_is_not_exposed_as_done_before_the_claim() {
        let rt = Runtime::new();
        let (mut ext, mut view) = seed(&rt, false);
        ext.reply = "turn".into();
        let session = rt.x_team(|team| team.tasks["t1"].child_session.clone());
        rt.x_team(|team| {
            if let Some(task) = team.tasks.get_mut("t1") {
                task.ext = Some(Box::new(ext.clone()));
            }
        });
        view["lifecycle_state"] = json!("idle");
        view["submission_settled"] = json!(true);
        assert!(
            rt.note_inferred("t1", "worker", &session, &ext, &view)
                .is_some()
        );
        assert!(!rt.has_inferred("t1"));
        let pending = rt
            .call("agent.await", json!({"tasks":["t1"],"timeout_ms":1}))
            .unwrap();
        assert_eq!(pending["done"], json!([]), "{pending}");
        assert_eq!(pending["pending"][0]["result"], Value::Null, "{pending}");

        rt.x_team(|team| {
            if let Some(task) = team.tasks.get_mut("t1")
                && let Some(ext) = task.ext.as_mut()
            {
                ext.reply = "result".into();
            }
        });
        assert!(rt.has_inferred("t1"));
    }
}
