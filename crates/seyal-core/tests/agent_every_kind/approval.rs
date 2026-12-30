use super::recorded_cells::RecordedCells;
use super::*;
use serde::Deserialize;
use seyal_core::agents::manifest::Store;

#[derive(Clone, Debug, Default, Deserialize)]
struct Answer {
    approve: Vec<String>,
    deny: Vec<String>,
}
#[derive(Deserialize)]
struct Cases {
    case: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    state: String,
    file: String,
    event: Option<String>,
    answer: Option<Answer>,
}

#[test]
fn approval_recordings_agree_in_get_blocked_and_answer() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents");
    let active = Store::default().active;
    let runtime = Runtime::new();
    let mut replays = 0;
    for kind in kinds() {
        let folder = fixtures.join(&kind);
        let path = folder.join("cases.toml");
        if !path.exists() {
            continue; // Per-kind recordings are gathered independently.
        }
        let source = std::fs::read_to_string(path).unwrap();
        let cases: Cases = toml::from_str(&source).unwrap();
        for case in cases
            .case
            .into_iter()
            .filter(|case| case.state == "approval" && case.event.is_none())
        {
            let label = format!("{kind}/{}", case.file);
            let body = std::fs::read_to_string(folder.join(&case.file)).unwrap();
            let (cols, ansi, expected) = if case.file.ends_with(".cells.json") {
                let cells: RecordedCells = serde_json::from_str(&body).unwrap();
                assert_eq!(
                    active.detect(&kind, &cells.text()).state,
                    "blocked",
                    "{label}"
                );
                (cells.cols, cells.ansi(), case.answer.unwrap_or_default())
            } else {
                let width = if case.file.contains("120") {
                    120
                } else if case.file.contains("48") {
                    48
                } else {
                    80
                };
                let expected = case.answer.unwrap_or_else(|| {
                    let rule = active
                        .detect(&kind, &body)
                        .rule
                        .unwrap_or_else(|| panic!("{label}: no recorded rule"));
                    Answer {
                        approve: rule.approve_keys,
                        deny: rule.deny_keys,
                    }
                });
                (width, body, expected)
            };
            for (choice, keys) in [("approve", expected.approve), ("deny", expected.deny)] {
                replay(&runtime, &kind, &label, cols, &ansi, choice, &keys);
                replays += 1;
            }
        }
    }
    assert!(replays >= 20, "too few recorded approval cases: {replays}");
}

fn replay(
    runtime: &Arc<Runtime>,
    kind: &str,
    label: &str,
    cols: u16,
    drawing: &str,
    choice: &str,
    keys: &[String],
) {
    let dir = common::unique_dir("approval-replay");
    let picture = dir.join("picture");
    let gate = dir.join("draw");
    std::fs::write(&picture, drawing).unwrap();
    let agent = "approval-replay";
    let script = r#"stty -echo -icanon -icrnl min 1 time 0
while [ ! -f "$2" ]; do sleep 0.04; done
printf '\033[?25l'
cat "$1"
printf '\r\n'
for b in $(dd bs=1 count="$3" 2>/dev/null | od -An -tx1); do printf 'key-byte:%s\r\n' "$b"; done
sleep 30"#;
    let started = start(
        runtime,
        kind,
        agent,
        json!({
            "argv":["/bin/sh","-c",script,"fixture",picture,gate, keys.len().max(1).to_string()]
        }),
    );
    ok(
        runtime,
        "session.resize",
        json!({"session":started["session"],"cols":cols,"rows":40}),
    );
    std::fs::write(&gate, []).unwrap();
    let (view, blocked) = until(label, || {
        let view = ok(runtime, "agent.get", json!({"agent":agent}));
        let blocked = ok(runtime, "agent.blocked", json!({"agent":agent}));
        (view["state"] == "blocked" && blocked["prompt_detected"] == true)
            .then_some((view, blocked))
    });
    assert_eq!(view["lifecycle_state"], "blocked", "{label}: {view}");
    assert_eq!(view["wait"]["kind"], "approval", "{label}: {view}");
    assert_eq!(view["detection"]["rule"], blocked["rule"]["id"], "{label}");
    assert_eq!(blocked["blocked"], true, "{label}: {blocked}");
    assert_eq!(
        blocked[if choice == "approve" {
            "can_approve"
        } else {
            "can_deny"
        }],
        !keys.is_empty(),
        "{label}: {blocked}"
    );
    let params = json!({"agent":agent,"choice":choice,"fingerprint":blocked["fingerprint"],"digest":blocked["prompt_digest"]});
    let result = runtime.call("agent.answer", params);
    if keys.is_empty() {
        assert_eq!(result.unwrap_err().code, "no_keys", "{label}/{choice}");
        assert!(!screen(runtime, agent).contains("key-byte:"), "{label}");
    } else {
        assert_eq!(result.unwrap()["keys"], json!(keys), "{label}/{choice}");
        let byte = match keys {
            [key] if key == "Enter" => "0d",
            [key] if key == "Escape" => "1b",
            _ => panic!("{label}: replay must declare the expected bytes for {keys:?}"),
        };
        until(label, || {
            screen(runtime, agent)
                .contains(&format!("key-byte:{byte}"))
                .then_some(())
        });
    }
    ok(
        runtime,
        "agent.close",
        json!({"agent":agent,"confirm":true}),
    );
}
