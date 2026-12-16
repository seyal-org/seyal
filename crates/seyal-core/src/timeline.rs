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
        params: "{pane?|all?, confirm}",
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
        }
    }

    /// Maps the pane header's status word. A word that is none of these is no state.
    pub(crate) fn from_status(status: &str) -> Option<State> {
        Some(match status {
            "working" | "running" => State::Working,
            "approval" | "awaiting_input" => State::NeedsYou,
            "failed" => State::Failed,
            "succeeded" | "completed" => State::Done,
            "idle" => State::Idle,
            "background" => State::Background,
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

struct Seen {
    screen: Arc<Screen>,
    at_ms: u64,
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
    /// The last live (not scrolled back) screen, a pointer only.
    last: Option<Seen>,
    saved_generation: u64,
    saved_screen: Option<Arc<Screen>>,
    last_snap_ms: Option<u64>,
    exit_done: bool,
    saved_any: bool,
}

impl Ring {
    fn bytes(&self) -> usize {
        self.segments.len() * SEGMENT_COST + self.snap_bytes + self.row_bytes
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
        self.saved_screen = None;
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
#[derive(Default)]
pub(crate) struct Recorder {
    rings: HashMap<String, Ring>,
    next_id: u64,
}

impl Recorder {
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

    pub(crate) fn total_bytes(&self) -> usize {
        self.rings.values().map(Ring::bytes).sum()
    }

    #[cfg(test)]
    pub(crate) fn bytes_of(&self, session: &str) -> usize {
        self.rings.get(session).map_or(0, Ring::bytes)
    }

    /// One look at a session. `status` is the pane header's state (None: unknown, nothing
    /// changes); `view` its screen (None when snapshots are not wanted). `mask` is the privacy
    /// masking applied to any text that is kept.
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
        if let Some((state, source)) = status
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
        ring.saved_any = false;
        if view.exited && !ring.exit_done {
            ring.exit_done = true;
            let screen = if scrolled {
                ring.last.as_ref().map(|l| Arc::clone(&l.screen))
            } else {
                Some(Arc::clone(view.screen))
            };
            if let Some(screen) = screen {
                self.save(cfg, ring, &screen, now_ms, Cause::Exit, state, true, mask);
                taken = true;
            }
        }
        if changed && !taken {
            // The screen as it was before the change, then as it is now.
            let before = ring.last.as_ref().map(|l| (Arc::clone(&l.screen), l.at_ms));
            let same = before
                .as_ref()
                .is_some_and(|(b, _)| Arc::ptr_eq(b, view.screen));
            if let Some((screen, at_ms)) = before
                && !ring
                    .saved_screen
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(s, &screen))
            {
                self.save(
                    cfg,
                    ring,
                    &screen,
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
                now_ms,
                Cause::Interval,
                state,
                false,
                mask,
            );
        }
        if ring.saved_any && !scrolled {
            // Later generations are changes since this one.
            ring.saved_generation = view.generation;
        }
        if !scrolled {
            ring.last = Some(Seen {
                screen: Arc::clone(view.screen),
                at_ms: now_ms,
            });
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a snapshot is its screen, time, cause and state; grouping them adds a type used once"
    )]
    fn save(
        &mut self,
        cfg: &Config,
        ring: &mut Ring,
        screen: &Arc<Screen>,
        at_ms: u64,
        cause: Cause,
        state: Option<State>,
        exited: bool,
        mask: &dyn Fn(&str) -> String,
    ) {
        ring.saved_screen = Some(Arc::clone(screen));
        ring.last_snap_ms = Some(at_ms.max(ring.last_snap_ms.unwrap_or(0)));
        ring.saved_any = true;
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

    fn enforce_total(&mut self, cap: usize) {
        while self.total_bytes() > cap {
            let oldest = self
                .rings
                .iter()
                .filter_map(|(k, r)| r.snaps.front().map(|s| (s.id, k.clone())))
                .min();
            let Some((_, key)) = oldest else { break };
            if let Some(ring) = self.rings.get_mut(&key) {
                ring.drop_oldest_snapshot();
            }
        }
    }

    // ---- reading ----------------------------------------------------------------------------

    /// The timeline of a session as the `pane.timeline` answer's lists.
    pub(crate) fn listing(
        &self,
        session: &str,
        since_ms: u64,
        limit: usize,
        now_ms: u64,
    ) -> (Vec<Value>, Vec<Value>, bool) {
        let Some(ring) = self.rings.get(session) else {
            return (vec![], vec![], false);
        };
        let mut segments: Vec<Value> = Vec::new();
        for (i, s) in ring.segments.iter().enumerate() {
            let end = ring.segments.get(i + 1).map(|n| n.start_ms);
            if end.unwrap_or(now_ms) < since_ms {
                continue;
            }
            segments.push(json!({"start_ms": s.start_ms, "end_ms": end,
                "state": s.state.name(), "source": s.source}));
        }
        let mut snapshots: Vec<Value> = ring
            .snaps
            .iter()
            .filter(|s| s.at_ms >= since_ms)
            .map(|s| {
                json!({"id": snap_name(s.id), "at_ms": s.at_ms, "cause": s.cause.name(),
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
            (None, Some(at)) => ring.snaps.iter().rev().find(|s| s.at_ms <= at)?,
            (None, None) => return None,
        };
        let mut data = Vec::with_capacity(snap.rows.iter().map(|r| r.len()).sum());
        for row in &snap.rows {
            data.extend_from_slice(row);
        }
        let meta: Value = serde_json::from_str(&snap.meta).unwrap_or(Value::Null);
        Some(json!({
            "id": snap_name(snap.id), "at_ms": snap.at_ms, "cause": snap.cause.name(),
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

/// The rows of `screen` encoded for a frame, with each wrapped line masked as a whole (a secret
/// that wraps over rows is still one match). A line the masking changes is stored as masked plain
/// text; every other row is stored as it was. Also the masked `Meta` as JSON, without images.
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
        let panes: Vec<(String, String)> = self
            .model
            .locked()
            .panes
            .iter()
            .map(|p| (p.id.clone(), p.session.clone()))
            .collect();
        let has_agents = !self.agents.locked().is_empty();
        if !all && !has_agents {
            let live: HashSet<String> = HashSet::new();
            self.timeline.locked().retain(&live);
            return;
        }
        let agents = if has_agents {
            self.call("agent.list", json!({}))
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let by_location: HashMap<(&str, &str), &Value> = agents
            .iter()
            .filter_map(|a| Some(((a["pane"].as_str()?, a["session"].as_str()?), a)))
            .collect();
        let approvals = self.panes_awaiting_approval();
        let remote: HashSet<String> = self
            .st
            .meta
            .locked()
            .iter()
            .filter(|(_, m)| m.host.is_some())
            .map(|(s, _)| s.clone())
            .collect();
        let literals = self.redactions();
        let mask = |text: &str| self.redact_text(&crate::redact::scrub(text, &literals));
        let now = now_ms();
        let mut live = HashSet::new();
        for (pane, sid) in &panes {
            let agent = by_location.get(&(pane.as_str(), sid.as_str())).copied();
            if !all && agent.is_none() {
                continue;
            }
            let Some(session) = self.session(sid) else {
                continue;
            };
            live.insert(sid.clone());
            let is_remote = remote.contains(sid);
            let pids = if is_remote {
                (None, None)
            } else {
                session.pids()
            };
            let approval = approvals.contains(&(pane.clone(), sid.clone()));
            let status =
                crate::panel_api::lifecycle_status(&session, is_remote, pids, agent, approval)
                    .and_then(|(word, source)| Some((State::from_status(word)?, source)));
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
        // Sessions that are gone, or no longer in scope, are forgotten.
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
        let in_scope = self.timeline_all() || self.agent_session_known(&session);
        let now = now_ms();
        let since = a.since_ms.unwrap_or(0);
        let limit = a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let (segments, snapshots, truncated) =
            self.timeline.locked().listing(&session, since, limit, now);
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

    /// Drops every timeline (`privacy.delete {what:["timeline"]}`).
    pub(crate) fn timeline_delete(&self) {
        self.timeline.locked().clear();
    }

    fn agent_session_known(&self, session: &str) -> bool {
        self.agents.locked().values().any(|a| a.session == session)
    }
}

impl Recorder {
    pub(crate) fn rings_len(&self) -> usize {
        self.rings.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::screen_sync::Mirror;

    fn cfg() -> Config {
        Config {
            states: true,
            snapshots: true,
            interval_ms: 10_000,
            pane_bytes: 4 << 20,
            total_bytes: 32 << 20,
            max_age_ms: 60 * 60_000,
        }
    }

    fn screen(lines: &[&str], cols: u16) -> Arc<Screen> {
        let rows = lines
            .iter()
            .map(|l| {
                let mut r: Vec<Cell> = l
                    .chars()
                    .map(|c| Cell {
                        text: c.to_string(),
                        ..Default::default()
                    })
                    .collect();
                r.resize(usize::from(cols), Cell::default());
                r
            })
            .collect::<Vec<_>>();
        Arc::new(Screen {
            cols,
            wrapped: vec![false; rows.len()],
            rows,
            ..Default::default()
        })
    }

    fn view(s: &Arc<Screen>, generation: u64, exited: bool) -> Option<View<'_>> {
        Some(View {
            screen: s,
            generation,
            exited,
        })
    }

    fn text_of(frame: &Value) -> String {
        let mut m = Mirror::default();
        m.apply(&frame["frame"]).unwrap();
        m.screen
            .rows
            .iter()
            .map(|r| row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    const WORK: Option<(State, &str)> = Some((State::Working, "agent_report"));
    const IDLE: Option<(State, &str)> = Some((State::Idle, "agent_report"));
    fn id(s: &str) -> String {
        s.to_owned()
    }

    #[test]
    fn states_become_segments_and_only_a_change_adds_one() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        for (t, st) in [
            (0, WORK),
            (500, WORK),
            (1000, IDLE),
            (1500, IDLE),
            (2000, WORK),
        ] {
            r.observe(&cfg(), "s", t, st, None, &none);
        }
        let (segs, snaps, truncated) = r.listing("s", 0, 100, 2500);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0]["state"], "working");
        assert_eq!(segs[0]["end_ms"], 1000);
        assert_eq!(segs[2]["end_ms"], Value::Null);
        assert!(snaps.is_empty() && !truncated);
        // since_ms drops segments that ended before it.
        assert_eq!(r.listing("s", 1200, 100, 2500).0.len(), 2);
        assert_eq!(r.listing("s", 0, 2, 2500).0.len(), 2);
        assert!(r.listing("s", 0, 2, 2500).2);
    }

    #[test]
    fn segments_are_capped_and_expire_by_age() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        for i in 0..(MAX_SEGMENTS as u64 * 2) {
            let st = if i % 2 == 0 { WORK } else { IDLE };
            r.observe(&cfg(), "s", i * 10, st, None, &none);
        }
        assert_eq!(r.rings["s"].segments.len(), MAX_SEGMENTS);
        let mut c = cfg();
        c.max_age_ms = 1000;
        r.observe(&c, "s", 1_000_000, None, None, &none);
        assert_eq!(
            r.rings["s"].segments.len(),
            1,
            "the segment covering the cutoff stays"
        );
    }

    #[test]
    fn a_replaced_session_starts_a_new_ring() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        r.observe(&cfg(), "old", 0, WORK, None, &none);
        r.observe(&cfg(), "new", 5, IDLE, None, &none);
        assert_eq!(r.listing("new", 0, 10, 10).0.len(), 1);
        r.retain(&HashSet::from([id("new")]));
        assert!(r.listing("old", 0, 10, 10).0.is_empty());
    }

    #[test]
    fn snapshots_off_keep_no_screen_and_turning_them_off_drops_them() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let s = screen(&["hello"], 10);
        let mut c = cfg();
        c.snapshots = false;
        r.observe(&c, "s", 0, WORK, view(&s, 1, false), &none);
        assert!(r.rings["s"].snaps.is_empty() && r.rings["s"].last.is_none());
        r.observe(&cfg(), "s", 100, WORK, view(&s, 1, false), &none);
        assert_eq!(r.rings["s"].snaps.len(), 1);
        r.observe(&c, "s", 200, WORK, view(&s, 1, false), &none);
        assert!(r.rings["s"].snaps.is_empty());
        assert_eq!(
            r.rings["s"].bytes(),
            r.rings["s"].segments.len() * SEGMENT_COST
        );
    }

    #[test]
    fn state_change_saves_the_screen_before_and_after_and_a_frame_round_trips() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let a = screen(&["building"], 12);
        let b = screen(&["done ok"], 12);
        r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
        r.observe(&cfg(), "s", 2000, IDLE, view(&b, 2, false), &none);
        let (_, snaps, _) = r.listing("s", 0, 10, 3000);
        let causes: Vec<_> = snaps.iter().map(|s| s["cause"].as_str().unwrap()).collect();
        assert_eq!(causes, ["interval", "state"], "{snaps:?}");
        let f = r.frame("s", None, Some(1999)).unwrap();
        assert!(text_of(&f).contains("building"));
        let f = r.frame("s", None, Some(2500)).unwrap();
        assert!(text_of(&f).contains("done ok"));
        assert!(r.frame("s", None, None).is_none());
        let first = snap_number(snaps[0]["id"].as_str().unwrap()).unwrap();
        assert!(text_of(&r.frame("s", Some(first), None).unwrap()).contains("building"));
    }

    #[test]
    fn interval_snapshots_wait_for_the_interval_and_for_a_change() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let a = screen(&["a"], 4);
        let b = screen(&["b"], 4);
        r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
        r.observe(&cfg(), "s", 5_000, WORK, view(&b, 2, false), &none);
        assert_eq!(r.rings["s"].snaps.len(), 1, "inside the interval");
        r.observe(&cfg(), "s", 11_000, WORK, view(&b, 2, false), &none);
        assert_eq!(
            r.rings["s"].snaps.len(),
            2,
            "the change inside the interval is taken now"
        );
        r.observe(&cfg(), "s", 12_000, WORK, view(&b, 2, false), &none);
        assert_eq!(r.rings["s"].snaps.len(), 2, "no change");
        let c = screen(&["c"], 4);
        r.observe(&cfg(), "s", 13_000, WORK, view(&c, 3, false), &none);
        assert_eq!(r.rings["s"].snaps.len(), 2, "inside the interval");
        r.observe(&cfg(), "s", 21_000, WORK, view(&c, 3, false), &none);
        assert_eq!(r.rings["s"].snaps.len(), 3);
    }

    #[test]
    fn exit_takes_one_last_snapshot_once() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let a = screen(&["bye"], 4);
        let end = Some((State::Done, "session_exit"));
        r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
        r.observe(&cfg(), "s", 100, end, view(&a, 1, true), &none);
        r.observe(&cfg(), "s", 200, end, view(&a, 1, true), &none);
        let causes: Vec<_> = r.rings["s"].snaps.iter().map(|s| s.cause.name()).collect();
        assert_eq!(causes, ["interval", "exit"]);
        assert!(r.frame("s", None, Some(150)).unwrap()["frame"]["exited"] == true);
    }

    #[test]
    fn nothing_is_saved_while_the_view_is_scrolled_back() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let live = screen(&["live"], 6);
        let mut old = (*screen(&["old output"], 12)).clone();
        old.scroll.offset = 3;
        let old = Arc::new(old);
        r.observe(&cfg(), "s", 0, WORK, view(&old, 1, false), &none);
        r.observe(&cfg(), "s", 50_000, IDLE, view(&old, 2, false), &none);
        assert!(r.rings["s"].snaps.is_empty());
        // A change of state saves the live screen held before scrolling, never the scrolled view.
        r.observe(&cfg(), "s", 60_000, WORK, view(&live, 3, false), &none);
        r.observe(&cfg(), "s", 61_000, IDLE, view(&old, 4, false), &none);
        for snap in &r.rings["s"].snaps {
            let f = r.frame("s", Some(snap.id), None).unwrap();
            assert!(!text_of(&f).contains("old output"));
        }
    }

    #[test]
    fn identical_rows_share_one_allocation_and_count_once() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let lines = vec!["same line"; 20];
        let a = screen(&lines, 16);
        r.observe(&cfg(), "s", 0, WORK, view(&a, 1, false), &none);
        let ring = &r.rings["s"];
        let snap = &ring.snaps[0];
        assert_eq!(ring.rows.len(), 1);
        assert!(snap.rows.windows(2).all(|w| Arc::ptr_eq(&w[0], &w[1])));
        assert_eq!(ring.row_bytes, snap.rows[0].len() + ROW_COST);
        // The same screen again adds no row bytes.
        let before = ring.row_bytes;
        let b = screen(&lines, 16);
        r.observe(&cfg(), "s", 30_000, IDLE, view(&b, 2, false), &none);
        assert_eq!(r.rings["s"].row_bytes, before);
        // Dropping every snapshot releases every row.
        while r.rings.get_mut("s").unwrap().drop_oldest_snapshot() {}
        assert!(r.rings["s"].rows.is_empty() && r.rings["s"].row_bytes == 0);
    }

    #[test]
    fn caps_hold_under_a_flood_of_changing_screens() {
        let mut r = Recorder::default();
        let none = |t: &str| t.to_owned();
        let mut c = cfg();
        c.interval_ms = 0;
        c.pane_bytes = 128 * 1024;
        c.total_bytes = 192 * 1024;
        for i in 0..3000u64 {
            let lines: Vec<String> = (0..24)
                .map(|l| format!("flood {i} line {l} {}", "x".repeat(40)))
                .collect();
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let s = screen(&refs, 80);
            for session in ["a", "b", "c"] {
                let st = if i % 7 == 0 { WORK } else { IDLE };
                r.observe(&c, session, i * 100, st, view(&s, i + 1, false), &none);
            }
            assert!(r.total_bytes() <= c.total_bytes, "total at {i}");
            for session in ["a", "b", "c"] {
                assert!(r.bytes_of(session) <= c.pane_bytes, "pane at {i}");
                assert!(r.rings[session].snaps.len() <= MAX_SNAPSHOTS);
            }
        }
        assert!(
            r.rings["a"].snaps.len() > 1,
            "something is still kept: {:?}",
            r.rings
                .iter()
                .map(|(k, v)| (k.clone(), v.snaps.len(), v.bytes(), v.row_bytes))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn masking_changes_a_secret_even_across_wrapped_rows_and_drops_images() {
        let mut r = Recorder::default();
        let secret = &["SNTL", "0123456789abcdef"].join("-");
        let mask = |t: &str| t.replace(secret.as_str(), "***");
        // The secret wraps from row 0 into row 1.
        let mut s = (*screen(&["xx SNTL-01234567", "89abcdef tail", "plain"], 16)).clone();
        s.wrapped = vec![true, false, false];
        s.title = format!("t {secret}");
        s.cwd = Some(format!("/tmp/{secret}"));
        s.images = vec![seyal_protocol::screen::ImagePlacement {
            id: 1,
            generation: 1,
            col: 0,
            row: 0,
            x_offset: 0,
            y_offset: 0,
            width: 1,
            height: 1,
            cols: 1,
            rows: 1,
            source: [0; 4],
            z: 0,
        }];
        let s = Arc::new(s);
        r.observe(&cfg(), "s", 0, WORK, view(&s, 1, false), &mask);
        let f = r.frame("s", None, Some(0)).unwrap();
        let t = text_of(&f);
        assert!(t.contains("***") && t.contains("plain"), "{t}");
        assert!(!f.to_string().contains(secret));
        let raw =
            seyal_protocol::screen_sync::b64_decode(f["frame"]["data"].as_str().unwrap()).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("SNTL"));
        assert_eq!(f["frame"]["meta"]["images"], json!([]));
        assert_eq!(f["frame"]["meta"]["title"], "t ***");
    }

    /// Measured, not estimated: run with `--nocapture` to print bytes and CPU per snapshot.
    #[test]
    fn snapshot_cost_is_measured_and_small() {
        let mask = |t: &str| crate::redact::scrub(t, &[]);
        for (rows, cols) in [(24usize, 80u16), (50, 200)] {
            // Distinct, coloured text on every row: the high-water case.
            let mut s = Screen {
                cols,
                ..Default::default()
            };
            for r in 0..rows {
                s.rows.push(
                    (0..usize::from(cols))
                        .map(|c| Cell {
                            text: char::from(b'a' + ((r + c) % 26) as u8).to_string(),
                            fg: Rgb((c % 7) as u8 * 30, 120, (r % 5) as u8 * 40),
                            ..Default::default()
                        })
                        .collect(),
                );
                s.wrapped.push(false);
            }
            let s = Arc::new(s);
            let mut r = Recorder::default();
            let mut c = cfg();
            c.interval_ms = 0;
            let n = 200u64;
            let start = std::time::Instant::now();
            for i in 0..n {
                r.observe(&c, "s", i, None, view(&s, i + 1, false), &mask);
            }
            let per = start.elapsed().as_micros() as f64 / n as f64;
            let ring = &r.rings["s"];
            // Identical screens share every row; the cost of one distinct snapshot:
            let one = {
                let mut r1 = Recorder::default();
                r1.observe(&c, "s", 0, None, view(&s, 1, false), &mask);
                r1.rings["s"].bytes()
            };
            println!(
                "snapshot {rows}x{cols}: {one} bytes distinct, {:.1} us each (identical repeat, {} kept, {} bytes total)",
                per,
                ring.snaps.len(),
                ring.bytes()
            );
            assert!(
                per < 20_000.0,
                "a snapshot should cost well under 20 ms: {per} us"
            );
            assert!(one <= MAX_ONE_SNAPSHOT);
        }
    }
}
