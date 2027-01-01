use super::*;
use serde_json::json;

/// How far past the focused card its halo reaches, in points.
pub(super) const FOCUS_HALO_REACH: f32 = 12.0;

/// The halo's bands round `card`, outermost first.
fn focus_halo(card: [f32; 4], colors: chrome::ChromeColors) -> [super::gpu::UiShape; 3] {
    let [x, y, w, h] = card;
    [(FOCUS_HALO_REACH, 4.0, 6), (8.0, 4.0, 14), (4.0, 3.5, 36)].map(|(grow, width, alpha)| {
        let mut ink = colors.accent;
        ink[3] = alpha;
        super::gpu::UiShape {
            rect: [x - grow, y - grow, w + 2.0 * grow, h + 2.0 * grow],
            border: ink,
            border_width: Some(width),
            radii: [colors.metrics.pane_radius + grow; 4],
            ..super::gpu::UiShape::default()
        }
    })
}

/// The halo reaches past the pane grid, where the title bar, the bottom margin and the side
/// panels are painted over the cards' layer and would cut it off along a hard edge. This draws
/// the part on each such `surface` again on top of it, so the halo fades out as it does between
/// cards. Only pixels inside a surface are drawn, so nothing is blended twice.
pub(super) fn draw_focus_halo_over(
    scene: &mut UiScene,
    card: [f32; 4],
    colors: chrome::ChromeColors,
    surfaces: impl IntoIterator<Item = [f32; 4]>,
) {
    let [x, y, w, h] = card;
    let reach = FOCUS_HALO_REACH;
    for surface in surfaces {
        let [sx, sy, sw, sh] = surface;
        let reached = sw > 0.0
            && sh > 0.0
            && x - reach < sx + sw
            && x + w + reach > sx
            && y - reach < sy + sh
            && y + h + reach > sy;
        if !reached {
            continue;
        }
        for mut band in focus_halo(card, colors) {
            band.clip = Some(surface);
            scene.shape(band);
        }
    }
}

impl App {
    /// How far a pane's header controls have faded in (0 hidden, 1 shown): `wanted` is whether
    /// they should show now, and a change of mind restarts the 160 ms fade from the other end.
    pub(super) fn controls_reveal(&self, pane: &str, wanted: bool) -> f32 {
        self.reveal(&self.header_reveal, pane, wanted, motion::CONTROLS)
    }

