use serde_json::{Value, json};

use crate::{runtime::Runtime, sync::LockExt};

#[path = "wait_titles.rs"]
mod wait_titles;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub id: &'static str,
    pub word: &'static str,
    pub priority: u8,
}

const WAITING: State = State {
    id: "waiting",
    word: "Waiting",
    priority: 2,
};
const WORKING: State = State {
    id: "working",
    word: "Working",
    priority: 3,
};
const NEEDS_YOU: State = State {
    id: "needs_you",
    word: "Needs you",
    priority: 6,
};
const FAILED: State = State {
    id: "failed",
    word: "Failed",
    priority: 5,
};
const ON_HOLD: State = State {
    id: "on_hold",
    word: "On hold",
    priority: 4,
};
const DONE: State = State {
    id: "done",
    word: "Done",
    priority: 1,
};
const LOST: State = State {
    id: "lost",
    word: "Lost",
    priority: 0,
};
const UNMARKED: Option<State> = None;

/// Raw statuses the task lifecycle persists or returns, and their shared state.
const STATE_TABLE: &[(&str, Option<State>)] = &[
    ("reserving", Some(WAITING)),
    ("queued", Some(WAITING)),
    ("waiting", Some(WAITING)),
    ("closing", UNMARKED),
    ("running", Some(WORKING)),
    ("working", Some(WORKING)),
    ("result_ready", Some(WORKING)),
    ("cancel_requested", Some(WORKING)),
    ("blocked", Some(NEEDS_YOU)),
    ("needs_attention", Some(NEEDS_YOU)),
    ("failed", Some(FAILED)),
    ("undelivered", Some(FAILED)),
    ("deadline", Some(FAILED)),
    ("dependency_failed", Some(ON_HOLD)),
    ("suspended", Some(ON_HOLD)),
    ("done", Some(DONE)),
    ("cancelled", UNMARKED),
    ("closed", UNMARKED),
    ("parent_closed", UNMARKED),
    ("orphaned", Some(FAILED)),
    ("uncertain", Some(FAILED)),
    ("child_finished_without_result", Some(FAILED)),
];

pub(crate) fn state(status: &str) -> Option<State> {
    STATE_TABLE
        .iter()
        .find_map(|(raw, state)| (*raw == status).then_some(*state).flatten())
}

pub(crate) fn add_task_state_fields(
    row: &mut Value,
    status: &str,
    restarted: bool,
    previous_status: Option<&str>,
) {
    let projected = match status {
        "orphaned" if restarted => Some(LOST),
        "uncertain" => previous_status.map_or(Some(FAILED), state),
        "closing" => previous_status.and_then(state),
        _ => state(status),
    };
    add_fields(row, projected);
}

fn add_fields(value: &mut Value, projected: Option<State>) {
    value["state_id"] = json!(projected.map(|state| state.id));
    value["state_word"] = json!(projected.map(|state| state.word));
    value["state_priority"] = json!(projected.map(|state| state.priority));
}

pub(crate) fn add_state_fields(value: &mut Value) {
    let projected = value["status"].as_str().and_then(state);
    add_fields(value, projected);
}

fn decisive_agent_state(view: &Value) -> Option<State> {
    let display = view["state"].as_str();
    let lifecycle = view["lifecycle_state"].as_str();
    let wait = view["wait"]["kind"].as_str();
    if view["approval_pending"] == true
        || [display, lifecycle].contains(&Some("blocked"))
        || matches!(wait, Some("approval" | "input"))
    {
        Some(NEEDS_YOU)
    } else if [display, lifecycle].contains(&Some("failed")) || wait == Some("error") {
        Some(FAILED)
    } else if [display, lifecycle].contains(&Some("working")) {
        Some(WORKING)
    } else {
        None
    }
}

/// The last published word belongs to the occupying run, and follows it through a rename.
#[derive(Default)]
struct PublishedState(Option<State>);

