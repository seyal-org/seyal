//! The card of a run: what ran, what failed and what did not start, docked at the foot of the
//! window like the terminal's own notices. It reads `workflow.runs` and nothing else.

use super::card::words;
use super::runs::{Run, StepState, Tone};
use super::*;
use crate::app::{
    appearance::{ChromeColors, Status},
    gpu::{UiRect, UiScene, UiShape},
    kit, scene, tokens,
};

const PAD: f32 = 16.0;
const HEAD: f32 = 42.0;
const ROW: f32 = 34.0;
const FOOT: f32 = 58.0;
const NOTE: f32 = 22.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Again,
    Stop,
    Close,
    /// The one line in the pane header: show the whole card.
    Open,
}

pub(super) struct Layout {
    pub(super) card: UiRect,
    pub(super) rows: Vec<(usize, UiRect)>,
    /// How many steps are not listed (they would not fit).
    pub(super) hidden: usize,
    pub(super) note: Option<UiRect>,
    pub(super) controls: Vec<(UiRect, Hit)>,
    /// Only one line, in the pane's header: the pane has no room for the card.
    pub(super) compact: bool,
}

impl Layout {
    pub(super) fn for_app(app: &App) -> Option<Self> {
        let [_, _, width, height] = app.geometry().viewport;
        let runs = &app.workflows.runs;
        if runs.expanded {
            return Self::new(width, height, runs);
        }
        let Some(place) = pane_place(app) else {
            return Self::new(width, height, runs);
        };
        let run = runs.shown_run()?;
        let fixed = fixed_height(run, runs);
        if place.room >= fixed + ROW {
            return Self::within(place.area, place.room, runs);
        }
        Self::strip(place.header, runs).or_else(|| Self::new(width, height, runs))
    }

    /// The card at the foot of the window: as much as fits in four fifths of its height.
    pub(super) fn new(width: f32, height: f32, runs: &runs::Runs) -> Option<Self> {
        Self::within([0.0, 0.0, width, height], height * 0.8, runs)
    }

    /// One line in the header of the pane, when the header has the width for it.
    pub(super) fn strip(header: UiRect, runs: &runs::Runs) -> Option<Self> {
        runs.shown_run()?;
        let w = (header[2] * 0.36).min(300.0);
        if header[2] < 520.0 || w < 180.0 {
            return None;
        }
        let card = [
            header[0] + header[2] - 176.0 - w,
            header[1] + (header[3] - 26.0) * 0.5,
            w,
            26.0,
        ];
        Some(Self {
            card,
            rows: Vec::new(),
            hidden: 0,
            note: None,
            controls: vec![(card, Hit::Open)],
            compact: true,
        })
    }

    /// The card inside `area`, at its bottom, at most `room` high.
    pub(super) fn within(area: UiRect, room: f32, runs: &runs::Runs) -> Option<Self> {
        let width = area[2];
        let height = area[1] + area[3];
        let run = runs.shown_run()?;
        let w = (width - 32.0).clamp(0.0, 880.0);
        let fixed = fixed_height(run, runs);
        let note = fixed > HEAD + FOOT;
        let room = (room - fixed).max(ROW);
        let fit = ((room / ROW) as usize).max(1);
        let count = run.steps.len();
        let listed = count.min(fit);
        let key = run
            .running_at()
            .or(run.failed_at())
            .map_or(0, |n| n.saturating_sub(1));
        let skip = if key >= listed {
            (key + 1 - listed).min(count - listed)
        } else {
            0
        };
        let total = fixed + listed as f32 * ROW;
        let card = [area[0] + (width - w) * 0.5, height - total - 16.0, w, total];
        let mut rows = Vec::new();
        for n in 0..listed {
            rows.push((
                skip + n,
                [
                    card[0] + PAD,
                    card[1] + HEAD + n as f32 * ROW,
                    w - 2.0 * PAD,
                    ROW,
                ],
            ));
        }
        let foot = [card[0], card[1] + card[3] - FOOT, w, FOOT];
        let note_rect = note.then(|| [card[0] + PAD, foot[1] - NOTE, w - 2.0 * PAD, NOTE]);
        let y = foot[1] + (FOOT - kit::BUTTON_HEIGHT) * 0.5;
        let mut controls = Vec::new();
        let close_w = kit::button_width("Close", None, false);
        controls.push((
            [
                foot[0] + foot[2] - PAD - close_w,
                y,
                close_w,
                kit::BUTTON_HEIGHT,
            ],
            Hit::Close,
        ));
        let mut x = card[0] + PAD;
        if let Some(label) = again_label(run, runs) {
            let again_w = kit::button_width(&label, None, false);
            controls.push(([x, y, again_w, kit::BUTTON_HEIGHT], Hit::Again));
            x += again_w + 10.0;
        }
        if run.active {
            let stop_w = kit::button_width("Stop", None, false);
            controls.push(([x, y, stop_w, kit::BUTTON_HEIGHT], Hit::Stop));
        }
        Some(Self {
            card,
            rows,
            hidden: count - listed,
            note: note_rect,
            controls,
            compact: false,
        })
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        self.controls
            .iter()
            .find(|(rect, _)| scene::contains(*rect, point))
            .map(|(_, hit)| hit.clone())
    }