    /// How far the header's grab handle has faded in over the program tile (0 tile, 1 arrows).
    pub(super) fn handle_reveal(&self, pane: &str, wanted: bool) -> f32 {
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
    fn small_motion(&self, now: Instant) -> bool {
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
    pub(super) fn scene_motion_frame(&mut self, now: Instant) -> bool {
        if self.scene_motion(now) {
            self.scene_motion_settled = false;
            true
        } else {
            !std::mem::replace(&mut self.scene_motion_settled, true)
        }
    }

    pub(super) fn active_transition(&self) -> bool {
        let pane = self
            .transition
            .as_ref()
            .is_some_and(|(t, _)| t.elapsed() < self.pane_duration());
        let popover = self
            .popover_transition
            .as_ref()
            .is_some_and(|(t, opening)| t.elapsed() < self.popover_span(*opening));
        let strip = self
            .strip
            .as_ref()
            .is_some_and(|s| self.motion_allowed() && s.opened.elapsed() < motion::DROP);
        pane || popover
            || strip
            || self.small_motion(Instant::now())
            || self.toast_fading(Instant::now())
            || self.focus_ring_moving(Instant::now())
            || self.sidebar_lens_moving(Instant::now())
            || self.tab_strip.moving(Instant::now())
            || self.ws_sliding(Instant::now())
            || self.settings_animating()
    }
    /// A frame whose approval text the renderer had to cut did not show the request in full:
    /// forget it, so it cannot be answered from that frame (the refusal text explains where to
    /// read it).
    pub(super) fn note_frame_clipped(&self, clipped: bool) {
        if clipped {
            *self.drawn_approval.borrow_mut() = None;
        }
    }

    /// The focus ring around the focused card when a tab has more than one pane. It glides
    /// (spring, `motion::MID`) from the card that had focus, on its own layer over the cards, so
    /// no terminal content moves; without motion, or on another tab, it snaps. Returns where it
    /// was drawn, for [`draw_focus_halo_over`].
    pub(super) fn draw_focus_ring(
        &mut self,
        underlay: &mut UiScene,
        card: Option<[f32; 4]>,
        colors: chrome::ChromeColors,
    ) -> Option<[f32; 4]> {
        let Some(card) = card else {
            self.focus_ring = None;
            self.focus_ring_settled = true;
            return None;
        };
        let now = Instant::now();
        let motion_ok = self.motion_allowed();
        let tab = self.tab.clone();
        let ring = match &mut self.focus_ring {
            Some((ring_tab, ring)) if *ring_tab == tab => {
                ring.retarget(card, now, motion::MID, motion::Curve::SPRING, motion_ok);
                *ring
            }
            _ => {
                let ring = motion::RectTween::rest(card, now);
                self.focus_ring = Some((tab, ring));
                ring
            }
        };
        self.focus_ring_settled = ring.is_done(now);
        let drawn = ring.at(now);
        let [x, y, w, h] = drawn;
        let radius = colors.metrics.pane_radius;
        // The design's focus tokens: a 1.5 pt line at 75% accent (85% on light
        // finishes), a 14% halo band behind it, and a soft glow of two fainter bands (a blurred shadow would bleed over the card).
        underlay.set_pane_transform([0.0, 0.0, 1.0, 1.0]);
        for band in focus_halo(drawn, colors) {
            underlay.shape(band);
        }
        let mut line = colors.accent;
        line[3] = super::tokens::focus_ring_alpha(colors.dark);
        underlay.shape(super::gpu::UiShape {
            rect: [x - 0.5, y - 0.5, w + 1.0, h + 1.0],
            border: line,
            border_width: Some(super::tokens::FOCUS_RING_WIDTH),
            radii: [radius + 0.5; 4],
            ..super::gpu::UiShape::default()
        });
        Some(drawn)
    }

    /// The rect a side panel is drawn at: its layout rect, eased from the previous one over
    /// `motion::MID` (a panel that appears grows from, and one that goes shrinks to, zero
    /// width). `None` once it has shrunk away.
    pub(super) fn glide_panel(
        tween: &mut Option<motion::RectTween>,
        layout: Option<[f32; 4]>,
        now: Instant,
        motion_ok: bool,
    ) -> Option<[f32; 4]> {
        let target = match (layout, tween.as_ref()) {
            (Some(rect), _) => rect,
            (None, Some(t)) => {
                let [x, y, _, h] = t.target();
                [x, y, 0.0, h]
            }
            (None, None) => return None,
        };
        let t = tween.get_or_insert_with(|| motion::RectTween::rest(target, now));
        // Only a change of width eases; a window resize moves the edges at once.
        let same_width = (t.target()[2] - target[2]).abs() < 0.5 && t.target()[0] == target[0];
        t.retarget(
            target,
            now,
            motion::MID,
            motion::Curve::EASE_OUT,
            motion_ok && !same_width,
        );
        let rect = t.at(now);
        if layout.is_none() && rect[2] < 0.5 {
            *tween = None;
            return None;
        }
        Some(rect)
    }

    /// A workspace switch: the tab capsules and sidebar rows of the old workspace slide and fade
    /// out as the new ones slide and fade in, over `motion::SWAP` on the same ease. Scene
    /// commands only, so the GPU interpolates; it ends on its own and a frame is asked for only
    /// while it runs.
    pub(super) fn slide_workspace_tabs(&mut self, scene: &mut UiScene, now: Instant) {
        const TRAVEL: f32 = 28.0;
        let spans = [0, 1].map(|i| self.panels.slide_spans[i].get());
        let running = self
            .ws_slide
            .filter(|(at, _)| now.saturating_duration_since(*at) < motion::SWAP)
            .filter(|_| self.motion_allowed());
        let Some((at, direction)) = running else {
            self.ws_slide = None;
            // At rest: keep what is drawn for the next switch to slide out.
            for (ghost, (start, end)) in self.ws_ghost.iter_mut().zip(spans) {
                *ghost = scene.fragment(start, end);
            }
            return;
        };
        let p = motion::swap_progress(at, now);
        // Later spans first, so an insert never moves the span still to do.
        let mut order = [0, 1];
        order.sort_by_key(|&i| std::cmp::Reverse(spans[i].0));
        for i in order {
            let (start, end) = spans[i];
            if end > start {
                scene.fade_range(start, end, p);
                scene.shift_range(start, end, direction * TRAVEL * (1.0 - p));
            }
            // The old tabs leave the other way: a copy faded and shifted in place.
            let ghost = self.ws_ghost[i].clone();
            let n = ghost.len();
            if n > 0 {
                scene.insert_fragment(end, ghost);
                scene.fade_range(end, end + n, 1.0 - p);
                scene.shift_range(end, end + n, -direction * TRAVEL * p);
            }
        }
    }

    pub(super) fn panel_widths_moving(&self, now: Instant) -> bool {
        [&self.left_panel_tween, &self.right_panel_tween]
            .into_iter()
            .flatten()
            .any(|t| t.deadline(now).is_some())
    }

    /// Put every running animation `elapsed` after its start (a snapshot script's
    /// `advance_ms`), so a capture shows it part way and the same script always shows the same
    /// frame, however long the capture itself took.
    pub(super) fn anchor_animations(&mut self, elapsed: Duration) {
        let now = Instant::now();
        let anchor = |at: &mut Instant| *at = now.checked_sub(elapsed).unwrap_or(*at);
        if let Some((at, _)) = &mut self.transition {
            anchor(at);
        }
        if let Some(at) = &mut self.tab_swap {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.ws_slide {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.born {
            anchor(at);
        }
        if let Some((at, _)) = &mut self.popover_transition {
            anchor(at);
        }
        if let Some(toast) = &mut self.undo_toast {
            anchor(&mut toast.started);
            toast.dismissed.iter_mut().for_each(anchor);
        }
        if let Some(at) = &mut self.sidebar_mode_at {
            anchor(at);
        }
        for tween in self
            .lens_glides
            .values_mut()
            .chain(self.sidebar_lens.iter_mut())
            .chain(self.left_panel_tween.iter_mut())
            .chain(self.right_panel_tween.iter_mut())
            .chain(self.focus_ring.iter_mut().map(|(_, ring)| ring))
        {
            tween.anchor(now, elapsed);
        }
        for (since, _) in self.needs_since.get_mut().values_mut() {
            anchor(since);
        }
        self.force_dirty = true;
    }

    /// Glide every selection lens (title-bar tab, segment, menu row) from where it was drawn
    /// last frame to where this frame's layout puts it. A lens not drawn last frame appears at
    /// rest, and without motion every lens is at its target.
    pub(super) fn glide_lenses(&mut self, scene: &mut UiScene, now: Instant) {
        let motion_ok = self.motion_allowed();
        let strip_scrolling = self.tab_strip.scrolling(now);
        let mut previous = std::mem::take(&mut self.lens_glides);
        let mut seen = HashMap::new();
        let mut counts: HashMap<LensKind, usize> = HashMap::new();
        scene.map_lenses(|kind, rect| {
            let n = counts.entry(kind).or_default();
            let key = (kind, *n);
            *n += 1;
            let mut tween = previous
                .remove(&key)
                .unwrap_or_else(|| motion::RectTween::rest(rect, now));
            // The tab and segment lenses spring (`mid`); the menu lens follows the pointer quickly.
            let (duration, curve) = match kind {
                LensKind::Menu => (motion::MENU_LENS, motion::Curve::EASE_OUT),
                _ => (motion::MID, motion::Curve::SPRING),
            };
            // A tab lens stays on its capsule while the strip scrolls under it.
            let follows = kind == LensKind::Tabs && strip_scrolling;
            tween.retarget(rect, now, duration, curve, motion_ok && !follows);
            let at = tween.at(now);
            seen.insert(key, tween);
            at
        });
        self.lens_glides = seen;
    }

    /// Whether the needs-you ring of `pane` may still pulse: for three cycles after the pane
    /// starts needing you (the design's `ring`, 3 times), never for ever.
    pub(super) fn needs_pulsing(
        &self,
        pane: &str,
        status: Option<appearance::Status>,
        now: Instant,
    ) -> bool {
        let mut seen = self.needs_since.borrow_mut();
        if !matches!(
            status,
            Some(appearance::Status::AwaitingInput | appearance::Status::Approval)
        ) {
            seen.remove(pane);
            return false;
        }
        let (since, _) = seen.entry(pane.to_owned()).or_insert((now, false));
        now.saturating_duration_since(*since) < super::compose::NEEDS_PULSE
    }

    /// Redraws once when a needs-you ring has pulsed its three times (so it holds still), and
    /// returns the next such moment for the idle wake-up.
    pub(super) fn needs_pulse_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        for (since, settled) in self.needs_since.get_mut().values_mut() {
            if *settled {
                continue;
            }
            let end = *since + super::compose::NEEDS_PULSE;
            if end <= now {
                *settled = true;
                self.force_dirty = true;
            } else {
                next = Some(next.map_or(end, |n| n.min(end)));
            }
        }
        next
    }

    /// True while a panel width or a selection lens is still gliding.
    pub(super) fn sidebar_lens_moving(&self, now: Instant) -> bool {
        self.sidebar_mode_at
            .is_some_and(|at| now.saturating_duration_since(at) < motion::FAST)
            || self
                .lens_glides
                .values()
                .any(|tween| tween.deadline(now).is_some())
            || self.panel_widths_moving(now)
            || self.cx_sliding(now)
            || self
                .sidebar_lens
                .as_ref()
                .is_some_and(|lens| lens.deadline(now).is_some())
    }

    /// True while the focus ring is still gliding: the frame loop keeps drawing until it rests.
    pub(super) fn focus_ring_moving(&self, now: Instant) -> bool {
        self.focus_ring
            .as_ref()
            .is_some_and(|(_, ring)| ring.deadline(now).is_some())
    }
}

pub(super) fn animation_progress(start: Instant, now: Instant, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    let t = (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32())
        .clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub(super) fn rect_transform(
    target: [f32; 4],
    animated: [f32; 4],
    width: f32,
    height: f32,
) -> [f32; 5] {
    let sx = (animated[2] / target[2].max(0.0001)).clamp(0.1, 10.0);
    let sy = (animated[3] / target[3].max(0.0001)).clamp(0.1, 10.0);
    [
        (animated[0] - target[0] * sx) * width,
        (animated[1] - target[1] * sy) * height,
        sx,
        sy,
        1.0,
    ]
}

pub(super) fn resize_terminal(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
    params: Value,
) -> bool {
    let mut reply = call("session.resize", params.clone());
    if reply.as_ref().is_err_and(|error| error.code == "resize_denied")
        && let Some(client) = params["client"].as_str()
        && let Ok(sessions) = call("session.list", json!({}))
        && let Some(owner) = sessions.as_array().into_iter().flatten()
            .find(|session| session["session"] == params["session"])
            .filter(|session| session["guarded_resize_owner"] == true)
            .and_then(|session| session["resize_owner"].as_str())
        && !owner.starts_with(backend::WINDOW_CLIENT_PREFIX)
        && call("session.resize_owner", json!({
            "session": params["session"], "client": client, "takeover": true, "expected_owner": owner,
        })).is_ok()
    {
        reply = call("session.resize", params);
    }
    // A different window owns the terminal. Only window focus can explicitly take it over.
    reply.is_ok() || reply.is_err_and(|error| error.code == "resize_denied")
}

/// A side panel's content while its width eases: cut to the animated rect and faded with it, so
/// nothing of a closing panel hangs in the window and an opening one arrives with its edge.
pub(super) fn fade_with_width(scene: &mut UiScene, start: usize, rect: [f32; 4], full: f32) {
    if full <= 0.0 || rect[2] >= full - 0.5 {
        return;
    }
    scene.clip_from(start, rect);
    let t = ((rect[2] / full - 0.15) / 0.85).clamp(0.0, 1.0);
    scene.fade_from(start, t * t * (3.0 - 2.0 * t));
}
