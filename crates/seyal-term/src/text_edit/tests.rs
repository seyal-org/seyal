use super::*;
use winit::keyboard::SmolStr;

const PLATFORMS: [Platform; 2] = [Platform::Mac, Platform::Linux];
/// A combining accent, a family emoji and a flag: each one grapheme.
const ACCENT: &str = "e\u{301}";
const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
const FLAG: &str = "\u{1f1ee}\u{1f1f3}";
/// A mono face has one advance per character whatever fonts the machine has.
const MONO: Face = Face {
    size: 10.0,
    mono: true,
};

fn edit(text: &str) -> TextEdit {
    TextEdit::new(text, true, 4096)
}

fn at(text: &str, caret: usize) -> TextEdit {
    let mut e = edit(text);
    e.apply(EditCommand::SetCaret(caret));
    e
}

/// The command a key gives on a platform, in a multiline field.
fn command(key: WinitKey, mods: ModifiersState, platform: Platform) -> Option<EditCommand> {
    edit_command(&key, mods, true, platform)
}

fn named(k: NamedKey) -> WinitKey {
    WinitKey::Named(k)
}

fn ch(c: &str) -> WinitKey {
    WinitKey::Character(SmolStr::new(c))
}

const NONE: ModifiersState = ModifiersState::empty();
const SHIFT: ModifiersState = ModifiersState::SHIFT;
const CTRL: ModifiersState = ModifiersState::CONTROL;
const ALT: ModifiersState = ModifiersState::ALT;
const CMD: ModifiersState = ModifiersState::SUPER;

#[test]
fn moving_and_deleting_treat_a_cluster_as_one_character() {
    for cluster in [ACCENT, FAMILY, FLAG, "界", "é"] {
        let text = format!("a{cluster}b");
        let mut e = at(&text, 1);
        assert!(e.apply(EditCommand::Move(Motion::CharRight)));
        assert_eq!(e.caret(), 1 + cluster.len(), "{cluster}");
        assert!(e.apply(EditCommand::Move(Motion::CharLeft)));
        assert_eq!(e.caret(), 1);
        assert!(e.apply(EditCommand::Delete(Motion::CharRight)));
        assert_eq!(e.text(), "ab");
        let mut e = at(&text, 1 + cluster.len());
        assert!(e.apply(EditCommand::Delete(Motion::CharLeft)));
        assert_eq!(e.text(), "ab");
        // A byte inside the cluster is not a place for the caret.
        assert_eq!(at(&text, 2).caret(), 1);
    }
}

#[test]
fn words_are_skipped_and_deleted_whole() {
    let text = "héllo, wörld_2 日本";
    let mut e = at(text, 0);
    let mut stops = Vec::new();
    while e.apply(EditCommand::Move(Motion::WordRight)) {
        stops.push(&text[..e.caret()]);
    }
    assert_eq!(stops[0], "héllo");
    assert_eq!(stops[1], "héllo, wörld_2");
    assert_eq!(*stops.last().unwrap(), text);
    let mut e = edit("one two  ");
    assert!(e.apply(EditCommand::Delete(Motion::WordLeft)));
    assert_eq!(e.text(), "one ");
    let mut e = at("one two", 0);
    assert!(e.apply(EditCommand::Delete(Motion::WordRight)));
    assert_eq!(e.text(), " two");
    assert!(!at("x", 0).apply(EditCommand::Delete(Motion::CharLeft)));
}

#[test]
fn lines_document_and_page_motions_work_on_logical_lines() {
    let text = "first line\nsé\nthird one";
    let mut e = at(text, 4);
    assert!(e.apply(EditCommand::Move(Motion::LineEnd)));
    assert_eq!(e.caret(), 10);
    assert!(e.apply(EditCommand::Move(Motion::LineStart)));
    assert_eq!(e.caret(), 0);
    e.apply(EditCommand::SetCaret(5));
    assert!(e.apply(EditCommand::Move(Motion::LineDown)));
    assert_eq!(&text[..e.caret()], "first line\nsé", "clamped to the line");
    assert!(e.apply(EditCommand::Move(Motion::LineDown)));
    assert_eq!(
        &text[..e.caret()],
        "first line\nsé\nthird",
        "the column is kept"
    );
    assert!(e.apply(EditCommand::Move(Motion::PageUp)));
    assert_eq!(e.caret(), 0);
    assert!(e.apply(EditCommand::Move(Motion::PageDown)));
    assert_eq!(e.caret(), text.len());
    assert!(e.apply(EditCommand::Move(Motion::DocStart)));
    assert_eq!(e.caret(), 0);
    assert!(e.apply(EditCommand::Move(Motion::DocEnd)));
    assert_eq!(e.caret(), text.len());
    assert!(e.apply(EditCommand::Delete(Motion::LineStart)));
    assert_eq!(e.text(), "first line\nsé\n");
    let mut e = at("ab\ncd", 2);
    assert!(e.apply(EditCommand::Delete(Motion::LineEnd)));
    assert_eq!(e.text(), "abcd", "at a line's end the break goes");
}

