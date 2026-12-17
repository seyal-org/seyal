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
pub(crate) fn change_bounds(before: &Frame, after: &Frame, threshold: u16) -> Option<Rect> {
    if !before.is_consistent()
        || !after.is_consistent()
        || (before.width, before.height) != (after.width, after.height)
    {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..before.height {
        let (a, b) = (before.row(y, 0, before.width), after.row(y, 0, after.width));
        for (x, (pa, pb)) in a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .enumerate()
        {
            if differs(pa, pb, threshold) {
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
}
