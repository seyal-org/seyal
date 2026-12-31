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