#[test]
fn selections_extend_collapse_replace_and_cut() {
    let mut e = at("héllo world", 0);
    e.apply(EditCommand::Extend(Motion::WordRight));
    assert_eq!(e.selected_text(), Some("héllo"));
    e.apply(EditCommand::Extend(Motion::CharLeft));
    assert_eq!(e.selected_text(), Some("héll"));
    assert!(e.apply(EditCommand::Move(Motion::CharRight)));
    assert_eq!((e.caret(), e.selection()), (5, None), "Right collapses");
    e.apply(EditCommand::Extend(Motion::DocStart));
    assert!(e.apply(EditCommand::Move(Motion::CharLeft)));
    assert_eq!((e.caret(), e.selection()), (0, None));
    e.apply(EditCommand::SelectAll);
    assert!(e.insert("日"));
    assert_eq!(e.text(), "日");
    e.apply(EditCommand::SelectAll);
    assert!(!e.apply(EditCommand::Copy) && !e.apply(EditCommand::Paste));
    assert!(e.apply(EditCommand::Cut));
    assert_eq!(e.text(), "");
    assert!(!e.apply(EditCommand::Cut), "nothing selected, nothing cut");
}

#[test]
fn a_word_and_a_line_are_selected_at_a_byte_and_drags_keep_the_unit() {
    let text = "one two three\nfour";
    let mut e = edit(text);
    e.apply(EditCommand::SelectWordAt(5));
    assert_eq!(e.selected_text(), Some("two"));
    e.apply(EditCommand::SelectWordAt(3));
    assert_eq!(e.selected_text(), Some(" "));
    e.apply(EditCommand::SelectLineAt(2));
    assert_eq!(e.selected_text(), Some("one two three"));
    e.apply(EditCommand::SelectWordAt(13));
    assert_eq!(e.selected_text(), Some("three"), "past the end of a line");
    let first = e.unit_range(5, Unit::Word);
    assert!(e.drag(10, Unit::Word, first.clone()));
    assert_eq!(e.selected_text(), Some("two three"));
    assert!(e.drag(0, Unit::Word, first));
    assert_eq!(e.selected_text(), Some("one two"));
    e.apply(EditCommand::SetCaret(4));
    e.apply(EditCommand::ExtendTo(7));
    assert_eq!(e.selected_text(), Some("two"));
}

#[test]
fn undo_takes_back_a_run_of_typing_and_redo_puts_it_again() {
    let mut e = edit("");
    for c in ["h", "é", "y", " ", "t", "o"] {
        e.insert(c);
    }
    assert!(e.apply(EditCommand::Undo));
    assert_eq!(e.text(), "héy ");
    assert!(e.apply(EditCommand::Undo));
    assert_eq!(e.text(), "héy");
    assert!(e.apply(EditCommand::Undo));
    assert_eq!(e.text(), "");
    assert!(!e.apply(EditCommand::Undo));
    assert!(e.apply(EditCommand::Redo));
    assert_eq!(e.text(), "héy");
    e.insert("!");
    assert!(!e.apply(EditCommand::Redo), "a new edit ends the redo");
    // A move ends the run, and undo brings the selection back.
    let mut e = edit("abc");
    e.apply(EditCommand::SelectAll);
    e.insert("z");
    e.apply(EditCommand::Undo);
    assert_eq!((e.text(), e.selected_text()), ("abc", Some("abc")));
}

