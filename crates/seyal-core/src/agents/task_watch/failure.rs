//! A settled PTY failure remains recoverable until its grace period expires.

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{agents_api::StateEvidence, runtime::Runtime, sync::LockExt};

use super::{TaskExt, attention_of, is_terminal};

#[derive(Clone)]
pub(crate) struct FailedTurn {
    since: Instant,
    evidence: StateEvidence,
}

impl FailedTurn {
    fn matches(&self, current: StateEvidence) -> bool {
        self.evidence.generation == current.generation
            && self.evidence.hint == current.hint
            && self.evidence.correlated == current.correlated
    }
}

impl TaskExt {
    pub(crate) fn has_failed_turn(&self) -> bool {
        self.failed_turn.is_some()
    }

    pub(crate) fn failed_turn_matches(&self, agent: &crate::agent::Agent) -> bool {
        self.failed_turn.as_ref().is_some_and(|failure| {
            self.run_id.as_deref() == Some(agent.run.id.as_str())
                && failure.evidence.check_agent(agent).is_ok()
                && agent.turn_record.settled()
        })
    }
}

impl Runtime {
    pub(crate) fn task_failure_is_current(
        &self,
        ext: &TaskExt,
        child: &str,
        session: &str,
    ) -> bool {
        ext.has_failed_turn()
            && self
                .agents
                .locked()
                .get(child)
                .is_some_and(|agent| agent.session == session && ext.failed_turn_matches(agent))
    }

    pub(super) fn resolve_pty_failure_at(
        &self,
        id: &str,
        ext: &TaskExt,
        view: &Value,
        evidence: StateEvidence,
        now: Instant,
    ) -> bool {
        let failed = view["lifecycle_state"] == "failed";
        if view["submission_settled"] != true || (!failed && !ext.has_failed_turn()) {
            self.clear_pty_failure(id, ext);
            return false;
        }
        self.apply_pty_failure(id, ext, view, evidence, now)
    }

    fn clear_pty_failure(&self, id: &str, ext: &TaskExt) {
        if !ext.has_failed_turn() {
            return;
        }
        let cleared = self.x_team(|team| {
            team.tasks
                .get_mut(id)
                .and_then(|task| task.ext.as_mut())
                .filter(|current| current.submission == ext.submission)
                .and_then(|current| current.failed_turn.take())
                .is_some()
        });
        if cleared {
            self.publish_team_wait();
        }
    }

    fn apply_pty_failure(
        &self,
        id: &str,
        ext: &TaskExt,
        view: &Value,
        evidence: StateEvidence,
        now: Instant,
    ) -> bool {
        let grace = Duration::from_secs(self.setting_u64("agents.failed_turn_grace_secs", 30));
        let (Some(name), Some(run_id)) = (view["agent"].as_str(), ext.run_id.as_deref()) else {
            return false;
        };
        let awaiting_person =
            attention_of(view).is_some() || view["submission_input_pending"] == true;
        let exited = view["process"]["exited"] == true;
        // Check the sampled report again under the registry lock, then hold Teamwork through
        // the result check and mutation. Result admission takes these same locks in this order.
        let agents = self.agents.locked();
        let Some(agent) = agents.get(name) else {
            return false;
        };
        if agent.run.id != run_id || evidence.check_agent(agent).is_err() {
            return false;
        }
        let (terminal, changed) = self.x_team(|team| {
            let Some(task) = team.tasks.get_mut(id).filter(|task| {
                task.child_session == agent.session
                    && !is_terminal(&task.status)
                    && !matches!(
                        task.status.as_str(),
                        "cancel_requested" | "closed" | "parent_closed"
                    )
            }) else {
                return (false, false);
            };
            let Some(current) = task.ext.as_mut().filter(|current| {
                current.run_id.as_deref() == Some(run_id)
                    && current.submission == Some(evidence.generation)
                    && current.close_pending.is_none()
                    && !current.cancel_in_progress
            }) else {
                return (false, false);
            };
            let kept = current
                .failed_turn
                .as_ref()
                .filter(|previous| previous.matches(evidence));
            let settled = view["submission_settled"] == true && agent.turn_record.settled();
            let failed = view["lifecycle_state"] == "failed" || kept.is_some();
            let has_result = task.result.is_some();
            if !settled || !failed || (!has_result && (awaiting_person || exited)) {
                return (false, current.failed_turn.take().is_some());
            }
            let since = kept.map_or(now, |previous| previous.since);
            if has_result || now.saturating_duration_since(since) >= grace {
                Self::set_live_task_status(
                    task,
                    "failed",
                    Some("the worker reported a failed turn"),
                );
                return (true, true);
            }
            let changed = kept.is_none();
            current.failed_turn = Some(FailedTurn { since, evidence });
            (false, changed)
        });
        drop(agents);
        if terminal {
            self.persist_task(id);
        } else if changed {
            self.publish_team_wait();
        }
        terminal
    }
}
