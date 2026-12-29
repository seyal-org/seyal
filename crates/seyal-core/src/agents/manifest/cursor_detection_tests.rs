use super::*;
use seyal_protocol::screen::{Cell, Cursor, Screen, ScrollState};

fn screen(lines: &[&str], cursor: Option<(u16, u16)>, scroll: u64) -> Screen {
    let rows = lines
        .iter()
        .map(|line| {
            let cells: Vec<Cell> = line
                .chars()
                .map(|ch| Cell {
                    text: ch.to_string(),
                    ..Cell::default()
                })
                .collect();
            let mut cells = cells;
            cells.resize(36, Cell::default());
            cells
        })
        .collect();
    Screen {
        cols: 36,
        rows,
        cursor: cursor.map(|(x, y)| Cursor { x, y }),
        scroll: ScrollState {
            history: scroll,
            offset: scroll,
        },
        ..Screen::default()
    }
}

fn loaded() -> Loaded {
    Loaded {
        manifest: Manifest::builtin(),
        source: "test".into(),
        sha256: String::new(),
        loaded_ms: 0,
    }
}

#[test]
fn idle_cursor_prompt_is_supported_at_real_viewport_heights() {
    let loaded = loaded();
    for height in [14, 36, 72] {
        let mut lines = vec![""; height - 1];
        lines.push("›");
        let view = screen(&lines, Some((1, (height - 1) as u16)), 0);
        assert_eq!(loaded.detect_live("generic", &view).state, "idle");

        lines[height - 2] = "›";
        lines[height - 1] = "answer";
        let stale = screen(&lines, Some((6, (height - 1) as u16)), 0);
        assert_eq!(loaded.detect_live("generic", &stale).state, "unknown");
    }
}

#[test]
fn idle_tail_rejects_hidden_scrolled_or_draft_rows() {
    let loaded = loaded();
    let below = screen(&["›", "footer"], Some((1, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &below).state, "unknown");

    let draft = screen(&["› do this"], Some((1, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &draft).state, "unknown");

    let scrolled = screen(&["›"], Some((1, 0)), 1);
    assert_eq!(loaded.detect_live("generic", &scrolled).state, "unknown");

    let hidden = screen(&["›"], None, 0);
    assert_eq!(loaded.detect_live("generic", &hidden).state, "unknown");
    let edge = screen(&["›"], Some((36, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &edge).state, "unknown");
    let outside = screen(&["›"], Some((37, 0)), 0);
    assert_eq!(loaded.detect_live("generic", &outside).state, "unknown");
    let mut mismatch = screen(&["›"], Some((1, 0)), 0);
    mismatch.cols = 1;
    assert_eq!(loaded.detect_live("generic", &mismatch).state, "unknown");
    let mut wide = screen(&["界›"], Some((1, 0)), 0);
    wide.rows[0][0].flags = seyal_protocol::screen::WIDE;
    wide.rows[0][1].text.clear();
    assert_eq!(loaded.detect_live("generic", &wide).state, "unknown");
    let working = screen(&["output", "esc to interrupt"], None, 0);
    assert_eq!(loaded.detect_live("generic", &working).state, "working");
    let blocked = screen(&["output", "Press enter to confirm"], None, 0);
    assert_eq!(loaded.detect_live("generic", &blocked).state, "blocked");
}

#[test]
fn cursor_status_reuses_its_exact_window_when_the_tail_window_starts_later() {
    let loaded = loaded();
    let mut lines = vec!["output"; 250];
    lines[30] = "long-tail-work-marker";
    lines[249] = "footer";
    let view = screen(&lines, Some((0, 220)), 0);
    let cursor_window = lines[21..=220].join("\n");
    let mut long_tail = loaded.clone();
    long_tail
        .manifest
        .kinds
        .get_mut("generic")
        .expect("generic profile")
        .rules
        .push(Rule {
            id: "long-tail-working".into(),
            state: "working".into(),
            contains: vec!["long-tail-work-marker".into()],
            last_line: vec![],
            tail: 200,
            confidence: "high".into(),
            approve_keys: vec![],
            deny_keys: vec![],
            auto: false,
            wait: None,
        });
    let expected = long_tail.detect("generic", &cursor_window);
    let got = long_tail.detect_live("generic", &view);
    assert_eq!(got.state, "working");
    assert_eq!(got.fingerprint, expected.fingerprint);

    let mut scrolled = view;
    scrolled.scroll.offset = 1;
    let scrolled = long_tail.detect_live("generic", &scrolled);
    assert_eq!(scrolled.state, "working");
    assert_eq!(scrolled.fingerprint, expected.fingerprint);
}

#[test]
fn a_single_row_cursor_window_reuses_its_exact_detection() {
    let loaded = loaded();
    let view = screen(&["›"], Some((1, 0)), 0);
    let expected = loaded.detect("generic", "›");
    assert_eq!(expected.state, "idle");
    assert_eq!(loaded.detect_live("generic", &view), expected);
}

#[test]
fn active_manifest_marker_is_fresh_for_equal_overlay_and_rollback() {
    let mut store = Store::default();
    let initial = store.active_marker.clone();
    store
        .load(r#"{"version":1,"kinds":{}}"#, "overlay", None)
        .expect("empty overlay is valid");
    let overlay = store.active_marker.clone();
    assert_ne!(initial, overlay);
    store.rollback().expect("the overlay can be rolled back");
    assert_ne!(overlay, store.active_marker);
    assert_ne!(initial, store.active_marker);
}
