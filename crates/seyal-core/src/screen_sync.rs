//! Screen sync, version 1: how a window that is not in the service's process follows terminals.
//!
//! `screen.sync` is a pull protocol, so nothing queues per client and a slow client cannot grow
//! the service: the client says which generation of each session it holds, the service answers
//! with what changed since (a full frame, or only the rows changed after that generation) and
//! waits, up to `wait_ms`, when nothing has. Rows carry the generation at which they last changed
//! (`Tracker`), so a diff needs no history. The client can resume from any generation it holds;
//! a different service `epoch`, a resize, or a generation the service cannot diff from yields a
//! full frame instead. Rows travel in a compact binary encoding (base64 inside the JSON frame).
//! Input, resize, mouse and paste are the existing `session.*` actions.

use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::sync::LockExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::engine::api::Screen;
use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};
// The wire form (row codec, `Meta`, the client's `Mirror`) lives in the contract crate.
pub use seyal_protocol::screen_sync::*;

const DEFAULT_BUDGET: usize = 1 << 20;
const MIN_BUDGET: usize = 4096;
/// Three MiB of row data: base64 inside the JSON frame stays under `SCREEN_FRAME_BYTES`.
const MAX_BUDGET: usize = 3 * 1024 * 1024;
const MAX_WAIT_MS: u64 = 30_000;
const MAX_SESSIONS: usize = 256;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "screen.sync",
        description: "Follow terminal screens: send the generation held per session, get a full frame or only the rows changed since it; waits up to wait_ms when nothing changed; max_bytes bounds one answer and pending:true asks for an immediate next call",
        scope: "read",
        params: "{version?:1, epoch?, sessions:[{session, generation}], wait_ms?, max_bytes?}",
    },
    ActionSpec {
        name: "screen.image",
        description: "Pixels of an inline image a screen.sync placement names, as base64 RGBA: fetched on demand by (session, id) in chunks of at most 1 MiB of pixels (offset, length; the answer names total); the answer carries the generation held now; images over 32 MiB are refused",
        scope: "read",
        params: "{session, image, offset?, length?}",
    },
    ActionSpec {
        name: "session.theme",
        description: "Set a terminal's default colours (what programs see when they ask); a missing or null theme restores the engine default. Also sets its default cursor shape and blink, which a program may override with DECSCUSR. Supply cursor_style when setting cursor_blink",
        scope: "input",
        params: "{session, theme?:{foreground,background,cursor,accent,ansi:[16 x [r,g,b]],palette?}, cursor_style?:block|bar|underline, cursor_blink?:bool}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// Counter and condvar the sessions ring when their screen changes.
#[derive(Default)]
pub struct Bell {
    n: Mutex<u64>,
    cv: Condvar,
}

impl Bell {
    pub fn ring(&self) {
        *self.n.locked() += 1;
        self.cv.notify_all();
    }
    fn count(&self) -> u64 {
        *self.n.locked()
    }
    fn wait_after(&self, seen: u64, timeout: Duration) {
        drop(crate::runtime::lifecycle::wait_timeout_while(
            &self.n,
            &self.cv,
            timeout,
            |n| *n == seen,
        ));
    }
}

/// Service-side state: the change bell and one row tracker per session.
pub struct ScreenSync {
    pub bell: Arc<Bell>,
    epoch: u64,
    trackers: Mutex<HashMap<String, Tracker>>,
}

impl Default for ScreenSync {
    fn default() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        ScreenSync {
            bell: Arc::default(),
            // Differs between service runs; the pid keeps two starts in one nanosecond apart.
            epoch: nanos ^ (u64::from(std::process::id()) << 40) | 1,
            trackers: Mutex::default(),
        }
    }
}

/// The last screen seen for a session and when each of its rows last changed.
struct Tracker {
    screen: Arc<Screen>,
    generation: u64,
    /// Oldest generation a client may hold and still be sent a diff.
    base: u64,
    row_gen: Vec<u64>,
}

