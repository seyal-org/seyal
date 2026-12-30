use super::{common, dir, recorded_cells};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn ok(runtime: &Arc<Runtime>, action: &str, params: Value) -> Value {
    runtime
        .call(action, params)
        .unwrap_or_else(|error| panic!("{action}: {}", error.message))
}

fn until<T>(what: &str, mut step: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(result) = step() {
            return result;
        }
        assert!(Instant::now() < end, "{what}: timed out");
        std::thread::sleep(Duration::from_millis(25));
    }
}

struct Recording {
    kind: &'static str,
    scene: &'static str,
    cursor: Option<(u16, u16)>,
    cols: u16,
    receipt: Option<&'static str>,
    rule: Option<&'static str>,
}

const RECORDINGS: &[Recording] = &[
    Recording {
        kind: "opencode",
        scene: "2.5.1-idle-80.txt",
        cursor: Some((20, 6)),
        cols: 80,
        receipt: Some("2.5.1-handover.json"),
        rule: None,
    },
    Recording {
        kind: "antigravity",
        scene: "1.6.6-idle-80.txt",
        cursor: Some((8, 3)),
        cols: 80,
        receipt: Some("1.6.6-handover.json"),
        rule: None,
    },
    Recording {
        kind: "pi",
        scene: "empty80.cells.json",
        cursor: None,
        cols: 80,
        receipt: Some("handover.txt"),
        rule: None,
    },
    Recording {
        kind: "amp",
        scene: "boxed-idle-cleared-80.cells.json",
        cursor: None,
        cols: 80,
        receipt: Some("account-live-handover.json"),
        rule: None,
    },
    Recording {
        kind: "droid",
        scene: "boxed-idle-80.cells.json",
        cursor: None,
        cols: 80,
        receipt: None,
        rule: Some("rule:composer-idle"),
    },
    Recording {
        kind: "claude",
        scene: "review-handover-idle.cells.json",
        cursor: None,
        cols: 80,
        receipt: None,
        rule: Some("rule:composer-idle"),
    },
    Recording {
        kind: "codex",
        scene: "0.180.0-narrow-idle.txt",
        cursor: Some((7, 3)),
        cols: 48,
        receipt: None,
        rule: Some("rule:composer-idle"),
    },
    Recording {
        kind: "gemini",
        scene: "gemini-plan-80.cells.json",
        cursor: None,
        cols: 80,
        receipt: Some("handover.txt"),
        rule: None,
    },
    Recording {
        kind: "copilot",
        scene: "1.0.129-idle-80.txt",
        cursor: Some((22, 3)),
        cols: 80,
        receipt: Some("1.0.129-handover.json"),
        rule: None,
    },
];

pub(super) const CLAIMED_RESULT: (&str, &str) = ("amp", "account-live-handover.json");

pub(super) fn replay_paths() -> Vec<(String, &'static str)> {
    RECORDINGS
        .iter()
        .map(|case| (case.kind.to_owned(), case.receipt.unwrap_or(case.scene)))
        .collect()
}

#[test]
fn recorded_idle_composers_take_the_handover_over_the_pty() {
    for &Recording {
        kind,
        scene,
        cursor,
        cols,
        receipt,
        rule,
    } in RECORDINGS
    {
        let folder = dir(kind);
        let captured = std::fs::read_to_string(folder.join(scene)).unwrap();
        let recorded: Option<Value> = receipt.map(|receipt| {
            serde_json::from_str(&std::fs::read_to_string(folder.join(receipt)).unwrap()).unwrap()
        });
        let expected_ready = recorded
            .as_ref()
            .map(|recorded| {
                let row = if let Some(rows) = recorded.as_array() {
                    rows.iter()
                        .find(|row| row["delivery"] == "delivered")
                        .unwrap()
                } else {
                    recorded
                };
                assert_eq!(row["delivery"], "delivered");
                assert_eq!(row["delivered"]["delivered"], true);
                row["delivered"]["ready_evidence"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .or_else(|| rule.map(str::to_owned));
        let ansi = if let Some((row, col)) = cursor {
            format!(
                "{}\x1b[?25h\x1b[{row};{col}H",
                captured.strip_suffix('\n').unwrap_or(&captured)
            )
        } else {
            serde_json::from_str::<recorded_cells::RecordedCells>(&captured)
                .unwrap()
                .ansi()
        };
        let r = Runtime::new();
        ok(
            &r,
            "agent.start",
            json!({"name":"boss","kind":"generic","argv":["/bin/cat"],"placement":"tab"}),
        );
        let dir = common::unique_dir("handover-receipt");
        std::fs::write(dir.join("scene"), ansi).unwrap();
        let script = r#"stty -echo
printf '%s' "$SEYAL_AGENT_TOKEN" > "$1/token"
while [ ! -f "$1/draw" ]; do sleep 0.05; done
cat "$1/scene"
while IFS= read -r line; do printf '%s\n' "$line" >> "$1/received"; done"#;
        let worker = ok(
            &r,
            "agent.start",
            json!({"name":"worker","kind":kind,"placement":"tab",
                   "argv":["/bin/sh","-c",script,"replay",dir]}),
        );

        ok(
            &r,
            "session.resize",
            json!({"session":worker["session"],"cols":cols,"rows":24}),
        );
        std::fs::write(dir.join("draw"), []).unwrap();
        let ready = ok(
            &r,
            "agent.wait",
            json!({
                "agents": ["worker"], "until": ["idle"], "timeout_ms": 2500,
            }),
        );
        assert_eq!(
            ready["satisfied"],
            true,
            "{kind}: {}",
            ok(&r, "agent.get", json!({"agent":"worker"})),
        );
        let payload = "recorded composer handover payload";
        let task = ok(
            &r,
            "agent.handover",
            json!({"from":"boss","to":"worker","access":"read","task":payload,
                   "delivery_timeout_secs":2}),
        )["task"]
            .clone();
        let row = until("the handover delivery decision", || {
            let row = ok(&r, "agent.handovers", json!({"task": task}));
            (row["delivery"] == "delivered" || row["status"] == "undelivered").then_some(row)
        });
        assert_eq!(row["delivery"], "delivered", "{kind}: {row}");
        assert_eq!(row["delivered"]["delivered"], true, "{kind}: {row}");
        if let Some(expected_ready) = expected_ready {
            assert_eq!(
                row["delivered"]["ready_evidence"], expected_ready,
                "{kind}: {row}"
            );
        }
        until("the PTY received the handover payload", || {
            std::fs::read_to_string(dir.join("received"))
                .is_ok_and(|receipt| receipt.contains(payload))
                .then_some(())
        });
        if Some(CLAIMED_RESULT) == receipt.map(|file| (kind, file)) {
            let recorded = recorded.as_ref().unwrap();
            let result = &recorded["result"];
            let token = std::fs::read_to_string(dir.join("token")).unwrap();
            ok(
                &r,
                "agent.delegation_result",
                json!({
                    "task":task, "token":token, "result":result["text"]
                }),
            );
            let final_row = ok(&r, "agent.handovers", json!({"task":task}));
            assert_eq!(final_row["status"], recorded["status"], "{final_row}");
            for field in ["source", "text", "untrusted"] {
                assert_eq!(final_row["result"][field], result[field], "{final_row}");
            }
        }
        ok(&r, "agent.close", json!({"agent":"worker","confirm":true}));
        ok(&r, "agent.close", json!({"agent":"boss","confirm":true}));
        common::remove_own(&dir).unwrap();
    }
}
