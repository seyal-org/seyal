//! Kitty graphics Unicode placeholders: images a program draws with text cells.
//!
//! The program transmits an image with a *virtual* placement (`U=1`), then prints cells of
//! U+10EEEE. A cell's foreground colour is the image id, its underline colour the placement id,
//! and the combining marks after it give the row, the column and the top 8 bits of the id (see
//! `diacritics.rs`). Cells next to each other that continue one another form a run, which shows
//! one slice of the image. The image is scaled to fit the placement's grid (`c` by `r` cells)
//! keeping its proportions, and centred in it.
//!
//! This module is plain arithmetic over what the engine read from the screen; it names no
//! libghostty type. The rules follow the protocol's reference behaviour, so a program tested
//! against other terminals draws the same picture here.

use super::diacritics::DIACRITICS;

/// The codepoint a program prints for each cell of the image.
pub(super) const PLACEHOLDER: char = '\u{10EEEE}';

/// The number a combining mark stands for.
fn mark_index(c: char) -> Option<u32> {
    DIACRITICS.binary_search(&(c as u32)).ok().map(|i| i as u32)
}

/// What one placeholder cell says, before it is joined to its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CellInfo {
    /// Low 24 bits of the image id, from the foreground colour.
    pub(super) image_low: u32,
    /// Top 8 bits, from the third mark, when given.
    pub(super) image_high: Option<u8>,
    /// From the underline colour; `None` when it is unset.
    pub(super) placement_id: Option<u32>,
    pub(super) row: Option<u32>,
    pub(super) col: Option<u32>,
}

impl CellInfo {
    /// `fg` and `underline` are the colours as ids (see `color_id`); `marks` are the combining
    /// characters that followed the placeholder. A mark that is not in the list reads as absent.
    pub(super) fn new(fg: u32, underline: u32, marks: &[char]) -> Self {
        let row = marks.first().and_then(|&c| mark_index(c));
        let col = marks.get(1).and_then(|&c| mark_index(c));
        let image_high = marks
            .get(2)
            .and_then(|&c| mark_index(c))
            .and_then(|v| u8::try_from(v).ok());
        CellInfo {
            image_low: fg & 0x00ff_ffff,
            image_high,
            placement_id: (underline != 0).then_some(underline & 0x00ff_ffff),
            row,
            col,
        }
    }
}

/// An id from a colour: the palette index, or the 24 bits of an RGB colour; 0 when unset.
pub(super) fn color_id(palette: Option<u8>, rgb: Option<(u8, u8, u8)>) -> u32 {
    match (palette, rgb) {
        (Some(p), _) => u32::from(p),
        (None, Some((r, g, b))) => (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        _ => 0,
    }
}

/// Cells in one row that show one stretch of one image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Run {
    /// First cell, in the viewport.
    pub(super) x: u16,
    pub(super) y: u16,
    pub(super) image_id: u32,
    pub(super) placement_id: u32,
    /// The slice shown: the image's grid row and column of the first cell.
    pub(super) row: u32,
    pub(super) col: u32,
    /// Cells in the run.
    pub(super) width: u32,
    first: CellInfo,
}

impl Run {
    fn start(x: u16, y: u16, cell: CellInfo) -> Run {
        let mut first = cell;
        first.row.get_or_insert(0);
        first.col.get_or_insert(0);
        Run {
            x,
            y,
            image_id: 0,
            placement_id: 0,
            row: 0,
            col: 0,
            width: 1,
            first,
        }
        .finish()
    }

    fn finish(mut self) -> Run {
        self.image_id =
            self.first.image_low | (u32::from(self.first.image_high.unwrap_or(0)) << 24);
        self.placement_id = self.first.placement_id.unwrap_or(0);
        self.row = self.first.row.unwrap_or(0);
        self.col = self.first.col.unwrap_or(0);
        self
    }

    /// Whether `next`, the cell right after the run, continues it: the same image and placement,
    /// and a row and a column that are either absent (taken from the run) or the expected ones.
    fn takes(&self, next: &CellInfo) -> bool {
        let first = &self.first;
        first.image_low == next.image_low
            && first.placement_id == next.placement_id
            && next.row.is_none_or(|r| Some(r) == first.row)
            && next
                .col
                .is_none_or(|c| Some(c) == first.col.map(|c0| c0 + self.width))
            && next.image_high.is_none_or(|h| Some(h) == first.image_high)
    }
}