#[test]
fn undo_history_is_bounded_in_steps_and_bytes() {
    let mut e = edit("");
    for i in 0..UNDO_STEPS * 2 {
        e.insert(&format!("{i} "));
    }
    let mut steps = 0;
    while e.apply(EditCommand::Undo) {
        steps += 1;
    }
    assert_eq!(steps, UNDO_STEPS);
    let big = "x".repeat(UNDO_BYTES);
    let mut e = TextEdit::new(big, true, usize::MAX);
    e.insert("a b");
    e.insert("c d");
    assert!(e.history.undo.len() == 1, "old steps go to keep the bytes");
}

#[test]
fn typing_is_bounded_in_bytes_cleaned_and_single_lines_take_no_break() {
    let mut e = TextEdit::new("é", true, 4);
    assert!(!e.insert("abc"), "refused whole");
    assert_eq!(e.text(), "é");
    assert!(e.insert("é"));
    assert!(!e.insert("x"));
    e.apply(EditCommand::SelectAll);
    assert!(e.insert("a\r\nb"), "a selection makes room");
    assert_eq!(e.text(), "a\nb");
    let mut e = TextEdit::new("", false, 100);
    assert!(!e.insert("a\nb"));
    assert!(e.insert("a\u{7}\u{202e}b"));
    assert_eq!(e.text(), "ab");
    e.set_text("new");
    assert_eq!((e.caret(), e.apply(EditCommand::Undo)), (3, false));
}

#[test]
fn both_platforms_map_arrows_words_lines_and_documents() {
    use EditCommand as C;
    use Motion as M;
    let left = || named(NamedKey::ArrowLeft);
    let right = || named(NamedKey::ArrowRight);
    for p in PLATFORMS {
        assert_eq!(command(left(), NONE, p), Some(C::Move(M::CharLeft)));
        assert_eq!(command(right(), SHIFT, p), Some(C::Extend(M::CharRight)));
        assert_eq!(
            command(named(NamedKey::ArrowUp), NONE, p),
            Some(C::Move(M::LineUp))
        );
        assert_eq!(
            command(named(NamedKey::ArrowDown), SHIFT, p),
            Some(C::Extend(M::LineDown))
        );
        assert_eq!(
            command(named(NamedKey::Home), NONE, p),
            Some(C::Move(M::LineStart))
        );
        assert_eq!(
            command(named(NamedKey::End), SHIFT, p),
            Some(C::Extend(M::LineEnd))
        );
        assert_eq!(
            command(named(NamedKey::Backspace), NONE, p),
            Some(C::Delete(M::CharLeft))
        );
        assert_eq!(
            command(named(NamedKey::Delete), NONE, p),
            Some(C::Delete(M::CharRight))
        );
        assert_eq!(
            command(named(NamedKey::PageUp), NONE, p),
            Some(C::Move(M::PageUp))
        );
        // The form owns Up and Down in a single-line field, and Enter and Tab everywhere.
        for k in [NamedKey::ArrowUp, NamedKey::ArrowDown, NamedKey::PageUp] {
            assert_eq!(edit_command(&named(k), NONE, false, p), None);
        }
        for k in [
            NamedKey::Enter,
            NamedKey::Tab,
            NamedKey::Escape,
            NamedKey::Space,
        ] {
            assert_eq!(command(named(k), NONE, p), None);
        }
        assert_eq!(command(ch("a"), NONE, p), None, "typing");
    }
    let mac = Platform::Mac;
    let linux = Platform::Linux;
    assert_eq!(command(left(), ALT, mac), Some(C::Move(M::WordLeft)));
    assert_eq!(
        command(right(), ALT | SHIFT, mac),
        Some(C::Extend(M::WordRight))
    );
    assert_eq!(command(left(), CMD, mac), Some(C::Move(M::LineStart)));
    assert_eq!(
        command(right(), CMD | SHIFT, mac),
        Some(C::Extend(M::LineEnd))
    );
    assert_eq!(
        command(named(NamedKey::ArrowUp), CMD, mac),
        Some(C::Move(M::DocStart))
    );
    assert_eq!(
        command(named(NamedKey::ArrowDown), CMD | SHIFT, mac),
        Some(C::Extend(M::DocEnd))
    );
    assert_eq!(
        command(named(NamedKey::Backspace), ALT, mac),
        Some(C::Delete(M::WordLeft))
    );
    assert_eq!(
        command(named(NamedKey::Delete), ALT, mac),
        Some(C::Delete(M::WordRight))
    );
    assert_eq!(
        command(named(NamedKey::Backspace), CMD, mac),
        Some(C::Delete(M::LineStart))
    );
    assert_eq!(command(left(), CTRL, linux), Some(C::Move(M::WordLeft)));
    assert_eq!(
        command(right(), CTRL | SHIFT, linux),
        Some(C::Extend(M::WordRight))
    );
    assert_eq!(
        command(named(NamedKey::Home), CTRL, linux),
        Some(C::Move(M::DocStart))
    );
    assert_eq!(
        command(named(NamedKey::End), CTRL | SHIFT, linux),
        Some(C::Extend(M::DocEnd))
    );
    assert_eq!(
        command(named(NamedKey::Backspace), CTRL, linux),
        Some(C::Delete(M::WordLeft))
    );
    assert_eq!(
        command(named(NamedKey::Delete), CTRL, linux),
        Some(C::Delete(M::WordRight))
    );
}