impl Tracker {
    fn new(screen: Arc<Screen>, generation: u64) -> Tracker {
        Tracker {
            row_gen: vec![generation; screen.rows.len()],
            screen,
            generation,
            base: generation,
        }
    }

    fn observe(&mut self, screen: &Arc<Screen>, generation: u64) {
        if generation <= self.generation {
            return;
        }
        if screen.rows.len() != self.screen.rows.len() || screen.cols != self.screen.cols {
            *self = Tracker::new(Arc::clone(screen), generation);
            return;
        }
        if !Arc::ptr_eq(screen, &self.screen) {
            for (i, row) in screen.rows.iter().enumerate() {
                if *row != self.screen.rows[i]
                    || screen.wrapped.get(i) != self.screen.wrapped.get(i)
                {
                    self.row_gen[i] = generation;
                }
            }
        }
        self.screen = Arc::clone(screen);
        self.generation = generation;
    }
}

// ---- service side -----------------------------------------------------------------------------

#[derive(Deserialize)]
struct Want {
    session: String,
    #[serde(default)]
    generation: u64,
}

#[derive(Deserialize)]
struct SyncArgs {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    epoch: Option<u64>,
    sessions: Vec<Want>,
    #[serde(default)]
    wait_ms: u64,
    #[serde(default)]
    max_bytes: Option<usize>,
}

impl ScreenSync {
    /// Frame for a client holding `held` of this session, or None when it is up to date.
    fn frame(
        &self,
        id: &str,
        snap: &crate::session::Snapshot,
        held: u64,
        same_epoch: bool,
    ) -> Option<Value> {
        if held == snap.generation && same_epoch {
            return None;
        }
        // A client holding a newer generation than this (never sent by this service run) is
        // handled below: it gets a full frame.
        let mut trackers = self.trackers.locked();
        match trackers.get_mut(id) {
            Some(t) => t.observe(&snap.screen, snap.generation),
            None => {
                trackers.insert(
                    id.to_owned(),
                    Tracker::new(Arc::clone(&snap.screen), snap.generation),
                );
            }
        }
        // Another caller may have observed a newer screen: answer from the tracker's own.
        let t = &trackers[id];
        let screen = &t.screen;
        let diff = same_epoch && held >= t.base && held <= t.generation && held > 0;
        let rows: Vec<usize> = (0..screen.rows.len())
            .filter(|&i| !diff || t.row_gen[i] > held)
            .collect();
        let mut data = Vec::new();
        for &i in &rows {
            encode_row(
                &mut data,
                &screen.rows[i],
                screen.wrapped.get(i).copied().unwrap_or(false),
            );
        }
        Some(json!({
            "session": id,
            "generation": t.generation,
            "base": if diff { held } else { 0 },
            "cols": screen.cols,
            "nrows": screen.rows.len(),
            "exited": snap.exited,
            "meta": Meta::of(screen),
            "rows": rows,
            "data": b64_encode(&data),
        }))
    }
}

