//! PTY ownership fence used during an explicit live daemon handoff.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

use crate::sync::LockExt;

use super::{Msg, READ_CHUNK, Session, Shared, Tap, reap_after_eof};

#[path = "report_capture.rs"]
mod report_capture;

fn forward_tap(tap: &Mutex<Option<Tap>>, bytes: &[u8]) {
    if !bytes.is_empty() {
        let mut guard = tap.locked();
        if guard.as_mut().is_some_and(|tap| !tap(bytes)) {
            *guard = None;
        }
    }
}

pub(super) struct ReaderControl {
    /// A running reader owns this duplicate, which the handoff can retain while it is parked.
    pub(super) poll_fd: std::sync::Weak<std::os::fd::OwnedFd>,
    pub(super) active: std::sync::atomic::AtomicBool,
    pub(super) stopped: std::sync::atomic::AtomicBool,
    pub(super) paused_ack: Mutex<bool>,
    pub(super) cv: Condvar,
    pub(super) wake: Mutex<UnixStream>,
}

impl ReaderControl {
    pub(super) fn stop(&self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = self.wake.locked().write_all(&[1]);
        self.cv.notify_all();
    }
    pub(super) fn set_active(&self, active: bool) {
        self.active
            .store(active, std::sync::atomic::Ordering::SeqCst);
        if active {
            *self.paused_ack.locked() = false;
        }
        let _ = self.wake.locked().write_all(&[1]);
    }

    pub(super) fn pause_until(&self, deadline: Instant) -> Result<(), crate::proto::ErrorBody> {
        self.active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        *self.paused_ack.locked() = false;
        let _ = self.wake.locked().write_all(&[1]);
        let guard = self.paused_ack.locked();
        let (guard, _) = self
            .cv
            .wait_timeout_while(
                guard,
                deadline.saturating_duration_since(Instant::now()),
                |ack| !*ack,
            )
            .unwrap_or_else(crate::sync::recover);
        if *guard {
            Ok(())
        } else {
            Err(crate::runtime::err(
                "busy",
                "PTY reader did not pause for live handoff",
            ))
        }
    }

    fn acknowledge_pause(&self) {
        *self.paused_ack.locked() = true;
        self.cv.notify_all();
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_pty_reader(
    mut reader: Box<dyn Read + Send>,
    poll_fd: Arc<std::os::fd::OwnedFd>,
    mut wake_read: UnixStream,
    control: Arc<ReaderControl>,
    out: SyncSender<Msg>,
    reader_tap: Arc<Mutex<Option<Tap>>>,
    screen_reply_tap: Arc<Mutex<Option<Tap>>>,
    reader_state: Arc<(Mutex<Shared>, Condvar)>,
    reap_child: Arc<crate::lockrank::Ranked<Box<dyn crate::pty::Child + Send + Sync>>>,
    reap_closing: Arc<std::sync::atomic::AtomicBool>,
    go: std::sync::mpsc::Receiver<()>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("seyal-pty-read".into())
        .spawn(move || {
            let _ = go.recv();
            use rustix::event::{PollFd, PollFlags, poll};
            let mut buf = vec![0u8; READ_CHUNK];
            let mut visible = Vec::new();
            let mut filter = report_capture::Filter::default();
            loop {
                if control.stopped.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                if !control.active.load(std::sync::atomic::Ordering::SeqCst) {
                    let mut wake_fd = [PollFd::new(&wake_read, PollFlags::IN)];
                    if poll(&mut wake_fd, None).is_err() {
                        break;
                    }
                    let mut wake = [0u8; 64];
                    let _ = wake_read.read(&mut wake);
                    control.acknowledge_pause();
                    continue;
                }
                let mut fds = [
                    PollFd::new(
                        poll_fd.as_ref(),
                        PollFlags::IN | PollFlags::HUP | PollFlags::ERR,
                    ),
                    PollFd::new(&wake_read, PollFlags::IN),
                ];
                if poll(&mut fds, None).is_err() {
                    break;
                }
                if control.stopped.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let pty_events = fds[0].revents();
                let wake_events = fds[1].revents();
                if wake_events.contains(PollFlags::IN) {
                    let mut wake = [0u8; 64];
                    let _ = wake_read.read(&mut wake);
                }
                if !control.active.load(std::sync::atomic::Ordering::SeqCst) {
                    control.acknowledge_pause();
                    continue;
                }
                if !pty_events.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                    continue;
                }
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let received_at = reader_state.0.locked().register_output();
                        let for_taps = filter.feed(&buf[..n], &mut visible);
                        forward_tap(&reader_tap, for_taps);
                        forward_tap(&screen_reply_tap, for_taps);
                        if out
                            .send(Msg::Output(buf[..n].to_vec(), received_at, false))
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
            let tail = filter.finish();
            forward_tap(&reader_tap, tail);
            forward_tap(&screen_reply_tap, tail);
            if out.send(Msg::Eof).is_ok() {
                reap_after_eof(&reap_child, &reap_closing, &out);
            }
        })
}

impl Session {
    /// Stops predecessor-side PTY I/O after a writer barrier and final screen publication.
    pub(crate) fn prepare_handoff(&self, deadline: Instant) -> Result<(), crate::proto::ErrorBody> {
        {
            let mut admitted = self.input_gate.locked();
            if !*admitted {
                return Err(crate::runtime::err("busy", "session I/O is already paused"));
            }
            *admitted = false;
        }
        let prepared = (|| {
            self.reader_control.pause_until(deadline)?;
            let (reply, answer) = mpsc::channel();
            let mut msg = Msg::HandoffBarrier(reply);
            loop {
                match self.tx.try_send(msg) {
                    Ok(()) => break,
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        return Err(crate::runtime::err(
                            "not_found",
                            "terminal session has ended",
                        ));
                    }
                    Err(mpsc::TrySendError::Full(back)) => {
                        if Instant::now() >= deadline {
                            return Err(crate::runtime::err(
                                "busy",
                                "terminal engine did not drain for handoff",
                            ));
                        }
                        msg = back;
                        thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
            }
            let result = answer
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| {
                    crate::runtime::err("busy", "terminal writer did not drain for handoff")
                })?;
            result.map_err(|why| crate::runtime::err("busy", why))?;
            self.input_control
                .park(deadline)
                .map_err(|e| crate::runtime::err("busy", format!("PTY writer did not park: {e}")))
        })();
        if prepared.is_err() {
            self.resume_handoff();
        }
        prepared
    }

    /// Restores predecessor PTY I/O after tentative handoff rollback.
    pub(crate) fn resume_handoff(&self) {
        *self.input_gate.locked() = true;
        self.reader_control.set_active(true);
        self.input_control.activate();
    }

    /// Starts successor PTY I/O after the predecessor has acknowledged release.
    pub(crate) fn activate_after_handoff(&self) {
        *self.input_gate.locked() = true;
        self.input_control.activate();
        self.reader_control.set_active(true);
    }
}
