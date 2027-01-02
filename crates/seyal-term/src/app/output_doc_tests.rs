//! The text model of the Open Output view: wrapping, wide characters, selection, search.

use super::output_doc::*;

/// A tiny deterministic generator, so the loops below are repeatable without a new dependency.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

const ALPHABET: [char; 12] = [
    'a',
    'b',
    ' ',
    'z',
    '\u{4e2d}',
    '\u{1F600}',
    'e',
    '\u{301}',
    '0',
    '-',
    '\u{e9}',
    'Q',
];

fn random_text(rng: &mut Lcg) -> String {
    let mut text = String::new();
    for _ in 0..rng.next(12) {
        for _ in 0..rng.next(40) {
            text.push(ALPHABET[rng.next(ALPHABET.len())]);
        }
        text.push('\n');
    }
    text
}

#[test]
fn text_is_kept_exactly_and_only_the_drawing_cleans_it() {
    assert_eq!(Doc::new("").line_count(), 0);
    assert_eq!(Doc::new("a\nb").line_count(), 2);
    for text in [
        "a\n\n\n",
        "\n",
        "a\r\nb\r",
        "\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467} family",
        "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
        "a\u{1b}[31mred\u{7}\u{200b}\u{202e}x\ty\n",
    ] {
        let doc = Doc::new(text);
        assert_eq!(doc.all(), text, "{text:?}");
        assert_eq!(doc.slice(Pos::default(), doc.end()), text);
    }
    assert_eq!(
        display("a\u{1b}[31mred\u{7}\u{200b}\u{202e}x\ty"),
        "a[31mredx y"
    );
    assert_eq!(display("\u{645}\u{200c}\u{62e}"), "\u{645}\u{200c}\u{62e}");
}

#[test]
fn search_sees_through_hidden_characters() {
    let doc = Doc::new("re\u{200b}d alert\u{7}");
    assert_eq!(doc.find("red").len(), 1);
    assert_eq!(doc.find("alert").len(), 1);
}

#[test]
fn every_drawn_piece_starts_at_its_own_column_for_ascii_cjk_and_emoji() {
    // x = column * cell width, at any cell width (1x and 2x displays alike).
    let text = "ab cd\u{4e2d}\u{6587}e\u{1F600}f\tgh\u{301}ij klmnopqrs";
    let runs = runs(text);
    let mut expected = Vec::new();
    let mut col = 0;
    for g in unicode_segmentation::UnicodeSegmentation::graphemes(text, true) {
        expected.push((col, g));
        col += g.chars().map(cells).sum::<usize>();
    }
    for run in &runs {
        let first: String = run.text.chars().take(1).collect();
        let at = expected
            .iter()
            .find(|(c, g)| *c == run.col && g.starts_with(&first))
            .unwrap_or_else(|| panic!("run {:?} at {} is on no character", run.text, run.col));
        assert!(at.0 == run.col);
        for cw in [8.0_f32, 17.0] {
            let x = run.col as f32 * cw;
            assert_eq!(x, at.0 as f32 * cw);
        }
    }
    // A wide character and an emoji are pieces of their own; plain letters go in fours.
    let at = |c: usize| runs.iter().find(|r| r.col == c).map(|r| r.text.as_str());
    assert_eq!(at(0), Some("ab"));
    assert_eq!(at(3), Some("cd"));
    assert_eq!(at(5), Some("\u{4e2d}"));
    assert_eq!(at(7), Some("\u{6587}"));
    assert_eq!(at(9), Some("e"));
    assert_eq!(at(10), Some("\u{1F600}"));
    assert!(
        runs.iter()
            .all(|r| r.text.chars().count() <= 4 || r.text.chars().any(|c| cells(c) != 1))
    );
    // Random rows: pieces never overlap and never start before the end of the one before.
    let mut rng = Lcg(3);
    for _ in 0..200 {
        let row: String = (0..rng.next(60))
            .map(|_| ALPHABET[rng.next(ALPHABET.len())])
            .collect();
        let mut end = 0;
        for r in super::output_doc::runs(&row) {
            assert!(r.col >= end, "{row:?}");
            end = r.col + r.text.chars().map(cells).sum::<usize>();
        }
    }
}

