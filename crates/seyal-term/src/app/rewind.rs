//! Rewind, the pure part: what a pane's recorded timeline says, where the scrub handle is, how
//! the keys and the pointer move it, and the words that describe the position. No window, no
//! Core calls: [`rewind_ui`](super::rewind_ui) owns the window side and feeds this what Core
//! answered (`pane.timeline`, `pane.snapshot_at`).

use super::appearance::Status;
use serde_json::Value;
use seyal_protocol::{
    screen::{Rgb, Screen},
    screen_sync::Mirror,
};
use std::sync::Arc;

/// How far the handle lands from the live end and still means "Live" (a share of the track).
const LIVE_SLOP: f32 = 0.012;
/// The shortest span the bar shows, so one lone state does not fill it with a point.
const MIN_SPAN_MS: u64 = 10_000;
/// A bigger step (Shift) is this share of the span.
const BIG_STEP_DIVISOR: u64 = 10;

/// What the recorder says a pane was doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Working,
    NeedsYou,
    Failed,
    Done,
    Idle,
    Background,
    /// The pane header showed nothing then: no claim is made.
    Unknown,
}

impl State {
    pub(super) fn parse(name: &str) -> Self {
        match name {
            "working" => Self::Working,
            "needs_you" => Self::NeedsYou,
            "failed" => Self::Failed,
            "done" => Self::Done,
            "idle" => Self::Idle,
            "background" => Self::Background,
            _ => Self::Unknown,
        }
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Failed => "Failed",
            Self::Done => "Done",
            Self::Idle => "Idle",
            Self::Background => "Waiting on background",
            Self::Unknown => "No status",
        }
    }

    /// The header's own status for it, so colours and marks are the shared ones.
    pub(super) fn status(self) -> Option<Status> {
        match self {
            Self::Working => Some(Status::Working),
            Self::NeedsYou => Some(Status::AwaitingInput),
            Self::Failed => Some(Status::Failed),
            Self::Done => Some(Status::Completed),
            Self::Idle => Some(Status::Idle),
            Self::Background => Some(Status::Background(None)),
            Self::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Snap {
    pub id: String,
    pub at_ms: u64,
}

/// Why no past screen can be shown at a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// `timeline.snapshots` is off: states are recorded, screens are not.
    SnapshotsOff,
    /// Screens are recorded but none is as old as this position.
    NothingYet,
    /// The snapshot was held and has been dropped (age or the byte caps).
    Gone,
}

/// What the pane body should show at the handle's position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Need {
    Live,
    Snapshot(String),
    Missing(Why),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pos {
    Live,
    At(u64),
}

/// A pane's recording as `pane.timeline` listed it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Timeline {
    pub segments: Vec<Segment>,
    pub snapshots: Vec<Snap>,
    pub now_ms: u64,
    /// Whether this pane's states and screens are being kept right now.
    pub states_on: bool,
    pub snapshots_on: bool,
    pub scope: String,
}

impl Timeline {
    pub(super) fn parse(answer: &Value) -> Option<Self> {
        let rec = &answer["recording"];
        let mut segments = Vec::new();
        for s in answer["segments"].as_array()? {
            segments.push(Segment {
                start_ms: s["start_ms"].as_u64()?,
                end_ms: s["end_ms"].as_u64(),
                state: State::parse(s["state"].as_str().unwrap_or("")),
            });
        }
        let mut snapshots = Vec::new();
        for s in answer["snapshots"].as_array()? {
            snapshots.push(Snap {
                id: s["id"].as_str()?.to_owned(),
                at_ms: s["at_ms"].as_u64()?,
            });
        }
        segments.sort_by_key(|s| s.start_ms);
        snapshots.sort_by_key(|s| s.at_ms);
        Some(Self {
            segments,
            snapshots,
            now_ms: answer["now_ms"].as_u64()?,
            states_on: rec["states"].as_bool().unwrap_or(false),
            snapshots_on: rec["snapshots"].as_bool().unwrap_or(false),
            scope: rec["scope"].as_str().unwrap_or("agents").to_owned(),
        })
    }