#[test]
fn both_platforms_map_the_letter_shortcuts() {
    use EditCommand as C;
    use Motion as M;
    for (p, chord) in [(Platform::Mac, CMD), (Platform::Linux, CTRL)] {
        for (key, want) in [
            ("a", C::SelectAll),
            ("c", C::Copy),
            ("x", C::Cut),
            ("v", C::Paste),
            ("z", C::Undo),
        ] {
            assert_eq!(command(ch(key), chord, p), Some(want), "{p:?} {key}");
        }
        assert_eq!(command(ch("Z"), chord | SHIFT, p), Some(C::Redo));
        assert_eq!(command(ch("q"), chord, p), None);
        for window in ["a", "c", "p"] {
            assert_eq!(command(ch(window), chord | SHIFT, p), None, "{window}");
        }
        assert_eq!(command(ch("a"), chord | ALT, p), None, "AltGr types");
    }
    assert_eq!(command(ch("y"), CTRL, Platform::Linux), Some(C::Redo));
    assert_eq!(command(ch("y"), CMD, Platform::Mac), None);
    for (key, want) in [
        ("a", C::Move(M::LineStart)),
        ("e", C::Move(M::LineEnd)),
        ("f", C::Move(M::CharRight)),
        ("b", C::Move(M::CharLeft)),
        ("n", C::Move(M::LineDown)),
        ("p", C::Move(M::LineUp)),
        ("d", C::Delete(M::CharRight)),
        ("h", C::Delete(M::CharLeft)),
        ("k", C::Delete(M::LineEnd)),
    ] {
        assert_eq!(command(ch(key), CTRL, Platform::Mac), Some(want), "{key}");
    }
}

/// Ten points of width per two characters of the mono face at size 10 (6 points each).
fn layout(text: &str, width: f32) -> EditLayout {
    EditLayout::new(text, Some(width), 20.0, MONO)
}

fn lines(l: &EditLayout, text: &str) -> Vec<String> {
    (0..l.line_count())
        .map(|i| text[l.line_range(i)].to_owned())
        .collect()
}

#[test]
fn words_wrap_long_words_break_and_newlines_stay() {
    let text = "alpha beta gamma\n\nabcdefghijklmnop é";
    let l = layout(text, 60.0);
    assert_eq!(
        lines(&l, text),
        ["alpha beta ", "gamma", "", "abcdefghij", "klmnop é"]
    );
    assert_eq!(l.height(), 100.0);
    let emoji = format!("{FAMILY}{FAMILY}{FAMILY}");
    let l = layout(&emoji, MONO.width(FAMILY));
    assert_eq!(l.line_count(), 3, "a cluster is never split");
    assert_eq!(EditLayout::new(text, None, 20.0, MONO).line_count(), 3);
}

#[test]
fn a_point_finds_the_nearest_byte_past_ends_and_below() {
    let text = "héllo world\nx";
    let l = layout(text, 48.0);
    assert_eq!(lines(&l, text), ["héllo ", "world", "x"]);
    assert_eq!(l.byte_at(2.0, 5.0), (0, false), "left half of h");
    assert_eq!(l.byte_at(4.0, 5.0), (1, false), "right half of h");
    assert_eq!(l.byte_at(14.0, 5.0), (3, false), "after é");
    assert_eq!(l.byte_at(500.0, 5.0), (7, true), "the wrapped line's end");
    assert_eq!(l.byte_at(500.0, 25.0), (12, false), "a line's end");
    assert_eq!(l.byte_at(0.0, 500.0), (text.len(), false));
    assert_eq!(l.byte_at(100.0, -4.0), (0, false));
    assert_eq!(
        l.line_of(7, false),
        1,
        "a wrap boundary starts the next line"
    );
    assert_eq!(l.line_of(7, true), 0);
    assert_eq!(l.caret_rect(7, true), [36.0, 0.0, 1.0, 20.0]);
    assert_eq!(l.caret_rect(7, false), [0.0, 20.0, 1.0, 20.0]);
}