    fn rect(&self, hit: &Hit) -> Option<UiRect> {
        self.controls
            .iter()
            .find(|(_, h)| h == hit)
            .map(|(r, _)| *r)
    }
}

fn fixed_height(run: &Run, runs: &runs::Runs) -> f32 {
    let note = runs.message.is_some()
        || !runs.protected.is_empty()
        || run.needs_answers
        || run.remark().is_some();
    HEAD + FOOT + if note { NOTE } else { 0.0 }
}

/// Where the run's pane is and how much of it below the last line is free.
struct Place {
    area: UiRect,
    header: UiRect,
    room: f32,
}

fn pane_place(app: &App) -> Option<Place> {
    let view = app
        .views
        .iter()
        .find(|view| view.pane == app.workflows.pane)?;
    let geometry = app.geometry().view(view);
    let (screen, _) = app.rt.screen(&view.session)?;
    let content = geometry.content;
    let rows = screen.rows.len().max(1) as f32;
    let used = screen.cursor.map_or(rows, |c| f32::from(c.y) + 1.0);
    let room = content[3] - used * (content[3] / rows) - 16.0;
    Some(Place {
        area: geometry.card,
        header: geometry.header,
        room: room.max(0.0),
    })
}

/// "Run Again From Step 3", when there is a failed step that can start again.
pub(super) fn again_label(run: &Run, runs: &runs::Runs) -> Option<String> {
    if run.active || run.needs_answers {
        return None;
    }
    let at = run.failed_at()?;
    Some(match (&runs.token, runs.protected.first()) {
        (Some(_), Some(place)) => format!("Yes, Run Again on {place}"),
        _ => format!("Run Again From Step {at}"),
    })
}

/// "1 s", "36 s", "2 min 5 s": how long a step took.
pub(super) fn took_word(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0 => "<1 s".to_owned(),
        1..=119 => format!("{secs} s"),
        _ => format!("{} min {} s", secs / 60, secs % 60),
    }
}

fn step_word(run: &Run, at: usize) -> String {
    let took = run.took.get(at).copied().flatten().map(took_word);
    match (run.steps[at], took) {
        (StepState::Passed | StepState::Failed, Some(time)) => time,
        (StepState::NotStarted, _) if run.joined => "Sent".to_owned(),
        (StepState::Unknown, _) if run.joined => "Sent".to_owned(),
        (StepState::NotStarted, _) => "Not started".to_owned(),
        (StepState::Running, _) => "Running".to_owned(),
        (StepState::Passed, _) => "Done".to_owned(),
        (StepState::Failed, _) => "Failed".to_owned(),
        (StepState::Unknown, _) => "Did not report".to_owned(),
    }
}