impl Runtime {
    pub(crate) fn screen_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "screen.sync" => self.screen_sync(p),
            "screen.image" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    image: u32,
                    /// Pixel bytes to skip (chunked fetch: see `seyal_protocol::screen_sync::fetch_image`).
                    offset: Option<usize>,
                    /// Pixel bytes wanted, at most `IMAGE_CHUNK_BYTES`.
                    length: Option<usize>,
                }
                let a: A = params(p)?;
                let image = self
                    .get(&a.session)?
                    .image(a.image)?
                    .ok_or_else(|| err("no_image", "the terminal holds no such image"))?;
                if image.rgba.len() > MAX_IMAGE_BYTES {
                    return Err(err("image_too_large", "image is over the 32 MiB limit"));
                }
                let total = image.rgba.len();
                let chunk = seyal_protocol::limits::IMAGE_CHUNK_BYTES;
                let offset = a.offset.unwrap_or(0);
                if offset > total {
                    return Err(err("invalid_params", "offset is past the end of the image"));
                }
                let end = offset + a.length.unwrap_or(chunk).min(chunk).min(total - offset);
                Ok(json!({
                    "session": a.session,
                    "image": a.image,
                    "generation": image.generation,
                    "width": image.width,
                    "height": image.height,
                    "total": total,
                    "offset": offset,
                    "data": b64_encode(&image.rgba[offset..end]),
                }))
            }
            "session.theme" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    theme: Option<crate::engine::api::Theme>,
                    /// block, bar or underline: the shape until the program asks for another.
                    cursor_style: Option<String>,
                    cursor_blink: Option<bool>,
                }
                let a: A = params(p)?;
                let session = self.get(&a.session)?;
                // Checked before anything changes: a refused call changes nothing.
                let cursor = a
                    .cursor_style
                    .as_deref()
                    .map(cursor_style_named)
                    .transpose()?;
                if a.cursor_blink.is_some() && cursor.is_none() {
                    return Err(err("invalid_params", "cursor_blink requires cursor_style"));
                }
                session.set_theme(a.theme);
                if let Some(style) = cursor {
                    session.set_default_cursor(style, a.cursor_blink.unwrap_or(true));
                }
                Ok(json!({"session": a.session}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn screen_sync(self: &Arc<Self>, p: Value) -> CallResult {
        let a: SyncArgs = params(p)?;
        if a.version.is_some_and(|v| v != VERSION) {
            return Err(err(
                "unsupported_version",
                format!("screen sync version {VERSION} only"),
            ));
        }
        if a.sessions.len() > MAX_SESSIONS {
            return Err(err("invalid_params", "too many sessions"));
        }
        // Never above what one screen-class reply can carry with its envelope.
        let budget = a
            .max_bytes
            .unwrap_or(DEFAULT_BUDGET)
            .clamp(MIN_BUDGET, MAX_BUDGET);
        let deadline = Instant::now() + Duration::from_millis(a.wait_ms.min(MAX_WAIT_MS));
        let sync = &self.screens;
        let same_epoch = a.epoch == Some(sync.epoch);
        loop {
            let seen = sync.bell.count();
            let mut frames = Vec::new();
            let (mut gone, mut used, mut pending) = (Vec::new(), 0usize, false);
            for want in &a.sessions {
                let Some(session) = self.session(&want.session) else {
                    gone.push(want.session.clone());
                    continue;
                };
                if used >= budget && !frames.is_empty() {
                    // Over budget: leave the rest for the next call (the client returns at once).
                    pending |= session.generation() != want.generation || !same_epoch;
                    continue;
                }
                let snap = session.snapshot();
                if let Some(f) = sync.frame(&want.session, &snap, want.generation, same_epoch) {
                    used += f["data"].as_str().map_or(0, str::len) + 256;
                    frames.push(f);
                }
            }
            sync.trackers
                .locked()
                .retain(|id, _| self.session(id).is_some());
            let now = Instant::now();
            if !frames.is_empty()
                || !gone.is_empty()
                || pending
                || now >= deadline
                || crate::runtime::lifecycle::cancelled()
            {
                return Ok(json!({
                    "version": VERSION,
                    "epoch": sync.epoch,
                    "frames": frames,
                    "gone": gone,
                    "pending": pending,
                }));
            }
            sync.bell.wait_after(seen, deadline - now);
        }
    }
}

/// The shape a `term.cursor_style` value names.
pub(crate) fn cursor_style_named(
    name: &str,
) -> Result<crate::engine::api::CursorStyle, crate::proto::ErrorBody> {
    use crate::engine::api::CursorStyle;
    match name {
        "block" => Ok(CursorStyle::Block),
        "bar" => Ok(CursorStyle::Bar),
        "underline" => Ok(CursorStyle::Underline),
        _ => Err(err(
            "invalid_params",
            "cursor_style is block, bar or underline",
        )),
    }
}
