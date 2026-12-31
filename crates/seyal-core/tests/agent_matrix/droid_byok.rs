use super::{dir, styled_screen};
use seyal_core::{
    agents::manifest::{Loaded, Store},
    engine::api::{Cell, Rgb, Screen},
};

const KIND: &str = "droid";

fn load(file: &str) -> Screen {
    styled_screen(&std::fs::read_to_string(dir(KIND).join(file)).unwrap())
}

fn row_with(screen: &Screen, marker: &str) -> usize {
    screen
        .rows
        .iter()
        .position(|row| {
            row.iter()
                .map(|cell| cell.text.as_str())
                .collect::<String>()
                .contains(marker)
        })
        .unwrap()
}

fn paint(row: &mut [Cell], text: &str, style: Cell) {
    for (cell, ch) in row
        .iter_mut()
        .zip(text.chars().chain(std::iter::repeat(' ')))
    {
        *cell = Cell {
            text: ch.to_string(),
            ..style.clone()
        };
    }
}

fn observed(manifest: &Loaded, screen: &Screen) -> &'static str {
    manifest.detect_live(KIND, screen).state
}

#[test]
fn native_boxed_spinner_reads_working_from_the_first_frame() {
    let manifest = Store::default().active;
    for n in 0..5 {
        assert_eq!(
            observed(
                &manifest,
                &load(&format!("byok-streaming-{n}-80.cells.json"))
            ),
            "working",
            "native frame {n}"
        );
    }
    assert_eq!(
        observed(&manifest, &load("byok-settled-80.cells.json")),
        "idle"
    );

    // Synthetic narrow reflow of the native frame. Keep the right border at the new edge.
    let mut narrow = load("byok-streaming-0-80.cells.json");
    narrow.cols = 48;
    for row in &mut narrow.rows {
        let end = row.last().unwrap().clone();
        row.truncate(48);
        if matches!(end.text.as_str(), "╮" | "│" | "╯") {
            row[47] = end;
        }
    }
    let at = row_with(&narrow, "(Press ESC to stop)");
    let style = narrow.rows[at][1].clone();
    for verb in ["Streaming", "Invoking tools", "Thinking"] {
        paint(
            &mut narrow.rows[at],
            &format!(" ⠙ {verb}...  (Press ESC to stop)"),
            style.clone(),
        );
        assert_eq!(
            observed(&manifest, &narrow),
            "working",
            "synthetic 48-column {verb}"
        );
    }

    // A complete, quoted stop line above an idle editor is ordinary output.
    let mut quote = load("byok-settled-80.cells.json");
    let mode = row_with(&quote, "Auto (Med)");
    paint(
        &mut quote.rows[mode - 2],
        " ⠙ Invoking tools...  (Press ESC to stop)",
        style,
    );
    assert_eq!(observed(&manifest, &quote), "idle");

    // The active-looking text alone cannot replace the native spinner's painted style.
    let mut unstyled = load("byok-streaming-0-80.cells.json");
    let at = row_with(&unstyled, "Streaming...");
    unstyled.rows[at][1].fg = Rgb(26, 26, 26);
    assert_ne!(observed(&manifest, &unstyled), "working");
}

#[test]
fn native_byok_failure_needs_the_current_notice_and_an_empty_composer() {
    let manifest = Store::default().active;
    let failure = load("byok-error-80.cells.json");
    assert_eq!(observed(&manifest, &failure), "failed");

    let mut draft = failure.clone();
    let mark = row_with(&draft, "│ >");
    for (cell, ch) in draft.rows[mark][4..].iter_mut().zip("unsent draft".chars()) {
        cell.text = ch.to_string();
    }
    assert_ne!(observed(&manifest, &draft), "failed");

    let mut changed = failure.clone();
    let banner = row_with(&changed, "BYOK Error:");
    let label = changed.rows[banner][3].clone();
    paint(
        &mut changed.rows[banner][3..],
        "BYOK Error: 503 a different upstream provider response",
        label,
    );
    assert_eq!(observed(&manifest, &changed), "failed");
    changed.rows[banner][0].flags = 0;
    assert_eq!(
        observed(&manifest, &changed),
        "idle",
        "ordinary quoted notice"
    );
    changed.rows[banner][0] = failure.rows[banner][0].clone();

    let mode = row_with(&changed, "Auto (Med)");
    let ink = changed.rows[banner][3].clone();
    paint(
        &mut changed.rows[mode - 1],
        "A new prompt follows the old failure",
        ink,
    );
    assert_eq!(observed(&manifest, &changed), "idle", "old notice");
    assert_eq!(
        observed(&manifest, &load("byok-streaming-0-80.cells.json")),
        "working"
    );
}

#[test]
fn synthetic_droid_hooks_stop_cannot_turn_a_quote_into_byok_failure() {
    let manifest = Store::default().active;
    let mut quote = load("account-off-failed-80.cells.json");
    let first = row_with(&quote, "Unable to reach the server");
    let ink = quote.rows[first][3].clone();
    paint(
        &mut quote.rows[first][1..],
        "  A note about BYOK Error:",
        ink.clone(),
    );
    paint(
        &mut quote.rows[first + 1],
        "Troubleshooting tips for custom models:",
        ink,
    );
    assert_eq!(observed(&manifest, &quote), "idle");
}
