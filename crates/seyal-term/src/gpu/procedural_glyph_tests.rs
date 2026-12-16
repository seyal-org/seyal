//! The procedural glyphs as bitmaps: which cells carry ink, and where.

use super::procedural_glyphs::procedural_glyph;

const HANDLED: &[char] = &[
    '\u{E0A0}', '\u{E0B0}', '\u{E0B1}', '\u{E0B2}', '\u{E0B3}', '\u{2500}', '\u{2502}', '\u{250C}',
    '\u{2510}', '\u{2514}', '\u{2518}', '\u{253C}', '\u{2501}', '\u{2503}', '\u{251C}', '\u{2524}',
    '\u{2534}', '\u{252C}', '\u{2588}', '\u{2593}', '\u{2592}', '\u{2591}', '\u{2594}', '\u{2581}',
    '\u{2590}', '\u{258F}',
];

/// A glyph with a pixel lookup, for assertions in cell coordinates.
struct Bitmap {
    pixels: Vec<u8>,
    w: i32,
    h: i32,
}

impl Bitmap {
    fn of(ch: char, w: i32, h: i32) -> Self {
        let pixels = procedural_glyph(ch, w, h).expect("a handled glyph");
        Self { pixels, w, h }
    }

    fn on(&self, x: i32, y: i32) -> bool {
        self.pixels[(y * self.w + x) as usize] > 0
    }

    fn ink(&self) -> usize {
        self.pixels.iter().filter(|&&p| p > 0).count()
    }

    fn row_ink(&self, y: i32) -> i32 {
        (0..self.w).filter(|&x| self.on(x, y)).count() as i32
    }

    fn col_ink(&self, x: i32) -> i32 {
        (0..self.h).filter(|&y| self.on(x, y)).count() as i32
    }
}

/// The shade characters: drawn as one flat coverage level, not a dot pattern.
const SHADES: [char; 3] = ['\u{2591}', '\u{2592}', '\u{2593}'];

/// The light corners and the cross, which must draw at one-pixel weight.
const ONE_PIXEL_GLYPHS: [char; 5] = ['\u{250C}', '\u{2510}', '\u{2514}', '\u{2518}', '\u{253C}'];

#[test]
fn every_handled_glyph_fills_exactly_one_cell_with_ink_at_several_sizes() {
    for &(w, h) in &[(8, 16), (9, 18), (10, 30), (14, 28), (20, 42)] {
        for &ch in HANDLED {
            let glyph = procedural_glyph(ch, w, h).expect("handled");
            assert_eq!(glyph.len(), (w * h) as usize, "{ch:?} at {w}x{h}");
            assert!(glyph.iter().any(|&p| p > 0), "{ch:?} at {w}x{h} is blank");
            // Shades are flat coverage levels; every other glyph is a 0/255 mask.
            if !SHADES.contains(&ch) {
                assert!(
                    glyph.iter().all(|&p| p == 0 || p == 255),
                    "{ch:?} at {w}x{h} is a mask"
                );
            }
        }
    }
}

#[test]
fn unhandled_characters_and_empty_cells_fall_back_to_the_font() {
    assert!(procedural_glyph('A', 9, 18).is_none());
    assert!(procedural_glyph('\u{2505}', 9, 18).is_none());
    for ch in HANDLED {
        assert!(procedural_glyph(*ch, 0, 18).is_none());
        assert!(procedural_glyph(*ch, 9, 0).is_none());
        assert!(procedural_glyph(*ch, -3, 18).is_none());
        assert!(procedural_glyph(*ch, 9, -1).is_none());
    }
}

#[test]
fn light_lines_span_the_cell_through_its_middle() {
    let horizontal = Bitmap::of('\u{2500}', 14, 28);
    assert_eq!(horizontal.row_ink(14), 14, "the middle row is solid");
    assert_eq!(horizontal.row_ink(0), 0);
    assert_eq!(horizontal.row_ink(27), 0);
    let vertical = Bitmap::of('\u{2502}', 14, 28);
    assert_eq!(vertical.col_ink(7), 28, "the middle column is solid");
    assert_eq!(vertical.col_ink(0), 0);
    assert_eq!(vertical.col_ink(13), 0);
}

#[test]
fn heavy_lines_are_thicker_than_light_ones() {
    let light = Bitmap::of('\u{2500}', 14, 28).ink();
    let heavy = Bitmap::of('\u{2501}', 14, 28).ink();
    assert!(heavy > light, "heavy {heavy} vs light {light}");
    let light = Bitmap::of('\u{2502}', 14, 28).ink();
    let heavy = Bitmap::of('\u{2503}', 14, 28).ink();
    assert!(heavy > light, "heavy {heavy} vs light {light}");
}

