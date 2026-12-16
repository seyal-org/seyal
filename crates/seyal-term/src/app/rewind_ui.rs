//! Rewind, the window side: the per-pane state (one owner: [`Host`]), the Core fetches
//! (`pane.timeline` on enter, `pane.snapshot_at` when the handle lands on a new screen; no
//! polling), key, pointer and wheel handling, input gating, and the scrub bar under the pane
//! header. The model is [`rewind`](super::rewind).

use super::gpu::UiText;
use super::rewind::{self, Need, Pos, Scrub, State, Timeline};
use super::*;
use std::cell::Cell;

/// The action name; registered next to `ui.screenshot` so scripts, the palette and key bindings
/// reach it like any other action.
pub(super) const ACTION: &str = "ui.rewind";
pub(super) const HISTORY_ACTION: &str = "ui.rewind_history";
pub(super) const TOAST_GATED: &str = "Exit rewind to type";

const BAR_HEIGHT: f32 = 26.0;
const MESSAGE_HEIGHT: f32 = 18.0;
const NONE: [u8; 4] = [0; 4];

/// A pane being rewound.
pub(super) struct Rewind {
    pub session: String,
    /// None while the timeline is being fetched.
    pub scrub: Option<Scrub>,
    /// The past screen on show, with the snapshot it came from.
    shown: Option<(String, Arc<Screen>)>,
    /// The snapshot being fetched.
    in_flight: Option<String>,
    dragging: bool,
    /// A body with no rows: what a position with no screen shows (never a made-up screen).
    blank: Arc<Screen>,
}

#[derive(Default)]
pub(super) struct Host {
    pub panes: HashMap<String, Rewind>,
    /// Input that was held back since the last notice.
    blocked: Cell<bool>,
    told: Cell<bool>,
    /// Changes whenever what a rewound pane shows does, so the window redraws it.
    generation: u64,
    /// Core has no settings action here, so screen history cannot be turned on from the bar.
    history_unavailable: bool,
    /// What the person is told when they turn screen history on.
    note: Option<String>,
}

impl Host {
    /// A pane starts being rewound; its timeline is not here yet.
    pub(super) fn begin(&mut self, pane: &str, session: &str) {
        self.told.set(false);
        self.blocked.set(false);
        self.note = None;
        self.panes.insert(
            pane.to_owned(),
            Rewind {
                session: session.to_owned(),
                scrub: None,
                shown: None,
                in_flight: None,
                dragging: false,
                blank: Arc::default(),
            },
        );
    }

    #[cfg(test)]
    pub(super) fn mark_history_unavailable_for_test(&mut self) {
        self.history_unavailable = true;
    }

    /// Tests: pretend a screen is on its way, so moving the handle asks Core for nothing.
    #[cfg(test)]
    pub(super) fn busy_for_test(&mut self, pane: &str) {
        if let Some(rewind) = self.panes.get_mut(pane) {
            rewind.in_flight = Some("busy".into());
        }
    }

    /// Whether typing, paste and mouse reports for this session are held back.
    pub(super) fn holds(&self, session: &str) -> bool {
        self.panes.values().any(|r| r.session == session)
    }

    /// Records that input was held; the window says so once per rewind.
    pub(super) fn hold_back(&self) {
        self.blocked.set(true);
    }

    pub(super) fn take_notice(&self) -> bool {
        self.blocked.replace(false) && !self.told.replace(true)
    }

    /// The screen a rewound pane shows instead of the live one, and its generation.
    pub(super) fn screen_for(&self, session: &str) -> Option<(Arc<Screen>, u64)> {
        let rewind = self.panes.values().find(|r| r.session == session)?;
        let scrub = rewind.scrub.as_ref()?;
        match scrub.need() {
            Need::Live => None,
            Need::Snapshot(id) => match &rewind.shown {
                Some((shown, screen)) if *shown == id => {
                    Some((Arc::clone(screen), self.generation))
                }
                _ => Some((Arc::clone(&rewind.blank), self.generation)),
            },
            Need::Missing(_) => Some((Arc::clone(&rewind.blank), self.generation)),
        }
    }

