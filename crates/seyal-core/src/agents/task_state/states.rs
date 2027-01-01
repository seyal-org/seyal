use serde_json::{Value, json};

use crate::runtime::Runtime;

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

/// All raw statuses that the task lifecycle can persist or return.
const RAW_STATUSES: &[(&str, Option<State>)] = &[
    ("reserving", Some(WAITING)),
    ("queued", Some(WAITING)),
    ("waiting", Some(WAITING)),
    ("closing", UNMARKED),
    ("running", Some(WORKING)),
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
    ("uncertain", Some(LOST)),
    ("child_finished_without_result", Some(FAILED)),
];

/// One canonical projection for task statuses across Core, CLI, MCP and Term.
pub(crate) const STATE_TABLE: &[(&str, Option<State>)] = RAW_STATUSES;

pub(crate) fn state(status: &str) -> Option<State> {
    STATE_TABLE
        .iter()
        .find_map(|(raw, state)| (*raw == status).then_some(*state).flatten())
}

pub(crate) fn state_with_reason(status: &str, reason: Option<&str>) -> Option<State> {
    if status == "orphaned"
        && reason
            .is_some_and(|why| why.starts_with("Seyal restarted while this task was in flight"))
    {
        Some(LOST)
    } else {
        state(status)
    }
}

pub(crate) fn add_state_fields(value: &mut Value) {
    value["state_id"] = Value::Null;
    value["state_word"] = Value::Null;
    value["state_priority"] = Value::Null;
    if let Some(state) = value["status"].as_str().and_then(state) {
        value["state_id"] = json!(state.id);
        value["state_word"] = json!(state.word);
        value["state_priority"] = json!(state.priority);
    }
}

