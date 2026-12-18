//! Frame reduction: how many pixels of a small rectangle changed, and when a change counts as
//! visible. Operates on plain BGRA byte buffers so it runs, and is tested, without a display or
//! any permission.

/// A rectangle in frame pixels (origin top left).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
}

/// A borrowed BGRA frame (4 bytes per pixel, `stride` bytes per row).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) stride: usize,
}

/// One reduced frame: its capture timestamp (nanoseconds, host clock) and changed pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) pts_ns: u64,
    pub(crate) changed: usize,
}

impl Frame<'_> {
    /// Whether the buffer really holds `height` rows of `width` pixels.
    pub(crate) fn is_consistent(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.stride >= self.width * 4
            && self.data.len() >= self.stride * (self.height - 1) + self.width * 4
    }

    fn row(&self, y: usize, x: usize, w: usize) -> &[u8] {
        let start = y * self.stride + x * 4;
        &self.data[start..start + w * 4]
    }
}

/// Whether two BGRA pixels differ by more than `threshold` (sum of the B, G and R differences;
/// alpha is ignored).
fn differs(a: &[u8; 4], b: &[u8; 4], threshold: u16) -> bool {
    let sum: u16 = (0..3).map(|i| u16::from(a[i].abs_diff(b[i]))).sum();
    sum > threshold
}

impl Rect {
    /// Whether `inner` lies wholly inside this rectangle (both must be non-empty).
    pub(crate) fn contains(&self, inner: &Rect) -> bool {
        self.w > 0
            && self.h > 0
            && inner.w > 0
            && inner.h > 0
            && inner.x >= self.x
            && inner.y >= self.y
            && inner.x + inner.w <= self.x + self.w
            && inner.y + inner.h <= self.y + self.h
    }

    pub(crate) fn fits(&self, width: usize, height: usize) -> bool {
        self.w > 0 && self.h > 0 && self.x + self.w <= width && self.y + self.h <= height
    }

    /// This rectangle grown by `margin` on every side and clipped to a `width` x `height` frame.
    pub(crate) fn grown(&self, margin: usize, width: usize, height: usize) -> Rect {
        let x = self.x.saturating_sub(margin);
        let y = self.y.saturating_sub(margin);
        Rect {
            x,
            y,
            w: (self.x + self.w + margin).min(width).saturating_sub(x),
            h: (self.y + self.h + margin).min(height).saturating_sub(y),
        }
    }
}

/// Where the typing pane's pixels can be: everything left of the output-load pane's dense moving
/// block (`flood`, from `Movement::dense_edge`; the load pane is to the right of the typing pane
/// over the full height, checked on the layout), minus `guard` pixels. This is a
/// measurement, not a proof: a column the load program never writes, or padding, does not move
/// and is not seen. `None` when nothing is left.
pub(crate) fn typing_area(
    flood: &Rect,
    guard: usize,
    frame_width: usize,
    frame_height: usize,
) -> Option<Rect> {
    let w = flood.x.checked_sub(guard)?.min(frame_width);
    (w > 0 && frame_height > 0).then_some(Rect {
        x: 0,
        y: 0,
        w,
        h: frame_height,
    })
}

const MOVING_LOOK_NOTE: &str = "look at the window before the probe";

/// A column counts as part of the moving output only when at least this percent of the window's
/// height changed in it (an animated indicator or badge touches only a few pixels per column)...
const DENSE_MIN_PCT_OF_HEIGHT: usize = 8;
/// ... and at least this percent of the busiest column's count (the load pane's text columns).
const DENSE_MIN_PCT_OF_MAX: usize = 30;
/// Dense columns closer together than this fraction of the window width (1/N) are one block: the
/// glyph shapes leave some columns unchanged between the ones that change.
const BLOCK_GAP_DIVISOR: usize = 8;

/// Which pixels changed across a series of frames, kept as a per-column count so a dense moving
/// block (the output-load pane) can be told from a few animated pixels elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Movement {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// For each pixel column, how many pixels changed in at least one consecutive pair.
    pub(crate) columns: Vec<usize>,
    /// The bounding box of every changed pixel (the outermost one: sensitive to a single badge).
    pub(crate) hull: Option<Rect>,
    /// Every pixel that changed in at least one pair (`width * height`, row by row; one frame's
    /// worth, so bounded by the window size).
    moved: Vec<bool>,
}

