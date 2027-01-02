use super::*;
use serde_json::json;

#[test]
fn public_working_alias_and_live_handover_uncertainty() {
    let mut row = json!({"status":"working"});
    add_state_fields(&mut row);
    assert_eq!(row["status"], "working");
    assert_eq!(row["state_word"], "Working");
    assert_ne!(state("uncertain"), Some(LOST));
}

#[test]
fn current_attention_beats_unknown_lifecycle_and_waiting() {
    let rt = Runtime::new();
    for (display, lifecycle, wait, approval, expected) in [
        ("failed", "unknown", Value::Null, false, "Failed"),
        ("blocked", "unknown", Value::Null, false, "Needs you"),
        (
            "unknown",
            "working",
            json!({"kind":"input"}),
            false,
            "Needs you",
        ),
        ("working", "working", Value::Null, true, "Needs you"),
        ("done", "done", Value::Null, false, "Waiting"),
        ("idle", "idle", Value::Null, false, "Waiting"),
        ("working", "working", Value::Null, false, "Working"),
    ] {
        let mut view = json!({
            "state": display, "lifecycle_state": lifecycle, "wait": wait,
            "approval_pending": approval, "current_task": {"status":"waiting"},
        });
        rt.add_agent_state_projection(&mut view);
        assert_eq!(view["state_word"], expected, "{view}");
    }
}

#[test]
fn a_background_wait_has_the_shared_waiting_word() {
    let rt = Runtime::new();
    let mut view = json!({
        "state": "idle", "lifecycle_state": "idle",
        "wait": {"kind":"background","background":{"count":2}}
    });
    rt.add_agent_state_projection(&mut view);
    assert_eq!(view["state_word"], "Waiting");
    assert_eq!(view["wait"]["background"]["count"], 2);
}

#[test]
fn recorded_copilot_failure_is_visible_even_with_a_child_wait() {
    let rt = Runtime::new();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/agents/copilot/live/wait.json"
    ))
    .unwrap();
    let mut view = fixture["recording"]["http_400"]["typed"]["observed"].clone();
    assert_eq!(view["state"], "failed");
    assert_eq!(view["lifecycle_state"], "unknown");
    view["agent"] = json!("worker");
    rt.x_team(|team| {
        team.orch.awaiting.push((
            1,
            Some(crate::agents::task::Awaiter {
                name: "worker".into(),
                session: Some("s1".into()),
            }),
            vec!["t1".into()],
        ))
    });
    rt.add_agent_state_projection(&mut view);
    assert_eq!(view["state_word"], "Failed");
}

