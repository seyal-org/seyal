//! One set of interruptible UI transitions, keyed by surface.
//!
//! A surface asks for its settled target each frame. When the identity behind the target
//! (`tag`: the focused pane, the selected tab) changes, a short tween starts from whatever
//! value is on screen right now, so a second change in mid-flight turns around smoothly
//! instead of jumping. While the tag stays the same the target is followed directly, so a
//! window resize or a tab-strip reflow never trails behind. Tweens exist only when motion
//! is allowed; otherwise every value is the target at once.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Border and outline colour change of a focused pane.
pub(super) const FOCUS: Duration = Duration::from_millis(100);
/// Tab-strip and sidebar selection slide.
pub(super) const SELECTION: Duration = Duration::from_millis(120);

/// Terminal text fading in after a tab or workspace switch.
pub(super) const FADE: Duration = Duration::from_millis(120);
/// Sidebar and right panel opening or closing.
pub(super) const PANEL: Duration = Duration::from_millis(150);

/// Four animated numbers: a rect, or a colour mix amount in the first slot.
pub(super) type Value = [f32; 4];

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum Surface {
    /// The edge colour of one pane.
    Focus(String),
    /// The pill behind the selected tab.
    TabSelection,
    /// The card behind the selected workspace row.
    WorkspaceSelection,
    /// The chip behind the selected tab row.
    TabRowSelection,
    /// The chip behind the focused pane row.
    PaneRowSelection,
    /// Opacity of the terminal text after a tab or workspace switch.
    ContentFade,
    /// Width of the sidebar and of the right panel while they open or close.
    LeftPanel,
    RightPanel,
}

#[derive(Clone, Debug)]
struct Entry {
    tag: String,
    from: Value,
    to: Value,
    start: Instant,
    duration: Duration,
    /// The frame in which this surface last asked for its value.
    seen: u64,
}

impl Entry {
    fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < self.duration
    }

    fn at(&self, now: Instant) -> Value {
        if !self.running(now) {
            return self.to;
        }
        let t = ease(now.saturating_duration_since(self.start), self.duration);
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
    }
}

fn ease(elapsed: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug, Default)]
pub(super) struct Tweens {
    entries: HashMap<Surface, Entry>,
    frame: u64,
}

impl Tweens {
    /// The value to draw for `surface` now. A new `tag` starts a transition to `to` from the
    /// value currently shown (or snaps when `allowed` is false); the same tag follows `to`.
    pub(super) fn drive(
        &mut self,
        surface: Surface,
        tag: &str,
        to: Value,
        duration: Duration,
        now: Instant,
        allowed: bool,
    ) -> Value {
        self.drive_from(surface, tag, None, to, duration, now, allowed)
    }

    /// Like [`Self::drive`], but a new `tag` starts from `enter_from` (a fade-in starts from
    /// nothing, whatever was last shown) instead of the value on screen.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drive_from(
        &mut self,
        surface: Surface,
        tag: &str,
        enter_from: Option<Value>,
        to: Value,
        duration: Duration,
        now: Instant,
        allowed: bool,
    ) -> Value {
        let frame = self.frame;
        let entry = self.entries.entry(surface).or_insert_with(|| Entry {
            tag: tag.to_owned(),
            from: to,
            to,
            start: now,
            duration: Duration::ZERO,
            seen: frame,
        });
        entry.seen = frame;
        if entry.tag != tag {
            let shown = enter_from.unwrap_or_else(|| entry.at(now));
            entry.tag = tag.to_owned();
            entry.to = to;
            if allowed {
                entry.from = shown;
                entry.start = now;
                entry.duration = duration;
            } else {
                entry.from = to;
                entry.duration = Duration::ZERO;
            }
        } else if !allowed {
            entry.from = to;
            entry.to = to;
            entry.duration = Duration::ZERO;
        } else {
            entry.to = to;
        }
        entry.at(now)
    }

    /// Whether any transition is still moving.
    pub(super) fn active(&self, now: Instant) -> bool {
        self.entries.values().any(|entry| entry.running(now))
    }

    /// Starts a frame: surfaces not asked for before the next `end_frame` are forgotten.
    pub(super) fn begin_frame(&mut self) {
        self.frame += 1;
    }

    pub(super) fn end_frame(&mut self) {
        let frame = self.frame;
        self.entries.retain(|_, entry| entry.seen == frame);
    }
}

