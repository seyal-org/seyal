use super::*;
use seyal_protocol::screen::{Cell, Cursor, Screen, ScrollState};

fn screen(lines: &[&str], cursor: (u16, u16)) -> Screen {
    let width = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let rows = lines
        .iter()
        .map(|line| {
            let mut cells: Vec<Cell> = line
                .chars()
                .map(|ch| Cell {
                    text: ch.to_string(),
                    ..Cell::default()
                })
                .collect();
            cells.resize(width, Cell::default());
            cells
        })
        .collect();
    Screen {
        cols: width as u16,
        rows,
        cursor: Some(Cursor {
            x: cursor.0,
            y: cursor.1,
        }),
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
fn idle_tail_must_reach_live_cursor_at_all_tested_widths() {
    let loaded = loaded();
    for width in [14, 36, 72] {
        let mut prompt = " ".repeat(width - 1);
        prompt.push('›');
        let view = screen(&[&prompt], (width as u16, 0));
        assert_eq!(loaded.detect_cursor_idle("generic", &view).state, "idle");

        let stale = screen(&["›", "old output", "answer"], (6, 2));
        assert_eq!(
            loaded.detect_cursor_idle("generic", &stale).state,
            "unknown"
        );
    }
}

#[test]
fn idle_tail_rejects_hidden_scrolled_or_draft_rows() {
    let loaded = loaded();
    let mut below = screen(&["›", "footer"], (1, 0));
    assert_eq!(
        loaded.detect_cursor_idle("generic", &below).state,
        "unknown"
    );

    let mut draft = screen(&["› do this"], (1, 0));
    assert_eq!(
        loaded.detect_cursor_idle("generic", &draft).state,
        "unknown"
    );

    let mut scrolled = screen(&["›"], (1, 0));
    scrolled.scroll = ScrollState {
        history: 1,
        offset: 1,
    };
    assert_eq!(
        loaded.detect_cursor_idle("generic", &scrolled).state,
        "unknown"
    );

    below.cursor = None;
    assert_eq!(
        loaded.detect_cursor_idle("generic", &below).state,
        "unknown"
    );
    draft.cursor = Some(Cursor { x: 9, y: 0 });
    assert_eq!(
        loaded.detect_cursor_idle("generic", &draft).state,
        "unknown"
    );
}
