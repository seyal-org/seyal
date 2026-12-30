use super::{dir, recorded_cells::RecordedCells};
use seyal_core::runtime::Runtime;

// Each case is a real CLI's one-time approval screen. The expected keys are deliberately
// independent of the active rules, so a changed or missing binding fails the byte test.
pub(super) const APPROVAL_SCREENS: &[(&str, &str, u16)] = &[
    ("amp", "amp-deny-prompt.txt", 80),
    ("antigravity", "1.6.6-approval-80.txt", 80),
    ("claude", "2.1.352-approval-bash.txt", 80),
    ("codex", "0.180.0-approval-command.txt", 80),
    ("copilot", "1.0.129-approval-80.txt", 80),
    ("droid", "approval-edit.cells.json", 80),
    ("gemini", "approval120.txt", 120),
    ("opencode", "2.5.1-selection-allow-once-80.cells.json", 80),
    ("pi", "permission-example-80-yes.cells.json", 80),
];

#[test]
fn recorded_approval_choices_write_exact_pty_bytes() {
    let runtime = Runtime::new();
    for &(kind, file, cols) in APPROVAL_SCREENS {
        let label = format!("{kind}/{file}");
        let screen = std::fs::read_to_string(dir(kind).join(file))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let drawing = if file.ends_with(".cells.json") {
            let cells: RecordedCells = serde_json::from_str(&screen).unwrap();
            assert_eq!(cells.cols, cols, "{label}");
            cells.ansi()
        } else {
            screen
        };
        for (choice, key) in [("approve", "Enter"), ("deny", "Escape")] {
            crate::approval_replay::replay(
                &runtime,
                kind,
                &label,
                cols,
                &drawing,
                choice,
                &[key.to_owned()],
            );
        }
    }
}
