//! Opt-in timeline of the native window (`SEYAL_PERF_TRACE=<file>`), one JSON object per line.
//!
//! It records what the window itself observes: launch phases, each presented frame, and the
//! delay from a key press to the next frame handed to the presentation queue. That frame may be
//! a cursor blink drawn before the shell echoes, and it ends when the frame is queued for the
//! display, not when light leaves the panel. It is neither an upper nor a proper lower bound of
//! what the user sees; an external capture is needed for that.
//!
//! The measurement must not disturb what it measures, so the calling thread only stamps the
//! time and hands a small record to a writer thread through a bounded queue (`try_send`, never
//! blocking). Formatting and file I/O happen on the writer. A full queue drops the record and
//! counts it; the count is written when the queue drains again, so a gap is visible rather than
//! silent. Unset, every call is one relaxed atomic load. Only the window process opens the file;
//! if the path exists a `.<pid>` suffix is used, so two windows never truncate each other. A
//! write failure stops tracing with one message on stderr. The file is capped.

use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::lock::LockExt;

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const QUEUE: usize = 4096;

enum Record {
    Mark(&'static str),
    Dropped(u64),
    Present { draw_us: u128, key_us: Option<u128> },
}

struct Trace {
    start: Instant,
    tx: SyncSender<(u128, Record)>,
    dropped: Arc<AtomicU64>,
    pending_key: Mutex<Option<Instant>>,
}

static TRACE: OnceLock<Option<Trace>> = OnceLock::new();
/// Mirrors whether `TRACE` holds a trace, so the disabled path is one relaxed load and callers
/// can skip taking their own timestamps.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// True when a trace is being written.
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Opens the trace file and stamps time zero. Call on the window path only.
pub(crate) fn init() {
    TRACE.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("SEYAL_PERF_TRACE")?);
        let (file, used) = open(&path)?;
        let (tx, rx) = sync_channel(QUEUE);
        let dropped = Arc::new(AtomicU64::new(0));
        let trace = Trace {
            start: Instant::now(),
            tx,
            dropped: dropped.clone(),
            pending_key: Mutex::new(None),
        };
        let epoch_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let header = format!(
            r#"{{"t_us":0,"ev":"process_start","epoch_ns":{epoch_ns},"pid":{}}}"#,
            std::process::id()
        );
        // Enabled before the writer exists so that a writer which fails at once (and so clears the
        // flag) cannot be overtaken by this store.
        ENABLED.store(true, Ordering::Relaxed);
        let spawned = std::thread::Builder::new()
            .name("seyal-trace".into())
            .spawn(move || writer(file, rx, &header, MAX_BYTES, &dropped));
        if let Err(error) = spawned {
            ENABLED.store(false, Ordering::Relaxed);
            eprintln!("seyal-term: cannot start the perf trace writer for {used:?}: {error}");
            return None;
        }
        Some(trace)
    });
}

fn open(path: &Path) -> Option<(File, PathBuf)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    for candidate in [path.to_path_buf(), {
        let mut name = path.to_path_buf().into_os_string();
        name.push(format!(".{}", std::process::id()));
        PathBuf::from(name)
    }] {
        match options.open(&candidate) {
            Ok(file) => return Some((file, candidate)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                eprintln!("seyal-term: cannot open the perf trace {candidate:?}: {error}");
                return None;
            }
        }
    }
    eprintln!("seyal-term: the perf trace {path:?} and its pid-suffixed name both exist");
    None
}