impl Runtime {
    /// Adds the shared word to agent views when its assigned work or current await is waiting.
    pub(crate) fn add_agent_state_projection(&self, view: &mut Value) {
        view["state_id"] = Value::Null;
        view["state_word"] = Value::Null;
        view["state_priority"] = Value::Null;
        let live = view["lifecycle_state"]
            .as_str()
            .unwrap_or_else(|| view["state"].as_str().unwrap_or("unknown"));
        let live_state = match live {
            "blocked" => Some(NEEDS_YOU),
            "failed" => Some(FAILED),
            "working" => Some(WORKING),
            "done" => Some(DONE),
            "idle" | "unknown" => None,
            _ => None,
        };
        let current_state = view["current_task"]["status"].as_str().and_then(state);
        let agent = view["agent"].as_str();
        let waiting_on_children = agent.is_some_and(|name| {
            self.x_team(|team| {
                team.orch
                    .awaiting
                    .iter()
                    .any(|(_, who, tasks)| who.as_deref() == Some(name) && !tasks.is_empty())
            })
        });
        let projected = live_state.or_else(|| {
            if live == "idle" || live == "unknown" {
                if waiting_on_children || current_state.is_some_and(|state| state.id == "waiting") {
                    Some(WAITING)
                } else {
                    None
                }
            } else {
                current_state
            }
        });
        if let Some(projected) = projected {
            view["state_id"] = json!(projected.id);
            view["state_word"] = json!(projected.word);
            view["state_priority"] = json!(projected.priority);
        }
        // The task keeps its own state: an agent can work on something new after it is done.
        if view["current_task"].is_object() {
            add_state_fields(&mut view["current_task"]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_registered_task_status_has_a_shared_state_and_word() {
        for (raw, expected) in RAW_STATUSES {
            assert_eq!(state(raw), *expected, "raw task status {raw}");
        }
        assert_eq!(RAW_STATUSES.len(), STATE_TABLE.len());
        assert_eq!(state("waiting").unwrap().word, "Waiting");
        assert_eq!(state("blocked").unwrap().word, "Needs you");
        assert_eq!(state("dependency_failed").unwrap().word, "On hold");
        assert_eq!(state("unknown"), None);
    }

    #[test]
    fn every_status_literal_in_task_sources_is_registered() {
        let sources = [
            include_str!("../task.rs"),
            include_str!("../task_state.rs"),
            include_str!("../task_watch.rs"),
            include_str!("../task_borrowed.rs"),
            include_str!("../task_store.rs"),
            include_str!("../task_reply.rs"),
            include_str!("../task_verify.rs"),
            include_str!("../task_cancel.rs"),
            include_str!("../task_table.rs"),
            include_str!("../team.rs"),
        ];
        let mut literals = Vec::new();
        for source in sources {
            let mut rest = source;
            while let Some((_, call)) = rest.split_once("set_status(") {
                let Some((call, suffix)) = call.split_once(")") else {
                    break;
                };
                if let Some(status_arg) = call.split(',').nth(1).map(str::trim)
                    && let Some(status) = status_arg
                        .strip_prefix('"')
                        .and_then(|value| value.split('"').next())
                {
                    literals.push(status);
                }
                rest = suffix;
            }
            for marker in ["status: \"", "status = \""] {
                let mut rest = source;
                while let Some((_, tail)) = rest.split_once(marker) {
                    let Some((literal, suffix)) = tail.split_once('"') else {
                        break;
                    };
                    literals.push(literal);
                    rest = suffix;
                }
            }
        }
        for raw in literals.into_iter().filter(|raw| !raw.is_empty()) {
            if raw == "pending" {
                continue;
            }
            assert!(
                STATE_TABLE.iter().any(|(status, _)| *status == raw),
                "unmapped task status literal {raw}"
            );
        }
    }

    #[test]
    fn on_hold_ranks_below_failed_and_above_done() {
        let ranks =
            [NEEDS_YOU, FAILED, ON_HOLD, WORKING, WAITING, DONE, LOST].map(|state| state.priority);
        for earlier in 0..ranks.len() {
            for later in (earlier + 1)..ranks.len() {
                assert!(
                    ranks[earlier] > ranks[later],
                    "priority pair {earlier}, {later}"
                );
            }
        }
    }

    #[test]
    fn task_result_adds_the_shared_state_without_rewriting_status() {
        let mut result = json!({"status":"dependency_failed"});
        add_state_fields(&mut result);
        assert_eq!(result["status"], "dependency_failed");
        assert_eq!(result["state_id"], "on_hold");
        assert_eq!(result["state_word"], "On hold");
    }

    #[test]
    fn agent_waiting_on_its_task_or_children_reports_waiting() {
        let rt = Runtime::new();
        let mut worker = json!({
            "agent":"worker",
            "state":"idle",
            "current_task":{"status":"waiting"}
        });
        rt.add_agent_state_projection(&mut worker);
        assert_eq!(worker["state"], "idle");
        assert_eq!(worker["state_id"], "waiting");
        assert_eq!(worker["state_word"], "Waiting");

        rt.x_team(|team| {
            team.orch
                .awaiting
                .push((1, Some("lead".into()), vec!["t1".into()]))
        });
        let mut lead = json!({"agent":"lead","state":"idle"});
        rt.add_agent_state_projection(&mut lead);
        assert_eq!(lead["state_word"], "Waiting");
    }

    #[test]
    fn agent_list_exposes_waiting_when_an_agent_awaits_children() {
        let rt = Runtime::new();
        rt.start_agent_pty(
            json!({"name":"lead","kind":"generic","argv":["/bin/sh","-c","while :; do sleep 1; done"]}),
            None,
            None,
        )
        .unwrap();
        rt.x_team(|team| {
            team.orch
                .awaiting
                .push((1, Some("lead".into()), vec!["t1".into()]));
        });
        let rows = rt.call("agent.list", json!({})).unwrap();
        let lead = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["agent"] == "lead")
            .unwrap();
        assert_eq!(lead["state"], "unknown");
        assert_eq!(lead["state_id"], "waiting");
        assert_eq!(lead["state_word"], "Waiting");
    }

    #[test]
    fn all_agent_surfaces_share_state_identity_and_word() {
        let rt = Runtime::new();
        rt.call("agent.start", json!({"name":"surface","kind":"generic","argv":["/bin/sh","-c","while :; do sleep 1; done"]})).unwrap();
        let after = rt.last_seq();
        rt.call(
            "agent.report",
            json!({"agent":"surface","state":"failed","seq":1}),
        )
        .unwrap();
        let list = rt.call("agent.list", json!({})).unwrap();
        let row = list
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["agent"] == "surface")
            .unwrap();
        let get = rt.call("agent.get", json!({"agent":"surface"})).unwrap();
        let describe = rt
            .call("agent.describe", json!({"agent":"surface"}))
            .unwrap();
        let activity = rt
            .call("activity.state", json!({"processes":false}))
            .unwrap();
        let activity_row = activity["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["agent"] == "surface")
            .unwrap();
        let events = rt.call("events.poll", json!({"after":after})).unwrap();
        let event = events
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "agent.state" && item["data"]["agent"] == "surface")
            .unwrap();
        for (id, word) in [
            (&row["state_id"], &row["state_word"]),
            (&get["state_id"], &get["state_word"]),
            (&activity_row["state_id"], &activity_row["state_word"]),
            (&event["data"]["state_id"], &event["data"]["state_word"]),
        ] {
            assert_eq!(id, "failed");
            assert_eq!(word, "Failed");
        }
        assert_eq!(describe["state"]["state_id"], "failed");
        assert_eq!(describe["state"]["state_word"], "Failed");
    }

    #[test]
    fn no_mark_statuses_stay_unmarked_and_closing_preserves_prior_mark() {
        for status in ["cancelled", "closed", "parent_closed"] {
            assert_eq!(state(status), None);
        }
        assert_eq!(state("closing"), None);
        assert_eq!(
            state_with_reason(
                "orphaned",
                Some("Seyal restarted while this task was in flight; its agent session is gone")
            )
            .unwrap()
            .word,
            "Lost"
        );
        assert_eq!(
            state_with_reason("orphaned", Some("the agent closed"))
                .unwrap()
                .word,
            "Failed"
        );
    }

    #[test]
    fn live_agent_state_beats_waiting_children_and_old_tasks() {
        let rt = Runtime::new();
        for (live, expected) in [
            ("blocked", "Needs you"),
            ("failed", "Failed"),
            ("working", "Working"),
            ("idle", "Waiting"),
            ("unknown", "Waiting"),
        ] {
            let mut view = json!({"agent":"lead", "state":live, "lifecycle_state":live, "current_task":{"status":"done"}});
            rt.x_team(|team| {
                team.orch
                    .awaiting
                    .push((1, Some("lead".into()), vec!["t1".into()]))
            });
            rt.add_agent_state_projection(&mut view);
            assert_eq!(view["state_word"], expected, "live state {live}");
        }
        let mut unknown = json!({"agent":"other", "state":"unknown", "lifecycle_state":"unknown"});
        rt.add_agent_state_projection(&mut unknown);
        assert!(unknown["state_id"].is_null());
    }
}
