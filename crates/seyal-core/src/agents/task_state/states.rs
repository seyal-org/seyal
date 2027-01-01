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
    fn agent_state_word(&self, view: &Value) -> Option<State> {
        decisive_agent_state(view).or_else(|| {
            let from_task = |status: Option<&str>, attention: bool| {
                if attention {
                    Some(NEEDS_YOU)
                } else {
                    status
                        .and_then(state)
                        .filter(|state| matches!(*state, WAITING | ON_HOLD | FAILED | NEEDS_YOU))
                }
            };
            let current = &view["current_task"];
            let task_status = if current["state_id"] == "failed" {
                Some("failed")
            } else {
                current["status"].as_str()
            };
            let visible_task = from_task(task_status, current["needs_attention"].is_object());
            if visible_task.is_some() {
                return visible_task;
            }
            let team_enabled = self.pack_state("teamwork") == crate::packs::PackState::On;
            let see_assignment = crate::access::acts_for_person(&crate::access::current());
            let task_or_wait =
                view["session"]
                    .as_str()
                    .filter(|_| team_enabled)
                    .and_then(|session| {
                        self.x_team(|team| {
                            let current = view["agent"]
                                .as_str()
                                .filter(|_| see_assignment)
                                .zip(view["run_id"].as_str())
                                .and_then(|(name, run)| {
                                    let (_, task) = team.current_assignment(name, session)?;
                                    let ext = task.ext.as_ref()?;
                                    let generation =
                                        view["submission"]["generation"].as_u64().unwrap_or(0);
                                    (ext.run_id.as_deref() == Some(run)
                                        && ext.submission.is_none_or(|stamp| stamp == generation))
                                    .then(|| from_task(Some(&task.status), ext.attention.is_some()))
                                    .flatten()
                                });
                            current.or_else(|| {
                                team.orch
                                    .awaiting
                                    .iter()
                                    .any(|(_, waiter, tasks)| {
                                        !tasks.is_empty()
                                            && waiter.as_ref().is_some_and(|who| {
                                                who.session.as_deref() == Some(session)
                                            })
                                    })
                                    .then_some(WAITING)
                            })
                        })
                    });
            task_or_wait.or_else(|| {
                if view["wait"]["kind"] == "background" {
                    Some(WAITING)
                } else {
                    (view["state"] == "done" || view["lifecycle_state"] == "done").then_some(DONE)
                }
            })
        })
    }

    /// The task keeps its own state. An agent can work on another turn after the task ends.
    pub(crate) fn add_agent_state_projection(&self, view: &mut Value) {
        if view["current_task"].is_object() {
            if self.current_task_has_failed_turn(view) {
                add_fields(&mut view["current_task"], Some(FAILED));
            } else {
                add_state_fields(&mut view["current_task"]);
            }
        }
        let projected = self.agent_state_word(view);
        add_fields(view, projected);
        if projected == Some(WAITING)
            && let Some(word) = self.agent_wait_title(view)
        {
            view["state_word"] = json!(word);
        }
    }

    fn current_task_has_failed_turn(&self, view: &Value) -> bool {
        if view["submission_settled"] != true || view["driver"] == "acp" {
            return false;
        }
        let (Some(name), Some(session), Some(id)) = (
            view["agent"].as_str(),
            view["session"].as_str(),
            view["current_task"]["id"].as_str(),
        ) else {
            return false;
        };
        let agents = self.agents.locked();
        let Some(agent) = agents
            .get(name)
            .filter(|agent| agent.session == session && view["run_id"] == agent.run.id)
        else {
            return false;
        };
        self.x_team(|team| {
            team.tasks
                .get(id)
                .filter(|task| task.child_session == session && !super::is_terminal(&task.status))
                .and_then(|task| task.ext.as_deref())
                .is_some_and(|ext| ext.failed_turn_matches(agent))
        })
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
        let projected = self.agent_state_word(snapshot.unwrap_or(event));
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
