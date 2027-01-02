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
    'a', 'b', ' ', 'z', '\u{4e2d}', '\u{1F600}', 'e', '\u{301}', '0', '-', '\u{e9}', 'Q',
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
fn lines_split_and_a_last_line_break_ends_the_last_line() {
    assert_eq!(Doc::new("").line_count(), 0);
    assert_eq!(Doc::new("a\nb\n").line_count(), 2);
    assert_eq!(Doc::new("a\nb").line_count(), 2);
    assert_eq!(Doc::new("a\n\nb\n").line_count(), 3);
    assert_eq!(Doc::new("a\r\nb\r").all(), "a\nb");
}

#[test]
fn controls_and_hidden_characters_are_removed_and_tabs_are_spaces() {
    let doc = Doc::new("a\u{1b}[31mred\u{7}\u{200b}\u{202e}x\ty\n");
    assert_eq!(doc.line(0), "a[31mredx    y");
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
        let byte = chars.get(rng.next(chars.len().max(1))).copied().unwrap_or(0);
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
            let at: Vec<usize> = t
                .char_indices()
                .map(|(i, _)| i)
                .chain([t.len()])
                .collect();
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