    /// The generation of what is shown for a session, when it is not the live screen.
    pub(super) fn generation_for(&self, session: &str) -> Option<u64> {
        self.screen_for(session).map(|(_, g)| g)
    }

    /// Whether the bar offers to turn screen history on: screens are off at this position.
    /// `Some(true)` when it can be done from here, `Some(false)` when the service cannot.
    pub(super) fn offer(&self, pane: &str) -> Option<bool> {
        let scrub = self.panes.get(pane)?.scrub.as_ref()?;
        (scrub.need() == Need::Missing(rewind::Why::SnapshotsOff))
            .then_some(!self.history_unavailable)
    }

    pub(super) fn layout_for(&self, pane: &str, header: Rect) -> BarLayout {
        bar_layout(header, self.message(pane).is_some()).offer(self.offer(pane).is_some())
    }

    /// The line under the bar, when there is something to say.
    pub(super) fn message(&self, pane: &str) -> Option<String> {
        let rewind = self.panes.get(pane)?;
        if self.history_unavailable
            && rewind
                .scrub
                .as_ref()
                .is_some_and(|s| s.need() == Need::Missing(rewind::Why::SnapshotsOff))
        {
            return Some("Screen history is off \u{b7} this service cannot turn it on from here (timeline.snapshots)".to_owned());
        }
        if let Some(note) = &self.note
            && rewind
                .scrub
                .as_ref()
                .is_some_and(|s| s.need() == Need::Live)
        {
            return Some(note.clone());
        }
        let Some(scrub) = &rewind.scrub else {
            return Some("Loading the timeline\u{2026}".to_owned());
        };
        match scrub.need() {
            Need::Live => None,
            Need::Missing(why) => Some(rewind::why_text(why).to_owned()),
            Need::Snapshot(id) => match &rewind.shown {
                Some((shown, _)) if *shown == id => None,
                _ => Some("Loading the screen\u{2026}".to_owned()),
            },
        }
    }
}

/// Where the parts of the bar sit, from the pane header's rectangle.
pub(super) struct BarLayout {
    pub bar: Rect,
    pub track: Rect,
    pub left: Rect,
    pub right: Rect,
    pub message: Option<Rect>,
    /// The "Turn on" control, in the message row, when screens are off and can be switched on.
    pub turn_on: Option<Rect>,
}

impl BarLayout {
    /// Adds the control (and room for it) under a message.
    pub(super) fn offer(mut self, on: bool) -> Self {
        if let (true, Some(message)) = (on, self.message.as_mut()) {
            let width = 64.0;
            if message[2] > width + 120.0 {
                message[2] -= width + 8.0;
                self.turn_on = Some([
                    message[0] + message[2] + 8.0,
                    message[1],
                    width,
                    MESSAGE_HEIGHT,
                ]);
            }
        }
        self
    }
}

pub(super) fn bar_layout(header: Rect, has_message: bool) -> BarLayout {
    let [x, y, w, h] = header;
    let height = BAR_HEIGHT + if has_message { MESSAGE_HEIGHT } else { 0.0 };
    let left_w = if w >= 420.0 {
        168.0
    } else if w >= 200.0 {
        64.0
    } else {
        0.0
    };
    let right_w = if w >= 360.0 { 132.0 } else { 0.0 };
    let pad = 10.0;
    let top = y + h;
    let track_x = x + left_w + pad;
    BarLayout {
        bar: [x + 1.0, top, (w - 2.0).max(0.0), height],
        track: [
            track_x,
            top + (BAR_HEIGHT - 8.0) * 0.5,
            (w - left_w - right_w - 2.0 * pad).max(0.0),
            8.0,
        ],
        left: [x + pad, top, left_w, BAR_HEIGHT],
        right: [x + w - right_w - pad, top, right_w, BAR_HEIGHT],
        turn_on: None,
        message: has_message.then_some([
            x + pad,
            top + BAR_HEIGHT - 2.0,
            (w - 2.0 * pad).max(0.0),
            MESSAGE_HEIGHT,
        ]),
    }
}

