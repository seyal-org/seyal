use super::{common, dir, load, wait_name};
use serde_json::{Value, json};
use seyal_core::client::Client;
use std::{
    fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

// Wait until the service has registered the pane, then run the same command and stdin
// protocol used by the installed hook. Keep the pane alive while the test reads its state.
const PANE: &str = r#"
while [ ! -f hook.ready ]; do sleep 0.02; done
SEYAL_SOCKET="$2" "$1" agent hook "$3" "$4" < "$5" > hook.output 2>&1
printf '%s' "$?" > hook.status
exec sleep 15
"#;

fn call(client: &mut Client, kind: &str, action: &str, params: Value) -> Value {
    client
        .call(action, params)
        .unwrap_or_else(|error| panic!("{kind} {action}: {error}"))
}

pub(super) const PAYLOADS: &[(&str, &str)] = &[
    ("amp", "account-hook-agent-error.json"),
    ("antigravity", "1.6.6-pre-invocation.json"),
    ("claude", "2.1.352-hook-PermissionRequest.json"),
    ("codex", "0.180.0-hook-PermissionRequest.json"),
    ("copilot", "1.0.129-permission-request.json"),
    ("droid", "account-hook-permission.json"),
    ("gemini", "after-agent.json"),
    ("opencode", "2.5.1-started.json"),
    ("pi", "agent-settled-stop.json"),
];

#[test]
fn recorded_hook_payloads_reach_agent_state_through_seyalctl() {
    let root = common::unique_dir("hook-replay");
    let socket = root.join("core.sock");
    let log = fs::File::create(root.join("daemon.log")).unwrap();
    let _daemon = common::Daemon {
        child: Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&socket)
            .env("SEYAL_STATE_DIR", root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
        extra: vec![],
    };
    common::wait_ready(&socket);
    let mut client = Client::connect(&socket).unwrap();

    for &(kind, evidence) in PAYLOADS {
        let cases = load(kind).unwrap();
        let case = cases
            .cases
            .iter()
            .find(|case| case.file == evidence && case.event.is_some())
            .unwrap_or_else(|| panic!("{kind}: {evidence} does not cite a recorded hook case"));
        let event = case.event.as_deref().unwrap();
        let fixture = dir(kind).join(evidence);
        let work = root.join(kind);
        fs::create_dir(&work).unwrap();

        let name = format!("hook-{kind}");
        let agent = call(
            &mut client,
            kind,
            "agent.start",
            json!({
                "name": name, "kind": kind, "placement": "tab", "cwd": work,
                "argv": ["/bin/sh", "-c", PANE, "replay", env!("CARGO_BIN_EXE_seyalctl"),
                         socket, kind, event, fixture],
            }),
        );
        assert!(agent["pane"].is_string(), "{kind}: {agent}");
        fs::write(work.join("hook.ready"), []).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            let status = fs::read_to_string(work.join("hook.status")).unwrap_or_default();
            if !status.is_empty() || Instant::now() >= deadline {
                break status;
            }
            thread::sleep(Duration::from_millis(20));
        };

        let view = call(&mut client, kind, "agent.get", json!({"agent": name}));
        call(
            &mut client,
            kind,
            "pane.close",
            json!({"pane": agent["pane"], "confirm": true}),
        );

        let output = fs::read_to_string(work.join("hook.output")).unwrap_or_default();
        assert_eq!(status, "0", "{kind} {event} {evidence}: {output}");
        assert_eq!(view["source"], "reported", "{kind}: {view}");
        assert_eq!(view["report"]["via"], "pane", "{kind}: {view}");
        let expected = if case.state == "done" {
            "idle"
        } else {
            &case.state
        };
        for observed in [&view, &view["report"]] {
            let actual = wait_name(
                observed["state"].as_str().unwrap_or_default(),
                &observed["wait"],
            );
            assert_eq!(actual, expected, "{kind} {event} {evidence}: {view}");
        }
    }
    drop(client);
    drop(_daemon);
    common::remove_own(&root).unwrap();
}