/// `from` mixed toward `to` by `amount` (0 is `from`, 1 is `to`), per channel.
pub(super) fn mix_color(from: [u8; 4], to: [u8; 4], amount: f32) -> [u8; 4] {
    let amount = amount.clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * amount).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: Duration = Duration::from_millis(100);

    fn drive(t: &mut Tweens, tag: &str, to: f32, at: Instant, allowed: bool) -> f32 {
        t.drive(
            Surface::TabSelection,
            tag,
            [to, 0.0, 0.0, 0.0],
            D,
            at,
            allowed,
        )[0]
    }

    #[test]
    fn first_sight_settles_without_motion() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        assert_eq!(drive(&mut t, "a", 10.0, now, true), 10.0);
        assert!(!t.active(now));
    }

    #[test]
    fn a_new_tag_eases_to_the_target_and_then_goes_quiet() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        drive(&mut t, "a", 0.0, now, true);
        assert_eq!(drive(&mut t, "b", 100.0, now, true), 0.0);
        assert!(t.active(now));
        let mid = drive(&mut t, "b", 100.0, now + D / 2, true);
        assert!((mid - 50.0).abs() < 1e-3, "{mid}");
        assert_eq!(drive(&mut t, "b", 100.0, now + D, true), 100.0);
        assert!(!t.active(now + D));
    }

    #[test]
    fn a_retarget_starts_from_the_value_on_screen() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        drive(&mut t, "a", 0.0, now, true);
        drive(&mut t, "b", 100.0, now, true);
        let half = now + D / 2;
        let shown = drive(&mut t, "b", 100.0, half, true);
        // Turn around: back to "a" at 0. No jump from what was shown.
        let again = drive(&mut t, "a", 0.0, half, true);
        assert!((again - shown).abs() < 1e-3, "{again} vs {shown}");
        assert!(t.active(half));
        assert_eq!(drive(&mut t, "a", 0.0, half + D, true), 0.0);
    }

    #[test]
    fn the_same_tag_follows_a_moving_target_at_once() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        drive(&mut t, "a", 0.0, now, true);
        assert_eq!(drive(&mut t, "a", 40.0, now, true), 40.0);
        assert!(!t.active(now));
    }

    #[test]
    fn nothing_moves_when_motion_is_not_allowed() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        drive(&mut t, "a", 0.0, now, false);
        assert_eq!(drive(&mut t, "b", 100.0, now, false), 100.0);
        assert!(!t.active(now));
        // Turning motion off mid-flight lands on the target.
        drive(&mut t, "c", 0.0, now, true);
        assert!(t.active(now));
        assert_eq!(drive(&mut t, "c", 0.0, now, false), 0.0);
        assert!(!t.active(now));
    }

    #[test]
    fn surfaces_not_asked_for_in_a_frame_are_forgotten() {
        let (mut t, now) = (Tweens::default(), Instant::now());
        t.begin_frame();
        drive(&mut t, "a", 0.0, now, true);
        t.end_frame();
        t.begin_frame();
        t.end_frame();
        assert!(t.entries.is_empty());
    }

    #[test]
    fn colours_mix_per_channel() {
        assert_eq!(
            mix_color([0, 100, 200, 255], [100, 100, 0, 255], 0.5),
            [50, 100, 100, 255]
        );
        assert_eq!(mix_color([1, 2, 3, 4], [9, 9, 9, 9], 0.0), [1, 2, 3, 4]);
    }
}
