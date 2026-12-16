//! Opt-in timeline of the native window (`SEYAL_PERF_TRACE=<file>`), one JSON object per line.
//!
//! It records what the window itself observes: launch phases, each presented frame, and the
//! delay from a key press to the next frame handed to the presentation queue. That last figure
//! ends when the frame is queued for the display, not when light leaves the panel, so it is a
//! lower bound on what the user sees; an external capture is needed for the rest. Without the
//! variable every call is a cheap no-op and nothing is written.

use std::{
    fs::File,
    io::Write,
    sync::{Mutex, OnceLock},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::lock::LockExt;

struct Trace {
    start: Instant,
    out: Mutex<File>,
    pending_key: Mutex<Option<Instant>>,
}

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
        let t_us = self.start.elapsed().as_micros();
        let _ = writeln!(
            self.out.locked(),
            r#"{{"t_us":{t_us},"ev":"{event}"{extra}}}"#
        );
    }
}

fn active() -> Option<&'static Trace> {
    TRACE.get().and_then(Option::as_ref)
}

/// A named point on the timeline (`window_created`, `gpu_ready`, `first_shell_content`, ...).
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

/// A frame was queued for presentation. `cpu_us` is the window's own draw time for it.
pub(crate) fn frame_presented(cpu_us: u128) {
    if let Some(trace) = active() {
        let key = trace.pending_key.locked().take();
        let latency = key.map_or(String::new(), |at| {
            format!(
                r#","key_to_present_queued_us":{}"#,
                at.elapsed().as_micros()
            )
        });
        trace.write("present", &format!(r#","cpu_us":{cpu_us}{latency}"#));
    }
}
