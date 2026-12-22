//! Runtime-level tests of the route table and the decision log (no agents, no screens).

use serde_json::json;

use super::{gate::INPUT_NOT_GATED, *};

fn route(digest: &str, phase: Phase, request: Option<&str>) -> Route {
    Route::new(
        digest,
        "r",
        vec!["line".into()],
        request.map(String::from),
        phase,
        None,
    )
}

fn rec(rt: &Arc<Runtime>, outcome: &str, digest: &str) {
    rt.push_record(
        json!({"agent": "a", "session": "s", "digest": digest, "rule": "r",
        "choice": null, "decider": {"type": "none"}, "request": null,
        "outcome": outcome, "prompt": ["x"]}),
    );
}

#[test]
fn a_new_route_never_replaces_one_that_claimed_the_slot_meanwhile() {
    let rt = Runtime::new();
    // `agent.answer` claimed this prompt between the tick's removal of the old route and its insert.
    rt.x_inner(|i| {
        i.approvals
            .routes
            .insert("s".into(), route("d", Phase::Claimed, None));
    });
    let back = rt.insert_new_route("s", route("d", Phase::Open, Some("r7")));
    assert_eq!(
        back.unwrap_err().as_deref(),
        Some("r7"),
        "the request comes back to withdraw"
    );
    let phase = rt.x_inner(|i| i.approvals.routes.get("s").map(|r| r.phase));
    assert_eq!(phase, Some(Phase::Claimed), "the claimed route stands");
    // An empty slot takes it.
    assert!(
        rt.insert_new_route("t", route("d", Phase::Open, None))
            .is_ok()
    );
}

#[test]
fn a_full_log_drops_non_decisions_first_and_keeps_sent_ones() {
    let rt = Runtime::new();
    rec(&rt, "sent", "first");
    for n in 0..(MAX_RECORDS + 40) {
        rec(&rt, "prompt_changed", &format!("d{n}"));
    }
    let (len, kept) = rt.x_inner(|i| {
        (
            i.approvals.records.len(),
            i.approvals.records.iter().any(|r| r["outcome"] == "sent"),
        )
    });
    assert_eq!(len, MAX_RECORDS, "bounded");
    assert!(kept, "the sent record was not pushed out by redraws");
    // Only decisions: the oldest goes.
    let rt = Runtime::new();
    for n in 0..(MAX_RECORDS + 3) {
        rec(&rt, "sent", &format!("d{n}"));
    }
    let first = rt.x_inner(|i| i.approvals.records.front().map(|r| r["digest"].clone()));
    assert_eq!(first, Some(json!("d3")));
}

#[test]
fn a_runtime_that_lost_the_directory_never_writes_the_log_and_a_retake_catches_up() {
    let dir = crate::test_support::unique_dir("approvals-lost");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let file = dir.join("runs").join("approvals.json");
    rec(&rt, "sent", "one");
    assert!(file.exists());
    rt.release_state_lock();
    let claim = crate::statelock::acquire(&dir).unwrap();
    std::fs::write(&file, "{\"theirs\":true}").unwrap();
    rt.retake_state_lock();
    assert!(!rt.owns_state_dir());
    rec(&rt, "sent", "two");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\"theirs\":true}",
        "the successor's file is untouched"
    );
    drop(claim);
    rt.retake_state_lock();
    assert!(rt.owns_state_dir());
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("\"two\""),
        "the retake wrote what changed meanwhile"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_hostile_log_file_is_cleaned_bounded_and_cannot_wrap_the_counter() {
    let dir = crate::test_support::unique_dir("approvals-hostile");
    let file = dir.join("runs").join("approvals.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let big = "x".repeat(100_000);
    let doc = json!({"version": 1, "next_record": u64::MAX, "records": [
        {"id": "decision5", "outcome": "sent", "decider": {"type": "person", "by": "me"},
         "agent": big, "prompt": [big, "ok"], "extra": big, "choice": "approve", "at_ms": 7},
        {"id": "decision6", "outcome": "launch_missiles", "decider": {"type": "none"}},
        {"id": "../etc", "outcome": "sent", "decider": {"type": "none"}},
        {"id": "decision7", "outcome": "sent", "decider": {"type": "root"}},
        {"id": "decision8", "outcome": "prompt_gone", "decider": {"type": "none"}, "count": u64::MAX}
    ]});
    std::fs::write(&file, doc.to_string()).unwrap();
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let kept = rt.x_inner(|i| i.approvals.records.clone());
    let ids: Vec<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, ["decision5", "decision8"], "{kept:?}");
    assert!(kept[0].get("extra").is_none(), "unknown fields are dropped");
    assert!(kept[0]["agent"].is_null(), "an oversized string is dropped");
    assert_eq!(kept[0]["prompt"].as_array().unwrap().len(), 2);
    assert!(kept[0]["prompt"][0].as_str().unwrap().len() <= 300);
    assert!(kept[1]["count"].as_u64().unwrap() <= 1 << 32);
    // The counter is capped: new records neither panic nor wrap.
    for _ in 0..3 {
        rec(&rt, "sent", "n");
    }
    let next = rt.x_inner(|i| i.approvals.next_record);
    assert!(next > 8 && next < (1 << 41), "{next}");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn every_input_scope_action_is_gated_or_listed_as_not_typing_an_answer() {
    let rt = Runtime::new();
    let specs = rt.action_specs();
    let input: Vec<&str> = specs
        .iter()
        .filter(|s| s.scope == "input")
        .map(|s| s.name)
        .collect();
    for needed in [
        "session.send_text",
        "session.send_key",
        "session.type_text",
        "session.paste",
        "session.paste_image",
        "session.insert_path",
        "session.mouse",
        "session.click_cursor",
        "tape.run",
        "buffer.paste",
        "agent.keys",
        "agent.prompt",
        "pane.broadcast_text",
    ] {
        assert!(input.contains(&needed), "{needed} is an input action");
        assert!(rt.gates_input(needed), "{needed} must be gated");
    }
    for exempt in INPUT_NOT_GATED {
        assert!(
            input.contains(exempt),
            "{exempt} is listed but is not an input action"
        );
        assert!(!rt.gates_input(exempt));
    }
    let gated = input.iter().filter(|m| rt.gates_input(m)).count();
    assert_eq!(
        gated + INPUT_NOT_GATED.len(),
        input.len(),
        "every input action is one or the other"
    );
}
