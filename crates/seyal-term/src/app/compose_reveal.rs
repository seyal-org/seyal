use super::super::*;

impl App {
    /// How far a pane's header controls have faded in (0 hidden, 1 shown): `wanted` is whether
    /// they should show now, and a change of mind restarts the 160 ms fade from the other end.
    pub(in super::super) fn controls_reveal(&self, pane: &str, wanted: bool) -> f32 {
        self.reveal(&self.header_reveal, pane, wanted, motion::CONTROLS)
    }

    /// How far the header's grab handle has faded in over the program tile (0 tile, 1 arrows).
    pub(in super::super) fn handle_reveal(&self, pane: &str, wanted: bool) -> f32 {
        self.reveal(&self.handle_reveal, pane, wanted, motion::HANDLE)
    }

    fn reveal(
        &self,
        map: &std::cell::RefCell<HashMap<String, (bool, Instant)>>,
        pane: &str,
        wanted: bool,
        span: Duration,
    ) -> f32 {
        if !self.motion_allowed() {
            return if wanted { 1.0 } else { 0.0 };
        }
        let mut map = map.borrow_mut();
        let now = Instant::now();
        let entry = map.entry(pane.to_owned()).or_insert((wanted, now - span));
        if entry.0 != wanted {
            // Resume from where the other direction had got to, not from a jump.
            let was = Self::reveal_at(*entry, now, span);
            *entry = (
                wanted,
                now - span.mul_f32(if wanted { was } else { 1.0 - was }),
            );
        }
        Self::reveal_at(*entry, now, span)
    }

    fn reveal_at((shown, since): (bool, Instant), now: Instant, span: Duration) -> f32 {
        let t = (now.saturating_duration_since(since).as_secs_f32() / span.as_secs_f32())
            .clamp(0.0, 1.0);
        let eased = motion::Curve::EASE_OUT.at(t);
        if shown { eased } else { 1.0 - eased }
    }

    /// True while a header's controls are fading or a tray, a tooltip or a toast is arriving.
    pub(in super::super) fn small_motion(&self, now: Instant) -> bool {
        if !self.motion_allowed() {
            return false;
        }
        self.header_reveal
            .borrow()
            .values()
            .any(|(_, since)| now.saturating_duration_since(*since) < motion::CONTROLS)
            || self
                .handle_reveal
                .borrow()
                .values()
                .any(|(_, since)| now.saturating_duration_since(*since) < motion::HANDLE)
            || self
                .tray_at
                .is_some_and(|at| now.saturating_duration_since(at) < motion::TRAY)
            || self.hints.tip.arriving(now, motion::TIP).is_some()
            || self
                .inbox_leaving
                .as_ref()
                .is_some_and(|(_, _, at)| now.saturating_duration_since(*at) < motion::SLIDE_OUT)
    }

    /// True while an animation that is built into the scene from the clock is running: the
    /// header controls, the tab tray, a tooltip, an inbox row leaving, a dialog dropping in, or a
    /// popover's chevron. The GPU does not move these; the scene must be rebuilt for each frame.
    fn scene_motion(&self, now: Instant) -> bool {
        self.small_motion(now)
            || self
                .strip
                .as_ref()
                .is_some_and(|s| self.motion_allowed() && s.opened.elapsed() < motion::DROP)
            || self
                .popover_transition
                .is_some_and(|(started, opening)| started.elapsed() < self.popover_span(opening))
            || self.tab_strip.moving(now)
    }

    /// Whether this tick must rebuild the scene for a clock-driven animation: true for every
    /// frame it runs and once more when it has ended (that frame draws it at rest). Idle, and
    /// with motion off, it is false.
    pub(in super::super) fn scene_motion_frame(&mut self, now: Instant) -> bool {
        if self.scene_motion(now) {
            self.scene_motion_settled = false;
            true
        } else {
            !std::mem::replace(&mut self.scene_motion_settled, true)
        }
    }
}