/// What changed between consecutive frames of `frames` (all the same size). `None` with fewer
/// than two frames or mixed sizes.
pub(crate) fn movement(frames: &[Frame], threshold: u16) -> Option<Movement> {
    let first = frames.first()?;
    if frames.len() < 2
        || frames
            .iter()
            .any(|f| (f.width, f.height) != (first.width, first.height) || !f.is_consistent())
    {
        return None;
    }
    let (width, height) = (first.width, first.height);
    let mut seen = vec![false; width * height];
    for pair in frames.windows(2) {
        for y in 0..height {
            let (a, b) = (pair[0].row(y, 0, width), pair[1].row(y, 0, width));
            for (x, (pa, pb)) in a
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b.as_chunks::<4>().0)
                .enumerate()
            {
                if differs(pa, pb, threshold) {
                    seen[y * width + x] = true;
                }
            }
        }
    }
    let mut columns = vec![0usize; width];
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..height {
        for x in 0..width {
            if seen[y * width + x] {
                columns[x] += 1;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    let hull = (x0 != usize::MAX).then(|| Rect {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    });
    Some(Movement {
        width,
        height,
        columns,
        hull,
        moved: seen,
    })
}

impl Movement {
    /// The count a column needs to be "dense", or `None` when no column reaches the floor.
    fn dense_threshold(&self) -> Option<usize> {
        let floor = (self.height * DENSE_MIN_PCT_OF_HEIGHT / 100).max(1);
        let max = *self.columns.iter().max()?;
        (max >= floor).then(|| floor.max(max * DENSE_MIN_PCT_OF_MAX / 100))
    }

    /// The left edge of the moving block on the right: the left-most dense column of the
    /// right-most block of dense columns (gaps up to `width / BLOCK_GAP_DIVISOR` stay in the
    /// block). Sparse changes (an indicator, a thin band) never count and a lone dense column
    /// far to the left is a different block. `None` when no column is dense.
    pub(crate) fn dense_edge(&self) -> Option<usize> {
        let threshold = self.dense_threshold()?;
        let max_gap = (self.width / BLOCK_GAP_DIVISOR).max(1);
        let mut dense = (0..self.width)
            .rev()
            .filter(|&x| self.columns[x] >= threshold);
        let mut edge = dense.next()?;
        for x in dense {
            if edge - x > max_gap {
                break;
            }
            edge = x;
        }
        Some(edge)
    }

    /// How many pixels moved during the look inside `rect` (clipped to the frame), and the box
    /// around them.
    pub(crate) fn moved_in(&self, rect: &Rect) -> (usize, Option<Rect>) {
        let (mut count, mut x0, mut y0, mut x1, mut y1) = (0, usize::MAX, usize::MAX, 0, 0);
        for y in rect.y..(rect.y + rect.h).min(self.height) {
            for x in rect.x..(rect.x + rect.w).min(self.width) {
                if self.moved[y * self.width + x] {
                    count += 1;
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        let bounds = (count > 0).then(|| Rect {
            x: x0,
            y: y0,
            w: x1 - x0 + 1,
            h: y1 - y0 + 1,
        });
        (count, bounds)
    }

    /// The reason to refuse a learned glyph region (margin included) that holds any pixel that
    /// moved during the look (something animated there would bias the trials), numbers only; `None`
    /// when it is quiet.
    pub(crate) fn region_unquiet(&self, region: &Rect) -> Option<String> {
        if !region.fits(self.width, self.height) {
            return Some(format!(
                "the glyph region {}x{} at {},{} does not fit the {}x{} px frame of the look; the moved-pixel check cannot be made",
                region.w, region.h, region.x, region.y, self.width, self.height
            ));
        }
        match self.moved_in(region) {
            (0, _) => None,
            (count, bounds) => Some(format!(
                "{count} pixel(s) moved during the {MOVING_LOOK_NOTE} inside the glyph region {}x{} at {},{} (they span {}); an animation there would bias the trials",
                region.w,
                region.h,
                region.x,
                region.y,
                bounds.map_or("none".to_string(), |b| format!(
                    "{}x{} at {},{}",
                    b.w, b.h, b.x, b.y
                ))
            )),
        }
    }

    /// Changed columns left of `x`, with how many there are and the highest per-column count:
    /// the sparse changes (an indicator) that did not count as the moving block.
    pub(crate) fn sparse_left_of(&self, x: usize) -> (usize, usize) {
        let left = &self.columns[..x.min(self.width)];
        (
            left.iter().filter(|&&c| c > 0).count(),
            left.iter().copied().max().unwrap_or(0),
        )
    }

    /// Everything a failed run needs to see: sizes, hull, thresholds, the dense edge and the
    /// per-column counts at nine sample columns across the window.
    pub(crate) fn describe(&self) -> String {
        let hull = self.hull.map_or("none".to_string(), |h| {
            format!("{}x{} at {},{}", h.w, h.h, h.x, h.y)
        });
        let edge = self.dense_edge();
        let threshold = self.dense_threshold();
        let samples: Vec<String> = (0..=8)
            .map(|i| {
                let x = (self.width.saturating_sub(1) * i / 8).min(self.width.saturating_sub(1));
                format!("x{x}={}", self.columns.get(x).copied().unwrap_or(0))
            })
            .collect();
        let sparse = edge.map(|e| self.sparse_left_of(e));
        format!(
            "window {}x{} px; changed-pixel hull {hull}; dense-column threshold {} (of the {} px height; floor {}%, {}% of the busiest column {}); dense edge x {}; changed columns left of the edge that did not count as the block {}; changed pixels per column at {}",
            self.width,
            self.height,
            threshold.map_or("none".to_string(), |t| t.to_string()),
            self.height,
            DENSE_MIN_PCT_OF_HEIGHT,
            DENSE_MIN_PCT_OF_MAX,
            self.columns.iter().max().copied().unwrap_or(0),
            edge.map_or("none".to_string(), |e| e.to_string()),
            sparse.map_or("n/a".to_string(), |(n, m)| format!(
                "{n} (at most {m} px each)"
            )),
            samples.join(" ")
        )
    }
}

/// The bounding box of every pixel that changes between consecutive frames of `frames`.
#[cfg(test)]
pub(crate) fn union_bounds(frames: &[Frame], threshold: u16) -> Option<Rect> {
    movement(frames, threshold)?.hull
}

/// The reason to refuse when the probe's frames are not exactly the size of the frames of the
/// look at the moving output (the typing area and the moved-pixel mask belong to those): any
/// other size, larger or smaller, means the window changed. Numbers only; `None` when equal.
pub(crate) fn probe_size_refusal(
    look: (usize, usize),
    before: (usize, usize),
    after: (usize, usize),
) -> Option<String> {
    (before != look || after != look).then(|| {
        format!(
            "window changed size between the look and the probe: the look was {}x{} px, the probe's frames were {}x{} and {}x{}; run again without touching the window",
            look.0, look.1, before.0, before.1, after.0, after.1
        )
    })
}

/// Whether a glyph's region is no wider than `max_cells` terminal cells plus `margin` on each
/// side. A cell is `area_width / cols` (an upper bound on its width, since the area also holds
/// the window's chrome), so a box stretching toward the output-load pane is caught.
pub(crate) fn glyph_width_ok(
    region_w: usize,
    area_width: usize,
    cols: u64,
    max_cells: usize,
    margin: usize,
) -> bool {
    let cell = area_width / usize::try_from(cols.max(1)).unwrap_or(1);
    region_w <= max_cells * cell + 2 * margin
}

/// The pixels of `rect` copied into a packed buffer (`rect.w * 4` bytes per row), or `None` when
/// the frame is inconsistent or the rectangle does not fit.
pub(crate) fn extract_region(frame: &Frame, rect: &Rect) -> Option<Vec<u8>> {
    if !frame.is_consistent() || !rect.fits(frame.width, frame.height) {
        return None;
    }
    let mut out = Vec::with_capacity(rect.w * rect.h * 4);
    for y in rect.y..rect.y + rect.h {
        out.extend_from_slice(frame.row(y, rect.x, rect.w));
    }
    Some(out)
}

/// Pixels of `rect` in `frame` that differ from the packed `reference` (as `extract_region`
/// returned it). `None` when the inputs do not describe the same rectangle.
pub(crate) fn changed_pixels(
    reference: &[u8],
    frame: &Frame,
    rect: &Rect,
    threshold: u16,
) -> Option<usize> {
    if !frame.is_consistent()
        || !rect.fits(frame.width, frame.height)
        || reference.len() != rect.w * rect.h * 4
    {
        return None;
    }
    let mut changed = 0;
    for (n, y) in (rect.y..rect.y + rect.h).enumerate() {
        let now = frame.row(y, rect.x, rect.w);
        let before = &reference[n * rect.w * 4..(n + 1) * rect.w * 4];
        changed += now
            .as_chunks::<4>()
            .0
            .iter()
            .zip(before.as_chunks::<4>().0)
            .filter(|(a, b)| differs(a, b, threshold))
            .count();
    }
    Some(changed)
}

/// The bounding box of every pixel that differs between two frames of the same size, or `None`
/// when they differ in size or nothing changed. Used once, to find where the typed glyph lands.
#[cfg(test)]
pub(crate) fn change_bounds(before: &Frame, after: &Frame, threshold: u16) -> Option<Rect> {
    change_bounds_in(before, after, threshold, None)
}

/// `change_bounds` over the pixels inside `within` only (the whole frame when `None`); pixels
/// outside it are never looked at. `None` also when `within` does not fit the frame.
pub(crate) fn change_bounds_in(
    before: &Frame,
    after: &Frame,
    threshold: u16,
    within: Option<&Rect>,
) -> Option<Rect> {
    if !before.is_consistent()
        || !after.is_consistent()
        || (before.width, before.height) != (after.width, after.height)
    {
        return None;
    }
    let area = within.copied().unwrap_or(Rect {
        x: 0,
        y: 0,
        w: before.width,
        h: before.height,
    });
    if !area.fits(before.width, before.height) {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in area.y..area.y + area.h {
        let (a, b) = (before.row(y, area.x, area.w), after.row(y, area.x, area.w));
        for (i, (pa, pb)) in a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .enumerate()
        {
            if differs(pa, pb, threshold) {
                let x = area.x + i;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    (x0 != usize::MAX).then(|| Rect {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    })
}

/// The first sample at or after `after_ns` whose region changed by at least `min_changed`
/// pixels: that frame is the first one that shows the glyph.
pub(crate) fn first_visible(
    samples: &[Sample],
    after_ns: u64,
    min_changed: usize,
) -> Option<&Sample> {
    samples
        .iter()
        .find(|s| s.pts_ns >= after_ns && s.changed >= min_changed)
}

/// Whether any sample before `before_ns` already shows a change: the region was not quiet when
/// the key was posted (blink, output, a late frame of the previous trial), so the trial is void.
pub(crate) fn changed_before(samples: &[Sample], before_ns: u64, min_changed: usize) -> bool {
    samples
        .iter()
        .any(|s| s.pts_ns < before_ns && s.changed >= min_changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 20;
    const H: usize = 10;

    fn blank(stride: usize) -> Vec<u8> {
        vec![0; stride * H]
    }

    fn put(buf: &mut [u8], stride: usize, x: usize, y: usize, bgr: [u8; 3]) {
        let at = y * stride + x * 4;
        buf[at..at + 3].copy_from_slice(&bgr);
        buf[at + 3] = 255;
    }

    fn frame(data: &[u8], stride: usize) -> Frame<'_> {
        Frame {
            data,
            width: W,
            height: H,
            stride,
        }
    }

    #[test]
    fn counts_only_pixels_that_changed_inside_the_region() {
        let stride = W * 4 + 8; // padded rows, as a capture buffer is
        let base = blank(stride);
        let rect = Rect {
            x: 4,
            y: 2,
            w: 6,
            h: 4,
        };
        let reference = extract_region(&frame(&base, stride), &rect).expect("region");
        let mut now = base.clone();
        put(&mut now, stride, 5, 3, [200, 200, 200]);
        put(&mut now, stride, 6, 3, [200, 200, 200]);
        put(&mut now, stride, 15, 8, [255, 255, 255]); // outside the region
        let f = frame(&now, stride);
        assert_eq!(changed_pixels(&reference, &f, &rect, 48), Some(2));
    }

    #[test]
    fn small_differences_stay_under_the_threshold() {
        let base = blank(W * 4);
        let rect = Rect {
            x: 0,
            y: 0,
            w: W,
            h: H,
        };
        let reference = extract_region(&frame(&base, W * 4), &rect).expect("region");
        let mut now = base.clone();
        put(&mut now, W * 4, 1, 1, [10, 10, 10]); // 30 total: noise
        put(&mut now, W * 4, 2, 2, [40, 40, 40]); // 120 total: ink
        let f = frame(&now, W * 4);
        assert_eq!(changed_pixels(&reference, &f, &rect, 48), Some(1));
        assert_eq!(changed_pixels(&reference, &f, &rect, 200), Some(0));
    }

    #[test]
    fn rejects_mismatched_inputs_instead_of_guessing() {
        let base = blank(W * 4);
        let f = frame(&base, W * 4);
        let rect = Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        };
        assert_eq!(changed_pixels(&[0; 8], &f, &rect, 48), None);
        let outside = Rect {
            x: W - 2,
            y: 0,
            w: 4,
            h: 4,
        };
        assert!(extract_region(&f, &outside).is_none());
        let short = Frame {
            data: &base[..10],
            ..f
        };
        assert!(!short.is_consistent());
        assert!(extract_region(&short, &rect).is_none());
    }

    #[test]
    fn bounds_cover_exactly_the_changed_pixels() {
        let a = blank(W * 4);
        let mut b = a.clone();
        put(&mut b, W * 4, 3, 2, [255, 255, 255]);
        put(&mut b, W * 4, 7, 5, [255, 255, 255]);
        let bounds = change_bounds(&frame(&a, W * 4), &frame(&b, W * 4), 48).expect("bounds");
        assert_eq!(
            bounds,
            Rect {
                x: 3,
                y: 2,
                w: 5,
                h: 4
            }
        );
        assert!(change_bounds(&frame(&a, W * 4), &frame(&a, W * 4), 48).is_none());
        let other = Frame {
            width: W - 1,
            ..frame(&a, W * 4)
        };
        assert!(change_bounds(&frame(&a, W * 4), &other, 48).is_none());
    }

    #[test]
    fn grown_rectangles_are_clipped_to_the_frame() {
        let r = Rect {
            x: 1,
            y: 1,
            w: 3,
            h: 3,
        };
        assert_eq!(
            r.grown(4, W, H),
            Rect {
                x: 0,
                y: 0,
                w: 8,
                h: 8
            }
        );
        let edge = Rect {
            x: W - 2,
            y: H - 2,
            w: 2,
            h: 2,
        };
        let g = edge.grown(4, W, H);
        assert_eq!((g.x + g.w, g.y + g.h), (W, H));
    }

    #[test]
    fn first_visible_skips_frames_before_the_post_and_quiet_frames() {
        let s = |pts_ns, changed| Sample { pts_ns, changed };
        let samples = [s(10, 99), s(20, 0), s(30, 3), s(40, 50)];
        assert_eq!(first_visible(&samples, 15, 12).map(|x| x.pts_ns), Some(40));
        assert_eq!(first_visible(&samples, 15, 3).map(|x| x.pts_ns), Some(30));
        assert!(first_visible(&samples, 41, 1).is_none());
        assert!(changed_before(&samples, 15, 12));
        assert!(!changed_before(&samples, 10, 12));
        assert!(!changed_before(&samples[1..], 25, 1));
    }

    #[test]
    fn bounds_can_be_limited_to_an_area_and_ignore_changes_outside_it() {
        const W: usize = 8;
        let a = vec![0u8; W * 4 * 4];
        let mut b = a.clone();
        // A change at (1, 1) inside the left half and a scrolling one at (6, 2) in the right half.
        for (x, y) in [(1, 1), (6, 2)] {
            b[(y * W + x) * 4..(y * W + x) * 4 + 3].fill(255);
        }
        let fa = Frame {
            data: &a,
            width: W,
            height: 4,
            stride: W * 4,
        };
        let fb = Frame {
            data: &b,
            width: W,
            height: 4,
            stride: W * 4,
        };
        let whole = change_bounds_in(&fa, &fb, 48, None).expect("whole");
        assert_eq!((whole.x, whole.w), (1, 6));
        let left = Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        };
        let inside = change_bounds_in(&fa, &fb, 48, Some(&left)).expect("left");
        assert_eq!(
            inside,
            Rect {
                x: 1,
                y: 1,
                w: 1,
                h: 1
            }
        );
        let quiet = Rect {
            x: 3,
            y: 0,
            w: 2,
            h: 4,
        };
        assert!(change_bounds_in(&fa, &fb, 48, Some(&quiet)).is_none());
        let outside = Rect {
            x: 6,
            y: 0,
            w: 4,
            h: 4,
        };
        assert!(
            change_bounds_in(&fa, &fb, 48, Some(&outside)).is_none(),
            "does not fit"
        );
    }

    #[test]
    fn containment_is_strict_about_every_edge() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        assert!(area.contains(&Rect {
            x: 10,
            y: 10,
            w: 20,
            h: 20
        }));
        assert!(area.contains(&Rect {
            x: 0,
            y: 0,
            w: 100,
            h: 50
        }));
        assert!(
            !area.contains(&Rect {
                x: 90,
                y: 10,
                w: 20,
                h: 20
            }),
            "past the right edge"
        );
        assert!(
            !area.contains(&Rect {
                x: 10,
                y: 40,
                w: 20,
                h: 20
            }),
            "past the bottom"
        );
        assert!(
            !area.contains(&Rect {
                x: 10,
                y: 10,
                w: 0,
                h: 5
            }),
            "empty"
        );
        assert!(
            !Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 5
            }
            .contains(&Rect {
                x: 0,
                y: 0,
                w: 1,
                h: 1
            })
        );
    }

    #[test]
    fn the_typing_area_ends_before_the_flood_with_a_guard() {
        let flood = Rect {
            x: 800,
            y: 40,
            w: 700,
            h: 900,
        };
        let area = typing_area(&flood, 16, 1600, 1000).expect("area");
        assert_eq!(
            area,
            Rect {
                x: 0,
                y: 0,
                w: 784,
                h: 1000
            }
        );
        assert!(
            !area.contains(&Rect {
                x: 780,
                y: 100,
                w: 10,
                h: 10
            }),
            "reaches the flood guard"
        );
        assert!(
            typing_area(
                &Rect {
                    x: 10,
                    y: 0,
                    w: 5,
                    h: 5
                },
                16,
                1600,
                1000
            )
            .is_none()
        );
        assert_eq!(typing_area(&flood, 0, 500, 1000).map(|r| r.w), Some(500));
    }

    /// A flood-like series: column 0 holds a digit that changes in every frame, column 3 a slow
    /// digit that changes only in the last frame, the rest stays blank.
    fn flood_frames(width: usize) -> Vec<Vec<u8>> {
        (0..6)
            .map(|n: usize| {
                let mut f = vec![0u8; width * 4 * 2];
                let ink = |f: &mut Vec<u8>, x: usize, v: u8| f[x * 4..x * 4 + 3].fill(v);
                ink(&mut f, 0, if n.is_multiple_of(2) { 255 } else { 90 });
                ink(&mut f, 3, if n == 5 { 255 } else { 0 });
                f
            })
            .collect()
    }

    #[test]
    fn the_union_of_many_frames_reaches_the_flood_panes_first_column() {
        const W: usize = 8;
        let data = flood_frames(W);
        let frames: Vec<Frame> = data
            .iter()
            .map(|d| Frame {
                data: d,
                width: W,
                height: 2,
                stride: W * 4,
            })
            .collect();
        // One pair sees only column 0 (the slow column has not moved yet).
        let one = change_bounds_in(&frames[0], &frames[1], 48, None).expect("pair");
        assert_eq!((one.x, one.w), (0, 1));
        // The series reaches the slow column too, and still starts at column 0.
        let all = union_bounds(&frames, 48).expect("union");
        assert_eq!((all.x, all.w), (0, 4));
        // Set into the window, the typing area stops before the flood's first column.
        let flood = Rect {
            x: 800 + all.x,
            y: 0,
            w: all.w,
            h: 2,
        };
        assert_eq!(typing_area(&flood, 16, 1600, 1000).map(|a| a.w), Some(784));
        assert!(union_bounds(&frames[..1], 48).is_none());
    }

    #[test]
    fn a_glyph_region_stretching_toward_the_flood_is_refused() {
        // 400 px of area over 40 columns is 10 px a cell: three cells plus margins is 46 px.
        assert!(glyph_width_ok(30, 400, 40, 3, 8));
        assert!(glyph_width_ok(46, 400, 40, 3, 8));
        assert!(!glyph_width_ok(47, 400, 40, 3, 8));
        assert!(
            !glyph_width_ok(380, 400, 40, 3, 8),
            "reaches digits next to the flood"
        );
        assert!(
            glyph_width_ok(10, 400, 0, 3, 8),
            "zero columns do not divide by zero"
        );
    }

    const FW: usize = 200;
    const FH: usize = 100;

    /// Six frames of a 200x100 window. `paint(frame_index, x, y)` says whether a pixel is lit.
    fn series(paint: impl Fn(usize, usize, usize) -> bool) -> Vec<Vec<u8>> {
        (0..6)
            .map(|n: usize| {
                let mut f = vec![0u8; FW * FH * 4];
                for y in 0..FH {
                    for x in 0..FW {
                        if paint(n, x, y) {
                            f[(y * FW + x) * 4..(y * FW + x) * 4 + 3].fill(255);
                        }
                    }
                }
                f
            })
            .collect()
    }

    fn movement_of(data: &[Vec<u8>]) -> Movement {
        let frames: Vec<Frame> = data
            .iter()
            .map(|d| Frame {
                data: d,
                width: FW,
                height: FH,
                stride: FW * 4,
            })
            .collect();
        movement(&frames, 48).expect("movement")
    }

    /// The load pane: a changing column at x=120 (the per-line digit), a static gap (the word
    /// `line`), then changing counter columns 130..135, on every row, flipping every frame.
    fn flood(n: usize, x: usize, _y: usize) -> bool {
        (x == 120 || (130..135).contains(&x)) && n.is_multiple_of(2)
    }

    /// A small animated indicator far left and a thin strip along the top edge.
    fn indicator(n: usize, x: usize, y: usize) -> bool {
        n.is_multiple_of(2) && ((x < 4 && y < 4) || y < 3)
    }

    fn area_of(m: &Movement) -> Option<Rect> {
        let edge = m.dense_edge()?;
        let moving = Rect {
            x: edge,
            y: 0,
            w: m.width - edge,
            h: m.height,
        };
        typing_area(&moving, 16, m.width, m.height)
    }

    #[test]
    fn a_dense_flood_on_the_right_gives_its_edge_and_a_typing_area() {
        let m = movement_of(&series(flood));
        assert_eq!(
            m.dense_edge(),
            Some(120),
            "the static gap between its columns does not split it"
        );
        assert_eq!(
            area_of(&m),
            Some(Rect {
                x: 0,
                y: 0,
                w: 104,
                h: FH
            })
        );
    }

    #[test]
    fn a_pane_whose_every_column_changes_is_dense_from_its_first_column() {
        let all = |n: usize, x: usize, _y: usize| x >= 100 && n.is_multiple_of(2);
        let m = movement_of(&series(all));
        assert_eq!(m.dense_edge(), Some(100));
        assert_eq!(m.columns[100], FH);
        assert_eq!(m.columns[199], FH);
        assert_eq!(
            area_of(&m),
            Some(Rect {
                x: 0,
                y: 0,
                w: 84,
                h: FH
            })
        );
        // An indicator on top of it still leaves the edge where it was.
        let both = movement_of(&series(|n, x, y| all(n, x, y) || indicator(n, x, y)));
        assert_eq!(both.dense_edge(), Some(100));
    }

    #[test]
    fn an_animated_indicator_far_left_and_top_does_not_move_the_edge() {
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || indicator(n, x, y)));
        let hull = m.hull.expect("hull");
        assert_eq!(
            (hull.x, hull.y),
            (0, 0),
            "the outermost changed pixel is at the corner"
        );
        // The old rule (outermost pixel) would leave no room; the dense edge still does.
        let old = typing_area(&hull, 16, m.width, m.height);
        assert!(old.is_none());
        assert_eq!(m.dense_edge(), Some(120));
        assert_eq!(
            area_of(&m),
            Some(Rect {
                x: 0,
                y: 0,
                w: 104,
                h: FH
            })
        );
        let (columns, most) = m.sparse_left_of(120);
        assert!(columns >= 4 && most < 15, "{columns} {most}");
    }

    #[test]
    fn a_wide_sparse_band_is_not_mistaken_for_the_flood() {
        let band = |n: usize, x: usize, y: usize| {
            n.is_multiple_of(2) && (20..100).contains(&x) && (40..45).contains(&y)
        };
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || band(n, x, y)));
        assert_eq!(m.dense_edge(), Some(120));
        // The band alone is not a flood.
        let only = movement_of(&series(band));
        assert_eq!(only.dense_edge(), None);
    }

    #[test]
    fn a_lone_dense_column_far_left_is_a_different_block() {
        let rule = |n: usize, x: usize, _y: usize| n.is_multiple_of(2) && x == 3;
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || rule(n, x, y)));
        assert_eq!(
            m.dense_edge(),
            Some(120),
            "3 is 117 px (more than width/8) from the block"
        );
    }

    #[test]
    fn without_a_flood_there_is_nothing_to_find() {
        assert_eq!(movement_of(&series(indicator)).dense_edge(), None);
        let quiet = movement_of(&series(|_, _, _| false));
        assert_eq!((quiet.hull, quiet.dense_edge()), (None, None));
        assert!(area_of(&quiet).is_none());
    }

    #[test]
    fn a_failure_message_carries_the_numbers() {
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || indicator(n, x, y)));
        let text = m.describe();
        for want in [
            "window 200x100 px",
            "hull 200x100 at 0,0",
            "dense edge x 120",
            "x0=",
            "x199=",
        ] {
            assert!(text.contains(want), "{want} in {text}");
        }
        assert!(
            movement_of(&series(|_, _, _| false))
                .describe()
                .contains("dense edge x none")
        );
    }

    #[test]
    fn mixed_or_single_frames_give_no_movement() {
        let data = series(flood);
        let one = [Frame {
            data: &data[0],
            width: FW,
            height: FH,
            stride: FW * 4,
        }];
        assert!(movement(&one, 48).is_none());
        let small = vec![0u8; 10 * 10 * 4];
        let mixed = [
            Frame {
                data: &data[0],
                width: FW,
                height: FH,
                stride: FW * 4,
            },
            Frame {
                data: &small,
                width: 10,
                height: 10,
                stride: 40,
            },
        ];
        assert!(movement(&mixed, 48).is_none());
    }

    #[test]
    fn an_indicator_pixel_inside_the_glyph_region_refuses_the_run() {
        // Something animates at x 40..44, y 50..54 (every other frame) next to the flood.
        let dot = |n: usize, x: usize, y: usize| {
            n.is_multiple_of(2) && (40..44).contains(&x) && (50..54).contains(&y)
        };
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || dot(n, x, y)));
        assert_eq!(
            m.dense_edge(),
            Some(120),
            "the indicator is too sparse to be the flood"
        );
        // A region on top of it is refused, with the count and where.
        let on_it = Rect {
            x: 30,
            y: 40,
            w: 20,
            h: 20,
        };
        let why = m.region_unquiet(&on_it).expect("refused");
        assert!(
            why.contains("16 pixel(s)") && why.contains("4x4 at 40,50"),
            "{why}"
        );
        // A region elsewhere in the typing area is accepted, and so is one that only touches
        // the neighbourhood without covering a moving pixel.
        assert!(
            m.region_unquiet(&Rect {
                x: 60,
                y: 40,
                w: 20,
                h: 20
            })
            .is_none()
        );
        assert!(
            m.region_unquiet(&Rect {
                x: 44,
                y: 54,
                w: 10,
                h: 10
            })
            .is_none()
        );
        // The flood's own pixels are not in the typing region, but the check would see them.
        assert!(
            m.region_unquiet(&Rect {
                x: 110,
                y: 0,
                w: 20,
                h: 20
            })
            .is_some()
        );
        assert_eq!(
            m.moved_in(&Rect {
                x: 0,
                y: 0,
                w: 5,
                h: 5
            }),
            (0, None)
        );
    }

    #[test]
    fn the_busiest_column_bar_and_the_block_gap_decide_the_edge() {
        // The block is columns 100..104 changing on every row; a second set of four columns at
        // `x0` changes on the top `rows` rows only.
        let with = |x0: usize, rows: usize| {
            move |n: usize, x: usize, y: usize| {
                n.is_multiple_of(2)
                    && ((100..104).contains(&x) || ((x0..x0 + 4).contains(&x) && y < rows))
            }
        };
        // 40% of the busiest column, close by (within width/8 = 25 px): part of the block.
        assert_eq!(movement_of(&series(with(90, 40))).dense_edge(), Some(90));
        // 20% is under the 30% bar: not part of it, however close.
        assert_eq!(movement_of(&series(with(90, 20))).dense_edge(), Some(100));
        // 40% but 40 px away (more than width/8): a different block.
        assert_eq!(movement_of(&series(with(56, 40))).dense_edge(), Some(100));
        // Exactly width/8 (25) apart stays one block; 26 does not.
        let gap = |g: usize| {
            move |n: usize, x: usize, _y: usize| n.is_multiple_of(2) && (x == 100 || x == 100 - g)
        };
        assert_eq!(movement_of(&series(gap(25))).dense_edge(), Some(75));
        assert_eq!(movement_of(&series(gap(26))).dense_edge(), Some(100));
    }

    #[test]
    fn a_region_stretching_toward_the_flood_is_too_wide_for_three_cells() {
        // A glyph box learned from the typing area's left edge up to the flood is far wider
        // than three cells of a 40-column pane.
        let area_w = 104;
        assert!(!glyph_width_ok(100, area_w, 40, 3, 8));
        assert!(glyph_width_ok(22, area_w, 40, 3, 8));
        assert!(!glyph_width_ok(23, area_w, 40, 3, 8));
    }

    #[test]
    fn a_dense_block_far_right_of_the_flood_is_found_as_the_edge_and_leaves_the_flood_in_the_area()
    {
        // A second dense block at x 190..199 sits far (> width/8) from the flood at 120..135: the
        // edge is the right-most block's, so the typing area would wrongly include the flood. The
        // 3-cell width check and the moved-pixel check are what refuse such a run.
        let far = |n: usize, x: usize, _y: usize| n.is_multiple_of(2) && (190..200).contains(&x);
        let m = movement_of(&series(|n, x, y| flood(n, x, y) || far(n, x, y)));
        assert_eq!(m.dense_edge(), Some(190));
        let wide = Rect {
            x: 0,
            y: 10,
            w: 150,
            h: 10,
        };
        assert!(
            m.region_unquiet(&wide).is_some(),
            "the flood's moving pixels are inside it"
        );
        assert!(!glyph_width_ok(wide.w, 174, 40, 3, 8));
    }

    #[test]
    fn the_probe_frame_must_be_exactly_the_size_of_the_look() {
        let look = (200, 100);
        assert_eq!(probe_size_refusal(look, look, look), None);
        let larger = probe_size_refusal(look, (240, 100), (240, 100)).expect("larger");
        assert!(
            larger.contains("200x100") && larger.contains("240x100"),
            "{larger}"
        );
        assert!(
            probe_size_refusal(look, (180, 100), (180, 100)).is_some(),
            "smaller"
        );
        assert!(
            probe_size_refusal(look, look, (200, 120)).is_some(),
            "changed during the probe"
        );
    }

    #[test]
    fn a_region_that_does_not_fit_the_mask_is_refused_not_clipped() {
        let m = movement_of(&series(flood));
        assert!(
            m.region_unquiet(&Rect {
                x: 40,
                y: 40,
                w: 20,
                h: 20
            })
            .is_none()
        );
        for outside in [
            Rect {
                x: 190,
                y: 0,
                w: 20,
                h: 10,
            },
            Rect {
                x: 0,
                y: 95,
                w: 10,
                h: 10,
            },
            Rect {
                x: 300,
                y: 0,
                w: 5,
                h: 5,
            },
        ] {
            let why = m.region_unquiet(&outside).expect("refused");
            assert!(
                why.contains("200x100") && why.contains("does not fit"),
                "{why}"
            );
        }
    }
}