/// The bar of a pane, in the overlay layer (it covers the top rows of the pane body while open).
pub(super) fn draw_bar(
    scene: &mut UiScene,
    rewind: &Rewind,
    message: Option<&str>,
    offer: Option<bool>,
    header: Rect,
    colors: ChromeColors,
) {
    let layout = bar_layout(header, message.is_some()).offer(offer.is_some());
    chrome::shape(scene, layout.bar, 0.0, colors.surface, NONE);
    let [bx, by, bw, bh] = layout.bar;
    chrome::shape(
        scene,
        [bx, by + bh - 1.0, bw, 1.0],
        0.0,
        colors.border,
        NONE,
    );
    let Some(scrub) = &rewind.scrub else {
        if let Some(text) = message {
            chrome::label(
                scene,
                layout.left_or_message(header),
                text,
                11.0,
                colors.muted,
                false,
            );
        }
        return;
    };
    let tl = &scrub.timeline;
    let [tx, ty, tw, th] = layout.track;
    chrome::shape(scene, layout.track, 2.0, colors.border, NONE);
    let start = tl.start_ms();
    let span = tl.span_ms() as f32;
    let at = |t: u64| tx + (t.saturating_sub(start) as f32 / span).min(1.0) * tw;
    for segment in &tl.segments {
        let x0 = at(segment.start_ms);
        let x1 = at(segment.end_ms.unwrap_or(tl.now_ms))
            .max(x0 + 1.0)
            .min(tx + tw);
        let color = segment
            .state
            .status()
            .map_or(colors.muted, |status| colors.status_color(status));
        chrome::shape(scene, [x0, ty, x1 - x0, th], 1.5, color, NONE);
    }
    // Where screens were kept: a small tick above the track.
    for snap in &tl.snapshots {
        chrome::shape(
            scene,
            [at(snap.at_ms) - 0.5, ty - 4.0, 1.0, 3.0],
            0.0,
            colors.muted,
            NONE,
        );
    }
    let handle_x = tx + scrub.fraction() * tw;
    chrome::shape(
        scene,
        [handle_x - 2.0, ty - 5.0, 4.0, th + 10.0],
        2.0,
        colors.accent,
        colors.surface,
    );
    let label = match scrub.pos {
        Pos::Live => "Live".to_owned(),
        Pos::At(t) => {
            let rel = rewind::relative_label(tl.now_ms, t);
            if layout.left[2] >= 160.0 {
                format!("Rewound {rel} \u{b7} {}", rewind::clock_label(t))
            } else {
                rel
            }
        }
    };
    chrome::label(
        scene,
        layout.left,
        &label,
        11.0,
        if scrub.pos == Pos::Live {
            colors.muted
        } else {
            colors.accent
        },
        scrub.pos != Pos::Live,
    );
    if layout.right[2] > 0.0 {
        let [rx, ry, rw, rh] = layout.right;
        let state = scrub.state_here();
        let mut text_x = rx;
        if let Some(status) = state.and_then(State::status) {
            chrome::status_mark(
                scene,
                [
                    rx,
                    ry + (rh - chrome::STATUS_RING) * 0.5,
                    chrome::STATUS_RING,
                    chrome::STATUS_RING,
                ],
                status,
                colors,
            );
            text_x += chrome::STATUS_RING + 6.0;
        }
        chrome::label(
            scene,
            [text_x, ry, rw - (text_x - rx), rh],
            state.map_or("No status", State::word),
            11.0,
            colors.text,
            false,
        );
    }
    if let (Some(rect), Some(text)) = (layout.message, message) {
        chrome::label(scene, rect, text, 11.0, colors.muted, false);
    }
    if let Some(rect) = layout.turn_on {
        // `offer` is Some(enabled): a service that cannot change settings shows it greyed.
        let enabled = offer == Some(true);
        let color = if enabled { colors.accent } else { colors.muted };
        chrome::shape(scene, rect, 9.0, colors.surface, color);
        scene.text(UiText {
            rect,
            text: "Turn on".to_owned(),
            size: 10.5,
            color,
            weight: true,
            align_center: true,
            ..Default::default()
        });
    }
}

impl BarLayout {
    fn left_or_message(&self, header: Rect) -> Rect {
        [
            header[0] + 10.0,
            self.bar[1],
            (header[2] - 20.0).max(0.0),
            BAR_HEIGHT,
        ]
    }
}

