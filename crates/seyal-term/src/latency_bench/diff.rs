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

/// Where the typing pane's pixels can be: everything left of the output-load pane's measured
/// moving pixels (`flood`, the union over many frames; the load pane is to the right of the
/// typing pane over the full height, checked on the layout), minus `guard` pixels. This is a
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

/// The bounding box of every pixel that changes between consecutive frames of `frames` (all the
/// same size): a long enough series shows slow columns too. `None` with fewer than two frames,
/// mixed sizes, or nothing changing.
pub(crate) fn union_bounds(frames: &[Frame], threshold: u16) -> Option<Rect> {
    let first = frames.first()?;
    if frames
        .iter()
        .any(|f| (f.width, f.height) != (first.width, first.height))
    {
        return None;
    }
    let mut union: Option<Rect> = None;
    for pair in frames.windows(2) {
        if let Some(bounds) = change_bounds_in(&pair[0], &pair[1], threshold, None) {
            union = Some(union.map_or(bounds, |u| hull(&u, &bounds)));
        }
    }
    union
}

fn hull(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        w: (a.x + a.w).max(b.x + b.w) - x,
        h: (a.y + a.h).max(b.y + b.h) - y,
    }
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
            .map(|n| {
                let mut f = vec![0u8; width * 4 * 2];
                let ink = |f: &mut Vec<u8>, x: usize, v: u8| f[x * 4..x * 4 + 3].fill(v);
                ink(&mut f, 0, if n % 2 == 0 { 255 } else { 90 });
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
}