#[test]
fn every_wrapped_row_fits_and_no_text_is_lost() {
    let mut rng = Lcg(7);
    for _ in 0..300 {
        let doc = Doc::new(&random_text(&mut rng));
        let cols = 1 + rng.next(30);
        let segs = doc.layout(cols);
        let mut joined = vec![String::new(); doc.line_count()];
        for s in &segs {
            let text = &doc.line(s.line)[s.from..s.to];
            let width: usize = text.chars().map(cells).sum();
            assert!(
                width <= cols || text.chars().count() == 1,
                "{text:?} is {width} cells in {cols}"
            );
            joined[s.line] += text;
        }
        for (i, j) in joined.iter().enumerate() {
            assert_eq!(j, doc.line(i), "line {i} at {cols} columns");
        }
    }
}

#[test]
fn rows_are_ordered_and_cover_each_line_without_a_gap() {
    let mut rng = Lcg(11);
    for _ in 0..200 {
        let doc = Doc::new(&random_text(&mut rng));
        let segs = doc.layout(1 + rng.next(20));
        for pair in segs.windows(2) {
            if pair[0].line == pair[1].line {
                assert_eq!(pair[0].to, pair[1].from);
            } else {
                assert_eq!(pair[0].line + 1, pair[1].line);
                assert_eq!(pair[1].from, 0);
            }
        }
    }
}

#[test]
fn a_wide_character_is_never_cut_and_takes_two_columns() {
    let doc = Doc::new("\u{4e2d}\u{4e2d}\u{4e2d}");
    let segs = doc.layout(5);
    assert_eq!(segs.len(), 2);
    assert_eq!(doc.col_of(segs[0], segs[0].to), 4);
    // The right half of the first character is still that character.
    assert_eq!(doc.pos_at(segs[0], 1).byte, 0);
    assert_eq!(doc.pos_at(segs[0], 2).byte, 3);
    assert_eq!(cells('\u{1F600}'), 2);
    assert_eq!(cells('e'), 1);
    assert_eq!(cells('\u{301}'), 0);
}

#[test]
fn a_position_finds_its_row_after_any_resize() {
    let mut rng = Lcg(23);
    for _ in 0..200 {
        let doc = Doc::new(&random_text(&mut rng));
        if doc.line_count() == 0 {
            continue;
        }
        let line = rng.next(doc.line_count());
        let text = doc.line(line);
        let chars: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let byte = chars
            .get(rng.next(chars.len().max(1)))
            .copied()
            .unwrap_or(0);
        for cols in [1, 2, 5, 17, 80] {
            let segs = doc.layout(cols);
            let row = Doc::row_of(&segs, Pos { line, byte });
            let s = segs[row];
            assert_eq!(s.line, line);
            assert!(s.from <= byte && (byte < s.to || byte == s.to && s.to == text.len()));
        }
    }
}

#[test]
fn selecting_across_lines_in_either_order_gives_the_same_text() {
    let doc = Doc::new("one\ntwo\nthree\n");
    let a = Pos { line: 0, byte: 1 };
    let b = Pos { line: 2, byte: 2 };
    assert_eq!(doc.slice(a, b), "ne\ntwo\nth");
    assert_eq!(doc.slice(b, a), "ne\ntwo\nth");
    assert_eq!(doc.slice(a, a), "");
    assert_eq!(doc.slice(Pos::default(), doc.end()), doc.all());
}

#[test]
fn random_selections_are_substrings_of_the_whole_text() {
    let mut rng = Lcg(5);
    for _ in 0..200 {
        let doc = Doc::new(&random_text(&mut rng));
        if doc.line_count() == 0 {
            continue;
        }
        let pick = |rng: &mut Lcg| {
            let line = rng.next(doc.line_count());
            let t = doc.line(line);
            let at: Vec<usize> = t.char_indices().map(|(i, _)| i).chain([t.len()]).collect();
            Pos {
                line,
                byte: at[rng.next(at.len())],
            }
        };
        let (a, b) = (pick(&mut rng), pick(&mut rng));
        assert!(doc.all().contains(&doc.slice(a, b)));
    }
}

