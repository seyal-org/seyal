//! Replay recorded menus and return screens in a PTY. Where an exact native terminal hook
//! is available, send its payload through the installed hook entry point.

use super::{common, dir, recorded_cells::RecordedCells, replay_answer::APPROVAL_SCREENS};
use serde_json::json;
use seyal_core::{runtime::Runtime, server};
use std::{
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

// A text recording's tuple gives its composer row and column. Styled recordings carry their
// own cursor. An absent background recording is an explicit limit.
type Frame = (&'static str, u16, u16);
const SETTLEMENT: &[(&str, Frame, Frame, Option<Frame>)] = &[
    (
        "amp",
        ("boxed-idle-80.cells.json", 0, 0),
        ("boxed-idle-80.cells.json", 0, 0),
        None,
    ),
    (
        "antigravity",
        ("account-after-deny-80.txt", 19, 3),
        ("account-approval-create-80.txt", 17, 3),
        Some(("account-background-80.cells.json", 0, 0)),
    ),
    (
        "claude",
        ("2.1.352-answer-denied.txt", 22, 3),
        ("2.1.352-answer-approved.txt", 22, 3),
        Some(("2.1.352-background-screen.txt", 22, 3)),
    ),
    (
        "codex",
        ("0.180.0-answer-denied.txt", 21, 3),
        ("0.180.0-answer-approved.txt", 21, 3),
        Some(("0.180.0-background-80-1.cells.json", 0, 0)),
    ),
    (
        "copilot",
        ("1.0.129-deny-live-cancelled.txt", 22, 2),
        ("1.0.129-idle-80.txt", 22, 2),
        Some(("copilot-background-80.cells.json", 0, 0)),
    ),
    (
        "droid",
        ("boxed-idle-80.cells.json", 0, 0),
        ("boxed-idle-80.cells.json", 0, 0),
        Some(("boxed-idle-cleared-80.cells.json", 0, 0)),
    ),
    (
        "gemini",
        ("gemini-plan-80.cells.json", 0, 0),
        ("gemini-plan-80.cells.json", 0, 0),
        Some(("background120.cells.json", 0, 0)),
    ),
    (
        "opencode",
        ("832-edit-answered-80.txt", 18, 6),
        ("832-edit-answered-80.txt", 18, 6),
        Some(("opencode-background-80.cells.json", 0, 0)),
    ),
    (
        "pi",
        ("empty80.cells.json", 0, 0),
        ("empty80.cells.json", 0, 0),
        None,
    ),
];

fn drawing(kind: &str, (file, row, col): Frame) -> String {
    let text = fs::read_to_string(dir(kind).join(file)).unwrap();
    if file.ends_with(".cells.json") {
        let screen: serde_json::Value = serde_json::from_str(&text).unwrap();
        let cells: RecordedCells = serde_json::from_str(&text).unwrap();
        let mut ansi = cells.ansi();
        if let Ok(cursor) =
            serde_json::from_value::<seyal_core::engine::api::Cursor>(screen["cursor"].clone())
        {
            ansi.push_str(&format!("\x1b[{};{}H\x1b[?25h", cursor.y + 1, cursor.x + 1));
        }
        ansi
    } else if row > 0 {
        format!("{}\x1b[{row};{col}H\x1b[?25h", text.trim_end_matches('\n'))
    } else {
        text
    }
}

#[test]
fn recorded_approvals_release_on_verified_outcomes() {
    let runtime = Runtime::new();
    let socket = common::unique_socket("approval-outcome");
    let (service, endpoint) = (Arc::clone(&runtime), socket.clone());
    thread::spawn(move || server::serve(service, &endpoint).unwrap());
    common::wait_ready(&socket);
    let call = |action, params| {
        runtime
            .call(action, params)
            .unwrap_or_else(|error| panic!("{action}: {error:?}"))
    };
    let mut failures = Vec::new();
    assert_eq!(APPROVAL_SCREENS.len(), SETTLEMENT.len());
    for (&(kind, menu, cols), &(outcome_kind, denied, approved, background)) in
        APPROVAL_SCREENS.iter().zip(SETTLEMENT)
    {
        assert_eq!(kind, outcome_kind);
        for (choice, frame, job) in [
            ("deny", Some(denied), false),
            ("approve", Some(approved), false),
            ("approve", background, true),
        ] {
            let Some(frame) = frame else { continue };
            let (menu, cols) = if kind == "gemini" && !job {
                ("832-create-80.txt", 80)
            } else {
                (menu, cols)
            };
            let label = format!("{kind}/{}", if job { "background" } else { choice });
            let files = common::unique_dir("recorded-approval-outcome");
            fs::write(files.join("menu"), drawing(kind, (menu, 0, 0))).unwrap();
            fs::write(files.join("outcome"), drawing(kind, frame)).unwrap();
            let recorded_hook = match (kind, choice, job) {
                ("amp", "deny", _) => Some(("agent.end", "account-hook-agent-cancelled.json")),
                ("amp", "approve", _) => Some(("agent.end", "account-hook-agent-done.json")),
                ("claude", _, true) => Some(("Stop", "2.1.352-hook-Stop-background.json")),
                ("gemini", _, false) => Some(("AfterAgent", "after-agent.json")),
                _ => None,
            };
            let native_hook = recorded_hook.map_or("", |(event, payload)| {
                fs::copy(dir(kind).join(payload), files.join("stop")).unwrap();
                event
            });
            let script = r#"
export SEYAL_SOCKET="$2"
stty -echo -icanon -icrnl min 1 time 0
while [ ! -f draw ]; do sleep 0.03; done
printf '\033[?25l'
cat menu
dd bs=1 count=1 of=key 2>/dev/null
printf '\033[2J\033[H'
cat outcome
if [ -n "$4" ]; then
  "$1" agent hook "$3" "$4" < stop > report 2>&1
elif [ "$6" = true ]; then
  "$1" pane.report "$(printf '{"pane":"%s","state":"idle","wait":{"kind":"background"}}' "$SEYAL_PANE")" > report 2>&1
elif [ "$3:$5" != copilot:deny ]; then
  "$1" agent report idle > report 2>&1
fi
exec sleep 30
"#;
            let name = format!("{kind}-{choice}-{job}");
            let start = call(
                "agent.start",
                json!({
                    "kind":kind,"name":name,"placement":"tab","cwd":files,
                    "argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),socket,kind,native_hook,choice,job.to_string()]
                }),
            );
            call(
                "session.resize",
                json!({"session":start["session"],"cols":cols,"rows":40}),
            );
            fs::write(files.join("draw"), []).unwrap();
            call(
                "agent.report",
                json!({"agent":name,"state":"blocked","wait":{"kind":"approval"}}),
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            let menu = loop {
                let view = call("agent.get", json!({"agent":name}));
                let menu = call("agent.blocked", json!({"agent":name}));
                if view["approval_pending"] == true && menu["fingerprint"].is_string() {
                    break menu;
                }
                assert!(Instant::now() < deadline, "{label}: {view}");
                thread::sleep(Duration::from_millis(20));
            };
            call(
                "agent.answer",
                json!({"agent":name,"choice":choice,"fingerprint":menu["fingerprint"],"digest":menu["prompt_digest"]}),
            );
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let view = call("agent.get", json!({"agent":name}));
                if view["approval_pending"] == false
                    && if job {
                        view["wait"]["kind"] == "background"
                    } else {
                        view["lifecycle_state"] == "idle"
                    }
                {
                    let bytes = fs::read(files.join("key")).unwrap();
                    assert_eq!(bytes, [if choice == "deny" { 27 } else { 13 }], "{label}");
                    break;
                }
                if Instant::now() >= deadline {
                    failures.push(format!(
                        "{label}: lifecycle={} pending={} wait={} detection={} report={}",
                        view["lifecycle_state"],
                        view["approval_pending"],
                        view["wait"],
                        view["detection"],
                        fs::read_to_string(files.join("report")).unwrap_or_default()
                    ));
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            call("session.close", json!({"session":start["session"]}));
            common::remove_own(files).unwrap();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