#[test]
fn every_status_literal_in_task_sources_is_registered() {
    let sources = [
        include_str!("../task.rs"),
        include_str!("../task_state.rs"),
        include_str!("../task_watch.rs"),
        include_str!("../task_watch/failure.rs"),
        include_str!("../task/status_mutation.rs"),
        include_str!("../handover.rs"),
        include_str!("../task_borrowed.rs"),
        include_str!("../task_store.rs"),
        include_str!("../task_reply.rs"),
        include_str!("../task_verify.rs"),
        include_str!("../task_cancel.rs"),
        include_str!("../task_table.rs"),
        include_str!("../team.rs"),
    ];
    let setters =
        regex::Regex::new(r#"\bset_(?:live_task_)?status\(\s*[^,]+,\s*"([a-z_]+)""#).unwrap();
    let writes =
        regex::Regex::new(r#"(?:\.status\s*=|\bstatus:)\s*(?:"([a-z_]+)"|(if[^;]+))"#).unwrap();
    let branches = regex::Regex::new(r#"\{\s*"([a-z_]+)"\s*\}"#).unwrap();
    let check = |raw: &str| {
        if raw != "pending" {
            assert!(
                STATE_TABLE.iter().any(|(status, _)| *status == raw),
                "unmapped task status literal {raw}"
            );
        }
    };
    for source in sources {
        for call in setters.captures_iter(source) {
            check(&call[1]);
        }
        for write in writes.captures_iter(source) {
            if let Some(literal) = write.get(1) {
                check(literal.as_str());
            } else if let Some(expression) = write.get(2) {
                for branch in branches.captures_iter(expression.as_str()) {
                    check(&branch[1]);
                }
            }
        }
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
        team.orch.awaiting.push((
            1,
            Some(crate::agents::task::Awaiter {
                name: "lead".into(),
                session: Some("s1".into()),
            }),
            vec!["t1".into()],
        ))
    });
    let mut lead = json!({"agent":"lead","session":"s1","state":"idle"});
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
        false,
    )
    .unwrap();
    let sid = rt.x_session("lead").unwrap();
    rt.x_team(|team| {
        team.orch.awaiting.push((
            1,
            Some(crate::agents::task::Awaiter {
                name: "lead".into(),
                session: Some(sid),
            }),
            vec!["t1".into()],
        ));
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
fn await_word_and_events_follow_the_session_across_rename() {
    use std::time::{Duration, Instant};

    let rt = Runtime::new();
    let start = |name| {
        rt.call(
            "agent.start",
            json!({"name":name,"kind":"generic","argv":["/bin/cat"]}),
        )
        .unwrap()
    };
    let lead = start("lead");
    let worker = start("worker");
    rt.x_team(|team| {
        team.tasks.insert(
            "t1".into(),
            crate::agents::team::Task {
                parent: "lead".into(),
                child: "worker".into(),
                parent_session: lead["session"].as_str().unwrap().into(),
                child_session: worker["session"].as_str().unwrap().into(),
                depth: 0,
                status: "running".into(),
                result: None,
                created_ms: 0,
                summary: "fixture".into(),
                delivery: "delivered".into(),
                kind: "task",
                ext: None,
            },
        );
    });
    let after = rt.last_seq();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            rt.call(
                "agent.await",
                json!({"from":"lead","tasks":["t1"],"timeout_ms":5000}),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        // Read only the event stream so a view read cannot generate the start event itself.
        loop {
            let events = rt.call("events.poll", json!({"after":after})).unwrap();
            if events.as_array().unwrap().iter().any(|event| {
                event["kind"] == "agent.state"
                    && event["data"]["session"] == lead["session"]
                    && event["data"]["state_word"] == "Waiting"
            }) {
                break;
            }
            assert!(Instant::now() < deadline, "await did not publish Waiting");
            std::thread::yield_now();
        }
        rt.call("agent.rename", json!({"agent":"lead","to":"moved"}))
            .unwrap();
        let fresh = start("lead");
        let original = rt.call("agent.get", json!({"agent":"moved"})).unwrap();
        let replacement = rt.call("agent.get", json!({"agent":"lead"})).unwrap();
        // Finish the actual wait even if one of the projection assertions will fail.
        rt.x_team(|team| team.tasks.get_mut("t1").unwrap().status = "done".into());
        rt.publish_team_wait();
        assert_eq!(
            waiting.join().unwrap().unwrap()["done"][0]["state_word"],
            "Done"
        );
        assert_eq!(original["state_word"], "Waiting for task t1");
        assert_eq!(replacement["session"], fresh["session"]);
        assert!(replacement["state_word"].is_null());
    });
    let events = rt.call("events.poll", json!({"after":after})).unwrap();
    let transitions = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| {
            event["kind"] == "agent.state" && event["data"]["session"] == lead["session"]
        })
        .map(|event| event["data"]["state_word"].clone())
        .collect::<Vec<_>>();
    assert_eq!(transitions, [json!("Waiting"), Value::Null]);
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
    let mut row = json!({"status":"closing"});
    add_task_state_fields(&mut row, "closing", false, Some("running"));
    assert_eq!(row["state_word"], "Working");
    let mut row = json!({"status":"orphaned"});
    add_task_state_fields(&mut row, "orphaned", true, None);
    assert_eq!(row["state_word"], "Lost");
    add_task_state_fields(&mut row, "orphaned", false, None);
    assert_eq!(row["state_word"], "Failed");
    let mut row = json!({"status":"uncertain"});
    add_task_state_fields(&mut row, "uncertain", false, Some("waiting"));
    assert_eq!(row["state_word"], "Waiting");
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
        let mut view = json!({"agent":"lead", "session":"s1", "state":live, "lifecycle_state":live, "current_task":{"status":"done"}});
        rt.x_team(|team| {
            team.orch.awaiting.push((
                1,
                Some(crate::agents::task::Awaiter {
                    name: "lead".into(),
                    session: Some("s1".into()),
                }),
                vec!["t1".into()],
            ))
        });
        rt.add_agent_state_projection(&mut view);
        assert_eq!(view["state_word"], expected, "live state {live}");
    }
    let mut unknown = json!({"agent":"other", "state":"unknown", "lifecycle_state":"unknown"});
    rt.add_agent_state_projection(&mut unknown);
    assert!(unknown["state_id"].is_null());
}

#[test]
fn p04_three_agent_chain_has_the_same_wait_targets_in_list_and_window() {
    let rt = Runtime::new();
    for name in ["lead", "api", "tests"] {
        rt.call(
            "agent.start",
            json!({
                "name":name,"kind":"generic","argv":["/bin/cat"],"placement":"tab"
            }),
        )
        .unwrap();
    }
    let lead_session = rt.x_session("lead").unwrap();
    // The lead is awaiting the tests. The tests cannot start until the API task finishes.
    let api = rt
        .call(
            "agent.task",
            json!({"to":"api","task":"Add refund endpoint","access":"read"}),
        )
        .unwrap();
    rt.call(
        "agent.report",
        json!({"agent":"api","state":"working","seq":1}),
    )
    .unwrap();
    let tests = rt
        .call(
            "agent.task",
            json!({
                "to":"tests","task":"Write refund tests","after":[api["task"]],"access":"read"
            }),
        )
        .unwrap();
    rt.x_team(|team| {
        team.orch.awaiting.push((
            1,
            Some(crate::agents::task::Awaiter {
                name: "lead".into(),
                session: Some(lead_session),
            }),
            vec![tests["task"].as_str().unwrap().into()],
        ))
    });
    let list = rt.call("agent.list", json!({})).unwrap();
    let panel = rt.call("panel.state", json!({"processes":false})).unwrap();
    for (name, word) in [("lead", "Waiting for tests"), ("tests", "Waiting for api")] {
        let listed = list
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["agent"] == name)
            .unwrap();
        let pane = panel["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["agent"]["agent"] == name)
            .unwrap();
        assert_eq!(listed["state_id"], "waiting");
        assert_eq!(listed["state_word"], word);
        assert_eq!(pane["agent"]["state_word"], listed["state_word"]);
    }
    let api = list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent"] == "api")
        .unwrap();
    assert_eq!(api["state_word"], "Working");
    let _ = rt.shutdown(std::time::Duration::from_secs(2));
}

#[test]
fn p04c_wait_view_names_all_verified_dependencies_including_a_long_name() {
    let rt = Runtime::new();
    let long = "abcdefghijklmnopqrstuvwxyz012345";
    for name in ["lead", long, "api"] {
        rt.call(
            "agent.start",
            json!({
                "name":name, "kind":"generic", "argv":["/bin/cat"], "placement":"tab"
            }),
        )
        .unwrap();
    }
    let ids = [long, "api"].map(|worker| {
        rt.call(
            "agent.task",
            json!({"to":worker,"task":"Review fixture","access":"read"}),
        )
        .unwrap()["task"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    let session = rt.x_session("lead").unwrap();
    rt.x_team(|team| {
        team.orch.awaiting.push((
            1,
            Some(crate::agents::task::Awaiter {
                name: "lead".into(),
                session: Some(session),
            }),
            ids.to_vec(),
        ))
    });
    let expected = format!("Waiting for {long}, api");
    let listed = rt.call("agent.list", json!({})).unwrap();
    let lead = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent"] == "lead")
        .unwrap();
    let panel = rt.call("panel.state", json!({"processes":false})).unwrap();
    let pane = panel["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["agent"]["agent"] == "lead")
        .unwrap();
    assert_eq!(lead["state_word"], expected);
    assert_eq!(pane["agent"]["state_word"], expected);
    rt.shutdown(std::time::Duration::from_secs(2));
}

#[test]
fn the_seven_state_words_say_needs_you_never_needs_input() {
    let mut words: Vec<&str> = [WAITING, WORKING, NEEDS_YOU, FAILED, ON_HOLD, DONE, LOST]
        .iter()
        .map(|state| state.word)
        .collect();
    assert_eq!(
        words,
        [
            "Waiting",
            "Working",
            "Needs you",
            "Failed",
            "On hold",
            "Done",
            "Lost"
        ]
    );
    // Every raw status the table maps lands on one of those words.
    for (status, mapped) in STATE_TABLE {
        if let Some(mapped) = mapped {
            assert!(words.contains(&mapped.word), "{status} -> {}", mapped.word);
        }
    }
    words.retain(|word| word.to_lowercase().contains("input"));
    assert!(words.is_empty(), "no state word may say input: {words:?}");
    // A blocked agent and an agent waiting on input both read "Needs you" in agent.list rows.
    let rt = Runtime::new();
    for view in [
        json!({"state":"blocked","lifecycle_state":"blocked"}),
        json!({"state":"working","lifecycle_state":"working","wait":{"kind":"input"}}),
    ] {
        let mut view = view;
        rt.add_agent_state_projection(&mut view);
        assert_eq!(view["state_word"], "Needs you", "{view}");
        assert_eq!(view["state_id"], "needs_you");
    }
}

/// D8.1: the seven states read back through the call the window uses (`agent.delegation`).
/// Waiting, and On hold (cancelling the task it waits for) happen for real. Working, Needs you,
/// Failed, Done and Lost are set on the stored task by hand: a real Lost needs a restart of
/// Core with the task journal, which this test does not do, so the row stays partly.
#[test]
fn d8_1_the_seven_states_read_back_through_agent_delegation() {
    let rt = Runtime::new();
    for name in ["lead", "api", "tests"] {
        rt.call(
            "agent.start",
            json!({"name":name,"kind":"generic","argv":["/bin/cat"],"placement":"tab"}),
        )
        .unwrap();
    }
    let first = rt
        .call(
            "agent.task",
            json!({"to":"api","task":"Add refund endpoint","access":"read"}),
        )
        .unwrap();
    let second = rt
        .call(
            "agent.task",
            json!({"to":"tests","task":"Write refund tests","after":[first["task"]],"access":"read"}),
        )
        .unwrap();
    let (first, second) = (
        first["task"].as_str().unwrap().to_owned(),
        second["task"].as_str().unwrap().to_owned(),
    );
    let read = |task: &str| {
        let row = rt.call("agent.delegation", json!({"task": task})).unwrap();
        (
            row["state_id"].as_str().unwrap_or("").to_owned(),
            row["state_word"].as_str().unwrap_or("").to_owned(),
        )
    };
    assert_eq!(read(&second), ("waiting".into(), "Waiting".into()));
    // For real: the task it waits for is cancelled, and it is on hold.
    rt.call("agent.task_cancel", json!({"task": first}))
        .unwrap();
    // Core's watcher moves the waiting task on its next tick.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while read(&second).0 != "on_hold" && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(read(&second), ("on_hold".into(), "On hold".into()));
    let set = |task: &str, status: &str, restarted: bool| {
        rt.x_team(|team| {
            let task = team.tasks.get_mut(task).unwrap();
            task.status = status.into();
            if let Some(ext) = task.ext.as_mut() {
                ext.orphaned_at_restart = restarted;
            }
        })
    };
    for (status, restarted, id, word) in [
        ("running", false, "working", "Working"),
        ("blocked", false, "needs_you", "Needs you"),
        ("failed", false, "failed", "Failed"),
        ("done", false, "done", "Done"),
        ("orphaned", true, "lost", "Lost"),
    ] {
        set(&second, status, restarted);
        assert_eq!(read(&second), (id.into(), word.into()), "{status}");
    }
    let _ = rt.shutdown(std::time::Duration::from_secs(2));
}