/// The header marker for a pane showing the past.
pub(super) fn badge(scene: &mut UiScene, header: Rect, colors: ChromeColors, shift: f32) {
    let w = 118.0;
    let [x, y, hw, h] = header;
    if hw < w + 140.0 {
        return;
    }
    let rect = [
        x + hw - 4.0 * 24.0 - 12.0 - w - shift,
        y + (scene::HEADER_HEIGHT.min(h) - 18.0) * 0.5,
        w,
        18.0,
    ];
    chrome::shape(scene, rect, 9.0, colors.surface, colors.accent);
    chrome::label(
        scene,
        [rect[0] + 9.0, rect[1], w - 12.0, 18.0],
        "Rewound - not live",
        9.5,
        colors.accent,
        true,
    );
}

/// What a screen reader gets for the bar.
pub(super) struct AccessibleRewind {
    pub bounds: Rect,
    pub value_text: String,
    pub description: String,
    pub min: f64,
    pub max: f64,
    pub value: f64,
}

#[cfg(feature = "embedded")]
pub(super) fn register_rewind(
    runtime: &Runtime,
    dispatch: impl Fn(Value) -> Result<(), seyal_protocol::ErrorBody> + Send + Sync + 'static,
) -> Result<(), seyal_protocol::ErrorBody> {
    let dispatch = Arc::new(dispatch);
    let history = Arc::clone(&dispatch);
    runtime.register_untargeted_action(spec(), move |params| {
        // Only what the action declares goes on: `history` is the other action's, and a caller
        // of this one (an agent among them) must not reach it from here.
        let pane = params["pane"].as_str().map(str::to_owned);
        let on = params["on"].as_bool();
        dispatch(json!({"pane": pane, "on": on}))?;
        Ok(json!({"requested": true}))
    })?;
    runtime.register_untargeted_action(history_spec(), move |_| {
        history(json!({"history": true}))?;
        Ok(json!({"requested": true}))
    })
}

/// Palette and script entry for the bar's "Turn on" control.
#[cfg(feature = "embedded")]
pub(super) fn history_spec() -> seyal_core::runtime::ActionSpec {
    seyal_core::runtime::ActionSpec {
        name: HISTORY_ACTION,
        description: "Turn on screen history: keep masked screens of panes in memory so rewind can show them (sets timeline.snapshots; off by default because screens can hold secrets)",
        // A setting that decides whether screen content is recorded is a person's choice:
        // agent profiles hold no `approve` scope, so only the person's own connection (the
        // button, the palette, the CLI) can call it, as the consent keys themselves require.
        scope: "approve",
        params: "{}",
    }
}

#[cfg(feature = "embedded")]
pub(super) fn spec() -> seyal_core::runtime::ActionSpec {
    seyal_core::runtime::ActionSpec {
        name: ACTION,
        description: "Toggle rewind for a pane in the terminal window: a scrub bar over the pane's recorded states and, when timeline.snapshots is on, its past screens. Read-only: the live terminal keeps running and typing is held back until rewind is left",
        // `control`, not `read`: it changes what the person sees and holds their typing. Not
        // `approve`: a caller with `control` can already type into or close the pane, so this
        // adds no reach, and Esc always leaves.
        scope: "control",
        params: "{pane?, on?}",
    }
}

/// How turning screen history on went.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum HistoryOutcome {
    On {
        max_age_mins: u64,
    },
    /// The service has no settings action.
    Unavailable,
    Refused(String),
}

/// Sets `timeline.snapshots` to true with the ordinary settings action, as the person's own
/// connection (the consent rule lets a person do it; an agent's grant is refused by Core).
pub(super) fn turn_on_history(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
) -> HistoryOutcome {
    match call(
        "settings.set",
        json!({"key":"timeline.snapshots","value":true}),
    ) {
        Ok(_) => HistoryOutcome::On {
            max_age_mins: call("settings.get", json!({"key":"timeline.max_age_mins"}))
                .ok()
                .and_then(|v| v["value"].as_u64())
                .unwrap_or(60),
        },
        Err(e) if e.code == "unknown_method" => HistoryOutcome::Unavailable,
        Err(e) => HistoryOutcome::Refused(e.message),
    }
}

