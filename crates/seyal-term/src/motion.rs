//! Motion curves and the rect tween for chrome indicators (the selection lens and the focus
//! ring), as `docs/design/design-system.md` §6 defines them.
//!
//! Layout always snaps to its final state; only an indicator interpolates toward its new rect.
//! A tween is active for a bounded time and reports when it is done, so an idle window draws no
//! frames. When motion is not allowed a tween jumps to its target.

use std::time::{Duration, Instant};

use super::gpu::UiRect;

/// A timing curve: a CSS-style cubic Bézier from (0, 0) to (1, 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Curve {
    p1: (f32, f32),
    p2: (f32, f32),
}

impl Curve {
    /// Decelerating ease for hover, opacity and panel width (`fast`, `slow`).
    pub(crate) const EASE_OUT: Curve = Curve::new((0.22, 0.8), (0.24, 1.0));
    /// A slight overshoot that settles, for the lens, the rail and popovers (`mid`, `pop`).
    pub(crate) const SPRING: Curve = Curve::new((0.32, 1.28), (0.55, 1.0));

    pub(crate) const fn new(p1: (f32, f32), p2: (f32, f32)) -> Self {
        Self { p1, p2 }
    }

    /// The curve's value at time fraction `t` (clamped to 0..=1). The ends are exact.
    pub(crate) fn at(self, t: f32) -> f32 {
        if !t.is_finite() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let bezier = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        // Solve x(s) = t by bisection; x is monotonic because both x control points are in 0..=1.
        let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if bezier(self.p1.0, self.p2.0, mid) < t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bezier(self.p1.1, self.p2.1, 0.5 * (lo + hi))
    }
}

/// The design's durations.
pub(crate) const FAST: Duration = Duration::from_millis(160);
pub(crate) const MID: Duration = Duration::from_millis(300);
pub(crate) const POP: Duration = Duration::from_millis(240);
/// A dialog, sheet or palette drops in over 300 ms on the spring (the design's `drop`).
pub(crate) const DROP: Duration = Duration::from_millis(300);
/// A tooltip arrives over 140 ms (the design's `tipin`).
pub(crate) const TIP: Duration = Duration::from_millis(140);
/// The title-bar tab tray opens over 350 ms on the spring (`tin`).
pub(crate) const TRAY: Duration = Duration::from_millis(350);
/// Pane header controls fade and slide in over 160 ms.
pub(crate) const CONTROLS: Duration = Duration::from_millis(160);
/// The pane header's grab handle cross-fades with the program tile over 120 ms.
pub(crate) const HANDLE: Duration = Duration::from_millis(120);
/// An inbox entry slides out over 200 ms.
pub(crate) const SLIDE_OUT: Duration = Duration::from_millis(200);
/// A toast arrives over 500 ms on the spring (the design's `tst`).
pub(crate) const TOAST: Duration = Duration::from_millis(500);
/// A popover leaves in 120 ms (the design's `popout`).
pub(crate) const POPOUT: Duration = Duration::from_millis(120);
/// The tab and workspace swap: the incoming cards rise and fade in (the design's `swap`).
/// The menu, palette and dropdown lens follows the pointer in 150 ms (the design's `mlens`).
pub(crate) const MENU_LENS: Duration = Duration::from_millis(150);
/// A new pane grows and fades in over 420 ms on the spring (the design's `born`).
pub(crate) const BORN: Duration = Duration::from_millis(420);
pub(crate) const SWAP: Duration = Duration::from_millis(260);

/// Progress of the swap started at `started`, on the ease-out curve: 0 at the start (fully
/// transparent, fully offset), exactly 1 once `SWAP` has passed.
pub(crate) fn swap_progress(started: Instant, now: Instant) -> f32 {
    let t = now.saturating_duration_since(started).as_secs_f32() / SWAP.as_secs_f32();
    Curve::EASE_OUT.at(t)
}

/// A rect moving from where it is drawn now to a new target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RectTween {
    from: UiRect,
    to: UiRect,
    started: Instant,
    duration: Duration,
    curve: Curve,
}

impl RectTween {
    /// A tween at rest on `rect`.
    pub(crate) fn rest(rect: UiRect, now: Instant) -> Self {
        Self {
            from: rect,
            to: rect,
            started: now,
            duration: Duration::ZERO,
            curve: Curve::EASE_OUT,
        }
    }

    /// Move toward `to`, starting from the rect drawn at `now` so a retarget mid-flight never
    /// jumps. Without `motion` the tween is at rest on `to` immediately. The same target again is
    /// a no-op, so calling this every frame with an unchanged layout costs nothing.
    pub(crate) fn retarget(
        &mut self,
        to: UiRect,
        now: Instant,
        duration: Duration,
        curve: Curve,
        motion: bool,
    ) {
        if to == self.to {
            return;
        }
        if !motion || duration.is_zero() || !to.iter().all(|v| v.is_finite()) {
            *self = Self::rest(to, now);
            return;
        }
        *self = Self {
            from: self.at(now),
            to,
            started: now,
            duration,
            curve,
        };
    }