/// The command of step `at`, as it was shown when the run started.
pub(super) fn command_of(runs: &runs::Runs, run: &Run, at: usize) -> String {
    runs.started(&run.id)
        .and_then(|s| s.commands.get(at))
        .cloned()
        .unwrap_or_else(|| format!("Step {}", at + 1))
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let runs = &app.workflows.runs;
    let Some(run) = runs.shown_run() else { return };
    let _ = (width, height);
    let Some(layout) = Layout::for_app(app) else {
        return;
    };
    scene.start_overlay();
    scene.start_popover();
    kit::popover_surface(scene, layout.card, kit::Radius::Popover, colors);
    if layout.compact {
        let [x, y, w, h] = layout.card;
        let (verdict, tone) = run.verdict();
        let vw = (kit::text_width_w(&verdict, 12.0, kit::Weight::Medium) + 4.0).min(w * 0.5);
        words(
            scene,
            [x + 10.0, y, (w - vw - 24.0).max(0.0), h],
            run.name.clone(),
            colors.text,
            12.5,
            true,
        );
        words(
            scene,
            [x + w - vw - 10.0, y, vw, h],
            verdict,
            tone_ink(tone, colors),
            12.0,
            true,
        );
        return;
    }
    let [x, y, w, _] = layout.card;
    let muted = tokens::text_secondary(colors.dark);
    let faint = tokens::text_tertiary(colors.dark);
    kit::glyph_tile(
        scene,
        [x + PAD, y + 11.0],
        22.0,
        process_tile::TileKind::Action("run"),
        None,
        kit::surface_fill(colors),
        colors,
    );
    let name_w = kit::text_width_w(&run.name, 13.5, kit::Weight::Medium).min(w * 0.4);
    words(
        scene,
        [x + PAD + 32.0, y + 10.0, name_w + 4.0, 24.0],
        run.name.clone(),
        colors.text,
        13.5,
        true,
    );
    let values = runs.started(&run.id).map_or("", |s| s.values.as_str());
    if !values.is_empty() {
        words(
            scene,
            [x + PAD + 40.0 + name_w, y + 10.0, (w * 0.4).max(0.0), 24.0],
            values.to_owned(),
            muted,
            13.0,
            false,
        );
    }
    let (verdict, tone) = run.verdict();
    let ink = tone_ink(tone, colors);
    let vw = kit::text_width_w(&verdict, 12.5, kit::Weight::Medium) + 4.0;
    words(
        scene,
        [x + w - PAD - vw, y + 10.0, vw, 24.0],
        verdict,
        ink,
        12.5,
        true,
    );
    for (at, rect) in &layout.rows {
        let state = if run.joined {
            StepState::NotStarted
        } else {
            run.steps[*at]
        };
        let mid = [rect[0] + 10.0, rect[1] + rect[3] * 0.5];
        mark(scene, mid, state, colors);
        let shown = kit::fit_end(
            &command_of(runs, run, *at),
            13.0,
            kit::Weight::Regular,
            rect[2] - 150.0,
        );
        scene.text(crate::app::gpu::UiText {
            rect: [rect[0] + 30.0, rect[1], rect[2] - 150.0, rect[3]],
            text: text_safe::clean(&shown),
            color: if state == StepState::NotStarted {
                muted
            } else {
                colors.text
            },
            size: 13.0,
            mono: true,
            must_fit: true,
            ..Default::default()
        });
        let word = step_word(run, *at);
        let ww = kit::text_width(&word, 12.0) + 4.0;
        words(
            scene,
            [rect[0] + rect[2] - ww, rect[1], ww, rect[3]],
            word,
            if state == StepState::Failed {
                colors.danger
            } else {
                faint
            },
            12.0,
            false,
        );
        scene.shape(UiShape {
            rect: [rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0],
            fill: tokens::popover_ring(colors.dark),
            ..UiShape::default()
        });
    }
    if layout.hidden > 0 {
        words(
            scene,
            [x + PAD + 30.0, y + 24.0, 200.0, 16.0],
            format!("{} more steps not listed", layout.hidden),
            faint,
            11.0,
            false,
        );
    }
    if let Some(note) = layout.note {
        let (text, color) = match (&runs.message, runs.protected.first()) {
            (Some(message), _) => (message.clone(), colors.danger),
            (None, Some(place)) => (
                format!("{place} is a protected place. Run again on it?"),
                colors.danger,
            ),
            _ if run.needs_answers => (
                "Its values are gone. Start it again from the list.".to_owned(),
                muted,
            ),
            _ => (run.remark().unwrap_or_default(), muted),
        };
        words(scene, note, text, color, 12.0, false);
    }
    for (rect, hit) in &layout.controls {
        let (label, kind) = match hit {
            Hit::Again => (
                again_label(run, runs).unwrap_or_default(),
                kit::ButtonKind::Primary,
            ),
            Hit::Stop => ("Stop".to_owned(), kit::ButtonKind::Destructive),
            Hit::Close => ("Close".to_owned(), kit::ButtonKind::Secondary),
            Hit::Open => continue,
        };
        kit::pill_button(
            scene,
            *rect,
            &label,
            kind,
            kit::ButtonState::default(),
            None,
            colors,
        );
    }
    let _ = layout.rect(&Hit::Close);
}

