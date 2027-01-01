//! PTY input written off the engine thread (F04, #58); see `session.rs` for the engine loop.

use std::io::Write;
use std::thread;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use anyhow::Result;

/// Chunks of PTY input queued between the engine thread and the thread that writes them.
pub(crate) const INPUT_QUEUE: usize = 64;

/// The engine thread's end of the PTY input. A child that never reads its input fills the kernel
/// buffer and a blocking `write` on the master then waits until the child reads, and a child that
/// dies does not wake it (measured on Linux 6.18). Doing that write on the engine thread stalled
/// the whole session and made `Drop` hang joining it, so the writes happen on their own thread
/// (`spawn_input_writer`) behind a bounded queue. A full queue refuses the chunk (`WouldBlock`):
/// the input is dropped, which is what the kernel would have done with it, and nothing else waits.
enum InputMsg {
    Bytes(Vec<u8>),
    CheckedLine {
        bytes: Vec<u8>,
        foreground: Box<dyn FnOnce() -> bool + Send>,
        reply: mpsc::Sender<std::io::Result<()>>,
        claim: Arc<std::sync::atomic::AtomicBool>,
    },
    DelayedSubmit(Vec<u8>, Vec<u8>, Duration),
    Barrier(mpsc::Sender<()>),
    Park(mpsc::Sender<()>, Arc<std::sync::atomic::AtomicBool>),
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GateState {
    Running,
    Parked,
    Stopped,
}

pub(crate) struct InputQueue(mpsc::SyncSender<InputMsg>, Arc<InputGauge>);

/// Control handle for the same ordered queue used by terminal writes.
#[derive(Clone)]
pub(crate) struct InputControl(
    mpsc::SyncSender<InputMsg>,
    Arc<(std::sync::Mutex<GateState>, std::sync::Condvar)>,
);

impl InputControl {
    /// Waits for the writer to finish every `write_all` queued before this barrier.
    pub(crate) fn barrier(&self, deadline: Instant) -> std::io::Result<()> {
        let (done, answer) = mpsc::channel();
        let mut msg = InputMsg::Barrier(done);
        loop {
            match self.0.try_send(msg) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                Err(mpsc::TrySendError::Full(back)) => {
                    if Instant::now() >= deadline {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    msg = back;
                }
            }
        }
        answer
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| std::io::ErrorKind::TimedOut.into())
    }