#[test]
fn vertical_moves_follow_visual_lines_and_keep_the_column() {
    let text = "abcdefgh ij klmnopqr";
    let l = layout(text, 54.0);
    assert_eq!(lines(&l, text), ["abcdefgh ", "ij ", "klmnopqr"]);
    let mut e = at(text, 6);
    assert!(e.apply_in(EditCommand::Move(Motion::LineDown), &l));
    assert_eq!(&text[..e.caret()], "abcdefgh ij ", "the short line's end");
    assert_eq!(l.line_of(e.caret(), e.upstream()), 1);
    assert!(e.apply_in(EditCommand::Move(Motion::LineDown), &l));
    assert_eq!(&text[..e.caret()], "abcdefgh ij klmnop", "column kept");
    assert!(e.apply_in(EditCommand::Extend(Motion::LineUp), &l));
    assert!(e.apply_in(EditCommand::Extend(Motion::LineUp), &l));
    assert_eq!(e.caret(), 6);
    assert_eq!(e.selected_text(), Some("gh ij klmnop"));
    e.apply(EditCommand::SetCaret(2));
    assert!(e.apply_in(EditCommand::Move(Motion::LineEnd), &l));
    assert_eq!((e.caret(), e.upstream()), (9, true), "stays on this line");
    assert!(e.apply_in(EditCommand::Move(Motion::LineStart), &l));
    assert_eq!(e.caret(), 0);
    assert!(!e.apply_in(EditCommand::Move(Motion::LineUp), &l));
}

#[test]
fn selection_rectangles_cover_each_line_and_mark_a_broken_one() {
    let text = "ab cd\nef";
    let l = layout(text, 100.0);
    assert_eq!(l.selection_rects(1..2), [[6.0, 0.0, 6.0, 20.0]]);
    assert_eq!(
        l.selection_rects(3..text.len()),
        [[18.0, 0.0, 16.0, 20.0], [0.0, 20.0, 12.0, 20.0]]
    );
    assert!(l.selection_rects(2..2).is_empty());
}

#[test]
fn scrolling_moves_only_as_far_as_the_caret_needs() {
    let text = "0123456789";
    let l = EditLayout::new(text, None, 20.0, MONO);
    assert_eq!(l.scroll_x(0.0, 3, 34.0), 0.0);
    assert_eq!(l.scroll_x(0.0, 10, 34.0), 30.0);
    assert_eq!(l.scroll_x(30.0, 8, 34.0), 30.0, "kept while in view");
    assert_eq!(l.scroll_x(30.0, 1, 34.0), 6.0);
    assert_eq!(l.scroll_x(99.0, 10, 500.0), 0.0);
    let l = EditLayout::new("a\nb\nc\nd\ne", None, 20.0, MONO);
    assert_eq!(l.first_visible(0, 1, 3), 0);
    assert_eq!(l.first_visible(0, 4, 3), 2);
    assert_eq!(l.first_visible(2, 1, 3), 1);
    assert_eq!(l.first_visible(9, 4, 3), 2);
}

#[test]
fn linux_takes_the_insert_and_delete_clipboard_keys_and_macos_does_not() {
    use EditCommand as C;
    let (insert, delete) = (named(NamedKey::Insert), named(NamedKey::Delete));
    let linux = |key: &WinitKey, mods| command(key.clone(), mods, Platform::Linux);
    assert_eq!(linux(&insert, SHIFT), Some(C::Paste));
    assert_eq!(linux(&insert, CTRL), Some(C::Copy));
    assert_eq!(linux(&delete, SHIFT), Some(C::Cut));
    assert_eq!(linux(&insert, NONE), None);
    assert_eq!(linux(&insert, CTRL | SHIFT), None);
    assert_eq!(linux(&delete, NONE), Some(C::Delete(Motion::CharRight)));
    assert_eq!(linux(&delete, CTRL), Some(C::Delete(Motion::WordRight)));
    let mac = |key: &WinitKey, mods| command(key.clone(), mods, Platform::Mac);
    assert_eq!(mac(&insert, SHIFT), None);
    assert_eq!(mac(&insert, CTRL), None);
    assert_eq!(mac(&delete, SHIFT), Some(C::Delete(Motion::CharRight)));
}

