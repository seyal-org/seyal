//! A bounded, in-memory record of what happened in a pane: when its state changed (always, unless
//! `timeline.states` is off) and, only when a person turned `timeline.snapshots` on, masked
//! screen snapshots. Nothing here is written to disk, so it is empty after a restart; nothing
//! enters events, `diagnostics.bundle` or `privacy.export`. Recording is visible: `pane.timeline`
//! reports whether states and snapshots are being kept for the pane (SCRIPT-025, no invisible
//! recording), `pane.timeline_clear` and `privacy.delete {what:["timeline"]}` discard it.
//!
//! The state is the one the pane header shows (`panel_api::lifecycle_status`). The supervisor
//! feeds it from its existing 500 ms check, never from the terminal I/O thread. Snapshots keep
//! the compact row encoding of `screen.sync`, so one comes back as an ordinary full frame that
//! `Mirror::apply` decodes. The recorder itself is a plain value that takes the time as an
//! argument, so tests inject a clock.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::api::{Cell, Rgb, Screen};
use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};
use seyal_protocol::screen_sync::{Meta, b64_encode, encode_row};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "pane.timeline",
        description: "What the recorder holds for a pane, in memory only: state segments (working, needs_you, failed, done, idle, background, each with its source) and the list of screen snapshots (id, time, cause, state; no content). recording says whether states and snapshots are being kept for this pane right now. Newest `limit` entries (default 200, at most 512) at or after since_ms; truncated says more were left out",
        scope: "read",
        params: "{pane, since_ms?, limit?}",
    },
    ActionSpec {
        name: "pane.snapshot_at",
        description: "The recorded screen snapshot of a pane nearest at or before at_ms (or the one with this id), as an ordinary full screen.sync frame. Opt-in (timeline.snapshots); rows are masked best effort, images dropped, and the time is not exact (exact:false)",
        scope: "read",
        params: "{pane, at_ms|id}",
    },
    ActionSpec {
        name: "pane.timeline_clear",
        description: "Discard the recorded timeline of a pane, or of every pane with all:true; needs confirm:\"clear\". Recording continues if the settings still allow it",
        scope: "control",
        params: "{pane?|all?, confirm:'clear'}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// State segments kept per pane.
pub(crate) const MAX_SEGMENTS: usize = 512;
/// Snapshots kept per pane (the byte caps usually bind first).
pub(crate) const MAX_SNAPSHOTS: usize = 512;
/// Entries one `pane.timeline` answer lists, and its default.
const MAX_LIMIT: usize = 512;
const DEFAULT_LIMIT: usize = 200;
/// Largest encoded size of one snapshot: its frame, base64 inside the JSON reply, stays under the
/// 4 MiB screen reply budget.
pub(crate) const MAX_ONE_SNAPSHOT: usize = 2 * 1024 * 1024;
/// What one segment, one snapshot record and one distinct row cost against the caps beyond their
/// payload (the record itself, the list slot, the interning entry).
const SEGMENT_COST: usize = 48;
const SNAPSHOT_COST: usize = 128;
const ROW_COST: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Working,
    NeedsYou,
    Failed,
    Done,
    Idle,
    Background,
    /// The pane header shows no state (a stale report, a foreground job with no shell
    /// integration): the timeline says so instead of leaving the last state open.
    Unknown,
}

