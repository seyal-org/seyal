use super::{action_replays, common, dir};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn call(runtime: &Arc<Runtime>, kind: &str, action: &str, params: Value) -> Value {
    runtime
        .call(action, params)
        .unwrap_or_else(|error| panic!("{kind} {action}: {} {}", error.code, error.message))
}

#[test]
fn recorded_acp_permission_turns_replay_through_seyal() {
    let replay = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents/replay-acp.py");
    let mut replayed = 0;
    let mut turns = 0;
    let mut recorded_closes = 0;
    for (kind, file) in action_replays("recorded_acp_permission_turns_replay_through_seyal") {
        let fixture = dir(&kind).join(file);
        let recorded: Value = serde_json::from_slice(&fs::read(&fixture).unwrap()).unwrap();
        let root = common::unique_dir("acp-permission-turn");
        let runtime = Runtime::try_with_state(Some(root.join("state/layout.json"))).unwrap();
        let close_receipt = root.join("close-confirmed");
        let argv = json!(["python3", "-I", replay, fixture, close_receipt]);
        let manifest = format!(
            "id = \"fixture\"\nversion = \"1\"\nengine = 1\n[launch]\ncommand = [\"/bin/cat\"]\n[drivers.acp]\ncommand = {argv}\n"
        );
        call(
            &runtime,
            &kind,
            "agent.manifest_load",
            json!({"json": manifest}),
        );

        let started = call(
            &runtime,
            &kind,
            "agent.start",
            json!({"name": "replay", "kind": "fixture", "driver": "acp", "cwd": root, "wait_ready": true}),
        );
        assert_eq!(started["ready"]["ready"], true, "{kind}: {started}");
        assert_eq!(started["driver"], "acp", "{kind}: {started}");

        replay_turn(&runtime, &kind, &started, &recorded);
        turns += 1;
        if let Some(next) = recorded["following_turns"].as_array() {
            for turn in next {
                replay_turn(&runtime, &kind, &started, turn);
                turns += 1;
            }
        }
        call(
            &runtime,
            &kind,
            "agent.close",
            json!({"agent": "replay", "confirm": true}),
        );
        if !recorded["session_close"].is_null() {
            assert!(
                close_receipt.is_file(),
                "{kind}: the adapter did not receive session/close"
            );
            recorded_closes += 1;
        }
        replayed += 1;
    }

    assert_eq!(replayed, 8, "expected eight recorded ACP sessions");
    assert_eq!(
        turns, 9,
        "expected eight approvals and the recorded rejection"
    );
    assert_eq!(recorded_closes, 1, "expected the recorded session close");
}

fn replay_turn(runtime: &Arc<Runtime>, kind: &str, started: &Value, recorded: &Value) {
    let prompt = &recorded["prompt"]["params"]["prompt"];
    assert_eq!(prompt.as_array().unwrap().len(), 1, "{kind}");
    call(
        runtime,
        kind,
        "agent.prompt",
        json!({"agent": "replay", "text": prompt[0]["text"], "wait": false}),
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let pending = loop {
        let requests = call(runtime, kind, "request.list", json!({}));
        let pending: Vec<Value> = requests
            .as_array()
            .unwrap()
            .iter()
            .filter(|request| request["status"] == "pending")
            .cloned()
            .collect();
        if !pending.is_empty() {
            break pending;
        }
        assert!(Instant::now() < deadline, "{kind}: no permission request");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(pending.len(), 1, "{kind}: {pending:?}");
    let request = &pending[0];
    assert_eq!(
        request["review"]["kind"], "acp_permission",
        "{kind}: {request}"
    );
    assert_eq!(
        request["review"]["run_id"], started["run_id"],
        "{kind}: {request}"
    );

    let wire = &recorded["permission"]["params"];
    assert_eq!(
        request["review"]["tool_title"], wire["toolCall"]["title"],
        "{kind}"
    );
    let options: Vec<Value> = wire["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| json!({"option_id": option["optionId"], "name": option["name"], "kind": option["kind"]}))
        .collect();
    assert_eq!(request["review"]["options"], json!(options), "{kind}");
    let blocked = call(runtime, kind, "agent.get", json!({"agent": "replay"}));
    assert_eq!(blocked["state"], recorded["before"], "{kind}: {blocked}");
    assert_eq!(blocked["wait"]["kind"], "approval", "{kind}: {blocked}");

    let choice = &recorded["selected"]["result"]["outcome"]["optionId"];
    call(
        runtime,
        kind,
        "request.answer",
        json!({"id": request["id"], "value": choice}),
    );
    let finished = call(
        runtime,
        kind,
        "agent.wait",
        json!({"agents": ["replay"], "until": [recorded["after"]], "timeout_ms": 5000}),
    );
    assert_eq!(finished["satisfied"], true, "{kind}: {finished}");
    assert_eq!(finished["agents"][0]["source"], "acp", "{kind}: {finished}");
    let run = call(
        runtime,
        kind,
        "run.timeline",
        json!({"run_id": started["run_id"]}),
    );
    assert!(
        run["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["kind"] == "approval" && item["data"]["choice"] == *choice }),
        "{kind}: {run}"
    );
    let view = call(runtime, kind, "agent.get", json!({"agent": "replay"}));
    assert_eq!(view["submission_settled"], true, "{kind}: {view}");
    assert_eq!(
        view["stop_reason"], recorded["finished"]["result"]["stopReason"],
        "{kind}: {view}"
    );
}
