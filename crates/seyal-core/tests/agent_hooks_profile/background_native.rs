use super::*;

#[path = "../common/recorded_cells.rs"]
mod recorded_cells;
use recorded_cells::RecordedCells;

fn draw(capture: &str) -> String {
    let json: Value = serde_json::from_str(capture).unwrap();
    let cells: RecordedCells = serde_json::from_value(json.clone()).unwrap();
    let mut ansi = cells.ansi();
    if let Ok(cursor) =
        serde_json::from_value::<seyal_core::engine::api::Cursor>(json["cursor"].clone())
    {
        use std::fmt::Write;
        write!(ansi, "\x1b[{};{}H\x1b[?25h", cursor.y + 1, cursor.x + 1).unwrap();
    }
    ansi
}

#[test]
fn copilot_automatic_background_permission_releases_with_fresh_native_stop() {
    let (r, sock) = start();
    let files = common::unique_dir("copilot-automatic-background");
    for (name, capture) in [
        (
            "idle",
            include_str!("../fixtures/agents/copilot/1.0.129-background-auto-before.cells.json"),
        ),
        (
            "background",
            include_str!("../fixtures/agents/copilot/1.0.129-background-auto-after.cells.json"),
        ),
    ] {
        std::fs::write(files.join(name), draw(capture)).unwrap();
    }
    for (name, capture) in [
        (
            "submitted",
            include_bytes!(
                "../fixtures/agents/copilot/1.0.129-background-auto-userPromptSubmitted.json"
            )
            .as_slice(),
        ),
        (
            "permission",
            include_bytes!(
                "../fixtures/agents/copilot/1.0.129-background-auto-PermissionRequest.json"
            )
            .as_slice(),
        ),
        (
            "stopped",
            include_bytes!("../fixtures/agents/copilot/1.0.129-background-auto-agentStop.json")
                .as_slice(),
        ),
    ] {
        std::fs::write(files.join(name), capture).unwrap();
    }

    // Copilot emits PermissionRequest even for this automatically allowed command.
    // There is no visible approval dialog and Core must not send an answer key.
    let script = r#"
export SEYAL_SOCKET="$2"
stty -echo
while [ ! -f draw ]; do sleep 0.04; done
cat idle
IFS= read -r prompt || exit 1
[ "$prompt" = "live-bg-approved" ] || exit 2
"$1" agent hook copilot userPromptSubmitted < submitted
"$1" agent hook copilot PermissionRequest < permission
while [ ! -f repaint ]; do sleep 0.04; done
printf '\033[2J\033[H'
cat background
while [ ! -f stop-now ]; do sleep 0.04; done
"$1" agent hook copilot agentStop < stopped
exec sleep 30
"#;
    let agent = "copilot-automatic-background";
    let begun = ok(
        &r,
        "agent.start",
        json!({
            "kind":"copilot","name":agent,"cwd":files,"placement":"tab",
            "argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),sock]
        }),
    );
    ok(
        &r,
        "session.resize",
        json!({"session":begun["session"],"cols":80,"rows":28}),
    );
    std::fs::write(files.join("draw"), []).unwrap();
    let view = || ok(&r, "agent.get", json!({"agent":agent}));
    let wait = |label: &str, condition: &dyn Fn(&Value) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        loop {
            let v = view();
            if condition(&v) {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "{label}: {v}");
            thread::sleep(std::time::Duration::from_millis(25));
        }
    };
    wait("ready editor", &|v| v["lifecycle_state"] == "idle");
    let submitted = ok(
        &r,
        "agent.prompt",
        json!({"agent":agent,"text":"live-bg-approved","wait":false}),
    );
    assert_eq!(submitted["sent"], true, "{submitted}");
    wait("pane approval with no dialog", &|v| {
        v["approval_pending"] == true
            && v["report"]["via"] == "pane"
            && v["report"]["state"] == "blocked"
    });
    let blocked = ok(&r, "agent.blocked", json!({"agent":agent}));
    assert_ne!(blocked["can_approve"], true, "{blocked}");

    std::fs::write(files.join("repaint"), []).unwrap();
    let background = wait("native background footer", &|v| {
        v["detection"]["rule"] == "composer-background-shells"
    });
    assert_eq!(background["approval_pending"], true, "{background}");
    assert_eq!(background["lifecycle_state"], "blocked", "{background}");
    std::fs::write(files.join("stop-now"), []).unwrap();

    let outcome = wait("fresh native Stop", &|v| {
        v["report"]["via"] == "pane"
            && v["report"]["state"] == "idle"
            && v["wait"]["kind"] == "background"
    });
    assert_eq!(outcome["wait"]["kind"], "background", "{outcome}");
    assert_eq!(outcome["approval_pending"], false, "{outcome}");
    assert_eq!(outcome["lifecycle_state"], "idle", "{outcome}");
    assert_eq!(outcome["person_draft"], false, "{outcome}");
    ok(&r, "agent.close", json!({"agent":agent,"confirm":true}));
    common::remove_own(files).unwrap();
}
