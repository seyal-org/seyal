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
#[test]
fn recorded_droid_command_menu_only_approves_the_one_time_choice() {
    let runtime = Runtime::new();
    for (file, approve_keys) in [
        (
            "command-approval-first-80.cells.json",
            vec!["Enter".to_owned()],
        ),
        ("command-approval-second-80.cells.json", vec![]),
    ] {
        let screen = std::fs::read_to_string(dir("droid").join(file)).unwrap();
        let cells: RecordedCells = serde_json::from_str(&screen).unwrap();
        let drawing = cells.ansi();
        if !approve_keys.is_empty() {
            // Synthetic negative: the real menu text is still visible, but the selected option
            // cannot be known without its style. Neither decision may send a key.
            let unstyled = drawing.replace("\x1b[0;1;", "\x1b[0;");
            for choice in ["approve", "deny"] {
                crate::approval_replay::replay(
                    &runtime,
                    "droid",
                    "synthetic ambiguous selection",
                    cells.cols,
                    &unstyled,
                    choice,
                    &[],
                );
            }
        }
        for (choice, keys) in [
            ("approve", approve_keys),
            ("deny", vec!["Escape".to_owned()]),
        ] {
            crate::approval_replay::replay(
                &runtime, "droid", file, cells.cols, &drawing, choice, &keys,
            );
        }
    }
}

#[test]
fn synthetic_droid_wrapped_command_keeps_escape() {
    let mut captured: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir("droid").join("command-approval-second-80.cells.json"))
            .unwrap(),
    )
    .unwrap();
    let rows = captured["rows"].as_array_mut().unwrap();
    let top = rows.iter().position(|row| row[0][0] == "╭").unwrap();
    rows.insert(top, rows[top - 1].clone());
    let cells: RecordedCells = serde_json::from_value(captured).unwrap();
    crate::approval_replay::replay(
        &Runtime::new(),
        "droid",
        "synthetic wrapped command",
        cells.cols,
        &cells.ansi(),
        "deny",
        &["Escape".to_owned()],
    );
}

#[test]
fn synthetic_droid_quoted_options_do_not_offer_keys() {
    let mut captured: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir("droid").join("command-approval-first-80.cells.json"))
            .unwrap(),
    )
    .unwrap();
    let rows = captured["rows"].as_array_mut().unwrap();
    for row in rows
        .iter_mut()
        .filter(|row| row[0][0] == "╭" || row[0][0] == "╰")
    {
        for cell in row.as_array_mut().unwrap() {
            cell[0] = serde_json::json!(" ");
        }
    }
    let footer = rows
        .iter_mut()
        .find(|row| row[2][0] == "↑")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let style = footer[0].clone();
    let prefix = "Example: ";
    footer.truncate(80 - prefix.len());
    footer.splice(
        0..0,
        prefix.chars().map(|ch| {
            let mut cell = style.clone();
            cell[0] = serde_json::json!(ch.to_string());
            cell
        }),
    );
    let cells: RecordedCells = serde_json::from_value(captured).unwrap();
    let runtime = Runtime::new();
    for choice in ["approve", "deny"] {
        crate::approval_replay::replay(
            &runtime,
            "droid",
            "synthetic quoted options",
            cells.cols,
            &cells.ansi(),
            choice,
            &[],
        );
    }
}