impl Runtime {
    /// Choose a task label from durable status and evidence bound to its submitted turn.
    pub(crate) fn task_state_basis<'a>(
        status: &'a str,
        ext: &super::super::TaskExt,
        unreported: bool,
        live: Option<&Value>,
    ) -> &'a str {
        if super::is_terminal(status)
            || matches!(status, "closed" | "parent_closed" | "uncertain")
            || ext.close_pending.is_some()
        {
            return status;
        }
        let live = live.filter(|view| {
            ext.run_id.as_deref() == view["run_id"].as_str()
                && ext.submission.is_some()
                && ext.submission == view["submission"]["generation"].as_u64()
        });
        let state = live.and_then(decisive_agent_state);
        if state == Some(NEEDS_YOU) {
            "blocked"
        } else if ext.has_failed_turn() {
            "failed"
        } else if unreported || status == super::super::super::task_borrowed::HANDOVER_UNREPORTED {
            super::super::super::task_borrowed::HANDOVER_UNREPORTED
        } else if ext.attention.is_some() {
            "needs_attention"
        } else {
            status
        }
    }

    pub(crate) fn task_projection_agent(
        &self,
        status: &str,
        ext: &super::super::TaskExt,
        child: &str,
        session: &str,
    ) -> Option<Value> {
        if super::is_terminal(status)
            || matches!(
                status,
                "closed" | "parent_closed" | "child_finished_without_result"
            )
            || ext.close_pending.is_some()
            || ext.submission.is_none()
            || session.is_empty()
        {
            return None;
        }
        if self.is_acp(child) {
            let agents = self.agents.locked();
            let agent = agents.get(child).filter(|agent| {
                agent.session == session && agent.last_display_state == crate::agent::State::Blocked
            })?;
            Some(json!({"run_id":agent.run.id, "state":"blocked",
                "submission":{"generation":agent.submission_generation}}))
        } else {
            self.agent_json_with_evidence_projection(child, false, Some(session), false)
                .ok()
                .map(|(view, _)| view)
        }
    }

    fn agent_state_word(&self, view: &Value, task: Option<State>) -> Option<State> {
        let live = decisive_agent_state(view);
        if matches!(live, Some(NEEDS_YOU | FAILED)) {
            return live;
        }
        if matches!(task, Some(NEEDS_YOU | FAILED)) {
            return task;
        }
        if live.is_some() {
            return live;
        }
        if matches!(task, Some(WAITING | ON_HOLD)) {
            return task;
        }
        let awaiting = self.pack_state("teamwork") == crate::packs::PackState::On
            && view["session"].as_str().is_some_and(|session| {
                self.x_team(|team| {
                    team.orch.awaiting.iter().any(|(_, waiter, tasks)| {
                        !tasks.is_empty()
                            && waiter
                                .as_ref()
                                .is_some_and(|who| who.session.as_deref() == Some(session))
                    })
                })
            });
        if awaiting || view["wait"]["kind"] == "background" {
            Some(WAITING)
        } else {
            (view["state"] == "done" || view["lifecycle_state"] == "done").then_some(DONE)
        }
    }

    fn assignment_state(&self, view: &Value) -> Option<State> {
        if self.pack_state("teamwork") != crate::packs::PackState::On {
            return None;
        }
        let (name, session, run) = (
            view["agent"].as_str()?,
            view["session"].as_str()?,
            view["run_id"].as_str()?,
        );
        self.x_team(|team| {
            let (_, task) = team.assignment_for_state(name, session)?;
            let ext = task.ext.as_deref()?;
            let generation = view["submission"]["generation"].as_u64().unwrap_or(0);
            if ext.run_id.as_deref() != Some(run)
                || ext.submission.is_some_and(|stamp| stamp != generation)
            {
                return None;
            }
            state(Self::task_state_basis(
                &task.status,
                ext,
                super::super::super::task_borrowed::settled_handover_reply(task).is_some(),
                Some(view),
            ))
        })
    }

    /// The task keeps its own state. An agent can work on another turn after the task ends.
    pub(crate) fn add_agent_state_projection(&self, view: &mut Value) {
        let row = &view["current_task"];
        let see_assignment = crate::access::acts_for_person(&crate::access::current());
        let assignment = see_assignment
            .then(|| self.assignment_state(view))
            .flatten();
        let task = assignment.or_else(|| {
            if row["needs_attention"].is_object() {
                Some(NEEDS_YOU)
            } else {
                row["status"].as_str().and_then(state)
            }
        });
        if row.is_object() {
            add_fields(&mut view["current_task"], task);
        }
        let projected = self.agent_state_word(view, task);
        add_fields(view, projected);
        if projected == Some(WAITING)
            && let Some(word) = self.agent_wait_title(view)
        {
            view["state_word"] = json!(word);
        }
    }

    pub(crate) fn publish_await_state(&self, session: &str) {
        if let Some(name) = self.agent_of_session(session)
            && self
                .check_agent_session(&name, session, Some(session))
                .is_ok()
            && !self.publish_acp_state(&name, session)
        {
            let _ = self.agent_state(&name, Some(session));
        }
    }

    /// Called under the agent registry lock, which serializes the word with reports and renames.
    pub(crate) fn project_agent_state_event(
        &self,
        event: &mut Value,
        snapshot: Option<&Value>,
    ) -> bool {
        let view = snapshot.unwrap_or(event);
        let projected = match decisive_agent_state(view) {
            attention @ Some(NEEDS_YOU | FAILED) => attention,
            _ => self.agent_state_word(view, self.assignment_state(view)),
        };
        let name = event["agent"].as_str().unwrap_or_default();
        let session = event["session"].as_str().unwrap_or_default();
        let changed = self.x_per(name, session, |per| {
            let last = &mut per.slots.get_mut::<PublishedState>().0;
            std::mem::replace(last, projected) != projected
        });
        add_fields(event, projected);
        changed
    }
}

#[cfg(test)]
#[path = "states_tests.rs"]
mod tests;
