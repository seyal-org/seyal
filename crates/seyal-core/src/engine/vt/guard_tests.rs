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
    let input = b"plain \x1b[31mred\x1b[0m text";
    assert!(std::ptr::eq(guard.filter(input).as_ptr(), input.as_ptr()));
}
