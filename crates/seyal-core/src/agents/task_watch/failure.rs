//! A settled PTY failure remains recoverable until its grace period expires.

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{agents_api::StateEvidence, runtime::Runtime, sync::LockExt};

use super::{TaskExt, attention_of, is_terminal};

#[derive(Clone)]
pub(crate) struct FailedTurn {
    deadline: Instant,
    generation: u64,
    occupant: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FailureDecision {
    Unhandled,
    Pending,
    Failed,
}

impl TaskExt {
    pub(crate) fn has_failed_turn(&self) -> bool {
        self.failed_turn
            .as_ref()
            .is_some_and(|failure| self.submission == Some(failure.generation))
    }
}

impl Runtime {
    pub(super) fn expire_failed_turns_before_sample(&self, child: &str, session: &str) {
        let expired = {
            let agents = self.agents.locked();
            let Some(agent) = agents.get(child).filter(|agent| agent.session == session) else {
                return;
            };
            self.recheck_failed_turns(agent, agent.submission_generation, false)
        };
        self.persist_expired_failures(expired);
    }

    /// Called with the agent registry held. New work ends episodes that are still in grace.
    pub(crate) fn recheck_failed_turns(
        &self,
        agent: &crate::agent::Agent,
        generation: u64,
        recovered: bool,
    ) -> Vec<String> {
        self.x_team(|team| {
            let now = Instant::now();
            team.tasks
                .iter_mut()
                .filter_map(|(id, task)| {
                    let deadline = failure_deadline(task, agent, generation)?;
                    if now >= deadline {
                        Self::set_live_task_status(
                            task,
                            "failed",
                            Some("the worker reported a failed turn"),
                        );
                        Some(id.clone())
                    } else {
                        if recovered && let Some(ext) = task.ext.as_mut() {
                            ext.failed_turn = None;
                        }
                        None
                    }
                })
                .collect()
        })
    }

    pub(crate) fn persist_expired_failures(&self, expired: Vec<String>) {
        for id in expired {
            self.persist_task(&id);
        }
    }

    /// Result admission and the watcher serialize the deadline with the same locks.
    pub(in crate::agents) fn expire_failed_turn_for_result(
        task: &mut super::super::team::Task,
        agent: &crate::agent::Agent,
    ) -> bool {
        if failure_deadline(task, agent, agent.submission_generation)
            .is_none_or(|deadline| Instant::now() < deadline)
        {
            return false;
        }
        Self::set_live_task_status(task, "failed", Some("the worker reported a failed turn"));
        true
    }

    pub(super) fn resolve_pty_failure_at(
        &self,
        id: &str,
        ext: &TaskExt,
        view: &Value,
        evidence: StateEvidence,
        now: Instant,
    ) -> FailureDecision {
        use FailureDecision::{Failed, Pending, Unhandled};
        let failed = view["lifecycle_state"] == "failed" && view["submission_settled"] == true;
        let awaiting_person =
            attention_of(view).is_some() || view["submission_input_pending"] == true;
        let grace = Duration::from_secs(self.setting_u64("agents.failed_turn_grace_secs", 30));
        let (Some(name), Some(run_id)) = (view["agent"].as_str(), ext.run_id.as_deref()) else {
            return Unhandled;
        };

        // Keep the worker binding and the result admission stable through the status write.
        let agents = self.agents.locked();
        let Some(agent) = agents.get(name).filter(|agent| agent.run.id == run_id) else {
            return Unhandled;
        };
        let (decision, armed) = self.x_team(|team| {
            let Some(task) = team.tasks.get_mut(id).filter(|task| {
                task.child_session == agent.session
                    && !is_terminal(&task.status)
                    && !matches!(
                        task.status.as_str(),
                        "cancel_requested" | "closed" | "parent_closed"
                    )
            }) else {
                return (Unhandled, false);
            };
            let Some(current) = task.ext.as_mut().filter(|current| {
                current.run_id.as_deref() == Some(run_id)
                    && current.submission == Some(evidence.generation)
                    && current.submission == Some(agent.submission_generation)
                    && current.close_pending.is_none()
                    && !current.cancel_in_progress
                    && !current.inference_claimed
            }) else {
                return (Unhandled, false);
            };

            if let Some(previous) = &current.failed_turn {
                if previous.generation != evidence.generation || previous.occupant != agent.created
                {
                    return (Unhandled, false);
                }
                if now < previous.deadline {
                    return (Pending, false);
                }
                // The witnessed failure is sticky for this exact submission. Report
                // freshness, a repeated report or a different viewport cannot undo it.
            } else {
                if !failed
                    || evidence.check_agent(agent).is_err()
                    || !agent.turn_record.settled()
                    || (task.result.is_none()
                        && (awaiting_person || view["process"]["exited"] == true))
                {
                    return (Unhandled, false);
                }
                if task.result.is_none() && !grace.is_zero() {
                    current.inferred = None;
                    current.failed_turn = Some(FailedTurn {
                        deadline: now + grace,
                        generation: evidence.generation,
                        occupant: agent.created,
                    });
                    return (Pending, true);
                }
            }
            Self::set_live_task_status(task, "failed", Some("the worker reported a failed turn"));
            (Failed, false)
        });
        drop(agents);
        if decision == Failed {
            self.persist_task(id);
        } else if armed {
            self.publish_team_wait();
        }
        decision
    }
}

fn failure_deadline(
    task: &super::super::team::Task,
    agent: &crate::agent::Agent,
    generation: u64,
) -> Option<Instant> {
    if task.child_session != agent.session
        || task.result.is_some()
        || is_terminal(&task.status)
        || matches!(
            task.status.as_str(),
            "cancel_requested" | "closed" | "parent_closed"
        )
    {
        return None;
    }
    let ext = task.ext.as_deref()?;
    if ext.run_id.as_deref() != Some(&agent.run.id)
        || ext.submission != Some(generation)
        || ext.close_pending.is_some()
        || ext.cancel_in_progress
    {
        return None;
    }
    let failure = ext.failed_turn.as_ref()?;
    (failure.generation == generation && failure.occupant == agent.created)
        .then_some(failure.deadline)
}