/// Use the matrix's named fixtures and hook envelopes found in additional recordings.
fn hook_recordings(kind: &str) -> std::collections::BTreeMap<std::path::PathBuf, String> {
    fn scan(
        dir: &std::path::Path,
        out: &mut std::collections::BTreeMap<std::path::PathBuf, String>,
    ) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                scan(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                let Ok(payload) = serde_json::from_slice::<Value>(&fs::read(&path).unwrap()) else {
                    continue;
                };
                if let Some(event) = ["hook_event_name", "hookEventName", "hookEventType"]
                    .into_iter()
                    .find_map(|key| payload[key].as_str())
                {
                    out.entry(path).or_insert_with(|| event.to_owned());
                }
            }
        }
    }
    let mut recordings: std::collections::BTreeMap<_, _> = super::load(kind)
        .unwrap()
        .cases
        .into_iter()
        .filter_map(|case| Some((dir(kind).join(case.file), case.event?)))
        .collect();
    let additional: &[(&str, &str)] = match kind {
        "amp" => &[
            ("account-hook-session-start.json", "session.start"),
            ("account-hook-agent-cancelled.json", "agent.end"),
        ],
        "pi" => &[("hook-bridge.json", "agent_settled")],
        _ => &[],
    };
    recordings.extend(
        additional
            .iter()
            .map(|(file, event)| (dir(kind).join(file), (*event).into())),
    );
    scan(&dir(kind), &mut recordings);
    recordings
}

// Capture the helper's report on a private test socket before Core can filter it.
fn capture_hook(
    work: &std::path::Path,
    helper: &std::path::Path,
    kind: &str,
    event: &str,
    input: &std::path::Path,
    needs: Value,
    config: Option<&std::path::Path>,
) -> Value {
    use seyal_core::proto::{Frame, Response, read_frame, write_frame};
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    let socket = work.join("wire.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut command = Command::new(helper);
    if let Some(config) = config {
        command.env("SEYAL_CONFIG", config);
    }
    let child = command
        .args(["agent", "hook", kind, event])
        .env("SEYAL_SOCKET", &socket)
        .env("SEYAL_PANE", "fixture")
        .stdin(fs::File::open(input).unwrap())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let child = common::Daemon {
        child,
        extra: vec![],
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10))
            }
            result => panic!("{kind}/{event}: helper connection failed: {result:?}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut probed = false;
    let fields = loop {
        let frame = read_frame(&mut stream).unwrap_or_else(|error| {
            panic!("{kind}/{event}: error reading hook frame after probe={probed}: {error}")
        });
        let Some(Frame::Request(request)) = frame else {
            panic!("{kind}/{event}: expected a hook request after probe={probed}");
        };
        let answer = match request.method.as_str() {
            "core.info" => json!({"channel":seyal_client::channel::DIR}),
            "pane.report" if request.params["hook"]["needs"] == true => {
                probed = true;
                needs.clone()
            }
            "pane.report" => {
                assert!(probed);
                write_frame(
                    &mut stream,
                    &Response::success(request.id, json!({"applied":true})),
                )
                .unwrap();
                break request.params["hook"]["fields"].clone();
            }
            method => panic!("unexpected hook method {method}"),
        };
        write_frame(&mut stream, &Response::success(request.id, answer)).unwrap();
    };
    drop(stream);
    drop(child);
    fields
}

