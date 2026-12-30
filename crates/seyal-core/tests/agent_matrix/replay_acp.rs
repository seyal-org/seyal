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
    for (kind, file) in action_replays("recorded_acp_permission_turns_replay_through_seyal") {
        let fixture = dir(&kind).join(file);
        let recorded: Value = serde_json::from_slice(&fs::read(&fixture).unwrap()).unwrap();
        let root = common::unique_dir("acp-permission-turn");
        let runtime = Runtime::try_with_state(Some(root.join("state/layout.json"))).unwrap();
        let argv = json!(["python3", "-I", replay, fixture]);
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

        let prompt = &recorded["prompt"]["params"]["prompt"];
        assert_eq!(prompt.as_array().unwrap().len(), 1, "{kind}");
        call(
            &runtime,
            &kind,
            "agent.prompt",
            json!({"agent": "replay", "text": prompt[0]["text"], "wait": false}),
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        let pending = loop {
            let requests = call(&runtime, &kind, "request.list", json!({}));
            if !requests.as_array().unwrap().is_empty() {
                break requests;
            }
            assert!(Instant::now() < deadline, "{kind}: no permission request");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(pending.as_array().unwrap().len(), 1, "{kind}: {pending}");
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
        let blocked = call(&runtime, &kind, "agent.get", json!({"agent": "replay"}));
        assert_eq!(blocked["state"], recorded["before"], "{kind}: {blocked}");
        assert_eq!(blocked["wait"]["kind"], "approval", "{kind}: {blocked}");

        let choice = &recorded["selected"]["result"]["outcome"]["optionId"];
        call(
            &runtime,
            &kind,
            "request.answer",
            json!({"id": request["id"], "value": choice}),
        );
        let finished = call(
            &runtime,
            &kind,
            "agent.wait",
            json!({"agents": ["replay"], "until": [recorded["after"]], "timeout_ms": 5000}),
        );
        assert_eq!(finished["satisfied"], true, "{kind}: {finished}");
        assert_eq!(finished["agents"][0]["source"], "acp", "{kind}: {finished}");
        let run = call(
            &runtime,
            &kind,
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
        call(
            &runtime,
            &kind,
            "agent.close",
            json!({"agent": "replay", "confirm": true}),
        );
        replayed += 1;
    }

    assert!(
        replayed == 7,
        "expected all seven recorded permission turns, replayed {replayed}"
    );
}