fn tone_ink(tone: Tone, colors: ChromeColors) -> crate::app::gpu::UiColor {
    match tone {
        Tone::Bad => colors.danger,
        Tone::Good | Tone::Run => colors.status_ink(Status::Succeeded),
        Tone::Quiet => tokens::text_secondary(colors.dark),
    }
}

/// The mark before a step: a tick, a cross, a running dot, or nothing yet.
fn mark(scene: &mut UiScene, at: [f32; 2], state: StepState, colors: ChromeColors) {
    let [x, y] = at;
    let stroke = |scene: &mut UiScene, a: [f32; 2], b: [f32; 2], color| {
        scene.shape(UiShape::stroke(a, b, 1.8, color));
    };
    match state {
        StepState::Passed => {
            let c = colors.status_ink(Status::Succeeded);
            stroke(scene, [x - 5.0, y], [x - 1.5, y + 4.0], c);
            stroke(scene, [x - 1.5, y + 4.0], [x + 5.5, y - 4.5], c);
        }
        StepState::Failed | StepState::Unknown => {
            let c = colors.danger;
            stroke(scene, [x - 4.5, y - 4.5], [x + 4.5, y + 4.5], c);
            stroke(scene, [x - 4.5, y + 4.5], [x + 4.5, y - 4.5], c);
        }
        StepState::Running => scene.shape(UiShape {
            rect: [x - 4.0, y - 4.0, 8.0, 8.0],
            fill: colors.accent,
            radii: [4.0; 4],
            ..UiShape::default()
        }),
        StepState::NotStarted => {}
    }
}

// What a screen reader is told.

const A11Y: u64 = cx::A11Y_CX + 0xF_0000 + 0x3000;

pub(super) fn accessible(app: &App) -> panels::AccessiblePanel {
    let runs = &app.workflows.runs;
    let mut rows = Vec::new();
    if let Some(run) = runs.shown_run() {
        rows.push((A11Y, format!("{}. {}", run.name, run.verdict().0), false));
        for (at, _) in run.steps.iter().enumerate() {
            rows.push((
                A11Y + 0x10 + at as u64,
                format!(
                    "Step {}: {}, {}",
                    at + 1,
                    command_of(runs, run, at),
                    step_word(run, at)
                ),
                false,
            ));
        }
        if let Some(label) = again_label(run, runs) {
            rows.push((A11Y + 1, label, true));
        }
        if run.active {
            rows.push((A11Y + 2, "Stop".into(), false));
        }
        rows.push((A11Y + 3, "Close".into(), false));
    }
    panels::AccessiblePanel {
        id: A11Y + 4,
        label: "Workflow run".into(),
        rows,
    }
}