#[test]
fn p04c_released_and_current_hook_helpers_replay_all_recorded_events() {
    let Some(older) = std::env::var_os("SEYAL_TEST_OLDER_SEYAL") else {
        common::skipped("set SEYAL_TEST_OLDER_SEYAL to a directory with the 1.0.0 binaries");
        return;
    };
    let legacy = std::path::PathBuf::from(older).join("seyalctl");
    let root = common::unique_dir("hook-versions");
    let socket = root.join("core.sock");
    let daemon = common::Daemon {
        child: Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&socket)
            .env("SEYAL_STATE_DIR", root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(root.join("daemon.log")).unwrap())
            .spawn()
            .unwrap(),
        extra: vec![],
    };
    common::wait_ready(&socket);
    let mut client = Client::connect(&socket).unwrap();
    let mut tested = 0;
    let mut legacy_missing_booleans = 0;
    for kind in super::kinds() {
        // The Bob profile uses no command hooks or hook recordings.
        for (fixture, event) in hook_recordings(&kind) {
            let payload: Value = serde_json::from_slice(&fs::read(&fixture).unwrap()).unwrap();
            let input = if kind == "opencode" {
                // Replay the recorded provider event at the installed bridge's stdin boundary.
                let mut input = payload.clone();
                input["session_id"] = payload["data"]["sessionID"].clone();
                if event == "session.execution.interrupted" {
                    input["data.reason"] = payload["data"]["reason"].clone();
                }
                let path = root.join(format!("hook-{tested}.json"));
                fs::write(&path, input.to_string()).unwrap();
                path
            } else {
                fixture.clone()
            };
            let mut outcomes = Vec::new();
            for (version, helper) in [
                ("legacy", legacy.as_path()),
                (
                    "current",
                    std::path::Path::new(env!("CARGO_BIN_EXE_seyalctl")),
                ),
            ] {
                let name = format!("replay-{tested}-{version}");
                let work = root.join(format!("{tested}-{version}"));
                fs::create_dir(&work).unwrap();
                let agent = call(
                    &mut client,
                    &kind,
                    "agent.start",
                    json!({
                        "kind":kind, "name":name, "placement":"tab", "cwd":work,
                        "argv":["/bin/sh","-c",PANE,"replay",helper,socket,kind,event,input],
                    }),
                );
                let private_field = match kind.as_str() {
                    "antigravity" => Some("lastUserInput"),
                    "gemini" => Some("prompt"),
                    _ => None,
                };
                if let Some(field) = private_field.filter(|field| payload[*field].is_string()) {
                    let needs = call(
                        &mut client,
                        &kind,
                        "pane.report",
                        json!({
                            "pane":agent["pane"],"hook":{"kind":kind,"event":event,"needs":true}
                        }),
                    );
                    let fields = capture_hook(&work, helper, &kind, &event, &input, needs, None);
                    assert!(
                        fields.get(field).is_none(),
                        "{kind}/{event} {version} sent {field}"
                    );
                }
                fs::write(work.join("hook.ready"), []).unwrap();
                let deadline = Instant::now() + Duration::from_secs(15);
                let status = loop {
                    let status = fs::read_to_string(work.join("hook.status")).unwrap_or_default();
                    if !status.is_empty() || Instant::now() >= deadline {
                        break status;
                    }
                    thread::sleep(Duration::from_millis(20));
                };
                let output = fs::read_to_string(work.join("hook.output")).unwrap_or_default();
                assert_eq!(
                    status, "0",
                    "{kind}/{event} {fixture:?} {version}: {output}"
                );
                let view = call(&mut client, &kind, "agent.get", json!({"agent":name}));
                for text in ["prompt", "lastUserInput", "user_prompt", "userPrompt"]
                    .into_iter()
                    .filter_map(|field| payload[field].as_str())
                    .filter(|text| text.len() >= 12)
                {
                    assert!(
                        !output.contains(text) && !view.to_string().contains(text),
                        "{kind}/{event} {fixture:?} {version} exposed typed text"
                    );
                }
                let mut wait = view["report"]["wait"].clone();
                if let Some(wait) = wait.as_object_mut() {
                    wait.remove("since_ms");
                }
                outcomes.push(json!({
                    "state":view["report"]["state"], "via":view["report"]["via"],
                    "wait":wait, "observed_provider_session":view["observed_provider_session"],
                    "submission":!view["submission"].is_null(),
                    "settled":view["submission_settled"]
                }));
                call(
                    &mut client,
                    &kind,
                    "pane.close",
                    json!({"pane":agent["pane"],"confirm":true}),
                );
            }
            if kind == "antigravity"
                && event == "Stop"
                && payload["fullyIdle"].is_boolean()
                && payload["terminationReason"] != "ERROR"
            {
                // The immutable 1.0.0 helper drops booleans. Both recorded idle and
                // background stops then say NO_TOOL_CALL, so Core cannot infer which occurred.
                assert!(outcomes[0]["state"].is_null(), "{fixture:?}: {outcomes:?}");
                assert_eq!(outcomes[1]["state"], "idle", "{fixture:?}");
                if payload["fullyIdle"] == false {
                    assert_eq!(outcomes[1]["wait"]["kind"], "background", "{fixture:?}");
                } else {
                    assert!(outcomes[1]["wait"].is_null(), "{fixture:?}");
                }
                legacy_missing_booleans += 1;
            } else {
                assert_eq!(outcomes[0], outcomes[1], "{kind}/{event} {fixture:?}");
            }
            tested += 1;
        }
    }
    assert!(tested > PAYLOADS.len());
    eprintln!(
        "replayed {tested} recorded hook events with each helper; {legacy_missing_booleans} needed a boolean the 1.0.0 helper drops"
    );
    drop(client);
    drop(daemon);
    common::remove_own(root).unwrap();
}

