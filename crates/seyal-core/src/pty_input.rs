//! PTY input written off the engine thread (F04, #58); see `session.rs` for the engine loop.

use std::io::Write;
use std::sync::mpsc;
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
struct InputQueue(mpsc::SyncSender<Vec<u8>>);

impl Write for InputQueue {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.0.try_send(buf.to_vec()) {
            Ok(()) => Ok(buf.len()),
            Err(mpsc::TrySendError::Full(_)) => Err(std::io::ErrorKind::WouldBlock.into()),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Starts the thread that owns the PTY writer and returns the queue feeding it plus its handle.
/// The thread ends when the engine drops the queue or a write fails. Published session drop
/// detaches it because a full input buffer can block until process exit; rejected cleanup tracks
/// completion without joining until `is_finished`. At most one such thread (and `INPUT_QUEUE`
/// chunks of input) is held per session.
pub(crate) fn spawn_input_writer(
    mut sink: Box<dyn Write + Send>,
) -> Result<(Box<dyn Write + Send>, thread::JoinHandle<()>)> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    let writer = thread::Builder::new()
        .name("seyal-pty-write".into())
        .spawn(move || {
            while let Ok(chunk) = rx.recv() {
                if sink.write_all(&chunk).and_then(|()| sink.flush()).is_err() {
                    break;
                }
            }
        })?;
    Ok((Box::new(InputQueue(tx)), writer))
}
