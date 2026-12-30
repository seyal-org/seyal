use super::*;

use crate::common::recorded_cells::RecordedCells;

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

#[test]
fn approval_hooks_release_at_an_ordinary_composer_without_a_drawn_dialog() {
    // Each provider here has a hook rule that reports a blocked approval. The
    // tapes pair those masked hook payloads with their own recorded composers.
    let cases = [
        (
            "copilot",
            "1.0.129-scene-idle-80.cells.json",
            "composer-boxed",
            "PermissionRequest",
            "1.0.129-background-auto-PermissionRequest.json",
            "agentStop",
            "1.0.129-background-auto-agentStop.json",
        ),
        (
            "claude",
            "2.1.352-idle-auto-80.cells.json",
            "composer-idle",
            "PermissionRequest",
            "2.1.352-hook-PermissionRequest.json",
            "Stop",
            "2.1.352-hook-Stop.json",
        ),
        (
            "codex",
            "0.180.0-scene-idle-80.cells.json",
            "composer-idle",
            "PermissionRequest",
            "0.180.0-hook-PermissionRequest.json",
            "Stop",
            "0.180.0-hook-Stop.json",
        ),
        (
            "droid",
            "boxed-idle-80.cells.json",
            "composer-idle",
            "Notification",
            "account-hook-permission.json",
            "",
            "",
        ),
    ];
    use seyal_core::agents::manifest::{HookOut, HookWait, Manifest};
    use std::collections::BTreeSet;

    let manifest = Manifest::builtin();
    let approval_kinds: BTreeSet<_> = manifest
        .kinds
        .iter()
        .filter(|(_, kind)| {
            kind.hooks.as_ref().is_some_and(|hooks| {
                hooks.rules.iter().any(|rule| {
                    matches!(
                        rule.out,
                        HookOut::Blocked {
                            wait: HookWait::Approval,
                            ..
                        }
                    )
                })
            })
        })
        .map(|(kind, _)| kind.as_str())
        .collect();
    assert_eq!(approval_kinds, cases.iter().map(|case| case.0).collect());

    let (r, sock) = start();
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents");
    for (kind, composer, rule, approval_event, approval, stop_event, stop) in cases {
        let files = common::unique_dir("approval-ordinary-composer");
        let fixtures = fixtures.join(kind);
        std::fs::copy(fixtures.join(approval), files.join("permission")).unwrap();
        if !stop_event.is_empty() {
            std::fs::copy(fixtures.join(stop), files.join("stopped")).unwrap();
        }
        let capture = std::fs::read_to_string(fixtures.join(composer)).unwrap();
        std::fs::write(files.join("outcome"), draw(&capture)).unwrap();
        // Use the actual pre-request capture and prompt-submit from the Copilot
        // recording. The ordinary post-turn composer is a separate capture.
        let copilot = kind == "copilot";
        if copilot {
            std::fs::write(
                files.join("before"),
                draw(include_str!(
                    "../fixtures/agents/copilot/1.0.129-background-auto-before.cells.json"
                )),
            )
            .unwrap();
            std::fs::write(
                files.join("submitted"),
                include_bytes!(
                    "../fixtures/agents/copilot/1.0.129-background-auto-userPromptSubmitted.json"
                ),
            )
            .unwrap();
        }
        let script = r#"
export SEYAL_SOCKET="$2"
stty -echo
while [ ! -f draw ]; do sleep 0.04; done
if [ -f before ]; then
  cat before
  IFS= read -r prompt || exit 1
  [ "$prompt" = "live-bg-approved" ] || exit 2
  "$1" agent hook "$3" userPromptSubmitted < submitted > submit-result 2>&1 || exit 3
else
  printf 'Provider is running\n'
fi
"$1" agent hook "$3" "$4" < permission > approval-result 2>&1 || exit 4
while [ ! -f repaint ]; do sleep 0.04; done
printf '\033[2J\033[H'
cat outcome
while [ ! -f stop-now ]; do sleep 0.04; done
if [ -n "$5" ]; then
  "$1" agent hook "$3" "$5" < stopped > stop-result 2>&1 || exit 5
else
  "$1" agent report idle > stop-result 2>&1 || exit 5
fi
exec sleep 30
"#;
        // Droid's native Stop is transcript-derived. The fixture process
        // supplies its normalized Idle via the authenticated pane report path.
        let begun = ok(
            &r,
            "agent.start",
            json!({
                "kind":kind,"name":kind,"cwd":files,"placement":"tab",
                "argv":[
                    "/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),sock,
                    kind,approval_event,stop_event
                ]
            }),
        );
        ok(
            &r,
            "session.resize",
            json!({"session":begun["session"],"cols":80,"rows":if copilot {28} else {24}}),
        );
        let wait = |label: &str, condition: &dyn Fn(&Value) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
            loop {
                let view = ok(&r, "agent.get", json!({"agent":kind}));
                if condition(&view) {
                    return view;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{kind} {label}: {view}"
                );
                thread::sleep(std::time::Duration::from_millis(25));
            }
        };
        std::fs::write(files.join("draw"), []).unwrap();
        if copilot {
            wait("ready editor", &|v| v["lifecycle_state"] == "idle");
            let submitted = ok(
                &r,
                "agent.prompt",
                json!({"agent":kind,"text":"live-bg-approved","wait":false}),
            );
            assert_eq!(submitted["sent"], true, "{submitted}");
        }
        wait("pending hook approval without a visible dialog", &|v| {
            v["approval_pending"] == true
                && v["report"]["via"] == "pane"
                && v["report"]["state"] == "blocked"
        });
        let blocked = ok(&r, "agent.blocked", json!({"agent":kind}));
        assert_ne!(blocked["can_approve"], true, "{blocked}");
        if copilot {
            ok(
                &r,
                "session.resize",
                json!({"session":begun["session"],"cols":80,"rows":24}),
            );
        }
        std::fs::write(files.join("repaint"), []).unwrap();
        let repainted = wait("kind's ordinary composer", &|v| {
            v["detection"]["rule"] == rule
        });
        assert_eq!(repainted["approval_pending"], true, "{repainted}");
        std::fs::write(files.join("stop-now"), []).unwrap();
        let outcome = wait("ordinary composer and fresh pane Idle", &|v| {
            v["report"]["via"] == "pane"
                && v["report"]["state"] == "idle"
                && v["approval_pending"] == false
                && v["lifecycle_state"] == "idle"
        });
        assert_ne!(outcome["wait"]["kind"], "background", "{outcome}");
        ok(&r, "agent.close", json!({"agent":kind,"confirm":true}));
        common::remove_own(files).unwrap();
    }
}
