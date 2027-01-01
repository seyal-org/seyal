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
pub(super) use report_capture::Decoder;
use report_capture::{Event, State};

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ReportingHandoff {
    version: u8,
    decoder: State,
    pub(super) engine: serde_json::Value,
}

impl ReportingHandoff {
    pub(in crate::session) fn into_decoder(self) -> anyhow::Result<(Decoder, serde_json::Value)> {
        let decoder = (self.version == 1)
            .then(|| Decoder::adopt(self.decoder))
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("unsupported shell reporting handoff state"))?;
        Ok((decoder, self.engine))
    }
}

pub(super) fn enroll(auth: crate::pty::CommandAuth) -> Decoder {
    Decoder::enrolled(auth)
}

fn forward_tap(tap: &Mutex<Option<Tap>>, bytes: &[u8]) {
    if !bytes.is_empty() {
        let mut guard = tap.locked();
        if guard.as_mut().is_some_and(|tap| !tap(bytes)) {
            *guard = None;
        }
    }
}

pub(super) struct ReaderControl {
    pub(super) reporting: Option<Mutex<Decoder>>,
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
                        let received_at = Instant::now();
                        let visible = |bytes: &[u8]| {
                            reader_state.0.locked().register_output();
                            forward_tap(&reader_tap, bytes);
                            forward_tap(&screen_reply_tap, bytes);
                            out.send(Msg::Output(bytes.to_vec(), received_at, false))
                                .is_ok()
                        };
                        let ok = if let Some(reporting) = &control.reporting {
                            let mut ok = true;
                            reporting.locked().feed(&buf[..n], |event| {
                                if ok {
                                    ok = match event {
                                        Event::Visible(bytes) => visible(bytes),
                                        Event::Report(payload) => out
                                            .send(Msg::CommandReport(
                                                payload.to_owned(),
                                                received_at,
                                            ))
                                            .is_ok(),
                                    };
                                }
                            });
                            ok
                        } else {
                            visible(&buf[..n])
                        };
                        if !ok {
                            return;
                        }
                    }
                }
            }
            if let Some(reporting) = &control.reporting {
                let mut reporting = reporting.locked();
                let tail = reporting.finish();
                if !tail.is_empty() {
                    let received_at = reader_state.0.locked().register_output();
                    forward_tap(&reader_tap, tail);
                    forward_tap(&screen_reply_tap, tail);
                    let _ = out.send(Msg::Output(tail.to_vec(), received_at, false));
                }
            }
            if out.send(Msg::Eof).is_ok() {
                reap_after_eof(&reap_child, &reap_closing, &out);
            }
        })
}

impl Session {
    pub(crate) fn reporting_handoff(
        &self,
    ) -> Result<Option<ReportingHandoff>, super::EngineTimeout> {
        let Some(reporting) = &self.reader_control.reporting else {
            return Ok(None);
        };
        let decoder = reporting.locked().snapshot();
        let engine = self
            .ask(super::ENGINE_REPLY_TIMEOUT, Msg::ExportCommandResults)?
            .ok_or(super::EngineTimeout)?;
        Ok(Some(ReportingHandoff {
            version: 1,
            decoder,
            engine,
        }))
    }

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
        if let Some(reporting) = &self.reader_control.reporting {
            reporting.locked().activate();
        }
        *self.input_gate.locked() = true;
        self.input_control.activate();
        self.reader_control.set_active(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::vt::command_results::{Part, Query, Reply};
    use std::time::Duration;

    #[test]
    fn command_results_pty_handoff_resumes_a_split_completion() {
        let script = r#"
            stty -echo
            IFS= read -r key <"$SEYAL_COMMAND_KEY_FILE" || exit
            unset SEYAL_COMMAND_KEY_FILE
            printf '\033]7503;%s;A\a\033]7503;%s;C;accepted\a' "$key" "$key"
            printf 'before handoff\n\033]7503;%s;E\a\033]7503;%s;D;' "$key" "$key"
            IFS= read -r ready || exit
            printf '7\aafter handoff\n\033]7503;%s;A\alast span\n' "$key"
            IFS= read -r done
        "#;
        let old = Session::spawn_with_env(
            &["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
            80,
            24,
            &[("SEYAL_COMMAND_REPORTS", std::ffi::OsStr::new("1"))],
            || {},
        )
        .unwrap();
        let eventually = |check: &mut dyn FnMut() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !check() {
                assert!(
                    Instant::now() < deadline,
                    "handoff fixture did not reach its barrier"
                );
                thread::sleep(Duration::from_millis(10));
            }
        };
        eventually(&mut || {
            let reader = old.reader_control.reporting.as_ref().unwrap().locked();
            let state = serde_json::to_value(reader.snapshot()).unwrap();
            state["body"]
                .as_str()
                .is_some_and(|body| body.ends_with(";D;"))
        });
        old.prepare_handoff(Instant::now() + Duration::from_secs(5))
            .unwrap();

        assert!(old.shared.0.locked().screen_ready_for_input());
        let (fd, cols, rows, pid) = old.live_handoff_parts().unwrap();
        let wire = serde_json::to_vec(&old.reporting_handoff().unwrap().unwrap()).unwrap();
        let replay = crate::persistence::live::replay(&old.snapshot().screen);
        let successor = Session::adopt_deferred(
            fd.try_clone().unwrap(),
            pid,
            (cols, rows),
            replay.as_bytes(),
            (
                old.snapshot().generation,
                Some(serde_json::from_slice(&wire).unwrap()),
            ),
            super::super::Start::default(),
            || {},
        )
        .unwrap();
        let (tap_tx, tap_rx) = mpsc::channel();
        successor.set_tap(Some(Box::new(move |bytes| {
            tap_tx.send(bytes.to_vec()).is_ok()
        })));
        successor.activate_after_handoff();
        successor.write_raw(b"\n".to_vec());
        let mut tapped = Vec::new();
        eventually(&mut || {
            for bytes in tap_rx.try_iter() {
                tapped.extend(bytes);
            }
            tapped.ends_with(b"last span\r\n")
        });
        assert_eq!(tapped, b"after handoff\r\nlast span\r\n");
        eventually(&mut || successor.shared.0.locked().screen_ready_for_input());
        let copy = |part| {
            successor
                .command_results(Query::Copy { id: None, part })
                .unwrap()
        };
        eventually(&mut || matches!(copy(Part::Output), Reply::Copy(_)));
        let Reply::Copy(result) = copy(Part::Both) else {
            panic!("command result missing after handoff");
        };
        assert_eq!(result.text, "accepted\nbefore handoff");
        assert_eq!(serde_json::to_value(result).unwrap()["result"]["exit"], 7);
        successor.write_raw(b"\n".to_vec());
        old.reader_control.stop();
    }
}