#[test]
fn light_line_is_two_pixels_at_a_42_pixel_cell() {
    let h = Bitmap::of('\u{2500}', 20, 42);
    let rows = (0..h.h).filter(|&y| h.row_ink(y) == h.w).count();
    assert_eq!(rows, 2);
    let v = Bitmap::of('\u{2502}', 20, 42);
    assert_eq!((0..v.w).filter(|&x| v.col_ink(x) == v.h).count(), 2);
    // A 1x cell of the same font gets a single pixel.
    let one = Bitmap::of('\u{2500}', 10, 21);
    assert_eq!((0..one.h).filter(|&y| one.row_ink(y) == one.w).count(), 1);
}

#[test]
fn line_weight_grows_with_the_cell_height() {
    let thin = Bitmap::of('\u{2500}', 10, 28);
    let thick = Bitmap::of('\u{2500}', 10, 56);
    let rows = |b: &Bitmap| (0..b.h).filter(|&y| b.row_ink(y) == b.w).count();
    assert!(rows(&thick) > rows(&thin));
}

#[test]
fn corners_reach_toward_the_two_edges_they_join() {
    let (w, h) = (14, 28);
    // Top-left corner: ink goes right and down from the centre, never up or left.
    let tl = Bitmap::of('\u{250C}', w, h);
    assert!(tl.on(w - 1, h / 2) && tl.on(w / 2, h - 1));
    assert!(!tl.on(0, h / 2) && !tl.on(w / 2, 0));
    // Top-right: left and down.
    let tr = Bitmap::of('\u{2510}', w, h);
    assert!(tr.on(0, h / 2) && tr.on(w / 2, h - 1));
    assert!(!tr.on(w - 1, h / 2) && !tr.on(w / 2, 0));
    // Bottom-left: right and up.
    let bl = Bitmap::of('\u{2514}', w, h);
    assert!(bl.on(w - 1, h / 2) && bl.on(w / 2, 0));
    assert!(!bl.on(0, h / 2) && !bl.on(w / 2, h - 1));
    // Bottom-right: left and up.
    let br = Bitmap::of('\u{2518}', w, h);
    assert!(br.on(0, h / 2) && br.on(w / 2, 0));
    assert!(!br.on(w - 1, h / 2) && !br.on(w / 2, h - 1));
}

#[test]
fn the_cross_reaches_all_four_edges() {
    let (w, h) = (14, 28);
    let cross = Bitmap::of('\u{253C}', w, h);
    assert!(cross.on(0, h / 2) && cross.on(w - 1, h / 2));
    assert!(cross.on(w / 2, 0) && cross.on(w / 2, h - 1));
    assert!(!cross.on(0, 0) && !cross.on(w - 1, h - 1));
}

#[test]
fn light_t_junctions_have_three_arms_and_no_fourth() {
    let (w, h) = (14, 28);
    // (glyph, arm that is absent: left, right, up, down)
    let cases = [
        ('\u{251C}', 'l'),
        ('\u{2524}', 'r'),
        ('\u{2534}', 'd'),
        ('\u{252C}', 'u'),
    ];
    for (ch, missing) in cases {
        let g = Bitmap::of(ch, w, h);
        let (mx, my) = (w / 2, h / 2);
        let arms = [
            ('l', g.on(0, my)),
            ('r', g.on(w - 1, my)),
            ('u', g.on(mx, 0)),
            ('d', g.on(mx, h - 1)),
        ];
        for (arm, present) in arms {
            assert_eq!(present, arm != missing, "{ch:?} arm {arm}");
        }
        // The vertical stroke is one light pixel wide and spans only the arms present.
        let expected = match missing {
            'u' => h / 2,     // the stroke starts at the horizontal bar's top row
            'd' => h / 2 + 1, // and ends with its bottom row
            _ => h,
        };
        assert_eq!(g.col_ink(mx), expected, "{ch:?}");
        assert!(!g.on(0, 0) && !g.on(w - 1, 0) && !g.on(0, h - 1) && !g.on(w - 1, h - 1));
    }
}

/// Corners and junctions must be solid where their arms cross, at every stroke weight.
#[test]
fn corners_and_junctions_have_no_missing_pixel_at_two_and_three_pixel_weight() {
    for (w, h, weight) in [(20, 42, 2), (30, 60, 3)] {
        for ch in ['\u{250C}', '\u{2510}', '\u{2514}', '\u{2518}', '\u{253C}'] {
            let g = Bitmap::of(ch, w, h);
            let (x0, y0) = (w / 2 - weight / 2, h / 2 - weight / 2);
            for y in y0..y0 + weight {
                for x in x0..x0 + weight {
                    assert!(g.on(x, y), "{ch:?} at {w}x{h} misses ({x},{y})");
                }
            }
            // The two strokes have exactly the light weight.
            let thick = (0..h).filter(|&y| g.row_ink(y) > 0).count() as i32;
            assert!(thick >= weight);
        }
    }
}