impl App {
    pub(in crate::app) fn workflows_run_accessible_click(&mut self, node: u64) -> bool {
        if self.workflows.runs.shown.is_none() {
            return false;
        }
        match node.checked_sub(A11Y) {
            Some(1) => self.workflows_run_again(),
            Some(2) => self.workflows_run_stop(),
            Some(3) => self.workflows_run_close(),
            _ => return false,
        }
        true
    }

    pub(in crate::app) fn workflows_run_close(&mut self) {
        self.workflows.runs.shown = None;
        self.workflows.runs.token = None;
        self.workflows.runs.protected.clear();
        self.workflows.runs.message = None;
        self.workflows.runs.expanded = false;
        self.workflows.runs.focus = false;
        self.force_dirty = true;
    }

    /// A key while a run's card is up. While the run is going, every key goes to the pane as it
    /// would without the card (Ctrl-C too), so the person can answer `read`, sudo or [y/N];
    /// the card has the keys only after a click on it. Then Enter runs again from the failed
    /// step, and stopping a step is the chord for "stop" (the primary key and a full stop).
    pub(in crate::app) fn workflows_run_key(&mut self, key: &WinitKey, text: Option<&str>) -> bool {
        use winit::keyboard::NamedKey;
        let going = self.workflows.runs.shown_run().is_some_and(|r| r.active);
        let interrupt = self.modifiers.control_key()
            && matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("c"));
        if going && (!self.workflows.runs.focus || interrupt) {
            self.workflows.runs.focus = false;
            self.workflows_run_to_pane(key, text);
            return true;
        }
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        match key {
            WinitKey::Named(NamedKey::Escape) => self.workflows_run_close(),
            WinitKey::Named(NamedKey::Enter) => self.workflows_run_again(),
            WinitKey::Character(c) if primary && c.as_str() == "." => self.workflows_run_stop(),
            _ => {}
        }
        true
    }

    /// The key, as the pane would have got it with no card.
    fn workflows_run_to_pane(&mut self, key: &WinitKey, text: Option<&str>) {
        let session = self
            .views
            .iter()
            .find(|view| view.pane == self.workflows.pane)
            .map(|view| view.session.clone())
            .or_else(|| self.active_session().map(str::to_owned));
        let pressed = crate::app::input::pressed_key(key, key, self.modifiers);
        if let (Some(session), Some(press)) = (
            session,
            crate::app::input::key_press(&pressed, self.modifiers, text.map(str::to_owned)),
        ) {
            self.send_to(&session, &press);
        }
    }

    /// Typed or composed text while a run is going goes to the pane, unless the card has the keys.
    pub(in crate::app) fn workflows_run_text(&mut self, text: &str) -> bool {
        if !self.workflows.runs.shown_run().is_some_and(|r| r.active) || self.workflows.runs.focus {
            return false;
        }
        let session = self
            .views
            .iter()
            .find(|view| view.pane == self.workflows.pane)
            .map(|view| view.session.clone())
            .or_else(|| self.active_session().map(str::to_owned));
        if let Some(session) = session {
            for c in text.chars() {
                let press = KeyPress {
                    key: Key::Char(c),
                    mods: Default::default(),
                    text: Some(c.to_string()),
                };
                self.send_to(&session, &press);
            }
        }
        true
    }

    pub(in crate::app) fn workflows_run_click(&mut self) {
        let point = self.logical_pointer();
        let Some(layout) = Layout::for_app(self) else {
            return;
        };
        match layout.hit(point) {
            Some(Hit::Again) => self.workflows_run_again(),
            Some(Hit::Stop) => self.workflows_run_stop(),
            Some(Hit::Close) => self.workflows_run_close(),
            Some(Hit::Open) => {
                self.workflows.runs.expanded = true;
                self.force_dirty = true;
            }
            None if !scene::contains(layout.card, point) => self.workflows_run_close(),
            // A click on the card gives it the keys; a click in the pane does not take them.
            None => self.workflows.runs.focus = true,
        }
    }
}