impl State {
    pub(crate) fn name(self) -> &'static str {
        match self {
            State::Working => "working",
            State::NeedsYou => "needs_you",
            State::Failed => "failed",
            State::Done => "done",
            State::Idle => "idle",
            State::Background => "background",
            State::Unknown => "unknown",
        }
    }

    /// Maps the pane header's status word (`panel_api::process::status`). A test there checks
    /// that every word it can return maps here, so a rename cannot drop a state.
    pub(crate) fn from_status(status: &str) -> Option<State> {
        Some(match status {
            "working" | "running" => State::Working,
            "approval" | "awaiting_input" => State::NeedsYou,
            "failed" => State::Failed,
            "succeeded" | "completed" => State::Done,
            "idle" => State::Idle,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cause {
    State,
    Interval,
    Exit,
}

impl Cause {
    fn name(self) -> &'static str {
        match self {
            Cause::State => "state",
            Cause::Interval => "interval",
            Cause::Exit => "exit",
        }
    }
}

/// The settings the recorder follows, read fresh at each check.
#[derive(Clone, Debug)]
pub(crate) struct Config {
    pub states: bool,
    pub snapshots: bool,
    pub interval_ms: u64,
    pub pane_bytes: usize,
    pub total_bytes: usize,
    pub max_age_ms: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Segment {
    pub start_ms: u64,
    pub state: State,
    pub source: &'static str,
}

struct Snap {
    id: u64,
    at_ms: u64,
    cause: Cause,
    state: Option<State>,
    cols: u16,
    exited: bool,
    /// One encoded row each (wrapped flag, runs); equal rows are one allocation.
    rows: Vec<Arc<[u8]>>,
    /// `Meta` as JSON, masked, without images.
    meta: Box<str>,
}

/// What the supervisor saw of a session's screen this time.
pub(crate) struct View<'a> {
    pub screen: &'a Arc<Screen>,
    pub generation: u64,
    pub exited: bool,
}

/// The last live screen the supervisor saw. It pins a screen the session may already have
/// replaced, so its estimated size counts against the pane's cap.
struct Seen {
    screen: Arc<Screen>,
    generation: u64,
    at_ms: u64,
    bytes: usize,
}

#[derive(Default)]
struct Ring {
    segments: VecDeque<Segment>,
    current: Option<State>,
    snaps: VecDeque<Snap>,
    /// Distinct encoded rows held by snapshots, with how many snapshot rows point at each.
    rows: HashMap<Arc<[u8]>, usize>,
    row_bytes: usize,
    snap_bytes: usize,
    /// The last live (not scrolled back) screen.
    last: Option<Seen>,
    /// Generation of the newest screen a snapshot was attempted for.
    saved_generation: u64,
    last_snap_ms: Option<u64>,
    exit_done: bool,
}

impl Ring {
    fn bytes(&self) -> usize {
        self.segments.len() * SEGMENT_COST
            + self.snap_bytes
            + self.row_bytes
            + self.last.as_ref().map_or(0, |l| l.bytes)
    }

    fn intern(&mut self, bytes: Vec<u8>) -> Arc<[u8]> {
        if let Some(key) = self
            .rows
            .get_key_value(&bytes[..])
            .map(|(k, _)| Arc::clone(k))
        {
            if let Some(n) = self.rows.get_mut(&bytes[..]) {
                *n += 1;
            }
            return key;
        }
        let row: Arc<[u8]> = Arc::from(bytes);
        self.row_bytes += row.len() + ROW_COST;
        self.rows.insert(Arc::clone(&row), 1);
        row
    }

    fn release(&mut self, snap: &Snap) {
        for row in &snap.rows {
            let Some(n) = self.rows.get_mut(&**row) else {
                continue;
            };
            *n -= 1;
            if *n == 0 {
                self.rows.remove(&**row);
                self.row_bytes -= row.len() + ROW_COST;
            }
        }
        self.snap_bytes -= snap_cost(snap);
    }

    fn drop_oldest_snapshot(&mut self) -> bool {
        let Some(snap) = self.snaps.pop_front() else {
            return false;
        };
        self.release(&snap);
        true
    }

    fn clear_snapshots(&mut self) {
        while self.drop_oldest_snapshot() {}
        self.last = None;
    }

    fn expire(&mut self, now_ms: u64, max_age_ms: u64) {
        let cutoff = now_ms.saturating_sub(max_age_ms);
        // A segment lasts until the next one starts: the one that covers the cutoff stays.
        while self.segments.get(1).is_some_and(|s| s.start_ms <= cutoff) {
            self.segments.pop_front();
        }
        while self.snaps.front().is_some_and(|s| s.at_ms < cutoff) {
            self.drop_oldest_snapshot();
        }
    }
}

/// Ids are strings in the action surface.
fn snap_name(id: u64) -> String {
    format!("t{id}")
}

fn snap_number(name: &str) -> Option<u64> {
    name.strip_prefix('t')?.parse().ok()
}

fn snap_cost(s: &Snap) -> usize {
    SNAPSHOT_COST + s.rows.len() * std::mem::size_of::<Arc<[u8]>>() + s.meta.len()
}

/// The recorder: one ring per session.
///
/// Times inside are milliseconds on a monotonic clock since `started`; only what is returned is
/// converted to wall time (`wall0` + monotonic), so a clock jump moves no interval or expiry.
pub(crate) struct Recorder {
    rings: HashMap<String, Ring>,
    next_id: u64,
    started: std::time::Instant,
    wall0: u64,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder::at(now_ms())
    }
}

impl Recorder {
    /// A recorder whose monotonic zero is the wall time `wall0` (ms since the epoch).
    pub(crate) fn at(wall0: u64) -> Recorder {
        Recorder {
            rings: HashMap::new(),
            next_id: 0,
            started: std::time::Instant::now(),
            wall0,
        }
    }

    /// Milliseconds on the monotonic clock now.
    pub(crate) fn mono_now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub(crate) fn wall(&self, mono: u64) -> u64 {
        self.wall0 + mono
    }

    fn mono_of(&self, wall: u64) -> u64 {
        wall.saturating_sub(self.wall0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rings.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.rings.clear();
    }

    pub(crate) fn clear_session(&mut self, session: &str) -> bool {
        self.rings.remove(session).is_some()
    }

    /// Forgets the sessions that no longer exist.
    pub(crate) fn retain(&mut self, live: &HashSet<String>) {
        self.rings.retain(|s, _| live.contains(s));
    }

    pub(crate) fn session_ids(&self) -> Vec<String> {
        self.rings.keys().cloned().collect()
    }

    pub(crate) fn total_bytes(&self) -> usize {
        self.rings.values().map(Ring::bytes).sum()
    }

    #[cfg(test)]
    pub(crate) fn bytes_of(&self, session: &str) -> usize {
        self.rings.get(session).map_or(0, Ring::bytes)
    }

    /// One look at a session at monotonic time `now_ms`. `status` is the pane header's state
    /// (None: the header shows nothing, which closes an open segment as `unknown`); `view` its
    /// screen (None when snapshots are not wanted). `mask` is the privacy masking applied to any
    /// text that is kept.
    pub(crate) fn observe(
        &mut self,
        cfg: &Config,
        session: &str,
        now_ms: u64,
        status: Option<(State, &'static str)>,
        view: Option<View>,
        mask: &dyn Fn(&str) -> String,
    ) {
        let mut ring = self.rings.remove(session).unwrap_or_default();
        if !cfg.states && !ring.segments.is_empty() {
            ring.segments.clear();
        }
        if !cfg.snapshots {
            ring.clear_snapshots();
        }
        let previous_state = ring.current;
        let mut changed = false;
        let next = match status {
            Some(next) => Some(next),
            // Nothing to show where something was: say so.
            None if ring.current.is_some_and(|c| c != State::Unknown) => {
                Some((State::Unknown, "none"))
            }
            None => None,
        };
        if let Some((state, source)) = next
            && ring.current != Some(state)
        {
            changed = ring.current.is_some();
            ring.current = Some(state);
            if cfg.states {
                ring.segments.push_back(Segment {
                    start_ms: now_ms,
                    state,
                    source,
                });
                while ring.segments.len() > MAX_SEGMENTS {
                    ring.segments.pop_front();
                }
            }
        }
        if cfg.snapshots
            && let Some(view) = view
        {
            self.snapshots(cfg, &mut ring, now_ms, changed, previous_state, &view, mask);
        }
        ring.expire(now_ms, cfg.max_age_ms);
        while ring.bytes() > cfg.pane_bytes && ring.drop_oldest_snapshot() {}
        if ring.bytes() > cfg.pane_bytes {
            ring.last = None;
        }
        self.rings.insert(session.to_owned(), ring);
        self.enforce_total(cfg.total_bytes);
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one decision point over the ring, the settings and one look at a screen"
    )]
    fn snapshots(
        &mut self,
        cfg: &Config,
        ring: &mut Ring,
        now_ms: u64,
        changed: bool,
        previous_state: Option<State>,
        view: &View,
        mask: &dyn Fn(&str) -> String,
    ) {
        // A viewport scrolled back shows old output, not the pane: no snapshot, and it does not
        // become the screen a later state change would save.
        let scrolled = view.screen.scroll.offset > 0;
        let state = ring.current;
        let mut taken = false;
        if view.exited && !ring.exit_done {
            ring.exit_done = true;
            let screen = if scrolled {
                ring.last
                    .as_ref()
                    .map(|l| (Arc::clone(&l.screen), l.generation))
            } else {
                Some((Arc::clone(view.screen), view.generation))
            };
            if let Some((screen, generation)) = screen {
                self.save(
                    cfg,
                    ring,
                    &screen,
                    generation,
                    now_ms,
                    Cause::Exit,
                    state,
                    true,
                    mask,
                );
                taken = true;
            }
        }
        if changed && !taken {
            // The screen as it was before the change, then as it is now.
            let before = ring
                .last
                .as_ref()
                .map(|l| (Arc::clone(&l.screen), l.generation, l.at_ms));
            let same = before
                .as_ref()
                .is_some_and(|(_, generation, _)| *generation == view.generation);
            if let Some((screen, generation, at_ms)) = before
                && generation != ring.saved_generation
            {
                self.save(
                    cfg,
                    ring,
                    &screen,
                    generation,
                    at_ms,
                    Cause::State,
                    previous_state,
                    false,
                    mask,
                );
            }
            if !same && !scrolled {
                self.save(
                    cfg,
                    ring,
                    view.screen,
                    view.generation,
                    now_ms,
                    Cause::State,
                    state,
                    false,
                    mask,
                );
            }
            taken = true;
        }
        if !taken
            && !scrolled
            && view.generation > ring.saved_generation
            && ring
                .last_snap_ms
                .is_none_or(|t| now_ms.saturating_sub(t) >= cfg.interval_ms)
        {
            self.save(
                cfg,
                ring,
                view.screen,
                view.generation,
                now_ms,
                Cause::Interval,
                state,
                false,
                mask,
            );
        }
        if !scrolled {
            let bytes = match &ring.last {
                Some(l) if l.generation == view.generation => l.bytes,
                _ => screen_bytes(view.screen),
            };
            ring.last = Some(Seen {
                screen: Arc::clone(view.screen),
                generation: view.generation,
                at_ms: now_ms,
                bytes,
            });
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a snapshot is its screen, generation, time, cause and state; grouping them adds a type used once"
    )]
    fn save(
        &mut self,
        cfg: &Config,
        ring: &mut Ring,
        screen: &Arc<Screen>,
        generation: u64,
        at_ms: u64,
        cause: Cause,
        state: Option<State>,
        exited: bool,
        mask: &dyn Fn(&str) -> String,
    ) {
        // Attempted, so a refused (too large) screen is not tried again until it changes.
        ring.saved_generation = ring.saved_generation.max(generation);
        ring.last_snap_ms = Some(at_ms.max(ring.last_snap_ms.unwrap_or(0)));
        let Some((rows, meta)) = encode(screen, mask) else {
            return;
        };
        let size: usize = rows.iter().map(Vec::len).sum::<usize>() + meta.len();
        if size > MAX_ONE_SNAPSHOT || size > cfg.pane_bytes {
            return;
        }
        let rows: Vec<Arc<[u8]>> = rows.into_iter().map(|r| ring.intern(r)).collect();
        self.next_id += 1;
        let snap = Snap {
            id: self.next_id,
            at_ms,
            cause,
            state,
            cols: screen.cols,
            exited,
            rows,
            meta: meta.into_boxed_str(),
        };
        ring.snap_bytes += snap_cost(&snap);
        ring.snaps.push_back(snap);
        while ring.snaps.len() > MAX_SNAPSHOTS {
            ring.drop_oldest_snapshot();
        }
    }

    /// Brings every ring under `cap` in this order: the oldest snapshots, then held screens,
    /// then the oldest segments of the ring with the most (each ring keeps one). A cap too small
    /// for one segment per ring is exceeded rather than made to forget a pane.
    fn enforce_total(&mut self, cap: usize) {
        while self.total_bytes() > cap {
            let oldest = self
                .rings
                .iter()
                .filter_map(|(k, r)| r.snaps.front().map(|s| (s.id, k.clone())))
                .min();
            if let Some((_, key)) = oldest {
                if let Some(ring) = self.rings.get_mut(&key) {
                    ring.drop_oldest_snapshot();
                }
                continue;
            }
            if let Some(ring) = self.rings.values_mut().find(|r| r.last.is_some()) {
                ring.last = None;
                continue;
            }
            let most = self
                .rings
                .iter()
                .filter(|(_, r)| r.segments.len() > 1)
                .max_by_key(|(_, r)| r.segments.len())
                .map(|(k, _)| k.clone());
            let Some(key) = most else { break };
            if let Some(ring) = self.rings.get_mut(&key) {
                ring.segments.pop_front();
            }
        }
    }

    // ---- reading ----------------------------------------------------------------------------

    /// The timeline of a session as the `pane.timeline` answer's lists.
    pub(crate) fn listing(
        &self,
        session: &str,
        since_wall: u64,
        limit: usize,
        now_ms: u64,
    ) -> (Vec<Value>, Vec<Value>, bool) {
        let Some(ring) = self.rings.get(session) else {
            return (vec![], vec![], false);
        };
        let since_ms = self.mono_of(since_wall);
        let mut segments: Vec<Value> = Vec::new();
        for (i, s) in ring.segments.iter().enumerate() {
            let end = ring.segments.get(i + 1).map(|n| n.start_ms);
            if end.unwrap_or(now_ms) < since_ms {
                continue;
            }
            segments.push(
                json!({"start_ms": self.wall(s.start_ms), "end_ms": end.map(|e| self.wall(e)),
                "state": s.state.name(), "source": s.source}),
            );
        }
        let mut snapshots: Vec<Value> = ring
            .snaps
            .iter()
            .filter(|s| s.at_ms >= since_ms)
            .map(|s| {
                json!({"id": snap_name(s.id), "at_ms": self.wall(s.at_ms), "cause": s.cause.name(),
                "state": s.state.map(State::name)})
            })
            .collect();
        let truncated = segments.len() > limit || snapshots.len() > limit;
        if segments.len() > limit {
            segments.drain(..segments.len() - limit);
        }
        if snapshots.len() > limit {
            snapshots.drain(..snapshots.len() - limit);
        }
        (segments, snapshots, truncated)
    }

    /// The snapshot with `id` (as `pane.timeline` lists it), else the newest at or before `at_ms`, as a full `screen.sync` frame.
    pub(crate) fn frame(
        &self,
        session: &str,
        id: Option<u64>,
        at_ms: Option<u64>,
    ) -> Option<Value> {
        let ring = self.rings.get(session)?;
        let snap = match (id, at_ms) {
            (Some(id), _) => ring.snaps.iter().find(|s| s.id == id)?,
            (None, Some(at)) if at < self.wall0 => return None,
            (None, Some(at)) => {
                let at = self.mono_of(at);
                ring.snaps.iter().rev().find(|s| s.at_ms <= at)?
            }
            (None, None) => return None,
        };
        let mut data = Vec::with_capacity(snap.rows.iter().map(|r| r.len()).sum());
        for row in &snap.rows {
            data.extend_from_slice(row);
        }
        let meta: Value = serde_json::from_str(&snap.meta).unwrap_or(Value::Null);
        Some(json!({
            "id": snap_name(snap.id), "at_ms": self.wall(snap.at_ms), "cause": snap.cause.name(),
            "state": snap.state.map(State::name),
            "frame": {
                "session": session, "generation": snap.id, "base": 0,
                "cols": snap.cols, "nrows": snap.rows.len(), "exited": snap.exited,
                "meta": meta, "rows": (0..snap.rows.len()).collect::<Vec<_>>(),
                "data": b64_encode(&data),
            },
        }))
    }
}

// ---- encoding with masking --------------------------------------------------------------------

/// The text of a row for matching: a blank cell is a space and a wide glyph's spacer is skipped.
fn row_text(row: &[Cell]) -> String {
    let mut out = String::new();
    let mut skip = false;
    for cell in row {
        if std::mem::take(&mut skip) {
            continue;
        }
        skip = cell.flags & seyal_protocol::screen::WIDE != 0;
        if cell.text.is_empty() {
            out.push(' ');
        } else {
            out.push_str(&cell.text);
        }
    }
    out
}

/// A row of plain text in the screen's default colours, `cols` cells wide.
fn plain_row(text: &[char], cols: usize, fg: Rgb, bg: Rgb) -> Vec<Cell> {
    let mut row: Vec<Cell> = text
        .iter()
        .take(cols)
        .map(|c| Cell {
            text: c.to_string(),
            fg,
            bg,
            flags: 0,
        })
        .collect();
    row.resize(
        cols,
        Cell {
            text: String::new(),
            fg,
            bg,
            flags: 0,
        },
    );
    row
}

/// Text for matching across rows: box-drawing and `|` frame characters removed, ends trimmed.
/// A full-screen program draws its own frames and wraps its own lines, so what its screen shows
/// as two rows of a frame can be one token.
fn unframed(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(*c, '\u{2500}'..='\u{259F}' | '|'))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Estimated heap size of a screen: the cell grid, each cell's text allocation, the row flags
/// and the strings. An estimate (allocator rounding differs), used to count a held screen
/// against the caps.
pub(crate) fn screen_bytes(s: &Screen) -> usize {
    let cell = std::mem::size_of::<Cell>();
    let rows: usize = s
        .rows
        .iter()
        .map(|r| {
            std::mem::size_of::<Vec<Cell>>()
                + r.len() * cell
                + r.iter()
                    .filter(|c| !c.text.is_empty())
                    .map(|c| c.text.len().next_multiple_of(16))
                    .sum::<usize>()
        })
        .sum();
    rows + s.wrapped.len()
        + s.title.len()
        + s.cwd.as_ref().map_or(0, String::len)
        + s.marks.len() * std::mem::size_of::<seyal_protocol::screen::PromptMark>()
        + s.images.len() * std::mem::size_of::<seyal_protocol::screen::ImagePlacement>()
        + std::mem::size_of::<Screen>()
}

/// The masking snapshots use: the same passes as `privacy.export` (credential shapes, then the
/// configured literals), with the literals read once by the caller, not per line.
pub(crate) fn masker(literals: Vec<String>) -> impl Fn(&str) -> String {
    move |text| {
        let text = crate::redact::scrub(text, &[]);
        crate::redact::mask_literals(&crate::redact::redact(&text), &literals, "***")
    }
}

const REDACTED_ROW: &str = "[redacted]";

/// The rows of `screen` encoded for a frame. Masking runs three ways, because what a person sees
/// as one token is not always one terminal line: each soft-wrapped line as a whole; each row with
/// frame characters removed; and runs of two or three adjacent rows joined without their frames
/// (a full-screen program wraps and frames by itself). A line the masking changes is stored as
/// masked plain text; a row that only hides a secret in such a run is replaced by `[redacted]`.
/// Every other row is stored as it was. Also the masked `Meta` as JSON, without images.
fn encode(screen: &Screen, mask: &dyn Fn(&str) -> String) -> Option<(Vec<Vec<u8>>, String)> {
    let cols = usize::from(screen.cols);
    let n = screen.rows.len();
    let wrapped = |i: usize| screen.wrapped.get(i).copied().unwrap_or(false);
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let mut j = i;
        while wrapped(j) && j + 1 < n {
            j += 1;
        }
        let text: String = (i..=j).map(|r| row_text(&screen.rows[r])).collect();
        let text = text.trim_end();
        let intact = screen.rows[i..=j].iter().all(|r| r.len() == cols);
        let masked = (!text.is_empty()).then(|| mask(text)).filter(|m| m != text);
        match masked {
            Some(masked) if cols > 0 => {
                let chars: Vec<char> = masked.chars().collect();
                for (k, r) in (i..=j).enumerate() {
                    let part = chars.get(k * cols..).unwrap_or(&[]);
                    let row = plain_row(part, cols, screen.foreground, screen.background);
                    let mut bytes = Vec::new();
                    encode_row(&mut bytes, &row, wrapped(r));
                    out.push(bytes);
                }
            }
            _ if intact => {
                for (r, row) in screen.rows.iter().enumerate().take(j + 1).skip(i) {
                    let mut bytes = Vec::new();
                    encode_row(&mut bytes, row, wrapped(r));
                    out.push(bytes);
                }
            }
            _ => {
                // A row of the wrong width cannot be decoded: keep its text, fitted.
                let chars: Vec<char> = text.chars().collect();
                for (k, r) in (i..=j).enumerate() {
                    let part = chars.get(k * cols..).unwrap_or(&[]);
                    let row = plain_row(part, cols, screen.foreground, screen.background);
                    let mut bytes = Vec::new();
                    encode_row(&mut bytes, &row, wrapped(r));
                    out.push(bytes);
                }
            }
        }
        i = j + 1;
    }
    if cols > 0 {
        let flat: Vec<String> = screen.rows.iter().map(|r| unframed(&row_text(r))).collect();
        let clean: Vec<bool> = flat.iter().map(|t| t.is_empty() || mask(t) == *t).collect();
        let mut hidden = vec![false; n];
        for width in [2usize, 3] {
            for start in 0..n.saturating_sub(width - 1) {
                let span = start..start + width;
                if flat[span.clone()].iter().any(String::is_empty)
                    || !clean[span.clone()].iter().all(|c| *c)
                {
                    continue;
                }
                // The fewest rows that still hide a secret together: a row that is not needed
                // is left alone.
                let (mut lo, mut hi) = (span.start, span.end);
                let dirty = |lo: usize, hi: usize| {
                    let joined: String = flat[lo..hi].concat();
                    mask(&joined) != joined
                };
                if !dirty(lo, hi) {
                    continue;
                }
                while hi - lo > 2 && dirty(lo + 1, hi) {
                    lo += 1;
                }
                while hi - lo > 2 && dirty(lo, hi - 1) {
                    hi -= 1;
                }
                // Inside one soft-wrapped line the whole-line pass above already masked it.
                if (lo..hi - 1).all(wrapped) {
                    continue;
                }
                for flag in &mut hidden[lo..hi] {
                    *flag = true;
                }
            }
        }
        let chars: Vec<char> = REDACTED_ROW.chars().collect();
        for (r, hide) in hidden.iter().enumerate() {
            if *hide {
                let row = plain_row(&chars, cols, screen.foreground, screen.background);
                let mut bytes = Vec::new();
                encode_row(&mut bytes, &row, wrapped(r));
                out[r] = bytes;
            }
        }
    }
    let mut meta = serde_json::to_value(Meta::of(screen)).ok()?;
    meta["images"] = json!([]);
    for key in ["title", "cwd"] {
        if let Some(text) = meta[key].as_str() {
            meta[key] = json!(mask(text));
        }
    }
    Some((out, meta.to_string()))
}

// ---- the runtime's side -----------------------------------------------------------------------

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The recorded state for what the pane header shows. The header says `idle` for an agent that
/// is idle with background work and puts the background in the row's `wait`; the timeline reads
/// the same report to tell the two apart. No header status is no state (`Unknown` once one was
/// recorded).
pub(crate) fn state_of(
    header: Option<(&'static str, &'static str)>,
    agent: Option<&Value>,
) -> Option<(State, &'static str)> {
    let (word, source) = header?;
    let state = State::from_status(word)?;
    if state == State::Idle
        && source == "agent_report"
        && agent.is_some_and(|a| a["report"]["wait"]["kind"] == "background")
    {
        return Some((State::Background, source));
    }
    Some((state, source))
}

#[derive(Deserialize)]
struct Timeline {
    pane: String,
    since_ms: Option<u64>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct At {
    pane: String,
    at_ms: Option<u64>,
    id: Option<String>,
}

#[derive(Deserialize)]
struct Clear {
    pane: Option<String>,
    all: Option<bool>,
    confirm: Option<String>,
}

impl Runtime {
    pub(crate) fn timeline_config(&self) -> Config {
        let s = self.settings.locked();
        let int = |k: &str| s.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        let flag = |k: &str| s.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        Config {
            states: flag("timeline.states"),
            snapshots: flag("timeline.snapshots"),
            interval_ms: int("timeline.snapshot_interval_secs") * 1000,
            pane_bytes: int("timeline.pane_bytes") as usize,
            total_bytes: int("timeline.total_bytes") as usize,
            max_age_ms: int("timeline.max_age_mins") * 60_000,
        }
    }

    fn timeline_all(&self) -> bool {
        self.setting_str("timeline.scope") == "all"
    }

    /// The supervisor's 500 ms check: one look at each pane that is in scope. It does nothing
    /// when both kinds of recording are off, and runs on the supervisor thread only.
    pub(crate) fn track_timeline(self: &Arc<Self>) {
        let cfg = self.timeline_config();
        if !cfg.states && !cfg.snapshots {
            let mut rec = self.timeline.locked();
            if !rec.is_empty() {
                rec.clear();
            }
            return;
        }
        let all = self.timeline_all();
        let views = self.agent_status_views();
        if !all && views.is_empty() {
            self.end_open_segments_out_of_scope(&cfg, &HashSet::new());
            self.forget_timelines_of_gone_sessions();
            return;
        }
        let by_location: HashMap<(&str, &str), &Value> = views
            .iter()
            .map(|(pane, session, view)| ((pane.as_str(), session.as_str()), view))
            .collect();
        let panes: Vec<(String, String)> = self
            .model
            .locked()
            .panes
            .iter()
            .map(|p| (p.id.clone(), p.session.clone()))
            .collect();
        let approvals = self.panes_awaiting_approval();
        // Sessions known to run here; one whose location is unknown is not (#431).
        let local: HashSet<String> = self
            .st
            .meta
            .locked()
            .iter()
            .filter(|(_, m)| !m.off_this_machine())
            .map(|(s, _)| s.clone())
            .collect();
        // Read once per check, and only when screens are kept.
        let mask = masker(if cfg.snapshots {
            self.redactions()
        } else {
            Vec::new()
        });
        let now = self.timeline.locked().mono_now();
        let mut visited: HashSet<&str> = HashSet::new();
        for (pane, sid) in &panes {
            let agent = by_location.get(&(pane.as_str(), sid.as_str())).copied();
            if !all && agent.is_none() {
                continue;
            }
            let Some(session) = self.session(sid) else {
                continue;
            };
            visited.insert(sid.as_str());
            let is_remote = !local.contains(sid);
            let pids = if is_remote {
                (None, None)
            } else {
                session.pids()
            };
            let approval = approvals.contains(&(pane.clone(), sid.clone()));
            let header = crate::panel_api::lifecycle_status(
                session.process_evidence(),
                is_remote,
                pids,
                agent,
                approval,
            );
            let status = state_of(header, agent);
            let snap = cfg.snapshots.then(|| session.snapshot());
            let view = snap.as_ref().map(|s| View {
                screen: &s.screen,
                generation: s.generation,
                exited: s.exited,
            });
            self.timeline
                .locked()
                .observe(&cfg, sid, now, status, view, &mask);
        }
        let visited: HashSet<String> = visited.into_iter().map(str::to_owned).collect();
        self.end_open_segments_out_of_scope(&cfg, &visited);
        self.forget_timelines_of_gone_sessions();
    }

    /// A pane that left the scope (its agent was removed) is no longer looked at, so its open
    /// segment ends as `unknown` once, instead of claiming a state nobody checks.
    fn end_open_segments_out_of_scope(&self, cfg: &Config, visited: &HashSet<String>) {
        let mut rec = self.timeline.locked();
        let now = rec.mono_now();
        for session in rec.session_ids() {
            if !visited.contains(&session) {
                rec.observe(cfg, &session, now, None, None, &|t| t.to_owned());
            }
        }
    }

    /// A ring lives as long as its session does, whatever the scope: an agent that finished
    /// leaves its record until the pane's session goes.
    fn forget_timelines_of_gone_sessions(&self) {
        if self.timeline.locked().is_empty() {
            return;
        }
        let live: HashSet<String> = self.sessions.locked().keys().cloned().collect();
        self.timeline.locked().retain(&live);
    }

    pub(crate) fn timeline_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "pane.timeline" => self.pane_timeline(params(p)?),
            "pane.snapshot_at" => self.pane_snapshot_at(params(p)?),
            "pane.timeline_clear" => self.pane_timeline_clear(params(p)?),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// The session of a pane, for a caller that may read it: a caller limited to some sessions
    /// needs this one among them (a read of the same terminal as `session.read`).
    fn timeline_session(&self, pane: &str) -> Result<String, crate::proto::ErrorBody> {
        let session = self
            .pane_session(pane)
            .ok_or_else(|| err("not_found", format!("no pane {pane}")))?;
        let caller = crate::access::current();
        if caller
            .sessions
            .as_ref()
            .is_some_and(|l| !l.iter().any(|s| s == &session))
        {
            return Err(err(
                "denied",
                format!("this connection may not read the terminal of pane {pane}"),
            ));
        }
        Ok(session)
    }

    fn pane_timeline(self: &Arc<Self>, a: Timeline) -> CallResult {
        let session = self.timeline_session(&a.pane)?;
        let cfg = self.timeline_config();
        let in_scope = self.timeline_all() || self.agent_in_pane(&a.pane, &session);
        let since = a.since_ms.unwrap_or(0);
        let limit = a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let (now, segments, snapshots, truncated) = {
            let rec = self.timeline.locked();
            let mono = rec.mono_now();
            let (segments, snapshots, truncated) = rec.listing(&session, since, limit, mono);
            (rec.wall(mono), segments, snapshots, truncated)
        };
        Ok(json!({
            "pane": a.pane, "session": session,
            "recording": {"states": cfg.states && in_scope,
                "snapshots": cfg.snapshots && in_scope,
                "scope": self.setting_str("timeline.scope"), "memory_only": true},
            "since_ms": since, "now_ms": now,
            "segments": segments, "snapshots": snapshots, "truncated": truncated,
        }))
    }

    fn pane_snapshot_at(self: &Arc<Self>, a: At) -> CallResult {
        let session = self.timeline_session(&a.pane)?;
        if a.at_ms.is_some() == a.id.is_some() {
            return Err(err("invalid_params", "give exactly one of at_ms or id"));
        }
        if !self.timeline_config().snapshots {
            return Err(err(
                "disabled",
                "screen snapshots are off; a person enables timeline.snapshots (nothing was recorded)",
            ));
        }
        let id =
            match &a.id {
                Some(name) => Some(snap_number(name).ok_or_else(|| {
                    err("invalid_params", "id is a snapshot id from pane.timeline")
                })?),
                None => None,
            };
        let found = self.timeline.locked().frame(&session, id, a.at_ms);
        let mut out = found.ok_or_else(|| {
            err(
                "not_found",
                "no snapshot of this pane at or before that time",
            )
        })?;
        out["pane"] = json!(a.pane);
        out["session"] = json!(session);
        // The time is the snapshot's, not the requested one; masking is best effort.
        out["exact"] = json!(false);
        out["redacted"] = json!(true);
        Ok(out)
    }

    fn pane_timeline_clear(self: &Arc<Self>, a: Clear) -> CallResult {
        if a.confirm.as_deref() != Some("clear") {
            return Err(err("confirm_required", "repeat with confirm:\"clear\""));
        }
        self.require_person_for_timeline()?;
        let caller = crate::access::current();
        if a.all == Some(true) && caller.restricted() {
            return Err(err(
                "denied",
                "all:true is not for a target-limited connection",
            ));
        }
        match (a.pane, a.all == Some(true)) {
            (Some(pane), false) => {
                let session = self.timeline_session(&pane)?;
                let cleared = self.timeline.locked().clear_session(&session);
                Ok(json!({"pane": pane, "cleared": u32::from(cleared)}))
            }
            (None, true) => {
                let mut rec = self.timeline.locked();
                let n = rec.rings_len();
                rec.clear();
                Ok(json!({"cleared": n}))
            }
            _ => Err(err("invalid_params", "give pane, or all:true")),
        }
    }

    /// The one rule for erasing the record: a grant (an agent's token) cannot, or an agent could
    /// clear what shows its own pane's history. A person's own connection, which holds no grant
    /// token, or a caller with the approve scope can.
    pub(crate) fn require_person_for_timeline(&self) -> Result<(), crate::proto::ErrorBody> {
        let caller = crate::access::current();
        if caller.is_grant() && !caller.has("approve") {
            return Err(err(
                "denied",
                "erasing the timeline needs the approve scope; a grant cannot erase the record",
            ));
        }
        Ok(())
    }

    /// Drops every timeline (`privacy.delete {what:["timeline"]}`), under the rule above.
    pub(crate) fn timeline_delete(&self) -> Result<(), crate::proto::ErrorBody> {
        self.require_person_for_timeline()?;
        self.timeline.locked().clear();
        Ok(())
    }

    /// The recorder's own condition for the `agents` scope: an agent registered on this pane
    /// and session.
    fn agent_in_pane(&self, pane: &str, session: &str) -> bool {
        self.agents
            .locked()
            .values()
            .any(|a| a.session == session && a.pane.as_deref() == Some(pane))
    }
}

impl Recorder {
    pub(crate) fn rings_len(&self) -> usize {
        self.rings.len()
    }
}

#[cfg(test)]
mod tests;
