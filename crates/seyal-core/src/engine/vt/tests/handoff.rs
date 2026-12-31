//! What a live handoff redraws on the successor's screen.

use super::*;

/// The text of the whole screen as a drag from its first to its last cell copies it.
fn copied(e: &mut VtEngine) -> String {
    let screen = e.screen().unwrap();
    let (x, y) = (screen.cols - 1, screen.rows.len() as u16 - 1);
    let unit = SelectUnit::Cell;
    e.select(Select::Start { x: 0, y: 0, unit }).unwrap();
    e.select(Select::Extend { x, y }).unwrap();
    let text = selected(e);
    e.select(Select::Clear).unwrap();
    text
}

#[test]
fn a_handoff_replay_keeps_soft_wraps_and_only_those() {
    let cases: [(&str, &[u8], &[bool]); 9] = [
        ("one wrap", b"abcdefghijkl\r\nnext", &[true]),
        ("two wraps", b"abcdefghijklmnopqrstuvwxy", &[true, true]),
        ("a full row that ended", b"abcdefghij\r\nklm", &[false]),
        ("blanks at the wrap", b"abcdefg       hij", &[true]),
        (
            "a wide character over the edge",
            "abcdefghi界jk".as_bytes(),
            &[true],
        ),
        (
            "a wide character at the edge",
            "abcdefgh界jk".as_bytes(),
            &[true],
        ),
        ("colours", b"\x1b[41mabcdefgh\x1b[1;32mijkl\x1b[0m", &[true]),
        ("a rest since erased", b"abcdefghijkl\x1b[2K", &[true]),
        (
            "a full-screen program",
            b"\x1b[?1049h\x1b[Habcdefghijkl",
            &[true],
        ),
    ];
    for (what, output, wrapped) in cases {
        let mut old = VtEngine::new(10, 5).unwrap();
        old.feed(output);
        let before = old.screen().unwrap();
        let mut want = wrapped.to_vec();
        want.resize(5, false);
        assert_eq!(before.wrapped, want, "{what}: before");
        let mut new = VtEngine::new(10, 5).unwrap();
        new.feed(old.history_replay().unwrap().text.as_bytes());
        let after = new.screen().unwrap();
        assert_eq!(after.wrapped, want, "{what}: after");
        assert_eq!(after.cursor, before.cursor, "{what}");
        assert_eq!(after.scroll.history, 0, "{what}: nothing scrolled away");
        for y in 0..5 {
            assert_eq!(text(&after, y), text(&before, y), "{what}: row {y}");
            let look = |s: &Screen| {
                s.rows[y]
                    .iter()
                    .map(|c| (c.bg, c.flags))
                    .collect::<Vec<_>>()
            };
            assert_eq!(look(&after), look(&before), "{what}: row {y}");
        }
        assert_eq!(copied(&mut new), copied(&mut old), "{what}");
    }
}

#[test]
fn a_wrapped_row_whose_last_character_is_drawn_narrower_after_a_handoff_still_ends_at_the_edge() {
    // The program had the terminal draw a heart with an emoji selector two cells wide.
    let mut old = VtEngine::new(10, 4).unwrap();
    old.feed("\x1b[?2027habc❤\u{fe0f}efghijkl\r\nend".as_bytes());
    assert_eq!(old.screen().unwrap().wrapped, [true, false, false, false]);
    // The successor draws it one cell wide.
    let mut new = VtEngine::new(10, 4).unwrap();
    new.feed(b"\x1b[?2027l");
    new.feed(old.history_replay().unwrap().text.as_bytes());
    let after = new.screen().unwrap();
    assert_eq!(after.wrapped, [true, false, false, false]);
    assert_eq!(text(&after, 1), text(&old.screen().unwrap(), 1));
    assert_eq!(text(&after, 2), "end");
}

#[test]
fn a_handoff_replay_keeps_the_rows_of_a_program_that_turned_clustering_off() {
    // A thumb and its skin tone in two cells each, split by the edge.
    let mut old = VtEngine::new(12, 6).unwrap();
    old.feed("\x1b[?2027lcommit: hi\u{1f44d}\u{1f3fd}\r\nline two\r\nline three".as_bytes());
    let before = old.screen().unwrap();
    assert!(before.wrapped[0]);
    let mut new = VtEngine::new(12, 6).unwrap();
    new.feed(old.history_replay().unwrap().text.as_bytes());
    new.feed(old.carried_state().as_bytes());
    let after = new.screen().unwrap();
    assert_eq!(after.wrapped, before.wrapped);
    assert_eq!(after.cursor, before.cursor);
    for y in 0..6 {
        assert_eq!(text(&after, y), text(&before, y), "row {y}");
    }
    assert!(new.carried_state().contains("\x1b[?2027l"));
}

#[test]
fn a_handoff_replay_keeps_characters_joined_before_clustering_was_turned_off() {
    let family = "ab \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} cdefg";
    let thumbs = "\u{1f44d}\u{1f3fd}\u{1f44d}\u{1f3fd} abcdef";
    let heart = "a\u{2764}\u{fe0f}bc";
    for printed in [family, thumbs, heart] {
        for off in ["\x1b[?2027l", "\x1bc\x1b[?2027l"] {
            let mut old = VtEngine::new(12, 6).unwrap();
            // A reset clears the screen, so it goes first.
            let (first, last) = if off.starts_with("\x1bc") {
                (off, "")
            } else {
                ("", off)
            };
            old.feed(format!("{first}{printed}\r\nnext{last}").as_bytes());
            let before = old.screen().unwrap();
            let mut new = VtEngine::new(12, 6).unwrap();
            new.feed(old.history_replay().unwrap().text.as_bytes());
            let after = new.screen().unwrap();
            assert_eq!(after.cursor, before.cursor, "{printed:?}");
            for y in 0..6 {
                assert_eq!(text(&after, y), text(&before, y), "{printed:?}: row {y}");
            }
        }
    }
}