    /// Write a line only if the foreground still matches when the writer reaches it.
    /// A timeout may cancel queued work; once the writer claimed it, delivery is uncertain.
    pub(crate) fn checked_line(
        &self,
        bytes: Vec<u8>,
        foreground: impl FnOnce() -> bool + Send + 'static,
        deadline: Instant,
    ) -> std::io::Result<()> {
        use std::io::ErrorKind;
        if Instant::now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        let (reply, answer) = mpsc::channel();
        let claim = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.0
            .try_send(InputMsg::CheckedLine {
                bytes,
                foreground: Box::new(foreground),
                reply,
                claim: claim.clone(),
            })
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => ErrorKind::WouldBlock,
                mpsc::TrySendError::Disconnected(_) => ErrorKind::BrokenPipe,
            })?;
        match answer.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(result) => result,
            Err(_) if claim.swap(true, Ordering::SeqCst) => Err(ErrorKind::Interrupted.into()),
            Err(_) => Err(ErrorKind::TimedOut.into()),
        }
    }

    pub(crate) fn activate(&self) {
        let (lock, cv) = &*self.1;
        let mut state = lock.lock().unwrap_or_else(crate::sync::recover);
        if *state != GateState::Stopped {
            *state = GateState::Running;
        }
        cv.notify_all();
    }

    pub(crate) fn stop(&self) {
        let (lock, cv) = &*self.1;
        *lock.lock().unwrap_or_else(crate::sync::recover) = GateState::Stopped;
        cv.notify_all();
        let _ = self.0.try_send(InputMsg::Stop);
    }

    /// Parks the predecessor writer during reversible handoff preparation. It retains its sink
    /// so dropping a platform writer cannot inject a final newline or EOF into the child.
    pub(crate) fn park(&self, deadline: Instant) -> std::io::Result<()> {
        if *self.1.0.lock().unwrap_or_else(crate::sync::recover) == GateState::Stopped {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        let (done, answer) = mpsc::channel();
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut msg = InputMsg::Park(done, cancelled.clone());
        loop {
            match self.0.try_send(msg) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                Err(mpsc::TrySendError::Full(back)) => {
                    if Instant::now() >= deadline {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    msg = back;
                }
            }
        }
        if answer
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_err()
        {
            cancelled.store(true, Ordering::SeqCst);
            let (lock, cv) = &*self.1;
            let mut state = lock.lock().unwrap_or_else(crate::sync::recover);
            if *state == GateState::Parked {
                *state = GateState::Running;
            }
            cv.notify_all();
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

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

impl InputQueue {
    pub(crate) fn submit(
        &self,
        mut paste: Vec<u8>,
        enter: Vec<u8>,
        delay: Duration,
    ) -> std::io::Result<()> {
        if delay.is_zero() {
            paste.extend(enter);
            return self.enqueue(InputMsg::Bytes(paste), true);
        }
        self.enqueue(InputMsg::DelayedSubmit(paste, enter, delay), true)
    }

    /// Admits an owned input chunk. A caller receives any refusal directly.
    pub(crate) fn try_write_bytes(&self, bytes: Vec<u8>) -> std::io::Result<()> {
        self.enqueue(InputMsg::Bytes(bytes), false)
    }

    fn enqueue(&self, message: InputMsg, count_drop: bool) -> std::io::Result<()> {
        self.1.pending.fetch_add(1, Ordering::Relaxed);
        match self.0.try_send(message) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(_)) => {
                self.1.pending.fetch_sub(1, Ordering::Relaxed);
                if count_drop {
                    self.1.dropped.fetch_add(1, Ordering::Relaxed);
                }
                Err(std::io::ErrorKind::WouldBlock.into())
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.1.pending.fetch_sub(1, Ordering::Relaxed);
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
    }
}

impl Write for InputQueue {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.enqueue(InputMsg::Bytes(buf.to_vec()), true)
            .map(|()| buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The queue the engine writes to, the writer thread's handle and the queue's gauge.
pub(crate) type InputWriter = (
    InputQueue,
    thread::JoinHandle<()>,
    Arc<InputGauge>,
    InputControl,
);

/// Starts the thread that owns the PTY writer and returns the queue feeding it plus its handle.
/// The thread ends when the engine drops the queue or a write fails. Published session drop
/// detaches it because a full input buffer can block until process exit; rejected cleanup tracks
/// completion without joining until `is_finished`. At most one such thread (and `INPUT_QUEUE`
/// chunks of input) is held per session.
pub(crate) fn spawn_input_writer(
    mut sink: Box<dyn Write + Send>,
    start_paused: bool,
) -> Result<InputWriter> {
    let (tx, rx) = mpsc::sync_channel::<InputMsg>(INPUT_QUEUE);
    let gauge = Arc::new(InputGauge::default());
    let seen = Arc::clone(&gauge);
    let gate = Arc::new((
        std::sync::Mutex::new(if start_paused {
            GateState::Parked
        } else {
            GateState::Running
        }),
        std::sync::Condvar::new(),
    ));
    let control = InputControl(tx.clone(), gate.clone());
    let writer = thread::Builder::new()
        .name("seyal-pty-write".into())
        .spawn(move || {
            let (lock, cv) = &*gate;
            let mut state = lock.lock().unwrap_or_else(crate::sync::recover);
            while *state == GateState::Parked {
                state = cv.wait(state).unwrap_or_else(crate::sync::recover);
            }
            if *state == GateState::Stopped {
                return;
            }
            drop(state);
            while let Ok(msg) = rx.recv() {
                if *lock.lock().unwrap_or_else(crate::sync::recover) == GateState::Stopped {
                    break;
                }
                match msg {
                    InputMsg::Bytes(chunk) => {
                        seen.pending.fetch_sub(1, Ordering::Relaxed);
                        if sink.write_all(&chunk).and_then(|()| sink.flush()).is_err() {
                            break;
                        }
                    }
                    InputMsg::CheckedLine {
                        bytes,
                        foreground,
                        reply,
                        claim,
                    } => {
                        if !claim.swap(true, Ordering::SeqCst) {
                            if foreground() {
                                let result = sink.write_all(&bytes).and_then(|()| sink.flush());
                                let failed = result.is_err();
                                let _ = reply.send(result);
                                if failed {
                                    break;
                                }
                            } else {
                                let _ =
                                    reply.send(Err(std::io::ErrorKind::PermissionDenied.into()));
                            }
                        }
                    }
                    InputMsg::DelayedSubmit(paste, enter, delay) => {
                        seen.pending.fetch_sub(1, Ordering::Relaxed);
                        if sink.write_all(&paste).and_then(|()| sink.flush()).is_err() {
                            break;
                        }
                        // Keep subsequent input behind Enter without delaying reads or the engine.
                        let state = lock.lock().unwrap_or_else(crate::sync::recover);
                        let (state, _) = cv
                            .wait_timeout_while(state, delay, |state| *state == GateState::Running)
                            .unwrap_or_else(crate::sync::recover);
                        if *state == GateState::Stopped {
                            break;
                        }
                        drop(state);
                        if sink.write_all(&enter).and_then(|()| sink.flush()).is_err() {
                            break;
                        }
                    }
                    InputMsg::Barrier(reply) => {
                        let _ = reply.send(());
                    }
                    InputMsg::Park(reply, cancelled) => {
                        let mut state = lock.lock().unwrap_or_else(crate::sync::recover);
                        if *state == GateState::Stopped {
                            break;
                        }
                        if cancelled.load(Ordering::SeqCst) {
                            *state = GateState::Running;
                            continue;
                        }
                        *state = GateState::Parked;
                        if reply.send(()).is_err() {
                            *state = GateState::Running;
                            cv.notify_all();
                            continue;
                        }
                        while *state == GateState::Parked && !cancelled.load(Ordering::SeqCst) {
                            state = cv.wait(state).unwrap_or_else(crate::sync::recover);
                        }
                        if cancelled.load(Ordering::SeqCst) && *state == GateState::Parked {
                            *state = GateState::Running;
                        }
                        if *state == GateState::Stopped {
                            break;
                        }
                    }
                    InputMsg::Stop => break,
                }
            }
        })?;
    Ok((InputQueue(tx, Arc::clone(&gauge)), writer, gauge, control))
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
        let (mut w, _t, gauge, _) = spawn_input_writer(Box::new(Stuck(gate)), false).unwrap();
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
        assert_eq!(
            w.try_write_bytes(b"reported".to_vec()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(gauge.dropped(), refused, "the caller got the refusal");
        drop(release);
    }

    /// The writer may take a chunk the moment it is queued: the count is never below zero, which
    /// would read as an overflow.
    #[test]
    fn the_queue_count_never_drops_below_zero_while_the_writer_races() {
        let (mut queue, writer, gauge, control) =
            spawn_input_writer(Box::new(std::io::sink()), false).unwrap();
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
        drop(control);
        writer.join().unwrap();
        assert!(most <= INPUT_QUEUE + 2, "count wrapped: {most}");
        assert_eq!(gauge.pending.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stopping_a_delayed_submit_drops_enter_and_following_input() {
        struct Capture(mpsc::Sender<Vec<u8>>);
        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.send(bytes.to_vec()).unwrap();
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let (capture, received) = mpsc::channel();
        let (mut input, writer, _, control) =
            spawn_input_writer(Box::new(Capture(capture)), false).unwrap();
        input
            .submit(b"paste".to_vec(), b"\r".to_vec(), Duration::from_secs(30))
            .unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            b"paste"
        );
        input.write_all(b"following input").unwrap();
        control.stop();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        writer.join().unwrap();
    }

    #[test]
    fn writer_barrier_acknowledges_only_after_earlier_write_all_finishes() {
        let (release, gate) = mpsc::channel();
        let (mut w, writer, _, control) = spawn_input_writer(Box::new(Stuck(gate)), false).unwrap();
        w.write_all(b"first").unwrap();
        assert_eq!(
            control
                .barrier(Instant::now() + Duration::from_millis(20))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut,
            "barrier must wait behind the blocked PTY write"
        );
        release.send(()).unwrap();
        control
            .barrier(Instant::now() + Duration::from_secs(5))
            .expect("barrier follows the completed write");
        control
            .park(Instant::now() + Duration::from_secs(1))
            .expect("parked writer acknowledges relinquishing ownership");
        assert!(!writer.is_finished(), "park retains the PTY writer sink");
        control.activate();
        drop(w);
        drop(control);
        writer.join().unwrap();
    }

    #[test]
    fn stopped_writer_exits_with_control_alive_from_running_paused_and_parked_states() {
        for initial in [false, true] {
            let (sink, writer, _, control) =
                spawn_input_writer(Box::new(Vec::<u8>::new()), initial).unwrap();
            if initial {
                control.stop();
            } else {
                control
                    .park(Instant::now() + Duration::from_secs(1))
                    .unwrap();
                control.stop();
            }
            drop(sink);
            let deadline = Instant::now() + Duration::from_secs(1);
            while !writer.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            assert!(
                writer.is_finished(),
                "writer remained blocked while control was retained"
            );
            writer.join().unwrap();
            control.activate();
            control.stop();
        }
        let (sink, writer, _, control) =
            spawn_input_writer(Box::new(Vec::<u8>::new()), false).unwrap();
        control.stop();
        drop(sink);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !writer.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(writer.is_finished());
        writer.join().unwrap();
    }

    #[test]
    fn timed_out_park_cannot_park_after_resume_or_reopen_after_stop() {
        let (release, gate) = mpsc::channel();
        let (mut writer, thread, _, control) =
            spawn_input_writer(Box::new(Stuck(gate)), false).unwrap();
        writer.write_all(b"blocking").unwrap();
        assert_eq!(
            control
                .park(Instant::now() + Duration::from_millis(10))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut
        );
        control.activate();
        writer.write_all(b"after resume").unwrap();
        release.send(()).unwrap();
        drop(release);
        control
            .barrier(Instant::now() + Duration::from_secs(5))
            .unwrap();
        control.stop();
        let deadline = Instant::now() + Duration::from_secs(1);
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(thread.is_finished());
        thread.join().unwrap();
    }
}