    /// The oldest time the bar shows.
    pub(super) fn start_ms(&self) -> u64 {
        let first = [
            self.segments.first().map(|s| s.start_ms),
            self.snapshots.first().map(|s| s.at_ms),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(self.now_ms);
        first.min(self.now_ms.saturating_sub(MIN_SPAN_MS))
    }

    pub(super) fn span_ms(&self) -> u64 {
        self.now_ms.saturating_sub(self.start_ms()).max(1)
    }

    /// Why nothing can be shown, in words, when the recorder holds nothing to scrub.
    pub(super) fn nothing_to_scrub(&self) -> Option<String> {
        if !self.segments.is_empty() {
            return None;
        }
        Some(if !self.states_on {
            format!(
                "This pane is not recorded (timeline.states, timeline.scope is {})",
                self.scope
            )
        } else {
            "Nothing is recorded for this pane yet".to_owned()
        })
    }
}

/// The scrub handle over one pane's timeline.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Scrub {
    pub timeline: Timeline,
    pub pos: Pos,
    /// Snapshot ids Core no longer has.
    gone: Vec<String>,
}

impl Scrub {
    pub(super) fn new(timeline: Timeline) -> Self {
        Self {
            timeline,
            pos: Pos::Live,
            gone: Vec::new(),
        }
    }

    pub(super) fn time(&self) -> u64 {
        match self.pos {
            Pos::Live => self.timeline.now_ms,
            Pos::At(t) => t,
        }
    }

    /// Where the handle is along the track, 0 (oldest) to 1 (Live).
    pub(super) fn fraction(&self) -> f32 {
        let start = self.timeline.start_ms();
        (self.time().saturating_sub(start) as f64 / self.timeline.span_ms() as f64) as f32
    }

    /// The position a point `fraction` along the track means; near the end it is Live.
    pub(super) fn pos_at(&self, fraction: f32) -> Pos {
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if fraction >= 1.0 - LIVE_SLOP {
            return Pos::Live;
        }
        let span = self.timeline.span_ms() as f64;
        Pos::At(self.timeline.start_ms() + (f64::from(fraction) * span) as u64)
    }

    pub(super) fn set_fraction(&mut self, fraction: f32) {
        self.pos = self.pos_at(fraction);
    }

    /// Every time a step can land on: the moments a state began and a screen was kept.
    pub(super) fn stops(&self) -> Vec<u64> {
        let start = self.timeline.start_ms();
        let mut stops: Vec<u64> = self
            .timeline
            .segments
            .iter()
            .map(|s| s.start_ms)
            .chain(self.timeline.snapshots.iter().map(|s| s.at_ms))
            .map(|t| t.clamp(start, self.timeline.now_ms))
            .collect();
        stops.push(start);
        stops.sort_unstable();
        stops.dedup();
        stops
    }

    /// One step back (`direction` < 0) or forward in time, to the neighbouring stop; `big` moves
    /// a tenth of the span instead. Stepping forward past the newest stop (or the span) is Live;
    /// back past the oldest stays at the oldest.
    pub(super) fn step(&mut self, direction: i32, big: bool) {
        let (now, start) = (self.timeline.now_ms, self.timeline.start_ms());
        let here = self.time();
        let target = if big {
            let jump = self.timeline.span_ms() / BIG_STEP_DIVISOR;
            if direction < 0 {
                Some(here.saturating_sub(jump.max(1)).max(start))
            } else {
                let to = here.saturating_add(jump.max(1));
                (to < now).then_some(to)
            }
        } else if direction < 0 {
            let stops = self.stops();
            Some(
                stops
                    .iter()
                    .rev()
                    .find(|t| **t < here)
                    .copied()
                    .unwrap_or(start),
            )
        } else {
            self.stops().into_iter().find(|t| *t > here)
        };
        self.pos = match target {
            Some(t) if t < now => Pos::At(t),
            _ => Pos::Live,
        };
    }

    /// Oldest recorded time.
    pub(super) fn oldest(&mut self) {
        self.pos = Pos::At(self.timeline.start_ms());
    }

    pub(super) fn live(&mut self) {
        self.pos = Pos::Live;
    }

    /// The segment holding a time.
    pub(super) fn segment_at(&self, t: u64) -> Option<&Segment> {
        self.timeline
            .segments
            .iter()
            .rev()
            .find(|s| s.start_ms <= t)
            .filter(|s| {
                s.end_ms
                    .is_none_or(|end| t < end || t >= self.timeline.now_ms)
            })
    }

    pub(super) fn state_here(&self) -> Option<State> {
        self.segment_at(self.time()).map(|s| s.state)
    }