/// The runs in one row. `cells` are the placeholder cells as `(x, info)`, left to right.
pub(super) fn runs_in_row(y: u16, cells: &[(u16, CellInfo)]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut current: Option<(Run, u16)> = None;
    for &(x, info) in cells {
        match current.as_mut() {
            // Only the next cell can continue a run; a gap ends it.
            Some((run, last)) if x == *last + 1 && run.takes(&info) => {
                run.width += 1;
                *last = x;
            }
            _ => {
                if let Some((run, _)) = current.take() {
                    out.push(run);
                }
                current = Some((Run::start(x, y, info), x));
            }
        }
    }
    out.extend(current.map(|(run, _)| run));
    out
}

/// Where and how one run is drawn, in the units of `ImagePlacement`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Drawn {
    /// Pixel offset inside the run's first cell.
    pub(super) x_offset: u32,
    pub(super) y_offset: u32,
    /// Size on screen, in pixels.
    pub(super) width: u32,
    pub(super) height: u32,
    /// The part of the image shown, in image pixels.
    pub(super) source: [u32; 4],
}

/// The sizes `draw` needs: the image, the placement's grid and a cell, all in pixels or cells.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sizes {
    pub(super) image_width: u32,
    pub(super) image_height: u32,
    /// The placement's grid in cells (`c` and `r` of the transmit), already defaulted.
    pub(super) grid_cols: u32,
    pub(super) grid_rows: u32,
    pub(super) cell_width: u32,
    pub(super) cell_height: u32,
}

/// The grid for a placement that gave `c` or `r` as 0: as many cells as the image needs.
pub(super) fn default_grid(
    requested: (u32, u32),
    image: (u32, u32),
    cell: (u32, u32),
) -> (u32, u32) {
    let cols = if requested.0 == 0 {
        image.0.div_ceil(cell.0.max(1))
    } else {
        requested.0
    };
    let rows = if requested.1 == 0 {
        image.1.div_ceil(cell.1.max(1))
    } else {
        requested.1
    };
    (cols, rows)
}

