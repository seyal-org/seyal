//! PTY input written off the engine thread (F04, #58); see `session.rs` for the engine loop.

use std::io::Write;
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
    mpsc,
};
use std::thread;

use anyhow::Result;

/// Chunks of PTY input queued between the engine thread and the thread that writes them.
pub(crate) const INPUT_QUEUE: usize = 64;

/// The engine thread's end of the PTY input. A child that never reads its input fills the kernel
/// buffer and a blocking `write` on the master then waits until the child reads, and a child that
/// dies does not wake it (measured on Linux 6.18). Doing that write on the engine thread stalled
/// the whole session and made `Drop` hang joining it, so the writes happen on their own thread
/// (`spawn_input_writer`) behind a bounded queue. A full queue refuses the chunk (`WouldBlock`):
/// the input is dropped, which is what the kernel would have done with it, and nothing else waits.
struct InputQueue(mpsc::SyncSender<Vec<u8>>, Arc<InputGauge>);

/// How full the PTY input queue is, and how much input it refused (SYS-02).
#[derive(Default)]
pub(crate) struct InputGauge {
    pending: AtomicUsize,
    dropped: AtomicU64,
}

impl InputGauge {
    /// Chunks of input refused because the queue was full.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Whether `chunks` more chunks fit without being refused.
    pub(crate) fn has_room(&self, chunks: usize) -> bool {
        self.pending.load(Ordering::Relaxed) + chunks <= INPUT_QUEUE
    }
}

impl Write for InputQueue {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // Counted before it is queued: the writer may take it, and count it off, at once.
        self.1.pending.fetch_add(1, Ordering::Relaxed);
        match self.0.try_send(buf.to_vec()) {
            Ok(()) => Ok(buf.len()),
            Err(mpsc::TrySendError::Full(_)) => {
                self.1.pending.fetch_sub(1, Ordering::Relaxed);
                self.1.dropped.fetch_add(1, Ordering::Relaxed);
                Err(std::io::ErrorKind::WouldBlock.into())
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.1.pending.fetch_sub(1, Ordering::Relaxed);
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The queue the engine writes to, the writer thread's handle and the queue's gauge.
pub(crate) type InputWriter = (
    Box<dyn Write + Send>,
    thread::JoinHandle<()>,
    Arc<InputGauge>,
);

/// Starts the thread that owns the PTY writer and returns the queue feeding it plus its handle.
/// The thread ends when the engine drops the queue or a write fails. Published session drop
/// detaches it because a full input buffer can block until process exit; rejected cleanup tracks
/// completion without joining until `is_finished`. At most one such thread (and `INPUT_QUEUE`
/// chunks of input) is held per session.
pub(crate) fn spawn_input_writer(mut sink: Box<dyn Write + Send>) -> Result<InputWriter> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    let gauge = Arc::new(InputGauge::default());
    let seen = Arc::clone(&gauge);
    let writer = thread::Builder::new()
        .name("seyal-pty-write".into())
        .spawn(move || {
            while let Ok(chunk) = rx.recv() {
                seen.pending.fetch_sub(1, Ordering::Relaxed);
                if sink.write_all(&chunk).and_then(|()| sink.flush()).is_err() {
                    break;
                }
            }
        })?;
    Ok((Box::new(InputQueue(tx, Arc::clone(&gauge))), writer, gauge))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sink that never finishes its first write, so the queue fills.
    struct Stuck(mpsc::Receiver<()>);
    impl Write for Stuck {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let _ = self.0.recv();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_queue_counts_drops_and_reports_no_room() {
        let (release, gate) = mpsc::channel();
        let (mut w, _t, gauge) = spawn_input_writer(Box::new(Stuck(gate))).unwrap();
        assert!(gauge.has_room(1));
        let mut refused = 0;
        for _ in 0..(INPUT_QUEUE + 10) {
            if w.write_all(b"x").is_err() {
                refused += 1;
            }
        }
        assert!(refused >= 9, "refused {refused}");
        assert_eq!(gauge.dropped(), refused);
        assert!(!gauge.has_room(1));
        drop(release);
    }

    /// The writer may take a chunk the moment it is queued: the count is never below zero, which
    /// would read as an overflow.
    #[test]
    fn the_queue_count_never_drops_below_zero_while_the_writer_races() {
        let (mut queue, writer, gauge) = spawn_input_writer(Box::new(std::io::sink())).unwrap();
        let watched = Arc::clone(&gauge);
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = Arc::clone(&done);
        let watcher = thread::spawn(move || {
            let mut most = 0;
            while !stop.load(Ordering::Relaxed) {
                most = most.max(watched.pending.load(Ordering::SeqCst));
            }
            most
        });
        for _ in 0..200_000 {
            let _ = queue.write(b"x");
        }
        done.store(true, Ordering::Relaxed);
        let most = watcher.join().unwrap();
        drop(queue);
        writer.join().unwrap();
        assert!(most <= INPUT_QUEUE + 2, "count wrapped: {most}");
        assert_eq!(gauge.pending.load(Ordering::SeqCst), 0);
    }
}