    /// The rect to draw at `now`.
    pub(crate) fn at(&self, now: Instant) -> UiRect {
        let p = self.progress(now);
        if p >= 1.0 && self.is_done(now) {
            return self.to;
        }
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * p)
    }

    /// Start the tween `elapsed` before `now` (a snapshot script's clock step).
    pub(crate) fn anchor(&mut self, now: Instant, elapsed: Duration) {
        self.started = now.checked_sub(elapsed).unwrap_or(self.started);
    }

    /// The target the tween settles on.
    pub(crate) fn target(&self) -> UiRect {
        self.to
    }

    /// True once the final frame can be drawn at rest; the caller stops requesting frames.
    pub(crate) fn is_done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= self.duration
    }

    /// When the tween ends, for scheduling the last frame; `None` when already at rest.
    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        (!self.is_done(now)).then(|| self.started + self.duration)
    }

    fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        let t =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        self.curve.at(t)
    }
}

/// Progress of the born grow started at `started`, on the spring curve.
pub(crate) fn born_progress(started: Instant, now: Instant) -> f32 {
    let t = now.saturating_duration_since(started).as_secs_f32() / BORN.as_secs_f32();
    Curve::SPRING.at(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_opacity_runs_from_zero_to_one_and_ends() {
        let t0 = Instant::now();
        assert_eq!(swap_progress(t0, t0), 0.0);
        assert_eq!(swap_progress(t0, t0 + SWAP), 1.0);
        assert_eq!(swap_progress(t0, t0 + SWAP * 3), 1.0);
        let mid = swap_progress(t0, t0 + SWAP / 2);
        assert!(mid > 0.5 && mid < 1.0, "ease-out: {mid}");
    }

    #[test]
    fn curves_are_exact_at_the_ends_and_clamp_outside() {
        for c in [Curve::EASE_OUT, Curve::SPRING] {
            assert_eq!(c.at(0.0), 0.0);
            assert_eq!(c.at(1.0), 1.0);
            assert_eq!(c.at(-1.0), 0.0);
            assert_eq!(c.at(2.0), 1.0);
            assert_eq!(c.at(f32::NAN), 0.0);
        }
    }

    #[test]
    fn ease_out_is_monotonic_and_front_loaded() {
        let c = Curve::EASE_OUT;
        let mut last = 0.0;
        for i in 1..=100 {
            let v = c.at(i as f32 / 100.0);
            assert!(v >= last - 1e-5, "monotonic at {i}: {v} < {last}");
            last = v;
        }
        assert!(c.at(0.25) > 0.5, "decelerates: {}", c.at(0.25));
    }

    #[test]
    fn spring_overshoots_then_settles() {
        let c = Curve::SPRING;
        let peak = (1..100).map(|i| c.at(i as f32 / 100.0)).fold(0.0, f32::max);
        assert!(peak > 1.01 && peak < 1.15, "slight overshoot: {peak}");
        assert!((c.at(0.99) - 1.0).abs() < 0.02);
    }

    #[test]
    fn tween_moves_to_target_and_reports_done() {
        let t0 = Instant::now();
        let mut t = RectTween::rest([0.0, 0.0, 10.0, 10.0], t0);
        assert_eq!(t.deadline(t0), None);
        t.retarget([100.0, 0.0, 10.0, 10.0], t0, MID, Curve::EASE_OUT, true);
        assert_eq!(t.deadline(t0), Some(t0 + MID));
        let mid = t.at(t0 + MID / 2)[0];
        assert!(mid > 50.0 && mid < 100.0, "{mid}");
        assert_eq!(t.at(t0 + MID), [100.0, 0.0, 10.0, 10.0]);
        assert!(t.is_done(t0 + MID));
        assert_eq!(t.deadline(t0 + MID), None);
    }

    #[test]
    fn retarget_mid_flight_starts_from_the_drawn_rect() {
        let t0 = Instant::now();
        let mut t = RectTween::rest([0.0; 4], t0);
        t.retarget([100.0, 0.0, 0.0, 0.0], t0, MID, Curve::EASE_OUT, true);
        let now = t0 + MID / 3;
        let drawn = t.at(now);
        t.retarget([0.0, 50.0, 0.0, 0.0], now, MID, Curve::EASE_OUT, true);
        assert_eq!(t.at(now), drawn, "no jump on retarget");
        assert_eq!(t.target(), [0.0, 50.0, 0.0, 0.0]);
    }

    #[test]
    fn without_motion_the_tween_snaps_and_never_schedules_frames() {
        let t0 = Instant::now();
        let mut t = RectTween::rest([0.0; 4], t0);
        t.retarget([5.0, 5.0, 5.0, 5.0], t0, MID, Curve::SPRING, false);
        assert_eq!(t.at(t0), [5.0; 4]);
        assert_eq!(t.deadline(t0), None);
    }

    #[test]
    fn same_target_is_a_no_op() {
        let t0 = Instant::now();
        let mut t = RectTween::rest([0.0; 4], t0);
        t.retarget([9.0; 4], t0, MID, Curve::EASE_OUT, true);
        let later = t0 + MID / 2;
        t.retarget([9.0; 4], later, MID, Curve::EASE_OUT, true);
        assert_eq!(t.deadline(later), Some(t0 + MID), "not restarted");
    }
}