#[test]
fn p04c_custom_submit_matchers_work_with_the_released_service_and_helper() {
    let Some(older) = std::env::var_os("SEYAL_TEST_OLDER_SEYAL") else {
        common::skipped("set SEYAL_TEST_OLDER_SEYAL to a directory with the 1.0.0 binaries");
        return;
    };
    let older = std::path::PathBuf::from(older);
    let root = common::unique_dir("custom-hook-versions");
    let config = root.join("config.toml");
    fs::create_dir(root.join("agents")).unwrap();
    fs::write(root.join("agents/fixture.toml"), r#"
id = "fixture"
version = "1.0.0"
engine = 1
display = "Fixture"

[launch]
command = ["/bin/sh"]

[integration]
mechanism = "json-hooks"

[integration.hooks]
settings = [".fixture", "hooks.json"]
events = [{event = "UserPromptSubmit", report = "hook"}, {event = "Stop", report = "hook"}]
rules = [
    {event = "UserPromptSubmit", when = {field = "source", values = ["keyboard"]}, out = {state = "working"}},
    {event = "UserPromptSubmit", when = {field = "prompt", values = ["/build"]}, out = {state = "working"}},
    {event = "Stop", out = {state = "idle", reply = "answer"}},
]
correlation = {submit_event = "UserPromptSubmit", stop_event = "Stop", session_field = "conversation", submit_key_field = "entry", prompt_field = "body", reply_field = "answer"}
"#).unwrap();
    let submit = root.join("submit.json");
    fs::write(
        &submit,
        json!({
            "source":"keyboard","conversation":"synthetic-session","entry":"synthetic-turn",
            "body":"A person types this sentence","prompt":"A private matcher miss"
        })
        .to_string(),
    )
    .unwrap();
    for (index, (daemon, helper)) in [
        (
            older.join("seyald"),
            std::path::PathBuf::from(env!("CARGO_BIN_EXE_seyalctl")),
        ),
        (
            std::path::PathBuf::from(env!("CARGO_BIN_EXE_seyald")),
            older.join("seyalctl"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let work = root.join(index.to_string());
        fs::create_dir(&work).unwrap();
        let socket = work.join("core.sock");
        let daemon = common::Daemon {
            child: Command::new(daemon)
                .arg(&socket)
                .env("SEYAL_STATE_DIR", work.join("state"))
                .env("SEYAL_CONFIG", &config)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(fs::File::create(work.join("daemon.log")).unwrap())
                .spawn()
                .unwrap(),
            extra: vec![],
        };
        common::wait_ready(&socket);
        let mut client = Client::connect(&socket).unwrap();
        let agent = call(
            &mut client,
            "fixture",
            "agent.start",
            json!({
                "name":"custom","kind":"fixture","placement":"tab","cwd":work,
                "argv":["/bin/sh","-c",PANE,"replay",helper,socket,"fixture","UserPromptSubmit",submit]
            }),
        );
        if index == 0 {
            let needs = call(
                &mut client,
                "fixture",
                "pane.report",
                json!({
                    "pane":agent["pane"],"hook":{"kind":"fixture","event":"UserPromptSubmit","needs":true}
                }),
            );
            let fields = capture_hook(
                &work,
                &helper,
                "fixture",
                "UserPromptSubmit",
                &submit,
                needs,
                Some(&config),
            );
            assert_eq!(fields["source"], "keyboard");
            assert!(
                fields.get("prompt").is_none(),
                "the helper sent a matcher miss"
            );
        }
        fs::write(work.join("hook.ready"), []).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            let status = fs::read_to_string(work.join("hook.status")).unwrap_or_default();
            if !status.is_empty() || Instant::now() >= deadline {
                break status;
            }
            thread::sleep(Duration::from_millis(20));
        };
        let output = fs::read_to_string(work.join("hook.output")).unwrap_or_default();
        assert_eq!(status, "0", "pair {index}: {output}");
        let view = call(
            &mut client,
            "fixture",
            "agent.get",
            json!({"agent":"custom"}),
        );
        assert_eq!(view["report"]["state"], "working", "pair {index}: {view}");
        assert!(!view.to_string().contains("A person types this sentence"));
        call(
            &mut client,
            "fixture",
            "pane.close",
            json!({"pane":agent["pane"],"confirm":true}),
        );
        drop(client);
        drop(daemon);
    }
    common::remove_own(root).unwrap();
}