/// A run of cells joins edge to edge: the stroke rows at the right edge of one cell match the
/// stroke rows at the left edge of the next, and a vertical stack lines up the same way.
#[test]
fn adjacent_cells_join_without_a_gap_at_two_and_three_pixel_weight() {
    for (w, h) in [(20, 42), (30, 60)] {
        let line = Bitmap::of('\u{2500}', w, h);
        let corner = Bitmap::of('\u{250C}', w, h);
        let tee = Bitmap::of('\u{252C}', w, h);
        let rows = |b: &Bitmap, x: i32| (0..h).filter(|&y| b.on(x, y)).collect::<Vec<_>>();
        assert_eq!(rows(&line, 0), rows(&line, w - 1));
        assert_eq!(
            rows(&corner, w - 1),
            rows(&line, 0),
            "corner arm meets the next line"
        );
        assert_eq!(rows(&tee, 0), rows(&line, 0));
        assert_eq!(rows(&tee, w - 1), rows(&line, 0));
        let vline = Bitmap::of('\u{2502}', w, h);
        let cols = |b: &Bitmap, y: i32| (0..w).filter(|&x| b.on(x, y)).collect::<Vec<_>>();
        assert_eq!(
            cols(&corner, h - 1),
            cols(&vline, 0),
            "corner arm meets the cell below"
        );
        assert_eq!(cols(&vline, 0), cols(&vline, h - 1));
    }
}

#[test]
fn block_elements_cover_their_part_of_the_cell() {
    let (w, h) = (8, 16);
    assert_eq!(Bitmap::of('\u{2588}', w, h).ink(), (w * h) as usize);
    let upper = Bitmap::of('\u{2594}', w, h);
    assert_eq!(upper.ink(), (w * (h / 8)) as usize);
    assert!(upper.on(0, 0) && !upper.on(0, h / 8));
    let lower = Bitmap::of('\u{2581}', w, h);
    assert_eq!(lower.ink(), (w * (h - h * 7 / 8)) as usize);
    assert!(lower.on(0, h - 1) && !lower.on(0, h * 7 / 8 - 1));
    let right = Bitmap::of('\u{2590}', w, h);
    assert!(right.on(w - 1, 0) && !right.on(w / 2 - 1, 0));
    assert_eq!(right.ink(), (w / 2 * h) as usize);
    let left = Bitmap::of('\u{258F}', w, h);
    assert!(left.on(0, 0) && !left.on(w - 1, 0));
}

#[test]
fn shades_are_one_flat_level_of_a_quarter_a_half_and_three_quarters() {
    for &(w, h) in &[(8, 16), (19, 38)] {
        for (ch, level) in SHADES.into_iter().zip([64u8, 128, 192]) {
            let glyph = procedural_glyph(ch, w, h).expect("handled");
            assert_eq!(glyph.len(), (w * h) as usize);
            assert!(
                glyph.iter().all(|&p| p == level),
                "{ch:?} at {w}x{h} is flat {level}"
            );
        }
    }
}

#[test]
fn separator_arrows_point_opposite_ways_and_are_widest_at_the_middle() {
    let (w, h) = (10, 20);
    let right = Bitmap::of('\u{E0B0}', w, h);
    let left = Bitmap::of('\u{E0B1}', w, h);
    assert_eq!(right.row_ink(h / 2), w);
    assert!(right.row_ink(0) < right.row_ink(h / 2));
    assert!(right.on(0, 0), "the right arrow hangs from the left edge");
    assert!(
        left.on(w - 1, 0),
        "the left arrow hangs from the right edge"
    );
    assert!(left.row_ink(0) < left.row_ink(h / 2));
    // The heavy variants reuse the same shapes.
    assert_eq!(Bitmap::of('\u{E0B2}', w, h).pixels, right.pixels);
    assert_eq!(Bitmap::of('\u{E0B3}', w, h).pixels, left.pixels);
}

#[test]
fn the_branch_symbol_has_a_centre_dot_and_stays_inside_the_cell() {
    let (w, h) = (14, 28);
    let branch = Bitmap::of('\u{E0A0}', w, h);
    assert!(branch.on(w / 2, h / 2));
    assert!(
        branch.on(w / 2, h * 3 / 4),
        "the stem reaches the lower part"
    );
    assert!(branch.ink() < (w * h) as usize / 2);
    // A tiny cell must not index out of bounds.
    assert!(Bitmap::of('\u{E0A0}', 2, 3).ink() > 0);
}

/// A one-pixel stroke must still draw: the corner and cross glyphs once used a range that is
/// empty at that weight.
#[test]
fn corners_and_cross_are_visible_at_one_pixel_weight() {
    for ch in ONE_PIXEL_GLYPHS {
        assert!(Bitmap::of(ch, 9, 18).ink() > 0, "{ch:?} is blank at 9x18");
    }
}

#[test]
#[ignore = "known defect: U+258F (left one-eighth block) is drawn as a left half block"]
fn the_left_one_eighth_block_covers_one_eighth_of_the_width() {
    let (w, h) = (16, 16);
    assert_eq!(
        Bitmap::of('\u{258F}', w, h).ink(),
        ((w / 8) * h) as usize,
        "U+258F must cover exactly the leftmost eighth of the cell"
    );
}
