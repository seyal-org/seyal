//! Opt-in timeline of the native window (`SEYAL_PERF_TRACE=<file>`), one JSON object per line.
//! Only the window process opens it; the file is capped so a long session cannot grow it without bound.
//!
//! It records what the window itself observes: launch phases, each presented frame, and the
//! delay from a key press to the next frame of any kind handed to the presentation queue. That
//! frame may be a cursor blink drawn before the shell echoes, and it ends when the frame is
//! queued for the display, not when light leaves the panel. It is neither an upper nor a proper
//! lower bound of what the user sees; an external capture is needed for that. Without the
//! variable every call is a cheap no-op and nothing is written.

use std::{
    fs::File,
    io::Write,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::lock::LockExt;

struct Trace {
    start: Instant,
    out: Mutex<File>,
    written: AtomicU64,
    pending_key: Mutex<Option<Instant>>,
}

const MAX_BYTES: u64 = 16 * 1024 * 1024;

static TRACE: OnceLock<Option<Trace>> = OnceLock::new();

/// Opens the trace file and stamps time zero. Call first thing in the process.
pub(crate) fn init() {
    TRACE.get_or_init(|| {
        let path = std::env::var_os("SEYAL_PERF_TRACE")?;
        let file = match File::create(&path) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("seyal-term: cannot open the perf trace {path:?}: {error}");
                return None;
            }
        };
        let trace = Trace {
            start: Instant::now(),
            out: Mutex::new(file),
            written: AtomicU64::new(0),
            pending_key: Mutex::new(None),
        };
        let epoch_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        trace.write("process_start", &format!(r#","epoch_ns":{epoch_ns}"#));
        Some(trace)
    });
}

impl Trace {
    fn write(&self, event: &str, extra: &str) {
        if self.written.load(Ordering::Relaxed) >= MAX_BYTES {
            return;
        }
        let t_us = self.start.elapsed().as_micros();
        let line = format!(r#"{{"t_us":{t_us},"ev":"{event}"{extra}}}"#);
        self.written
            .fetch_add(line.len() as u64 + 1, Ordering::Relaxed);
        let _ = writeln!(self.out.locked(), "{line}");
    }
}

fn active() -> Option<&'static Trace> {
    TRACE.get().and_then(Option::as_ref)
}

/// A named point on the timeline (`window_visible`, `gpu_ready`, `first_shell_content`).
pub(crate) fn mark(event: &str) {
    if let Some(trace) = active() {
        trace.write(event, "");
    }
}

/// A key press reached the window. Only the oldest unanswered press is timed.
pub(crate) fn key_pressed() {
    if let Some(trace) = active() {
        trace.pending_key.locked().get_or_insert_with(Instant::now);
    }
}

/// A frame was queued for presentation. `draw_us` spans the whole draw call, including any wait for a drawable.
pub(crate) fn frame_presented(draw_us: u128) {
    if let Some(trace) = active() {
        let key = trace.pending_key.locked().take();
        let latency = key.map_or(String::new(), |at| {
            format!(
                r#","key_to_next_present_queued_us":{}"#,
                at.elapsed().as_micros()
            )
        });
        trace.write("present", &format!(r#","draw_us":{draw_us}{latency}"#));
    }
}