#[test]
fn search_ignores_case_and_reports_each_place_once() {
    let doc = Doc::new("Error: error\nnothing\nERROR\n");
    let hits = doc.find("error");
    assert_eq!(hits.len(), 3);
    assert_eq!(
        hits[1],
        Hit {
            line: 0,
            from: 7,
            to: 12
        }
    );
    assert_eq!(hits[2].line, 2);
    assert!(doc.find("").is_empty());
    assert!(doc.find("absent").is_empty());
}

#[test]
fn search_hits_sit_on_character_boundaries_in_wide_text() {
    let doc = Doc::new("\u{4e2d}\u{6587} abc \u{4e2d}\u{6587}\n");
    let hits = doc.find("\u{6587}");
    assert_eq!(hits.len(), 2);
    for h in hits {
        assert!(doc.line(0).is_char_boundary(h.from) && doc.line(0).is_char_boundary(h.to));
    }
}

#[test]
fn search_stops_at_the_limit() {
    let doc = Doc::new(&"a\n".repeat(MAX_HITS + 10));
    assert_eq!(doc.find("a").len(), MAX_HITS);
}

#[test]
fn a_very_long_line_wraps_without_losing_text() {
    let long = "x".repeat(200_000);
    let doc = Doc::new(&long);
    let segs = doc.layout(80);
    assert_eq!(segs.len(), 2500);
    assert_eq!(segs.last().map(|s| s.to), Some(200_000));
}

#[test]
fn a_continuation_row_starts_without_the_space_it_was_broken_at_but_copy_keeps_it() {
    let doc = Doc::new("aaaa bbbb cccc");
    let segs = doc.layout(5);
    assert_eq!(doc.line(0)[segs[0].from..segs[0].to].to_owned(), "aaaa ");
    assert_eq!(doc.lead(segs[0]), 0);
    let second = &doc.line(0)[segs[1].from..segs[1].to];
    assert_eq!(second, "bbbb ");
    // Broken mid-run of spaces: the next row starts with them and drawing skips them.
    let doc = Doc::new("abcde   fgh");
    let segs = doc.layout(5);
    assert_eq!(doc.lead(segs[1]), 3);
    assert_eq!(doc.all(), "abcde   fgh");
    assert_eq!(doc.slice(Pos::default(), doc.end()), "abcde   fgh");
}

#[test]
fn a_drag_never_cuts_a_character_from_its_accent_or_selector() {
    use unicode_segmentation::UnicodeSegmentation;
    let texts = [
        "caf\u{65}\u{301} au lait",
        "love \u{2764}\u{fe0f} and \u{1F468}\u{200d}\u{1F469} end",
        "\u{2705} done \u{274C} failed \u{2728}\u{231B}\u{1F7E2}",
    ];
    for text in texts {
        let doc = Doc::new(text);
        let seg = doc.layout(200)[0];
        let width: usize = text.chars().map(cells).sum();
        let boundaries: Vec<usize> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        // Every pointer column, both directions: each end is on a whole character.
        for a in 0..=width {
            for b in 0..=width {
                let (pa, pb) = (doc.pos_at(seg, a), doc.pos_at(seg, b));
                assert!(
                    boundaries.contains(&pa.byte) && boundaries.contains(&pb.byte),
                    "{text:?} {a} {b}"
                );
                assert_eq!(doc.slice(pa, pb), doc.slice(pb, pa));
            }
        }
        // By word and by line, as a double or triple click would take them.
        let whole = doc.slice(Pos::default(), doc.end());
        assert_eq!(whole, text);
        let word = doc.slice(doc.pos_at(seg, 0), doc.pos_at(seg, 4));
        assert!(text.starts_with(&word));
    }
    let doc = Doc::new("caf\u{65}\u{301}!");
    let seg = doc.layout(20)[0];
    // Dragging from the start over the accented letter copies it whole.
    assert_eq!(
        doc.slice(doc.pos_at(seg, 0), doc.pos_at(seg, 4)),
        "caf\u{65}\u{301}"
    );
    assert_eq!(
        doc.slice(doc.pos_at(seg, 4), doc.pos_at(seg, 0)),
        "caf\u{65}\u{301}"
    );
    for c in ['\u{2705}', '\u{274C}', '\u{2728}', '\u{231B}', '\u{1F7E2}'] {
        assert_eq!(cells(c), 2, "{c}");
    }
}
