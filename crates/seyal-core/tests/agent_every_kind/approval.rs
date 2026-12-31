use super::recorded_cells::RecordedCells;
use super::*;
use crate::approval_replay::replay;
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