fn line((t_us, record): &(u128, Record)) -> String {
    match record {
        Record::Mark(event) => format!(r#"{{"t_us":{t_us},"ev":"{event}"}}"#),
        Record::Dropped(count) => {
            format!(r#"{{"t_us":{t_us},"ev":"dropped_records","count":{count}}}"#)
        }
        Record::Present { draw_us, key_us } => {
            let key = key_us.map_or(String::new(), |us| {
                format!(r#","key_to_next_present_queued_us":{us}"#)
            });
            format!(r#"{{"t_us":{t_us},"ev":"present","draw_us":{draw_us}{key}}}"#)
        }
    }
}

/// Drains the queue, writing in batches and flushing whenever it runs empty, so a process that
/// is killed loses at most what was in flight. Any way out of this function (cap, write error,
/// closed queue) drops the receiver and clears `ENABLED`: there is nothing to drain, because the
/// sender lives in a static and never closes. Senders already past the flag see a disconnected
/// queue and count a drop; later callers take the disabled path.
fn writer(
    file: File,
    rx: Receiver<(u128, Record)>,
    header: &str,
    max_bytes: u64,
    dropped: &AtomicU64,
) {
    struct Disable;
    impl Drop for Disable {
        fn drop(&mut self) {
            ENABLED.store(false, Ordering::Relaxed);
        }
    }
    let _disable = Disable;
    let mut out = BufWriter::new(file);
    let mut written = 0u64;
    // Writes one line; false when the trace must stop. `t_us` stamps the cap marker.
    let mut emit = |text: &str, t_us: u128, out: &mut BufWriter<File>| -> bool {
        written += text.len() as u64 + 1;
        if written > max_bytes {
            let _ = writeln!(out, r#"{{"t_us":{t_us},"ev":"trace_capped"}}"#);
            let _ = out.flush();
            eprintln!("seyal-term: the perf trace reached its {max_bytes} byte cap and stopped");
            return false;
        }
        match writeln!(out, "{text}") {
            Ok(()) => true,
            Err(error) => {
                eprintln!("seyal-term: the perf trace stopped: {error}");
                false
            }
        }
    };
    // Flushed at once: a file that cannot be written ends the trace now, not at the first record.
    if !emit(header, 0, &mut out) {
        return;
    }
    if let Err(error) = out.flush() {
        eprintln!("seyal-term: the perf trace stopped: {error}");
        return;
    }
    let mut last_t = 0;
    while let Ok(first) = rx.recv() {
        let mut next = Some(first);
        while let Some(item) = next {
            last_t = item.0;
            if !emit(&line(&item), item.0, &mut out) {
                let _ = out.flush();
                return;
            }
            next = rx.try_recv().ok();
        }
        // The queue is empty again: say how many records it had to turn away, here on the
        // writer so the count is never left unwritten at the end of a run.
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 && !emit(&line(&(last_t, Record::Dropped(lost))), last_t, &mut out) {
            let _ = out.flush();
            return;
        }
        if let Err(error) = out.flush() {
            eprintln!("seyal-term: the perf trace stopped: {error}");
            return;
        }
    }
    let _ = out.flush();
}

fn active() -> Option<&'static Trace> {
    if !enabled() {
        return None;
    }
    TRACE.get().and_then(Option::as_ref)
}

impl Trace {
    fn send(&self, record: Record) {
        let t_us = self.start.elapsed().as_micros();
        if self.tx.try_send((t_us, record)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A named point on the timeline (`window_visible`, `gpu_ready`, `first_shell_content`).
pub(crate) fn mark(event: &'static str) {
    if let Some(trace) = active() {
        trace.send(Record::Mark(event));
    }
}

/// A key press reached the window. Only the oldest unanswered press is timed.
pub(crate) fn key_pressed() {
    if let Some(trace) = active() {
        trace.pending_key.locked().get_or_insert_with(Instant::now);
    }
}

/// A frame was queued for presentation; `drawn` is when its draw call began. `draw_us` spans the
/// whole call, including any wait for a drawable.
pub(crate) fn frame_presented(drawn: Instant) {
    if let Some(trace) = active() {
        let key_us = trace
            .pending_key
            .locked()
            .take()
            .map(|at| at.elapsed().as_micros());
        trace.send(Record::Present {
            draw_us: drawn.elapsed().as_micros(),
            key_us,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{remove_own, root};
    use std::hint::black_box;

    fn private_dir(name: &str) -> PathBuf {
        let dir = root().join(format!("trace-{}-{name}", std::process::id()));
        let _ = remove_own(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn lines_are_valid_json() {
        let present = line(&(
            7,
            Record::Present {
                draw_us: 3,
                key_us: Some(9),
            },
        ));
        let value: serde_json::Value = serde_json::from_str(&present).expect("json");
        assert_eq!(value["key_to_next_present_queued_us"], 9);
        for record in [Record::Mark("gpu_ready"), Record::Dropped(4)] {
            assert!(serde_json::from_str::<serde_json::Value>(&line(&(1, record))).is_ok());
        }
    }

    #[test]
    fn a_full_queue_drops_instead_of_blocking_and_an_existing_file_is_kept() {
        let dir = private_dir("full");
        let path = dir.join("t.jsonl");
        let (file, _) = open(&path).expect("open");
        // A second open of the same name falls back to the pid suffix, never truncates.
        let (_, second) = open(&path).expect("suffixed");
        assert_ne!(second, path);
        let (tx, rx) = sync_channel(4);
        for i in 0..4 {
            tx.try_send((i, Record::Mark("a"))).expect("room");
        }
        assert!(
            tx.try_send((9, Record::Mark("a"))).is_err(),
            "full queue must not block"
        );
        drop(tx);
        writer(file, rx, "{}", MAX_BYTES, &AtomicU64::new(0));
        let text = std::fs::read_to_string(&path).expect("read");
        assert_eq!(text.lines().count(), 5);
        let _ = remove_own(&dir);
    }

    /// Every way the writer can end clears the flag and releases the receiver at once, although
    /// the sender stays alive (as the static one does): none may wait for the queue to close.
    /// One test, because the flag is process-wide.
    #[test]
    fn every_writer_exit_disables_tracing_and_releases_the_queue() {
        let dir = private_dir("exit");
        let ended = |rx_alive_tx: &SyncSender<(u128, Record)>| {
            assert!(
                matches!(
                    rx_alive_tx.try_send((0, Record::Mark("late"))),
                    Err(std::sync::mpsc::TrySendError::Disconnected(_))
                ),
                "the receiver must be gone"
            );
            assert!(!enabled(), "tracing must be disabled");
        };
        // Cap: stops with a parseable marker carrying a time, and does not hang.
        let path = dir.join("cap.jsonl");
        let (file, _) = open(&path).expect("open");
        let (tx, rx) = sync_channel(QUEUE);
        ENABLED.store(true, Ordering::Relaxed);
        for t in 1..=50 {
            tx.try_send((t, Record::Mark("filler"))).expect("room");
        }
        let thread = std::thread::spawn(move || writer(file, rx, "{}", 200, &AtomicU64::new(0)));
        thread
            .join()
            .expect("the writer returns without the queue closing");
        ended(&tx);
        let text = std::fs::read_to_string(&path).expect("read");
        let last: serde_json::Value =
            serde_json::from_str(text.lines().last().expect("a line")).expect("json");
        assert_eq!(last["ev"], "trace_capped");
        assert!(last["t_us"].is_u64(), "the cap marker carries t_us");
        // Write error (a file opened read-only): ends the same way.
        let (tx, rx) = sync_channel(QUEUE);
        ENABLED.store(true, Ordering::Relaxed);
        tx.try_send((1, Record::Mark("a"))).expect("room");
        let readonly = File::open(&path).expect("open read-only");
        std::thread::spawn(move || writer(readonly, rx, "{}", MAX_BYTES, &AtomicU64::new(0)))
            .join()
            .expect("the writer returns after a write error");
        ended(&tx);
        // A writer that fails at once (the header cannot be flushed) has already cleared the flag
        // when its thread ends, and init stores true before it spawns, so the store cannot win.
        let (tx, rx) = sync_channel(QUEUE);
        ENABLED.store(true, Ordering::Relaxed);
        let readonly = File::open(&path).expect("open read-only");
        std::thread::spawn(move || writer(readonly, rx, "{}", MAX_BYTES, &AtomicU64::new(0)))
            .join()
            .expect("returns");
        ended(&tx);
        let _ = remove_own(&dir);
    }

    #[test]
    fn drops_reported_after_the_last_record_are_still_written() {
        let dir = private_dir("late-drops");
        let path = dir.join("d.jsonl");
        let (file, _) = open(&path).expect("open");
        let (tx, rx) = sync_channel(QUEUE);
        tx.try_send((5, Record::Mark("last"))).expect("room");
        let dropped = AtomicU64::new(7);
        drop(tx);
        writer(file, rx, "{}", MAX_BYTES, &dropped);
        let text = std::fs::read_to_string(&path).expect("read");
        let last: serde_json::Value =
            serde_json::from_str(text.lines().last().expect("a line")).expect("json");
        assert_eq!(
            (last["ev"].as_str(), last["count"].as_u64()),
            (Some("dropped_records"), Some(7))
        );
        let _ = remove_own(&dir);
    }

    /// Cost of the calls the window makes per frame. Run with `--ignored --nocapture`; the figure
    /// is quoted against a frame's own 300-900 us of draw time.
    #[test]
    #[ignore = "timing probe, not an assertion"]
    fn call_cost_disabled_and_enabled() {
        const N: u32 = 1_000_000;
        let started = Instant::now();
        for _ in 0..N {
            let drawn = black_box(enabled()).then(Instant::now);
            if let Some(drawn) = drawn {
                frame_presented(drawn);
            }
            mark(black_box("x"));
            key_pressed();
        }
        eprintln!(
            "disabled: {:.1} ns per frame's worth of calls",
            started.elapsed().as_nanos() as f64 / f64::from(N)
        );
        let dir = private_dir("cost");
        // Build a trace by hand instead of through the process-wide static.
        let (file, _) = open(&dir.join("c.jsonl")).expect("open");
        let (tx, rx) = sync_channel(QUEUE);
        let thread =
            std::thread::spawn(move || writer(file, rx, "{}", MAX_BYTES, &AtomicU64::new(0)));
        let trace = Trace {
            start: Instant::now(),
            tx,
            dropped: Arc::new(AtomicU64::new(0)),
            pending_key: Mutex::new(None),
        };
        let started = Instant::now();
        for _ in 0..N {
            trace.pending_key.locked().get_or_insert_with(Instant::now);
            let drawn = Instant::now();
            let key_us = trace
                .pending_key
                .locked()
                .take()
                .map(|at| at.elapsed().as_micros());
            trace.send(Record::Present {
                draw_us: drawn.elapsed().as_micros(),
                key_us,
            });
        }
        eprintln!(
            "enabled: {:.1} ns per present, dropped {}",
            started.elapsed().as_nanos() as f64 / f64::from(N),
            trace.dropped.load(Ordering::Relaxed)
        );
        drop(trace);
        let _ = thread.join();
        let _ = remove_own(&dir);
    }
}