/// Where `run` lands. `None` when the slice lies outside the picture (a program that prints more
/// cells than the grid holds) or a size is zero.
pub(super) fn draw(run: &Run, s: Sizes) -> Option<Drawn> {
    // A grid wider or taller than `u16::MAX` cells is refused, as is any zero size.
    let limit = u32::from(u16::MAX);
    if s.grid_cols > limit
        || s.grid_rows > limit
        || [
            s.image_width,
            s.image_height,
            s.grid_cols,
            s.grid_rows,
            s.cell_width,
            s.cell_height,
        ]
        .contains(&0)
    {
        return None;
    }
    let (iw, ih) = (f64::from(s.image_width), f64::from(s.image_height));
    let (cw, ch) = (f64::from(s.cell_width), f64::from(s.cell_height));
    let (gc, gr) = (f64::from(s.grid_cols), f64::from(s.grid_rows));
    let (grid_w, grid_h) = (gc * cw, gr * ch);

    // Fit the image into the grid keeping its proportions; the spare space is split evenly.
    let (x_scale, y_scale, x_pad, y_pad) = if iw * grid_h > ih * grid_w {
        let k = grid_w / iw;
        (k, k, 0.0, (grid_h - ih * k) / 2.0)
    } else {
        let k = grid_h / ih;
        (k, k, (grid_w - iw * k) / 2.0, 0.0)
    };
    // The image grown by the padding on each side, in image pixels.
    let (x_off, y_off) = (x_pad / x_scale, y_pad / y_scale);
    let (full_w, full_h) = (iw + x_off * 2.0, ih + y_off * 2.0);

    let (run_w, run_h) = (f64::from(run.width), 1.0);
    let (run_col, run_row) = (f64::from(run.col), f64::from(run.row));
    let mut src_w = full_w * (run_w / gc);
    let mut src_h = full_h * (run_h / gr);
    let mut src_x = full_w * (run_col / gc);
    let mut src_y = full_h * (run_row / gr);

    let mut dest_x = 0.0;
    let mut dest_y = 0.0;
    let mut dest_w = run_w * cw;
    let mut dest_h = run_h * ch;

    // Vertical: the slice may start in the top padding, or reach into the bottom padding.
    if src_y < y_off {
        let pad = y_off - src_y;
        src_h -= pad;
        dest_y = pad;
        dest_h -= pad * y_scale;
        src_y = 0.0;
        // Both paddings inside one slice: show the whole image height.
        if src_h > ih {
            src_h = ih;
            dest_h = ih * y_scale;
        }
    } else if src_y + src_h > full_h - y_off {
        src_y -= y_off;
        src_h = full_h - y_off - src_y;
        src_h -= y_off;
        dest_h = src_h * y_scale;
    } else {
        src_y -= y_off;
    }
    // The same across.
    if src_x < x_off {
        let pad = x_off - src_x;
        src_w -= pad;
        dest_x = pad;
        dest_w -= pad * x_scale;
        src_x = 0.0;
        if src_w > iw {
            src_w = iw;
            dest_w = iw * x_scale;
        }
    } else if src_x + src_w > full_w - x_off {
        src_x -= x_off;
        src_w = full_w - x_off - src_x;
        src_w -= x_off;
        dest_w = src_w * x_scale;
    } else {
        src_x -= x_off;
    }
    let px = |v: f64| v.round().max(0.0) as u32;
    if src_w <= 0.0 || src_h <= 0.0 || px(dest_w) == 0 || px(dest_h) == 0 {
        return None;
    }
    Some(Drawn {
        x_offset: px(dest_x * x_scale),
        y_offset: px(dest_y * y_scale),
        width: px(dest_w),
        height: px(dest_h),
        source: [px(src_x), px(src_y), px(src_w).max(1), px(src_h).max(1)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const D0: char = '\u{0305}';
    const D1: char = '\u{030D}';
    const D2: char = '\u{030E}';

    fn cell(id: u32, marks: &[char]) -> CellInfo {
        CellInfo::new(id, 0, marks)
    }

    #[test]
    fn marks_are_numbers_and_unknown_marks_are_absent() {
        assert_eq!(mark_index(D0), Some(0));
        assert_eq!(mark_index(D2), Some(2));
        assert_eq!(mark_index('a'), None);
        let c = cell(7, &['a', D1]);
        assert_eq!((c.row, c.col), (None, Some(1)));
    }

    #[test]
    fn the_third_mark_adds_the_top_eight_bits_of_the_id() {
        let c = cell(5, &[D0, D0, D2]);
        let run = Run::start(0, 0, c);
        assert_eq!(run.image_id, 5 | (2 << 24));
    }

    #[test]
    fn colour_ids_use_the_palette_index_or_the_24_bits() {
        assert_eq!(color_id(Some(7), None), 7);
        assert_eq!(color_id(None, Some((1, 2, 3))), 0x010203);
        assert_eq!(color_id(None, None), 0);
    }

    #[test]
    fn cells_without_marks_continue_the_run_and_a_wrong_column_starts_a_new_one() {
        let cells = [
            (0, cell(7, &[D0, D0])),
            (1, cell(7, &[])),
            (2, cell(7, &[D0, D2])),
            (3, cell(7, &[D0, D0])),
        ];
        let runs = runs_in_row(0, &cells);
        let shape: Vec<_> = runs.iter().map(|r| (r.x, r.col, r.width)).collect();
        // 0,1 form a run; col 2 follows at x=2; the cell at x=3 restarts at col 0.
        assert_eq!(shape, vec![(0, 0, 3), (3, 0, 1)]);
    }

    #[test]
    fn a_gap_or_another_image_ends_a_run() {
        let cells = [(0, cell(7, &[D0, D0])), (2, cell(7, &[D0, D1]))];
        assert_eq!(runs_in_row(3, &cells).len(), 2);
        let cells = [(0, cell(7, &[D0, D0])), (1, cell(8, &[D0, D1]))];
        let runs = runs_in_row(3, &cells);
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|r| r.y == 3));
    }

    fn sizes(iw: u32, ih: u32, gc: u32, gr: u32) -> Sizes {
        Sizes {
            image_width: iw,
            image_height: ih,
            grid_cols: gc,
            grid_rows: gr,
            cell_width: 8,
            cell_height: 16,
        }
    }

    fn run(col: u32, row: u32, width: u32) -> Run {
        let mut r = Run::start(0, 0, cell(7, &[]));
        r.col = col;
        r.row = row;
        r.width = width;
        r
    }

    #[test]
    fn a_wide_image_is_centred_between_bars_above_and_below() {
        // 2x2 image in a 2x2 grid of 8x16 cells (16x32 px): drawn 16x16 with 8 px of bar each side.
        let s = sizes(2, 2, 2, 2);
        let top = draw(&run(0, 0, 2), s).unwrap();
        assert_eq!((top.x_offset, top.y_offset), (0, 8));
        assert_eq!((top.width, top.height), (16, 8));
        assert_eq!(top.source, [0, 0, 2, 1]);
        let bottom = draw(&run(0, 1, 2), s).unwrap();
        assert_eq!((bottom.x_offset, bottom.y_offset), (0, 0));
        assert_eq!((bottom.width, bottom.height), (16, 8));
        assert_eq!(bottom.source, [0, 1, 2, 1]);
    }

    #[test]
    fn a_tall_image_is_centred_between_bars_left_and_right() {
        // 1x4 image in 4x1 cells (32x16 px): scale 4, drawn 4 wide, 14 px of bar each side.
        let s = sizes(1, 4, 4, 1);
        let mid = draw(&run(1, 0, 2), s).unwrap();
        assert_eq!(mid.source[2], 1, "{mid:?}");
        assert_eq!(mid.source[3], 4);
        assert_eq!(mid.height, 16);
        let edge = draw(&run(0, 0, 1), s);
        assert!(edge.is_none(), "all bar: {edge:?}");
    }

    #[test]
    fn an_exact_fit_shows_the_slice_of_the_run() {
        // 16x32 image in 2x2 cells: no bars. The right column, bottom row.
        let s = sizes(16, 32, 2, 2);
        let d = draw(&run(1, 1, 1), s).unwrap();
        assert_eq!(d.source, [8, 16, 8, 16]);
        assert_eq!((d.x_offset, d.y_offset, d.width, d.height), (0, 0, 8, 16));
    }

    #[test]
    fn zero_sizes_and_runs_outside_the_grid_draw_nothing() {
        assert!(draw(&run(0, 0, 1), sizes(0, 2, 2, 2)).is_none());
        assert!(draw(&run(5, 0, 1), sizes(16, 32, 2, 2)).is_none());
    }

    #[test]
    fn absurd_sizes_draw_nothing_and_never_panic() {
        assert!(draw(&run(0, 0, 1), sizes(16, 32, u32::MAX, 2)).is_none());
        assert!(draw(&run(0, 0, 1), sizes(16, 32, 2, 70_000)).is_none());
        let mut huge = run(u32::MAX, u32::MAX, u32::MAX);
        huge.width = u32::MAX;
        assert!(draw(&huge, sizes(u32::MAX, u32::MAX, 65_535, 65_535)).is_none());
        let _ = draw(&run(0, 0, 1), sizes(u32::MAX, 1, 1, 1));
    }

    #[test]
    fn a_sliver_under_one_pixel_is_kept_when_it_rounds_to_a_pixel() {
        // 1x1 px image in 3 cells of 8 px: 8 px wide in the middle cell, and edge cells are bars.
        let d = draw(&run(1, 0, 1), sizes(3, 1, 3, 1)).unwrap();
        assert!(d.width >= 1 && d.height >= 1);
    }

    #[test]
    fn a_missing_grid_is_as_many_cells_as_the_image_needs() {
        assert_eq!(default_grid((0, 0), (20, 33), (8, 16)), (3, 3));
        assert_eq!(default_grid((5, 0), (20, 33), (8, 16)), (5, 3));
    }
}
