use super::*;

/// Everything the engine would receive for these reads, with nothing left held.
fn through(reads: &[&[u8]]) -> Vec<u8> {
    let mut guard = Guard::default();
    let mut out = Vec::new();
    for read in reads {
        out.extend_from_slice(guard.filter(read));
    }
    out
}

#[test]
fn the_text_presentation_selector_is_removed() {
    assert_eq!(
        through(&["a\u{2764}\u{fe0e}b".as_bytes()]),
        "a\u{2764}b".as_bytes()
    );
    assert_eq!(through(&["\u{fe0e}\u{fe0e}".as_bytes()]), b"");
}

#[test]
fn a_selector_split_at_any_point_is_still_removed() {
    let all = "x\u{65e5}\u{fe0e}y".as_bytes();
    for cut in 0..=all.len() {
        for cut2 in cut..=all.len() {
            let got = through(&[&all[..cut], &all[cut..cut2], &all[cut2..]]);
            assert_eq!(got, "x\u{65e5}y".as_bytes(), "cuts {cut}, {cut2}");
        }
    }
}

#[test]
fn near_misses_pass_through_unchanged() {
    // U+FE0F (emoji selector) and other characters starting with the same byte.
    for text in [
        "\u{fe0f}",
        "\u{ff21}\u{ff22}",
        "\u{fe0d}\u{fe00}",
        "\u{feff}",
    ] {
        assert_eq!(through(&[text.as_bytes()]), text.as_bytes(), "{text:?}");
    }
    let broken: &[&[u8]] = &[b"\xef\xef\xb8\x8e", b"\xef\xb8\xef\xb8\x8ez", b"\xef\xb8"];
    assert_eq!(through(&broken[..1]), b"\xef");
    assert_eq!(through(&broken[1..2]), b"\xef\xb8z");
    // An unfinished tail is held until the stream goes on.
    assert_eq!(through(&broken[2..]), b"");
    assert_eq!(through(&[b"\xef\xb8", b"a"]), b"\xef\xb8a");
}

#[test]
fn unaffected_input_is_not_copied() {
    let mut guard = Guard::default();
    let input = b"plain text, no escapes";
    assert!(std::ptr::eq(guard.filter(input).as_ptr(), input.as_ptr()));
}

fn osc_bytes(number: &str, body: usize) -> Vec<u8> {
    let mut v = format!("\x1b]{number};").into_bytes();
    v.extend(std::iter::repeat_n(b'a', body));
    v
}

#[test]
fn an_unterminated_osc_is_ended_after_its_cap_and_the_rest_dropped() {
    // ENG-06.
    for number in ["66", "72", "5522"] {
        for read in [1000, 65_536, 1 << 20] {
            let mut guard = Guard::default();
            let all = osc_bytes(number, 4 << 20);
            let mut out = Vec::new();
            for chunk in all.chunks(read) {
                out.extend_from_slice(guard.filter(chunk));
            }
            let st = out.windows(2).filter(|w| w == b"\x1b\\").count();
            assert_eq!(st, 1, "{number}/{read}: one injected ST");
            assert!(
                out.len() < OSC_CAP + 64,
                "{number}/{read}: {} bytes",
                out.len()
            );
            // The real terminator ends the drop, BEL is swallowed, and text goes on.
            let after = guard.filter(b"\x07tail \x1b[0mmore").to_vec();
            assert_eq!(after, b"tail \x1b[0mmore", "{number}/{read}");
        }
    }
}

#[test]
fn osc_52_keeps_room_for_the_largest_clipboard_write() {
    let mut guard = Guard::default();
    let write = format!("\x1b]52;c;{}\x07x", "A".repeat(MAX_CLIPBOARD_BYTES / 3 * 4));
    assert_eq!(guard.filter(write.as_bytes()), write.as_bytes());
    let mut open = osc_bytes("52", 2 * OSC52_CAP);
    open.extend_from_slice(b"\x1b\\z");
    let mut out = Vec::new();
    for chunk in open.chunks(4096) {
        out.extend_from_slice(guard.filter(chunk));
    }
    assert!(out.len() < OSC52_CAP + 64);
    assert!(out.ends_with(b"\x1b\\z"));
}

#[test]
fn other_and_closed_sequences_pass_unchanged() {
    let mut guard = Guard::default();
    // A title is not capped here (the engine bounds it); a closed OSC 66 at the cap is fine.
    let mut input = osc_bytes("0", 3 * OSC_CAP);
    input.extend_from_slice(b"\x07");
    // The cap counts everything after the command number, the first `;` included.
    input.extend_from_slice(&osc_bytes("66", OSC_CAP - 1));
    input.extend_from_slice(b"\x1b\\\x1b[31mred\x1b]7;file:///x\x07\x1b(B\x1b");
    let mut out = Vec::new();
    for chunk in input.chunks(777) {
        out.extend_from_slice(guard.filter(chunk));
    }
    // The last ESC is held until the byte after it arrives.
    assert_eq!(out, input[..input.len() - 1]);
    assert_eq!(guard.filter(b"c"), b"\x1bc");
}

#[test]
fn a_sequence_cut_at_any_point_gives_the_same_bytes() {
    let mut input = b"a\x1b]66;".to_vec();
    input.extend(std::iter::repeat_n(b'x', OSC_CAP + 10));
    input.extend_from_slice(b"\x1b\\b\x1b]0;t\x07\x1b[1mc\x1b]52;c;QQ==\x07");
    let whole = through(&[&input]);
    for read in [1, 2, 3, 5, 13, 1000] {
        let reads: Vec<&[u8]> = input.chunks(read).collect();
        assert_eq!(through(&reads), whole, "reads of {read}");
    }
}
