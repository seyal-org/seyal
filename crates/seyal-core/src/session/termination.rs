use super::reap::bounded_signal;
use super::{Msg, Session, TEARDOWN_JOIN};
use crate::sync::LockExt;
use std::thread::{self, JoinHandle};

impl Session {
    /// The child's exit code once it has exited (None while running or when unknown). It is known
    /// from the post-EOF reap (`reap_after_eof`) or, for a child that exited before its output
    /// ended, from one non-blocking check here.
    pub fn exit_code(&self) -> Option<u32> {
        self.exit_info().map(|(code, _)| code)
    }

    /// The exit code and, when a signal ended the child, its description (the code is then 1:
    /// the PTY library reports a signalled child that way). `None` while it runs.
    pub fn exit_info(&self) -> Option<(u32, Option<String>)> {
        {
            let s = self.shared.0.locked();
            if let Some(code) = s.exit {
                return Some((code, s.exit_signal.clone()));
            }
        }
        self.child
            .locked()
            .try_wait()
            .ok()
            .flatten()
            .map(|s| (s.exit_code(), s.signal().map(bounded_signal)))
    }

    /// Whether the child has exited, without waiting: `false` while the child lock is held
    /// (`terminate` holds it while it signals the child, up to about 200 ms). For callers that
    /// hold a runtime table lock and may only count a child as gone once that is certain.
    pub(crate) fn exited_now(&self) -> bool {
        if self.shared.0.locked().exit.is_some() {
            return true;
        }
        let mut child = match self.child.try_lock() {
            Ok(child) => child,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        matches!(child.try_wait(), Ok(Some(_)))
    }

    /// Ends the child and the session's threads without waiting for them: the child is killed
    /// (a second call, or one after exit, does nothing) and the engine is told to stop. The
    /// threads are joined when the last reference is dropped.
    /// SIGHUP to the child without waiting for it (CNC-03); `terminate` follows for survivors.
    pub(crate) fn hangup(&self) {
        // Check and signal under the one child mutex: a child already reaped must not be
        // signalled, because its pid may have been given to another process.
        let mut child = self.child.locked();
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        if let Some(pid) = child.process_id().and_then(|pid| i32::try_from(pid).ok()) {
            let _ = crate::platform::sys::signal(pid, rustix::process::Signal::HUP);
        }
    }

    /// Whether the child is gone (reaped or never running), without waiting.
    pub(crate) fn child_gone(&self) -> bool {
        self.child.locked().try_wait().ok().flatten().is_some()
    }

    /// SIGKILL to the child's group and the child at once, for survivors of a hangup.
    pub(crate) fn kill_now(&self) {
        if let Some(pid) = self
            .child
            .locked()
            .process_id()
            .and_then(|pid| i32::try_from(pid).ok())
        {
            let _ = crate::platform::sys::signal_group(pid, rustix::process::Signal::KILL);
            let _ = crate::platform::sys::signal(pid, rustix::process::Signal::KILL);
        }
    }

    pub fn terminate(&self) {
        if !self
            .child_termination_owned
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            let mut child = self.child.locked();
            // `ChildKiller::kill` may signal a cached PID after it was reaped. Check and take
            // the one signal attempt under the same child mutex.
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
            }
        }
        self.stop_engine(false);
    }

    pub(super) fn prepare_rejected(&self) {
        // Disarm Drop before ownership reaches the worker. Signal the still-owned group and
        // leader together: descendants may hold the PTY slave after the shell exits.
        self.rejected_drop_disarmed
            .store(true, std::sync::atomic::Ordering::Release);
        if !self
            .child_termination_owned
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            let mut child = self.child.locked();
            if matches!(child.try_wait(), Ok(None)) {
                if let Some(pid) = child.process_id().and_then(|pid| i32::try_from(pid).ok()) {
                    let _ = crate::platform::sys::signal_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.kill();
            }
        }
        self.stop_engine(true);
        self.pty.locked().close_master();
    }

    pub(super) fn rejected_child_reaped(&self) -> bool {
        self.child.locked().try_wait().ok().flatten().is_some()
    }

    pub(super) fn join_finished_threads(&mut self) -> bool {
        let mut pending = Vec::new();
        for thread in self.threads.drain(..) {
            if thread.is_finished() {
                let _ = thread.join();
            } else {
                pending.push(thread);
            }
        }
        self.threads = pending;
        let writer_finished = self
            .writer_thread
            .as_ref()
            .is_none_or(JoinHandle::is_finished);
        if writer_finished && let Some(writer) = self.writer_thread.take() {
            let _ = writer.join();
        }
        self.threads.is_empty() && self.writer_thread.is_none()
    }

    /// Stops the engine thread without blocking. The flag is what cannot be lost: while a program
    /// floods output the queue is full and a `Stop` message does not fit, but then the engine is
    /// busy draining and sees the flag; with room in the queue the message wakes an idle engine.
    ///
    /// It also lets go of a held start: every end of a session (rejected, terminated, dropped)
    /// passes here, so a reader never waits for a `release` that cannot come.
    fn stop_engine(&self, stop_reader: bool) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.input_control.stop();
        if stop_reader {
            self.reader_control.stop();
        }
        drop(self.held.locked().take());
        let _ = self.tx.try_send(Msg::Stop);
    }

    pub fn exit_status(&mut self) -> Option<u32> {
        self.exit_code()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if !self
            .rejected_drop_disarmed
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.terminate();
        } else {
            self.stop_engine(true);
        }
        // Closing the PTY ends the reader; the engine thread stops on Stop or channel close. A
        // reader that a descendant of the child keeps alive is detached after a bound, never
        // waited for (SYS-06).
        self.pty.locked().close_master();
        let deadline = std::time::Instant::now() + TEARDOWN_JOIN;
        for t in self.threads.drain(..) {
            while !t.is_finished() && std::time::Instant::now() < deadline {
                thread::sleep(std::time::Duration::from_millis(2));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}
