//! PTY input written off the engine thread (F04, #58); see `session.rs` for the engine loop.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use anyhow::Result;

/// Chunks of PTY input queued between the engine thread and the thread that writes them.
pub(crate) const INPUT_QUEUE: usize = 64;

/// Keeps the descriptor owner before its accounting guard in declaration order: Rust drops the
/// writer first and releases the cleanup slot only after the descriptor is gone.
struct InputWorker {
    sink: Box<dyn Write + Send>,
    _owner: Option<crate::pty::ChildWorker>,
}

/// The engine thread's end of the PTY input. A child that never reads its input fills the kernel
/// buffer and a blocking `write` on the master then waits until the child reads, and a child that
/// dies does not wake it (measured on Linux 6.18). Doing that write on the engine thread stalled
/// the whole session and made `Drop` hang joining it, so the writes happen on their own thread
/// (`spawn_input_writer`) behind a bounded queue. A full queue refuses the chunk (`WouldBlock`):
/// the input is dropped, which is what the kernel would have done with it, and nothing else waits.
struct QueueState {
    chunks: VecDeque<Vec<u8>>,
    closed: bool,
}

struct InputQueue {
    shared: Arc<Mutex<QueueState>>,
    ready: Arc<Condvar>,
}

impl Write for InputQueue {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut state = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        if state.chunks.len() >= INPUT_QUEUE {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        state.chunks.push_back(buf.to_vec());
        self.ready.notify_one();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for InputQueue {
    fn drop(&mut self) {
        let mut state = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        self.ready.notify_all();
    }
}

/// Starts the thread that owns the PTY writer and returns the queue feeding it plus its join
/// handle. Cancellation makes a pending readiness wait return, so session cleanup can join it.
/// At most one such thread (and `INPUT_QUEUE` chunks of input) is held per session.
pub(crate) fn spawn_input_writer(
    sink: Box<dyn Write + Send>,
    cancel: std::sync::Arc<crate::pty::Cancel>,
    owner: Option<crate::pty::ChildWorker>,
) -> Result<(Box<dyn Write + Send>, thread::JoinHandle<()>)> {
    let shared = Arc::new(Mutex::new(QueueState {
        chunks: VecDeque::with_capacity(INPUT_QUEUE),
        closed: false,
    }));
    let ready = Arc::new(Condvar::new());
    cancel.register_input_waiter(&shared, &ready);
    let worker_shared = shared.clone();
    let worker_ready = ready.clone();
    let resources = InputWorker {
        sink,
        _owner: owner,
    };
    let worker = thread::Builder::new()
        .name("seyal-pty-write".into())
        .spawn(move || {
            let mut resources = resources;
            loop {
                if cancel.is_cancelled() {
                    return;
                }
                let chunk = {
                    let mut state = worker_shared.lock().unwrap_or_else(|e| e.into_inner());
                    while state.chunks.is_empty() && !state.closed && !cancel.is_cancelled() {
                        state = worker_ready.wait(state).unwrap_or_else(|e| e.into_inner());
                    }
                    if cancel.is_cancelled() || (state.closed && state.chunks.is_empty()) {
                        return;
                    }
                    let Some(chunk) = state.chunks.pop_front() else {
                        return;
                    };
                    chunk
                };
                let mut offset = 0;
                while offset < chunk.len() && !cancel.is_cancelled() {
                    match resources.sink.write(&chunk[offset..]) {
                        Ok(0) => return,
                        Ok(n) => offset += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        // PTY sinks wait for writable readiness inside `write`; a generic
                        // nonblocking sink has no readiness event to wait on here.
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
                        Err(_) => return,
                    }
                }
                if cancel.is_cancelled() {
                    return;
                }
                if resources.sink.flush().is_err() {
                    return;
                }
            }
        })?;
    Ok((Box::new(InputQueue { shared, ready }), worker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct PartialSink(Arc<Mutex<Vec<u8>>>, bool);
    impl Write for PartialSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if !self.1 {
                self.1 = true;
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let n = buf.len().min(2);
            self.0.lock().unwrap().extend_from_slice(&buf[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn input_writer_preserves_the_suffix_across_partial_writes() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = PartialSink(written.clone(), false);
        let cancel = crate::pty::Cancel::pair_for_test();
        let (mut queue, worker) = spawn_input_writer(Box::new(sink), cancel.clone(), None).unwrap();
        queue.write_all(b"abcdef").unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while written.lock().unwrap().len() < 6 && std::time::Instant::now() < end {
            thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(&*written.lock().unwrap(), b"abcdef");
        cancel.cancel();
        worker.join().unwrap();
    }

    #[test]
    fn full_input_queue_refuses_another_chunk() {
        let shared = Arc::new(Mutex::new(QueueState {
            chunks: VecDeque::with_capacity(INPUT_QUEUE),
            closed: false,
        }));
        let mut queue = InputQueue {
            shared,
            ready: Arc::new(Condvar::new()),
        };
        for _ in 0..INPUT_QUEUE {
            assert_eq!(queue.write(b"x").unwrap(), 1);
        }
        assert_eq!(
            queue.write(b"y").unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn cancellation_wakes_an_idle_input_worker() {
        let cancel = crate::pty::Cancel::pair_for_test();
        let (queue, worker) = spawn_input_writer(
            Box::new(PartialSink(Arc::new(Mutex::new(Vec::new())), true)),
            cancel.clone(),
            None,
        )
        .unwrap();
        drop(queue);
        cancel.cancel();
        worker.join().unwrap();
    }
}