pub(super) fn history_note(max_age_mins: u64) -> String {
    format!(
        "Screens are now kept in memory only, with secrets masked, for {max_age_mins} min. Turn off in settings: timeline.snapshots"
    )
}

impl App {
    /// `ui.rewind`: toggles (or sets with `on`) rewind for a pane, the focused one by default.
    pub(super) fn rewind_request(&mut self, params: &Value) {
        if params["history"] == true {
            self.rewind_turn_on_history();
            return;
        }
        let pane = params["pane"]
            .as_str()
            .map_or_else(|| self.focused.clone(), str::to_owned);
        let active = self.rewind.panes.contains_key(&pane);
        match params["on"].as_bool() {
            Some(on) if on == active => {}
            Some(false) => self.rewind_exit(&pane),
            Some(true) => self.rewind_enter(&pane),
            None if active => self.rewind_exit(&pane),
            None => self.rewind_enter(&pane),
        }
    }

    /// The bar's "Turn on" control and the palette action.
    pub(super) fn rewind_turn_on_history(&mut self) {
        match turn_on_history(|method, params| self.rt.call(method, params)) {
            HistoryOutcome::On { max_age_mins } => {
                let note = history_note(max_age_mins);
                self.rewind.note = Some(note.clone());
                for rewind in self.rewind.panes.values_mut() {
                    if let Some(scrub) = &mut rewind.scrub {
                        scrub.snapshots_on();
                    }
                }
                self.toast(note);
                self.rewind_changed();
            }
            HistoryOutcome::Unavailable => {
                self.rewind.history_unavailable = true;
                self.toast(
                    "Screen history cannot be turned on here: this service has no settings action",
                );
                self.rewind_changed();
            }
            HistoryOutcome::Refused(why) => {
                self.toast(format!("Could not turn on screen history: {why}"));
            }
        }
    }

    pub(super) fn rewind_toggle_focused(&mut self) {
        self.rewind_request(&json!({}));
    }