#[test]
fn select_all_forgets_the_column_vertical_moves_kept() {
    let mut e = at("a long first line\nab\nanother long line", 12);
    e.apply(EditCommand::Move(Motion::LineDown));
    assert_eq!(e.caret(), 20, "held to the short line's end");
    e.apply(EditCommand::SelectAll);
    e.apply(EditCommand::Move(Motion::LineUp));
    // From the end of the text, column 17, not the column 12 kept before.
    assert_eq!(e.caret(), 20);
    e.apply(EditCommand::Move(Motion::LineUp));
    assert_eq!(e.caret(), 17);
}

fn boundaries(text: &str) -> Vec<usize> {
    let mut all: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
    all.push(text.len());
    all
}

#[test]
fn joining_text_never_leaves_the_caret_inside_a_character() {
    // Deleting the break before a combining mark joins the mark to the letter.
    let mut e = at("a\n\u{301}b", 2);
    e.apply(EditCommand::Delete(Motion::CharLeft));
    assert_eq!((e.text(), e.caret()), ("a\u{301}b", 3));
    // Typing a letter before a mark makes one character of them.
    let mut e = at("\u{301}b", 0);
    assert!(e.insert("a"));
    assert_eq!(e.caret(), 3);
    // Deleting what parts two halves of a flag.
    let mut e = at("\u{1f1ee}x\u{1f1f3}", 5);
    e.apply(EditCommand::Delete(Motion::CharLeft));
    assert_eq!((e.text(), e.caret()), (FLAG, FLAG.len()));
    // A line's end before a CRLF break is not between its two bytes.
    let mut e = at("ab\r\ncd", 0);
    e.apply(EditCommand::Move(Motion::LineEnd));
    assert_eq!(e.caret(), 2);
}

#[test]
fn any_run_of_edits_keeps_the_caret_and_anchor_between_characters() {
    use EditCommand as C;
    use Motion as M;
    const PIECES: [&str; 14] = [
        "a",
        " ",
        ".",
        "\n",
        "\r\n",
        "\u{301}",
        "\u{200d}",
        "\u{1f469}",
        "\u{1f4bb}",
        "\u{1f1ee}",
        "\u{1f1f3}",
        "\u{754c}",
        "\u{fe0f}",
        "\u{915}\u{94d}",
    ];
    const MOTIONS: [Motion; 12] = [
        M::CharLeft,
        M::CharRight,
        M::WordLeft,
        M::WordRight,
        M::LineUp,
        M::LineDown,
        M::LineStart,
        M::LineEnd,
        M::DocStart,
        M::DocEnd,
        M::PageUp,
        M::PageDown,
    ];
    // Xorshift with a fixed seed: the same run every time, on every platform.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % n as u64).unwrap_or(0)
    };
    for round in 0..400 {
        let text: String = (0..below(12))
            .map(|_| PIECES[below(PIECES.len())])
            .collect();
        let mut e = edit(&text);
        for step in 0..60 {
            let motion = MOTIONS[below(MOTIONS.len())];
            let at = below(e.text().len() + 1);
            let command = match below(9) {
                0 => C::Move(motion),
                1 => C::Extend(motion),
                2 => C::Delete(motion),
                3 => C::SelectAll,
                4 => C::SelectWordAt(at),
                5 => C::SelectLineAt(at),
                6 => C::ExtendTo(at),
                7 => C::SetCaret(at),
                _ if below(2) == 0 => C::Undo,
                _ => C::Redo,
            };
            let typed = below(3) == 0;
            if typed {
                e.insert(PIECES[below(PIECES.len())]);
            } else if below(2) == 0 {
                e.apply(command);
            } else {
                let layout = EditLayout::new(e.text(), Some(25.0), 10.0, MONO);
                e.apply_in(command, &layout);
            }
            let ok = boundaries(e.text());
            assert!(
                ok.contains(&e.caret()) && ok.contains(&e.anchor()),
                "round {round} step {step} typed {typed} {command:?}: caret {} anchor {} in {:?}",
                e.caret(),
                e.anchor(),
                e.text()
            );
        }
    }
}