    pub(super) fn mark_gone(&mut self, id: &str) {
        if !self.gone.iter().any(|g| g == id) {
            self.gone.push(id.to_owned());
        }
    }

    /// Screens were just turned on: none were kept before this, but later ones will be.
    pub(super) fn snapshots_on(&mut self) {
        self.timeline.snapshots_on = true;
    }

    /// Core said screens are off (the setting changed since the list was read).
    pub(super) fn snapshots_off(&mut self) {
        self.timeline.snapshots_on = false;
    }

    /// What the pane body shows at the handle.
    pub(super) fn need(&self) -> Need {
        let Pos::At(t) = self.pos else {
            return Need::Live;
        };
        match self.timeline.snapshots.iter().rev().find(|s| s.at_ms <= t) {
            Some(snap) if self.gone.contains(&snap.id) => Need::Missing(Why::Gone),
            Some(snap) if self.timeline.snapshots_on => Need::Snapshot(snap.id.clone()),
            _ if !self.timeline.snapshots_on => Need::Missing(Why::SnapshotsOff),
            None => Need::Missing(Why::NothingYet),
            Some(_) => Need::Missing(Why::NothingYet),
        }
    }
}

/// The line under the bar when the body cannot show a past screen, naming the setting where one
/// turns it on.
pub(super) fn why_text(why: Why) -> &'static str {
    match why {
        Why::SnapshotsOff => {
            "Screen history is off \u{b7} turn on timeline.snapshots to see past screens"
        }
        Why::NothingYet => "No screen was recorded this far back",
        Why::Gone => "Screen no longer available",
    }
}

/// A distance in time as the bar's short label: `now`, `-40s`, `-2m`, `-1h05m`.
pub(super) fn relative_label(now_ms: u64, t: u64) -> String {
    let secs = now_ms.saturating_sub(t) / 1000;
    match secs {
        0 => "now".to_owned(),
        1..=59 => format!("-{secs}s"),
        60..=3599 => format!("-{}m", secs / 60),
        _ => format!("-{}h{:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// The same, as a person says it, for a screen reader.
pub(super) fn spoken_ago(now_ms: u64, t: u64) -> String {
    let secs = now_ms.saturating_sub(t) / 1000;
    let unit = |n: u64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    match secs {
        0 => "now".to_owned(),
        1..=59 => format!("{} ago", unit(secs, "second")),
        60..=3599 => format!("{} ago", unit(secs / 60, "minute")),
        _ => {
            let (h, m) = (secs / 3600, secs % 3600 / 60);
            if m == 0 {
                format!("{} ago", unit(h, "hour"))
            } else {
                format!("{} {} ago", unit(h, "hour"), unit(m, "minute"))
            }
        }
    }
}

/// Wall time of a millisecond timestamp, `HH:MM:SS UTC`. UTC because the window has no local
/// time zone source that needs no unsafe code; the label says so.
pub(super) fn clock_label(ms: u64) -> String {
    let day = ms / 1000 % 86_400;
    format!(
        "{:02}:{:02}:{:02} UTC",
        day / 3600,
        day % 3600 / 60,
        day % 60
    )
}

/// What a screen reader says for the handle: `2 minutes ago, Working`.
pub(super) fn value_text(scrub: &Scrub) -> String {
    let when = match scrub.pos {
        Pos::Live => "Live".to_owned(),
        Pos::At(t) => spoken_ago(scrub.timeline.now_ms, t),
    };
    match scrub.state_here() {
        Some(state) => format!("{when}, {}", state.word()),
        None => when,
    }
}

/// The frame of a `pane.snapshot_at` answer as a read-only screen: slightly dimmed, with no
/// cursor, images or prompt marks (the past is looked at, not driven).
pub(super) fn decode_frame(answer: &Value) -> Option<Arc<Screen>> {
    let mut mirror = Mirror::default();
    mirror.apply(&answer["frame"]).ok()?;
    let mut screen = mirror.screen;
    let inner = Arc::make_mut(&mut screen);
    inner.cursor = None;
    inner.images.clear();
    inner.marks.clear();
    inner.mouse = false;
    for cell in inner.rows.iter_mut().flatten() {
        cell.fg = toward(cell.fg, cell.bg, 0.3);
    }
    Some(screen)
}

fn toward(Rgb(r, g, b): Rgb, Rgb(tr, tg, tb): Rgb, amount: f32) -> Rgb {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
}