    fn rewind_enter(&mut self, pane: &str) {
        let Some(session) = self
            .views
            .iter()
            .find(|v| v.pane == pane)
            .map(|v| v.session.clone())
        else {
            self.toast("Rewind: no such pane in view");
            return;
        };
        self.rewind.begin(pane, &session);
        self.rewind_changed();
        let request = json!({"pane":pane,"limit":512});
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            let pane = pane.to_owned();
            std::thread::spawn(move || {
                let result = rt.call_background("pane.timeline", request);
                let _ = proxy.send_event(UserEvent::RewindTimeline(pane, result));
            });
        } else {
            let result = self.rt.call("pane.timeline", request);
            self.rewind_timeline_ready(pane, result);
        }
    }

    pub(super) fn rewind_exit(&mut self, pane: &str) {
        if self.rewind.panes.remove(pane).is_some() {
            self.rewind_changed();
        }
    }

    #[cfg(test)]
    pub(super) fn rewind_changed_for_test(&mut self) {
        self.rewind_changed();
    }

    fn rewind_changed(&mut self) {
        self.rewind.generation = self.rewind.generation.wrapping_add(1);
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn rewind_timeline_ready(&mut self, pane: &str, result: backend::CallResult) {
        if !self.rewind.panes.contains_key(pane) {
            return;
        }
        let timeline = match result {
            Ok(answer) => Timeline::parse(&answer),
            Err(error) => {
                self.rewind_exit(pane);
                self.toast(if error.code == "unknown_method" {
                    "Rewind needs a newer service: it records no timeline".to_owned()
                } else {
                    format!("Rewind: {}", error.message)
                });
                return;
            }
        };
        let Some(timeline) = timeline else {
            self.rewind_exit(pane);
            self.toast("Rewind: the service's timeline could not be read");
            return;
        };
        if let Some(reason) = timeline.nothing_to_scrub() {
            self.rewind_exit(pane);
            self.toast(reason);
            return;
        }
        if let Some(rewind) = self.rewind.panes.get_mut(pane) {
            rewind.scrub = Some(Scrub::new(timeline));
        }
        self.rewind_changed();
    }

    /// The handle moved: show what is wanted, fetching a screen only when it is a new one.
    fn rewind_moved(&mut self, pane: &str) {
        let Some(rewind) = self.rewind.panes.get_mut(pane) else {
            return;
        };
        let want = rewind.scrub.as_ref().map(Scrub::need);
        if let Some(Need::Snapshot(id)) = want
            && rewind.in_flight.is_none()
            && rewind.shown.as_ref().is_none_or(|(shown, _)| *shown != id)
        {
            rewind.in_flight = Some(id.clone());
            let request = json!({"pane":pane,"id":id});
            if let Some(proxy) = self.proxy.clone() {
                let rt = self.rt.clone();
                let pane = pane.to_owned();
                std::thread::spawn(move || {
                    let result = rt.call_background("pane.snapshot_at", request);
                    let _ = proxy.send_event(UserEvent::RewindFrame(pane, id, result));
                });
            } else {
                let result = self.rt.call("pane.snapshot_at", request);
                self.rewind_frame_ready(pane, &id, result);
                return;
            }
        }
        self.rewind_changed();
    }

    pub(super) fn rewind_frame_ready(&mut self, pane: &str, id: &str, result: backend::CallResult) {
        let Some(rewind) = self.rewind.panes.get_mut(pane) else {
            return;
        };
        rewind.in_flight = None;
        match result {
            Ok(answer) => match rewind::decode_frame(&answer) {
                Some(screen) => rewind.shown = Some((id.to_owned(), screen)),
                None => {
                    if let Some(scrub) = &mut rewind.scrub {
                        scrub.mark_gone(id);
                    }
                }
            },
            Err(error) => {
                if let Some(scrub) = &mut rewind.scrub {
                    if error.code == "disabled" {
                        scrub.snapshots_off();
                    } else {
                        scrub.mark_gone(id);
                    }
                }
            }
        }
        // The handle may have moved on while this was on its way.
        self.rewind_moved(pane);
    }

    /// Moves the handle of a pane's scrub, then shows what is there.
    fn rewind_scrub(&mut self, pane: &str, motion: impl FnOnce(&mut Scrub)) {
        if let Some(scrub) = self
            .rewind
            .panes
            .get_mut(pane)
            .and_then(|r| r.scrub.as_mut())
        {
            motion(scrub);
            self.rewind_moved(pane);
        }
    }

    /// Rewind's own keys for the focused pane; true when the key was one of them.
    pub(super) fn rewind_key(&mut self, key: &WinitKey) -> bool {
        let pane = self.focused.clone();
        if !self.rewind.panes.contains_key(&pane)
            || self.modifiers.control_key()
            || self.modifiers.alt_key()
            || self.modifiers.super_key()
            || self.user_binding_claims(key)
        {
            return false;
        }
        let big = self.modifiers.shift_key();
        match key {
            WinitKey::Named(NamedKey::Escape) => self.rewind_exit(&pane),
            WinitKey::Named(NamedKey::ArrowLeft) => self.rewind_scrub(&pane, |s| s.step(-1, big)),
            WinitKey::Named(NamedKey::ArrowRight) => self.rewind_scrub(&pane, |s| s.step(1, big)),
            WinitKey::Named(NamedKey::Home) => self.rewind_scrub(&pane, Scrub::oldest),
            WinitKey::Named(NamedKey::End) => self.rewind_scrub(&pane, Scrub::live),
            _ => return false,
        }
        true
    }

    /// The pane whose header or bar is under the point, when it is being rewound.
    pub(super) fn rewind_header_at(&self, point: Point) -> Option<String> {
        let (view, pane, point) = self.pane_at(point)?;
        let rewind = self.rewind.panes.get(&view.pane)?;
        let bar = self.rewind.layout_for(&view.pane, pane.header).bar;
        let _ = rewind;
        (contains(pane.header, point) || contains(bar, point)).then(|| view.pane.clone())
    }

    pub(super) fn rewind_wheel(&mut self, pane: &str, lines: i32) {
        // Wheel up is towards older output, as in scrollback.
        let direction = lines.signum();
        for _ in 0..lines.unsigned_abs().min(8) {
            self.rewind_scrub(pane, |s| s.step(direction, false));
        }
    }

    /// A press on a rewound pane's bar starts a scrub; a press in its body only focuses it.
    pub(super) fn rewind_press(&mut self) -> bool {
        let point = self.logical_pointer();
        let Some((view, pane, point)) = self
            .pane_at(point)
            .map(|(v, p, pt)| (v.pane.clone(), p, pt))
        else {
            return false;
        };
        if !self.rewind.panes.contains_key(&view) {
            return false;
        }
        let layout = self.rewind.layout_for(&view, pane.header);
        if !contains(layout.bar, point) {
            return false;
        }
        if layout.turn_on.is_some_and(|rect| contains(rect, point)) {
            if self.rewind.offer(&view) == Some(true) {
                self.rewind_turn_on_history();
            }
            return true;
        }
        if view != self.focused {
            self.terminal_input("pane.focus", json!({"pane":view}));
            self.layout_serial = self.layout_serial.wrapping_add(1);
            self.focused = view.clone();
        }
        if let Some(rewind) = self.rewind.panes.get_mut(&view) {
            rewind.dragging = rewind.scrub.is_some();
        }
        self.rewind_drag_to(&view, point[0], layout.track);
        true
    }

    fn rewind_drag_to(&mut self, pane: &str, x: f32, track: Rect) {
        if track[2] <= 0.0 {
            return;
        }
        let fraction = (x - track[0]) / track[2];
        self.rewind_scrub(pane, |s| s.set_fraction(fraction));
    }

    /// While the handle is held, the pointer moves it; true when it is held.
    pub(super) fn rewind_drag_update(&mut self) -> bool {
        let Some(pane) = self
            .rewind
            .panes
            .iter()
            .find_map(|(pane, r)| r.dragging.then(|| pane.clone()))
        else {
            return false;
        };
        let Some(view) = self.views.iter().find(|v| v.pane == pane) else {
            return false;
        };
        let header = self.geometry().pane(view.rect).header;
        let layout = self.rewind.layout_for(&pane, header);
        let x = self.logical_pointer()[0];
        self.rewind_drag_to(&pane, x, layout.track);
        true
    }

    pub(super) fn rewind_release(&mut self) -> bool {
        let mut held = false;
        for rewind in self.rewind.panes.values_mut() {
            held |= std::mem::take(&mut rewind.dragging);
        }
        held
    }

    /// Says once that typing is held back, after the input that was.
    pub(super) fn rewind_notice(&mut self) {
        if self.rewind.take_notice() {
            self.toast(TOAST_GATED);
        }
    }

    /// Panes that left the layout are no longer rewound.
    pub(super) fn rewind_prune(&mut self) {
        if self.rewind.panes.is_empty() {
            return;
        }
        let known: Vec<&str> = self.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["id"].as_str())
            .collect();
        if known.is_empty() {
            return;
        }
        self.rewind
            .panes
            .retain(|pane, _| known.contains(&pane.as_str()));
    }

    pub(super) fn rewind_accessible(&self, pane: &str, header: Rect) -> Option<AccessibleRewind> {
        let rewind = self.rewind.panes.get(pane)?;
        let message = self.rewind.message(pane);
        let layout = self.rewind.layout_for(pane, header);
        let (value_text, min, max, value) = match &rewind.scrub {
            Some(scrub) => (
                rewind::value_text(scrub),
                scrub.timeline.start_ms() as f64,
                scrub.timeline.now_ms as f64,
                scrub.time() as f64,
            ),
            None => ("Loading".to_owned(), 0.0, 1.0, 1.0),
        };
        Some(AccessibleRewind {
            bounds: layout.bar,
            value_text,
            description: message.unwrap_or_else(|| {
                "Left and Right step, Home is the oldest, End is Live, Escape leaves rewind"
                    .to_owned()
            }),
            min,
            max,
            value,
        })
    }

    /// Accessibility Increment / Decrement on the bar's slider.
    pub(super) fn rewind_accessible_step(&mut self, pane: &str, direction: i32) {
        self.rewind_scrub(pane, |s| s.step(direction, false));
    }
}
