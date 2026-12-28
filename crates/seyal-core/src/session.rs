//! A running terminal session: a child on a PTY, a VT engine, and a published screen.
//!
//! One engine thread owns the (non-`Send`) engine. A reader thread feeds it PTY output through a
//! bounded channel, so a flooding program is slowed by backpressure instead of growing memory.
//! Clients get coalesced screen snapshots and a wake callback; they never touch the engine.

use crate::sync::LockExt;
use std::{
    io::Write,
    os::unix::net::UnixStream,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

use anyhow::Result;

use crate::{
    engine::{
        ShellPhase,
        api::{
            CursorStyle, Engine, KeyPress, MouseEvent, Screen, Scroll, Select, Theme, WheelEvent,
        },
        vt::{MAX_SCROLLBACK, VtEngine},
    },
    pty::{self, Child, Pty},
};

use handoff::ReaderControl;
use interest::Interest;
pub(crate) use interest::internal;
pub use reap::REAP_CHECKS;
use reap::{bounded_signal, reap_after_eof};
#[cfg(test)]
pub(crate) use rejected::IsolatedRejectedCleaner;
pub(crate) use rejected::RejectedPermit;
pub(crate) use report_poll::FileReportPoll;

/// Output chunks queued between the PTY reader and the engine.
const OUTPUT_QUEUE: usize = 32;
/// How long a call that waits for the engine thread's answer waits before it reports a timeout.
pub const ENGINE_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The engine thread did not answer within `ENGINE_REPLY_TIMEOUT` (it is stalled or very busy).
#[derive(Debug, PartialEq, Eq)]
pub struct EngineTimeout;

impl From<EngineTimeout> for crate::proto::ErrorBody {
    fn from(_: EngineTimeout) -> Self {
        crate::runtime::err(
            "timeout",
            "the terminal engine did not answer in time; nothing was changed",
        )
    }
}
/// The longest wait between reap checks for a child that outlives its output.
const REAP_MAX_GAP: std::time::Duration = std::time::Duration::from_millis(200);
const READ_CHUNK: usize = 64 * 1024;
/// The longest a program's synchronized update may hold the screen back. A program that never
/// ends one (or sends garbage) is shown anyway after this.
const SYNC_MAX: std::time::Duration = std::time::Duration::from_millis(1000);

/// What a terminal shows, as one reply of its engine.
pub(crate) struct Shown {
    pub text: String,
    pub owned: Option<Vec<Vec<crate::engine::vt::history::Span>>>,
}

enum Msg {
    Output(Vec<u8>, std::time::Instant, bool),
    /// The output side of the PTY ended (the child may still be running).
    Eof,
    /// The child was reaped with this exit code (sent after `Eof`; see `reap_after_eof`).
    ChildExited(u32, Option<String>),
    Key(KeyPress),
    Paste(String),
    /// Paste text and submit (send Enter key) as one atomic operation.
    PasteAndSubmit(String),
    Raw(Vec<u8>),
    Mouse(MouseEvent),
    Wheel(WheelEvent),
    Scroll(Scroll),
    Select(Select),
    Resize(u16, u16, Option<(u32, u32)>),
    CellSize(u32, u32),
    Image(u32, mpsc::Sender<Option<crate::engine::api::Image>>),
    Theme {
        palette: Option<Theme>,
        cursor_style: Option<CursorStyle>,
        cursor_blink: Option<bool>,
    },
    /// The cursor shape and blink a program has not overridden with DECSCUSR.
    Cursor(CursorStyle, bool),
    /// The same as `Cursor` before the terminal has shown anything: not a screen change.
    StartCursor(CursorStyle, bool),
    /// The palette a session starts with: not a change anyone needs to see (no repaint, never counts as activity).
    StartTheme(Theme),
    Focus(bool),
    Copy(mpsc::Sender<Option<String>>),
    Search(
        String,
        bool,
        usize,
        mpsc::Sender<Vec<crate::engine::api::Match>>,
    ),
    JumpPrompt(i32, mpsc::Sender<bool>),
    /// A held-back update is due.
    Tick,
    Hyperlink(u16, u16, mpsc::Sender<Option<String>>),
    /// The claim flag: whoever sets it first (the engine to act, the caller to give up) owns the effect.
    ClickMove(
        u16,
        u16,
        mpsc::Sender<i32>,
        Arc<std::sync::atomic::AtomicBool>,
    ),
    History(u64, usize, bool, bool, mpsc::Sender<Option<(String, u64)>>),
    /// Writer queue barrier used to transfer PTY ownership without a late old write.
    HandoffBarrier(mpsc::Sender<Result<(), String>>),
    /// The whole text and which screen it is, of one moment.
    Shown(mpsc::Sender<Option<Shown>>),
    HistoryReplay(mpsc::Sender<Result<crate::engine::vt::history::Replay, EngineTimeout>>),
    Stop,
}

impl Msg {
    fn writes_pty(&self) -> bool {
        matches!(
            self,
            Self::Key(_)
                | Self::Paste(_)
                | Self::PasteAndSubmit(_)
                | Self::Raw(_)
                | Self::Mouse(_)
                | Self::Wheel(_)
                | Self::Focus(_)
                | Self::ClickMove(..)
        )
    }

    fn may_move_viewport(&self) -> bool {
        matches!(
            self,
            Self::Key(_)
                | Self::PasteAndSubmit(_)
                | Self::Wheel(_)
                | Self::Scroll(_)
                | Self::Resize(..)
                | Self::CellSize(..)
                | Self::JumpPrompt(..)
        )
    }

    fn needs_screen_update(&self) -> bool {
        matches!(self, Self::Output(..)) || self.may_move_viewport()
    }
}

/// What a terminal holds before it reads the program's first byte.
pub struct Start {
    pub theme: Option<Theme>,
    /// Scrollback in bytes.
    pub scrollback: usize,
    /// The cursor shape and blink until the program asks for another (DECSCUSR).
    pub cursor: Option<(CursorStyle, bool)>,
    /// The program's output is not read until [`Session::release`], so that what is put on the
    /// screen there is above all of it.
    pub hold: bool,
}

impl Default for Start {
    fn default() -> Self {
        Start {
            theme: None,
            scrollback: MAX_SCROLLBACK,
            cursor: None,
            hold: false,
        }
    }
}

/// What clients read: the latest screen and counters.
#[derive(Default)]
struct Shared {
    screen: Arc<Screen>,
    shell_phase: ShellPhase,
    kube_front: Option<bool>,
    kube_fresh: bool,
    /// Bumps whenever `screen` changes.
    generation: u64,
    /// The child has exited and its output is drained: `eof && exit.is_some()`. End of output
    /// alone proves nothing (a child can close its terminal and keep running).
    exited: bool,
    /// The PTY reached end of file.
    eof: bool,
    /// The engine thread panicked; what it said (SYS-05). The session counts as ended.
    fault: Option<String>,
    /// The child's exit code once it was reaped.
    exit: Option<u32>,
    /// The description of the signal that ended the child, when one did (bounded).
    exit_signal: Option<String>,
    bell: bool,
    /// OSC 52 writes waiting for the runtime's clipboard policy (bounded by the engine).
    clipboard: Vec<String>,
    /// The program has bracketed paste on.
    bracketed: bool,
    /// Status payloads the program sent in-band (OSC 7501), oldest first, bounded.
    status: std::collections::VecDeque<String>,
    /// Batches drained by the runtime whose reports have not all been applied yet.
    applying_status: usize,
    reading_report_file: bool,
    report_file_backlog: bool,
    /// When the screen last changed (None: never).
    changed: Option<std::time::Instant>,
    /// Most recent PTY output reflected in the published screen.
    output_at: Option<std::time::Instant>,
    /// Published text after the most recent client change to the viewport.
    viewport_baseline: Option<(std::time::Instant, u64)>,
    /// Queued PTY output or viewport requests that have not reached a published screen.
    pending_screen_updates: usize,
    /// The first published screen after pending updates at work intake have drained.
    deferred_work_screen: Option<DeferredWorkScreen>,
}

#[derive(Clone, Copy)]
enum DeferredWorkScreen {
    Pending(std::time::Instant),
    Captured {
        requested_at: std::time::Instant,
        captured_at: std::time::Instant,
        fingerprint: Option<u64>,
    },
}

impl Shared {
    fn reports_pending(&self) -> bool {
        !self.status.is_empty()
            || self.applying_status != 0
            || self.reading_report_file
            || self.report_file_backlog
    }

    fn screen_ready_for_input(&self) -> bool {
        self.pending_screen_updates == 0 && !self.reports_pending()
    }

    fn register_output(&mut self) -> std::time::Instant {
        self.pending_screen_updates += 1;
        std::time::Instant::now()
    }

    fn retire_screen_updates(&mut self, count: usize) {
        self.pending_screen_updates -= count;
        if self.pending_screen_updates == 0
            && let Some(DeferredWorkScreen::Pending(requested_at)) = self.deferred_work_screen
        {
            self.deferred_work_screen = Some(DeferredWorkScreen::Captured {
                requested_at,
                captured_at: std::time::Instant::now(),
                fingerprint: (self.screen.scroll.offset == 0)
                    .then(|| screen_fingerprint(&crate::runtime::screen_text(&self.screen))),
            });
        }
    }
}

/// Observer of raw program output (for opt-in capture). Returns false to detach itself.
pub type Tap = Box<dyn FnMut(&[u8]) -> bool + Send>;

pub struct Session {
    /// Keeps the reader of a held start waiting; see [`Session::release`].
    held: Mutex<Option<mpsc::Sender<()>>>,
    tx: SyncSender<Msg>,
    /// Only sessions with restored output need to consult the engine for handoff provenance.
    has_history: std::sync::atomic::AtomicBool,
    tap: Arc<Mutex<Option<Tap>>>,
    screen_reply_tap: Arc<Mutex<Option<Tap>>>,
    /// Any accepted input or view operation revokes a cooperative reply observation.
    screen_reply_epoch: Arc<std::sync::atomic::AtomicU64>,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    /// Whether a client reads this session: it sets how often the screen is rebuilt.
    interest: Arc<Interest>,
    /// Shared with the engine thread, which sets the kernel size after the grid (SYS-03).
    pty: Arc<Mutex<Pty>>,
    /// Stops the sole reader before a handoff snapshot; an adopted successor stays inactive until
    /// the predecessor has exited.
    reader_control: Arc<ReaderControl>,
    /// Orders and acknowledges writes already accepted by the PTY writer.
    input_control: crate::pty_input::InputControl,
    /// Serializes PTY input admission with the handoff barrier.
    input_gate: Mutex<bool>,
    /// When a human last typed or pasted (automated `write_raw` does not count).
    human: Mutex<Option<std::time::Instant>>,
    /// A person typed here and has not sent or cleared it since (seen from their keys). Only a
    /// fallback for a screen the input profile cannot read; the screen decides where it can.
    person_unsent: std::sync::atomic::AtomicBool,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    /// Termination is owned once under `child`; ChildKiller may signal a cached PID after wait.
    child_termination_owned: std::sync::atomic::AtomicBool,
    /// A rejected session is cleaned by the poller, whose Drop must never signal a reaped PID.
    rejected_drop_disarmed: std::sync::atomic::AtomicBool,
    /// Set on drop so the post-EOF reap loop ends.
    closing: Arc<std::sync::atomic::AtomicBool>,
    /// Tells the engine thread to stop even when its queue is full (a `Stop` message would not fit).
    stop: Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// Only rejected cleanup waits for this writer; ordinary session drop detaches it.
    writer_thread: Option<JoinHandle<()>>,
    /// How full the PTY input queue is and how much input it refused.
    input_gauge: Arc<crate::pty_input::InputGauge>,
    /// The child is the user's login shell (started with no argv), which sends prompt marks;
    /// any other child may print marks of its own, and that says nothing about a shell.
    login_shell: bool,
    /// Whether the processes the exited child left in its terminal session have been read for
    /// peer classification (`LEFTOVERS_SETTLED`), or how many reads of the process table failed.
    /// Per session, so a later child reusing this one's pid is never taken for it.
    leftovers: std::sync::atomic::AtomicU8,
}

const LEFTOVERS_SETTLED: u8 = u8::MAX;

/// A copy of the screen and the generation it belongs to.
pub struct Snapshot {
    /// Shared, immutable: cloning a snapshot copies a pointer, not the grid.
    pub screen: Arc<Screen>,
    pub generation: u64,
    /// Whether the program has bracketed paste enabled in this same published engine state.
    pub(crate) bracketed_paste: bool,
    pub(crate) output_at: Option<std::time::Instant>,
    pub(crate) viewport_baseline: Option<(std::time::Instant, u64)>,
    deferred_work_screen: Option<DeferredWorkScreen>,
    pub(crate) reports_pending: bool,
    /// The child has exited and its output is drained.
    pub exited: bool,
    /// The program's output ended. The child may still be running (`exited` is false then).
    pub output_ended: bool,
}

impl Snapshot {
    pub(crate) fn work_baseline(
        &self,
        work_at: std::time::Instant,
    ) -> Option<(std::time::Instant, Option<u64>)> {
        match self.deferred_work_screen {
            Some(DeferredWorkScreen::Captured {
                requested_at,
                captured_at,
                fingerprint,
            }) if requested_at == work_at => Some((captured_at, fingerprint)),
            _ => None,
        }
    }
}

impl Session {
    /// Starts `argv` (the login shell when empty). `wake` is called, from the engine thread,
    /// after the screen changes; it must be cheap and must not block.
    pub fn spawn(
        argv: &[String],
        cols: u16,
        rows: u16,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_with_env(argv, cols, rows, &[], wake)
    }

    /// Like `spawn_with_env`, with an explicit working directory for the child.
    pub fn spawn_with_env_cwd(
        argv: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
        env: &[(&str, &std::ffi::OsStr)],
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_configured(argv, cols, rows, cwd, env, Start::default(), wake)
    }

    /// Like `spawn_with_env_cwd`, with what the terminal starts with (see `Start`): in place before the
    /// program's first byte is read, so its first colour query already gets the theme's answer
    /// and a cursor shape it chooses is not replaced by the default.
    pub fn spawn_themed(
        argv: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
        env: &[(&str, &std::ffi::OsStr)],
        start: Start,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_configured(argv, cols, rows, cwd, env, start, wake)
    }

    /// Like `spawn`, with extra environment variables for the child.
    pub fn spawn_with_env(
        argv: &[String],
        cols: u16,
        rows: u16,
        env: &[(&str, &std::ffi::OsStr)],
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_configured(argv, cols, rows, None, env, Start::default(), wake)
    }

    fn spawn_configured(
        argv: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
        env: &[(&str, &std::ffi::OsStr)],
        start: Start,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        let spawned = pty::spawn(argv, cols, rows, cwd, env)?;
        Self::from_spawned(
            spawned,
            argv.is_empty(),
            (cols, rows),
            &[],
            start,
            wake,
            false,
        )
    }

    /// Takes over a running child's terminal received from a predecessor daemon. `replay` is VT
    /// text that redraws the old screen before any new output; `start` is in place before both.
    pub fn adopt(
        fd: std::os::fd::OwnedFd,
        pid: i32,
        cols: u16,
        rows: u16,
        replay: &[u8],
        start: Start,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::from_spawned(
            pty::adopt(fd, pid, cols, rows)?,
            false,
            (cols, rows),
            replay,
            start,
            wake,
            false,
        )
    }

    /// A live successor constructs this session without reading or writing the PTY until the
    /// predecessor has exited and committed ownership.
    pub(crate) fn adopt_deferred(
        fd: std::os::fd::OwnedFd,
        pid: i32,
        cols: u16,
        rows: u16,
        replay: &[u8],
        start: Start,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::from_spawned(
            pty::adopt(fd, pid, cols, rows)?,
            false,
            (cols, rows),
            replay,
            start,
            wake,
            true,
        )
    }

    /// What a successor needs to take this session over: master descriptor, size and child pid.
    pub fn handoff_parts(&self) -> Option<(std::os::fd::RawFd, u16, u16, i32)> {
        // A nonce-bound observation never crosses a runtime handoff. The next Core must issue a
        // new challenge for an explicitly admitted turn.
        self.set_screen_reply_tap(None);
        let pty = self.pty.locked();
        let (cols, rows) = pty.size()?;
        let pid = self.child.locked().process_id()?;
        Some((pty.raw_fd()?, cols, rows, i32::try_from(pid).ok()?))
    }

    /// A live reference to the reader's master duplicate, plus the current size and child pid.
    pub(crate) fn live_handoff_parts(&self) -> Option<(Arc<std::os::fd::OwnedFd>, u16, u16, i32)> {
        let (_, cols, rows, pid) = self.handoff_parts()?;
        Some((self.reader_control.poll_fd.upgrade()?, cols, rows, pid))
    }

    fn from_spawned(
        spawned: pty::Spawned,
        login_shell: bool,
        (cols, rows): (u16, u16),
        replay: &[u8],
        Start {
            theme,
            scrollback,
            cursor,
            hold,
        }: Start,
        wake: impl Fn() + Send + 'static,
        defer_io: bool,
    ) -> Result<Session> {
        let (tx, rx) = mpsc::sync_channel::<Msg>(OUTPUT_QUEUE);
        // First in the queue, ahead of anything the program prints.
        if let Some(t) = theme {
            let _ = tx.send(Msg::StartTheme(t));
        }
        if let Some((style, blink)) = cursor {
            let _ = tx.send(Msg::StartCursor(style, blink));
        }
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));

        let reader = spawned.reader;
        let out = tx.clone();
        let has_history = !replay.is_empty() && crate::engine::vt::history::is_owned_replay(replay);
        if !replay.is_empty() {
            let received_at = shared.0.locked().register_output();
            let _ = tx.send(Msg::Output(replay.to_vec(), received_at, has_history));
        }
        // Dropping the sender (released, or the session discarded) lets the reader start.
        let (held, go) = mpsc::channel::<()>();
        let held = hold.then_some(held);
        let tap: Arc<Mutex<Option<Tap>>> = Arc::new(Mutex::new(None));
        let reader_tap = tap.clone();
        let screen_reply_tap: Arc<Mutex<Option<Tap>>> = Arc::new(Mutex::new(None));
        let reader_screen_reply_tap = screen_reply_tap.clone();
        let child = Arc::new(Mutex::new(spawned.child));
        let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine_stop = stop.clone();
        let interest = Arc::new(Interest::new());
        let engine_interest = interest.clone();
        let reader_state = shared.clone();
        let poll_fd = Arc::new(spawned.pty.duplicate_poll_fd()?);
        let (wake_read, wake_write) = UnixStream::pair()?;
        let (mut writer, writer_thread, input_gauge, input_control) =
            crate::pty_input::spawn_input_writer(spawned.writer, defer_io)?;
        let engine_input_control = input_control.clone();
        let reader_control = Arc::new(ReaderControl {
            poll_fd: Arc::downgrade(&poll_fd),
            active: std::sync::atomic::AtomicBool::new(!defer_io),
            stopped: std::sync::atomic::AtomicBool::new(false),
            paused_ack: Mutex::new(false),
            cv: Condvar::new(),
            wake: Mutex::new(wake_write),
        });
        let reader_thread = match handoff::spawn_pty_reader(
            reader,
            poll_fd,
            wake_read,
            reader_control.clone(),
            out.clone(),
            reader_tap,
            reader_screen_reply_tap,
            reader_state,
            child.clone(),
            closing.clone(),
            go,
        ) {
            Ok(thread) => thread,
            Err(error) => {
                input_control.stop();
                let _ = writer_thread.join();
                return Err(error.into());
            }
        };

        let state = shared.clone();
        let pty = Arc::new(Mutex::new(spawned.pty));
        let engine_pty = pty.clone();
        // The engine is not `Send`: it is created, used and dropped on its own thread.
        let (ready_tx, ready) = mpsc::channel::<Result<(), String>>();
        let engine_thread =
            match thread::Builder::new()
                .name("seyal-engine".into())
                .spawn(
                    move || match VtEngine::with_scrollback(cols, rows, scrollback) {
                        Ok(mut engine) => {
                            let _ = ready_tx.send(Ok(()));
                            // A panic in the loop must not leave a session that looks live and discards
                            // its input: it ends, and says why (SYS-05).
                            let ran =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    engine_loop::run(
                                        &mut engine,
                                        &rx,
                                        &mut writer,
                                        &state,
                                        &wake,
                                        (
                                            &engine_stop,
                                            &engine_interest,
                                            &engine_pty,
                                            &engine_input_control,
                                        ),
                                        (cols.max(1), rows.max(1)),
                                    );
                                }));
                            if let Err(payload) = ran {
                                let what = payload
                                    .downcast_ref::<&str>()
                                    .map(|m| (*m).to_owned())
                                    .or_else(|| payload.downcast_ref::<String>().cloned())
                                    .unwrap_or_else(|| "panic".into());
                                let mut s = state.0.locked();
                                s.fault = Some(what.chars().take(256).collect());
                                s.eof = true;
                                s.exited = true;
                                s.exit.get_or_insert(0);
                                drop(s);
                                state.1.notify_all();
                                wake();
                            }
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                        }
                    },
                ) {
                Ok(thread) => thread,
                Err(error) => {
                    reader_control.stop();
                    input_control.stop();
                    drop(held);
                    pty.locked().close_master();
                    let _ = reader_thread.join();
                    let _ = writer_thread.join();
                    return Err(error.into());
                }
            };
        if let Err(error) = ready
            .recv()
            .map_err(anyhow::Error::from)
            .and_then(|result| result.map_err(anyhow::Error::msg))
        {
            reader_control.stop();
            input_control.stop();
            drop(held);
            pty.locked().close_master();
            let _ = reader_thread.join();
            let _ = writer_thread.join();
            let _ = engine_thread.join();
            return Err(anyhow::anyhow!("terminal engine: {error}"));
        }

        Ok(Session {
            has_history: std::sync::atomic::AtomicBool::new(has_history),
            tx,
            held: Mutex::new(held),
            tap,
            screen_reply_tap,
            screen_reply_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            shared,
            interest,
            pty,
            reader_control,
            input_control,
            input_gate: Mutex::new(!defer_io),
            human: Mutex::new(None),
            person_unsent: std::sync::atomic::AtomicBool::new(false),
            child,
            child_termination_owned: std::sync::atomic::AtomicBool::new(false),
            rejected_drop_disarmed: std::sync::atomic::AtomicBool::new(false),
            closing,
            stop,
            threads: vec![reader_thread, engine_thread],
            writer_thread: Some(writer_thread),
            input_gauge,
            login_shell,
            leftovers: std::sync::atomic::AtomicU8::new(0),
        })
    }

    /// Fire-and-forget messages block while the engine queue is full: that is the back-pressure.
    fn send(&self, m: Msg) {
        if !matches!(m, Msg::Output(..)) {
            self.screen_reply_epoch
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if m.writes_pty() {
            let admitted = self.input_gate.locked();
            if !*admitted {
                return;
            }
            if m.needs_screen_update() {
                self.shared.0.locked().pending_screen_updates += 1;
            }
            let _ = self.tx.send(m);
            return;
        }
        if m.needs_screen_update() {
            self.shared.0.locked().pending_screen_updates += 1;
        }
        let _ = self.tx.send(m);
    }

    fn try_send_screen_update(
        &self,
        msg: Msg,
        shared: &mut Shared,
    ) -> Result<(), mpsc::TrySendError<Msg>> {
        let needs_update = msg.needs_screen_update();
        self.tx.try_send(msg)?;
        shared.pending_screen_updates += usize::from(needs_update);
        Ok(())
    }

    /// Sends a message that carries a reply channel and waits for the answer, all within `wait`:
    /// a full engine queue (a stalled engine with a child still writing) and a missing answer both
    /// end in `Err(EngineTimeout)`, never a hang. `Ok(None)`: the engine has ended.
    fn ask<T>(
        &self,
        wait: std::time::Duration,
        build: impl FnOnce(mpsc::Sender<T>) -> Msg,
    ) -> Result<Option<T>, EngineTimeout> {
        self.ask_claimed(wait, None, build)
    }

    /// `ask` for a message that has side effects when the engine handles it. `claim` is the flag
    /// the message carries: whoever sets it first owns the effect. On a timeout the caller sets it
    /// (the engine then skips the effect); if the engine had set it already the effect is
    /// happening, so the caller waits for its answer instead of reporting a timeout.
    fn ask_claimed<T>(
        &self,
        wait: std::time::Duration,
        claim: Option<&std::sync::atomic::AtomicBool>,
        build: impl FnOnce(mpsc::Sender<T>) -> Msg,
    ) -> Result<Option<T>, EngineTimeout> {
        let deadline = std::time::Instant::now() + wait;
        let (reply, answer) = mpsc::channel();
        let mut msg = build(reply);
        loop {
            let result = if msg.needs_screen_update() {
                self.try_send_screen_update(msg, &mut self.shared.0.locked())
            } else {
                self.tx.try_send(msg)
            };
            match result {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => return Ok(None),
                Err(mpsc::TrySendError::Full(back)) => {
                    if std::time::Instant::now() >= deadline {
                        return Err(EngineTimeout);
                    }
                    msg = back;
                    thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
        match answer.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok(v) => Ok(Some(v)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if claim.is_some_and(|c| c.swap(true, std::sync::atomic::Ordering::SeqCst)) {
                    // The engine claimed the effect between our deadline and now: its answer is
                    // being sent.
                    return Ok(answer.recv().ok());
                }
                Err(EngineTimeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(None),
        }
    }

    /// Installs (or with `None` removes) the output observer. It runs on the PTY reader thread,
    /// so it must be quick and bounded.
    pub fn set_tap(&self, tap: Option<Tap>) {
        *self.tap.locked() = tap;
    }

    pub(crate) fn set_screen_reply_tap(&self, tap: Option<Tap>) {
        *self.screen_reply_tap.locked() = tap;
    }

    pub(crate) fn screen_reply_epoch(&self) -> Arc<std::sync::atomic::AtomicU64> {
        self.screen_reply_epoch.clone()
    }

    /// Puts `above` on the screen of a session started with [`Start::hold`], then reads its
    /// program's output.
    pub(crate) fn release(&self, above: Vec<u8>) {
        if !above.is_empty() {
            self.inject_output(above);
        }
        drop(self.held.locked().take());
    }

    /// Feeds bytes to the terminal emulator as if the program had printed them. The program
    /// itself is not touched; used to clear or reset the emulator without killing the child.
    pub fn inject_output(&self, bytes: Vec<u8>) {
        self.inject(bytes, false);
    }

    pub(crate) fn inject_history(&self, bytes: Vec<u8>) {
        self.has_history
            .store(true, std::sync::atomic::Ordering::Release);
        self.inject(bytes, true);
    }

    fn inject(&self, bytes: Vec<u8>, owned: bool) {
        let received_at = self.shared.0.locked().register_output();
        let _ = self.tx.send(Msg::Output(bytes, received_at, owned));
    }

    pub fn key(&self, press: KeyPress) {
        *self.human.locked() = Some(std::time::Instant::now());
        // Enter sends the line; Ctrl-C, Ctrl-D and Ctrl-U drop it. Only printable text adds to
        // it: Escape, arrows, Tab, modifiers and deleting leave what was known as it was.
        use crate::engine::api::Key;
        let sets = (!press.mods.ctrl && !press.mods.alt && !press.mods.logo)
            && (press
                .text
                .as_ref()
                .is_some_and(|t| t.chars().any(|c| !c.is_control()))
                || matches!(press.key, Key::Char(c) if !c.is_control()));
        let ends = matches!(press.key, Key::Enter)
            || (press.mods.ctrl && matches!(press.key, Key::Char('c' | 'd' | 'u')));
        if sets {
            self.person_unsent
                .store(true, std::sync::atomic::Ordering::Relaxed);
        } else if ends {
            self.person_unsent
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
        self.send(Msg::Key(press));
    }
    /// A key from automation: encoded like `key` but not counted as a person typing.
    pub fn key_automated(&self, press: KeyPress) {
        self.send(Msg::Key(press));
    }
    /// Time since a human last typed here; None if never. Automation uses this to avoid
    /// writing into a draft the person is composing.
    pub fn human_idle(&self) -> Option<std::time::Duration> {
        self.human.locked().map(|t| t.elapsed())
    }

    /// Whether a person typed here and has not sent or cleared it (their keys, not the screen).
    pub(crate) fn person_unsent(&self) -> bool {
        self.person_unsent
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The screen shows no draft, so what the keys suggested no longer holds.
    pub(crate) fn clear_person_unsent(&self) {
        self.person_unsent
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// OS process ids: the child we started and the foreground process group, where known.
    pub fn pids(&self) -> (Option<u32>, Option<i32>) {
        let child = self.child.locked().process_id();
        let foreground = self.pty.locked().foreground();
        (child, foreground)
    }

    /// The child's pid and the terminal device its programs hold as their controlling terminal.
    pub(crate) fn process_identity(&self) -> (Option<u32>, Option<String>) {
        // One lock at a time (`pty` is ordered before `child`, so they are never nested here).
        let child = self.child.locked().process_id();
        let tty = self.pty.locked().tty_name();
        (child, tty)
    }

    /// The child's pid (it leads the session's terminal session), with the child lock only.
    pub(crate) fn leader_pid(&self) -> Option<i32> {
        self.child
            .locked()
            .process_id()
            .and_then(|pid| i32::try_from(pid).ok())
    }

    /// Whether the child's exit has been recorded (after its output ended), with no system call.
    pub(crate) fn exit_recorded(&self) -> bool {
        self.shared.0.locked().exit.is_some()
    }

    /// Whether the processes the exited child left behind have been read (or given up on).
    pub(crate) fn leftovers_settled(&self) -> bool {
        self.leftovers.load(std::sync::atomic::Ordering::Acquire) == LEFTOVERS_SETTLED
    }

    pub(crate) fn settle_leftovers(&self) {
        self.leftovers
            .store(LEFTOVERS_SETTLED, std::sync::atomic::Ordering::Release);
    }

    /// Counts a failed read; after `attempts` failures the leftovers are settled unread.
    pub(crate) fn leftovers_read_failed(&self, attempts: u8) {
        let failures = self.leftovers.load(std::sync::atomic::Ordering::Acquire);
        let next = if failures.saturating_add(1) >= attempts {
            LEFTOVERS_SETTLED
        } else {
            failures + 1
        };
        self.leftovers
            .store(next, std::sync::atomic::Ordering::Release);
    }

    /// Whether the child is the login shell (false for a pane started with its own command).
    pub(crate) fn is_login_shell(&self) -> bool {
        self.login_shell
    }

    /// Records whether the child is the login shell: decided from the request's argv, before the
    /// shell integration rewrites an empty argv into a command line (bash gets `--rcfile`).
    pub(crate) fn set_login_shell(&mut self, yes: bool) {
        self.login_shell = yes;
    }

    /// Whether the login shell this session started is at its prompt with no foreground job, as
    /// its own prompt marks say. False for any other child (a program that prints a prompt mark
    /// is not a shell) and when the phase is unknown, so it is only ever evidence that a program
    /// run from the shell has ended.
    pub(crate) fn shell_at_prompt(&self) -> bool {
        if !self.login_shell {
            return false;
        }
        let (phase, exit) = self.process_evidence();
        let (child, foreground) = self.pids();
        exit.is_none()
            && matches!(phase, ShellPhase::Prompt | ShellPhase::Completed(_))
            && foreground.is_some_and(|g| u32::try_from(g).ok() == child)
    }

    /// Whether the shell last reported its KUBECONFIG as the pane's own (see `engine::marks`).
    pub(crate) fn kube_front(&self) -> Option<bool> {
        self.shared.0.locked().kube_front
    }

    /// Whether a report came after the last command the shell started.
    pub(crate) fn kube_fresh(&self) -> bool {
        self.shared.0.locked().kube_fresh
    }

    /// Command phase from the same publication as the latest screen, and any reaped child exit.
    pub(crate) fn process_evidence(&self) -> (ShellPhase, Option<u32>) {
        let state = self.shared.0.locked();
        (state.shell_phase, state.exit)
    }

    /// `process_evidence` and the shell's finished-command count from one publication, so a
    /// pane's outcome and the occurrence it is keyed by always belong together.
    pub(crate) fn outcome_evidence(&self) -> (ShellPhase, Option<u32>, u64) {
        let state = self.shared.0.locked();
        (
            state.shell_phase,
            state.exit,
            state.screen.commands_finished,
        )
    }

    /// Bytes written to the program as typed input, bypassing key encoding.
    pub fn write_raw(&self, bytes: Vec<u8>) {
        self.send(Msg::Raw(bytes));
    }
    /// Send committed human text while protecting the current draft from automation.
    pub fn type_text(&self, text: String) {
        *self.human.locked() = Some(std::time::Instant::now());
        self.person_unsent.store(
            !text.ends_with(['\r', '\n']),
            std::sync::atomic::Ordering::Relaxed,
        );
        self.send(Msg::Raw(text.into_bytes()));
    }
    pub fn paste(&self, text: String) {
        *self.human.locked() = Some(std::time::Instant::now());
        self.person_unsent
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.send(Msg::Paste(text));
    }
    /// A paste that comes from automation: does not count as a person typing.
    pub fn paste_automated(&self, text: String) {
        self.send(Msg::Paste(text));
    }
    /// Enqueue a paste with Enter in one PTY operation without waiting for queue capacity.
    #[cfg(test)]
    pub(crate) fn try_submit_prompt(
        &self,
        text: String,
        expected_screen: u64,
        protect_draft: bool,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::PasteAndSubmit(text), expected_screen, protect_draft)
            .map(|_| ())
    }

    pub(crate) fn try_submit_prompt_with_epoch(
        &self,
        text: String,
        expected_screen: u64,
        protect_draft: bool,
    ) -> Result<u64, crate::proto::ErrorBody> {
        self.try_submit(Msg::PasteAndSubmit(text), expected_screen, protect_draft)
    }

    /// Enqueue a line as literal input, including the caller's submit bytes.
    pub(crate) fn try_submit_raw(
        &self,
        bytes: Vec<u8>,
        expected_screen: u64,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::Raw(bytes), expected_screen, true)
            .map(|_| ())
    }

    /// Queue an automated interrupt against the live screen that allowed it.
    pub(crate) fn try_submit_interrupt(
        &self,
        key: KeyPress,
        expected_screen: u64,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::Key(key), expected_screen, false)
            .map(|_| ())
    }

    fn try_submit(
        &self,
        msg: Msg,
        expected_screen: u64,
        protect_draft: bool,
    ) -> Result<u64, crate::proto::ErrorBody> {
        let human = self.human.locked();
        if protect_draft && human.is_some_and(|at| at.elapsed() < crate::agents::HUMAN_GRACE) {
            return Err(crate::runtime::err(
                "human_active",
                "a person is typing in this session",
            ));
        }
        // The handoff admission is outermost for all input paths, then the shared publication
        // lock. `send` uses the same order, so no input can appear after its handoff barrier.
        let admitted = self.input_gate.locked();
        if !*admitted {
            return Err(crate::runtime::err(
                "busy",
                "terminal input is paused for live handoff",
            ));
        }
        // Keep the locks through admission so human input or earlier PTY output
        // cannot get in front of a submission authorized by an older snapshot.
        let mut shared = self.shared.0.locked();
        if shared.exited
            || expected_screen != shared.generation
            || !shared.screen_ready_for_input()
            || shared.screen.scroll.offset != 0
        {
            return Err(crate::runtime::err(
                "not_ready",
                "terminal changed before input was queued",
            ));
        }
        if !self.input_gauge.has_room(1) {
            return Err(crate::runtime::err("busy", "terminal input queue is full"));
        }
        let leaves_draft =
            matches!(&msg, Msg::Key(press) if press.key == crate::engine::api::Key::Escape);
        let sent = self
            .try_send_screen_update(msg, &mut shared)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => {
                    crate::runtime::err("busy", "terminal input queue is full")
                }
                mpsc::TrySendError::Disconnected(_) => {
                    crate::runtime::err("not_found", "terminal session has ended")
                }
            });
        let epoch = sent.as_ref().ok().map(|_| {
            self.screen_reply_epoch
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1
        });
        if sent.is_ok() && !leaves_draft {
            // The line was sent (a forced merge included), or an interrupt cleared it.
            self.clear_person_unsent();
        }
        sent.map(|_| epoch.unwrap_or_default())
    }

    /// Why the engine thread ended, when it panicked (the session then counts as exited).
    pub fn engine_fault(&self) -> Option<String> {
        self.shared.0.locked().fault.clone()
    }

    /// Chunks of input the PTY queue refused because the program was not reading.
    pub fn input_dropped(&self) -> u64 {
        self.input_gauge.dropped()
    }

    pub fn mouse(&self, event: MouseEvent) {
        self.send(Msg::Mouse(event));
    }
    pub fn wheel(&self, event: WheelEvent) {
        self.send(Msg::Wheel(event));
    }
    pub fn scroll(&self, scroll: Scroll) {
        self.send(Msg::Scroll(scroll));
    }
    pub fn select(&self, select: Select) {
        self.send(Msg::Select(select));
    }
    pub fn set_theme(&self, theme: Option<Theme>) {
        self.set_theme_with_cursor(theme, None, None);
    }
    pub(crate) fn set_theme_with_cursor(
        &self,
        palette: Option<Theme>,
        cursor_style: Option<CursorStyle>,
        cursor_blink: Option<bool>,
    ) {
        self.send(Msg::Theme {
            palette,
            cursor_style,
            cursor_blink,
        });
    }
    /// The cursor shape and blink the terminal uses until its program asks for another (DECSCUSR);
    /// a program that resets to the default gets this one.
    pub fn set_default_cursor(&self, style: CursorStyle, blink: bool) {
        self.send(Msg::Cursor(style, blink));
    }
    pub fn focus(&self, focused: bool) {
        self.send(Msg::Focus(focused));
    }

    /// Resizes the engine and the PTY together.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.resize_with_cell_size(cols, rows, None)
    }

    pub(crate) fn resize_with_cell_size(
        &self,
        cols: u16,
        rows: u16,
        cell: Option<(u32, u32)>,
    ) -> Result<()> {
        // A PTY resize can notify the child before the emulator receives its
        // message. Revoke the old screen before either operation starts.
        self.shared.0.locked().pending_screen_updates += 1;
        // The engine thread sets the kernel size right after the grid, so the two never differ for
        // long and neither overtakes the output queued before this call (SYS-03).
        let open = self.pty.locked().size().is_some();
        self.screen_reply_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !open || self.tx.send(Msg::Resize(cols, rows, cell)).is_err() {
            self.shared.0.locked().retire_screen_updates(1);
        }
        if !open {
            anyhow::bail!("PTY master is closed");
        }
        Ok(())
    }

    /// Tells the engine how many pixels a cell has, which inline images are sized by.
    pub fn set_cell_size(&self, width: u32, height: u32) {
        self.send(Msg::CellSize(width, height));
    }

    /// The pixels of inline image `id` as the engine holds them now. Blocks for the engine thread.
    pub fn image(&self, id: u32) -> Result<Option<crate::engine::api::Image>, EngineTimeout> {
        Ok(self
            .ask(ENGINE_REPLY_TIMEOUT, |r| Msg::Image(id, r))?
            .flatten())
    }

    /// The selected text, if any; `Err` when the engine does not answer in `ENGINE_REPLY_TIMEOUT`
    /// (not the same as no selection).
    pub fn selected_text(&self) -> Result<Option<String>, EngineTimeout> {
        Ok(self.ask(ENGINE_REPLY_TIMEOUT, Msg::Copy)?.flatten())
    }

    /// Lines of history and screen text (see `Engine::history_text`); blocks for the engine thread.
    pub fn history_text(
        &self,
        back: u64,
        count: usize,
        styled: bool,
        unwrap: bool,
    ) -> Result<Option<(String, u64)>, EngineTimeout> {
        Ok(self
            .ask(ENGINE_REPLY_TIMEOUT, |r| {
                Msg::History(back, count, styled, unwrap, r)
            })?
            .flatten())
    }

    /// All of history and screen as plain unwrapped text, and which screen that is.
    pub(crate) fn shown(&self) -> Result<Option<Shown>, EngineTimeout> {
        Ok(self.ask(ENGINE_REPLY_TIMEOUT, Msg::Shown)?.flatten())
    }

    pub(crate) fn history_replay(
        &self,
    ) -> Result<Option<crate::engine::vt::history::Replay>, EngineTimeout> {
        if !self.has_history.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(None);
        }
        self.ask(ENGINE_REPLY_TIMEOUT, Msg::HistoryReplay)?
            .ok_or(EngineTimeout)?
            .map(Some)
    }

    /// Where `query` occurs in history and screen, oldest first. Blocks for the engine thread.
    pub fn search(
        &self,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> Result<Vec<crate::engine::api::Match>, EngineTimeout> {
        let q = query.to_string();
        Ok(self
            .ask(ENGINE_REPLY_TIMEOUT, |r| {
                Msg::Search(q, case_sensitive, limit, r)
            })?
            .unwrap_or_default())
    }

    /// Scrolls to the previous (`-1`) or next (`1`) prompt; false if there is none that way.
    pub fn jump_prompt(&self, direction: i32) -> Result<bool, EngineTimeout> {
        Ok(self
            .ask(ENGINE_REPLY_TIMEOUT, |r| Msg::JumpPrompt(direction, r))?
            .unwrap_or(false))
    }

    /// A client read: the session is watched from now on (see `interest`).
    fn watch(&self) {
        if self.interest.touch() {
            let _ = self.tx.try_send(Msg::Tick);
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.watch();
        let s = self.shared.0.locked();
        Snapshot {
            screen: Arc::clone(&s.screen),
            generation: s.generation,
            bracketed_paste: s.bracketed,
            output_at: s.output_at,
            viewport_baseline: s.viewport_baseline,
            deferred_work_screen: s.deferred_work_screen,
            reports_pending: s.reports_pending(),
            exited: s.exited,
            output_ended: s.eof,
        }
    }

    /// Work starting while output is pending must use the first caught-up screen.
    /// Returning no screen reserves that baseline for this work observation.
    pub(crate) fn begin_work_screen(&self) -> (u64, std::time::Instant, Option<Arc<Screen>>) {
        self.watch();
        let mut shared = self.shared.0.locked();
        let at = std::time::Instant::now();
        let screen = if shared.pending_screen_updates == 0 {
            Some(Arc::clone(&shared.screen))
        } else {
            shared.deferred_work_screen = Some(DeferredWorkScreen::Pending(at));
            None
        };
        (shared.generation, at, screen)
    }

    /// Blocks until the generation exceeds `after`, the child exits, or `timeout` passes.
    /// Returns the current generation.
    pub fn wait_change(&self, after: u64, timeout: std::time::Duration) -> u64 {
        self.watch();
        let _waiting = self.interest.waiting();
        let (lock, cv) = &*self.shared;
        let guard = lock.locked();
        let (g, _) = cv
            .wait_timeout_while(guard, timeout, |s| s.generation <= after && !s.exited)
            .unwrap_or_else(crate::sync::recover);
        g.generation
    }

    /// Cheap check for repaint decisions.
    /// Time since the screen last changed; None if it never has.
    pub fn quiet_for(&self) -> Option<std::time::Duration> {
        self.shared.0.locked().changed.map(|t| t.elapsed())
    }

    /// The child has exited and its output is drained (cheap; no screen copy).
    pub fn has_exited(&self) -> bool {
        self.shared.0.locked().exited
    }

    pub fn generation(&self) -> u64 {
        self.watch();
        self.shared.0.locked().generation
    }

    pub(crate) fn matches_screen(&self, generation: u64, exited: bool) -> bool {
        self.watch();
        let shared = self.shared.0.locked();
        shared.generation == generation
            && shared.exited == exited
            && shared.screen_ready_for_input()
    }

    /// Authorize a bounded control-channel append against a live terminal publication.
    pub(crate) fn with_current_screen<T>(
        &self,
        expected: u64,
        send: impl FnOnce() -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<T, crate::proto::ErrorBody> {
        let shared = self.shared.0.locked();
        if shared.generation != expected
            || shared.exited
            || !shared.screen_ready_for_input()
            || shared.screen.scroll.offset != 0
        {
            return Err(crate::runtime::err(
                "screen_changed",
                "terminal changed before cancellation",
            ));
        }
        send()
    }

    pub(crate) fn begin_file_report_poll(&self) -> Option<FileReportPoll<'_>> {
        FileReportPoll::begin(&self.shared.0)
    }

    /// Clipboard writes a program requested since the last call.
    pub fn take_clipboard(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.0.locked().clipboard)
    }

    /// Whether the program has bracketed paste on (as of the last published screen).
    pub fn bracketed_paste(&self) -> bool {
        self.shared.0.locked().bracketed
    }

    /// Apply a batch of untrusted in-band status payloads without admitting input
    /// between removing one from the queue and applying it to the agent.
    pub(crate) fn for_each_status(&self, mut apply: impl FnMut(&str)) {
        struct Applying<'a>(&'a Mutex<Shared>);
        impl Drop for Applying<'_> {
            fn drop(&mut self) {
                self.0.locked().applying_status -= 1;
            }
        }
        let (batch, _applying) = {
            let mut shared = self.shared.0.locked();
            if shared.status.is_empty() || shared.applying_status != 0 {
                return;
            }
            shared.applying_status += 1;
            (std::mem::take(&mut shared.status), Applying(&self.shared.0))
        };
        for report in &batch {
            apply(report);
        }
    }

    pub fn take_bell(&self) -> bool {
        std::mem::take(&mut self.shared.0.locked().bell)
    }

    /// Moves the shell's text cursor to a clicked cell of its command line by sending cursor
    /// keys; returns the keys sent (negative Left, positive Right), 0 when the click is not on
    /// the command line.
    /// Waits at most `ENGINE_REPLY_TIMEOUT` for the engine thread: `Err(EngineTimeout)` when it
    /// is stalled (for example held in a slow wake callback), never a hang.
    pub fn click_move(&self, x: u16, y: u16) -> Result<i32, EngineTimeout> {
        self.click_move_within(x, y, ENGINE_REPLY_TIMEOUT)
    }

    fn click_move_within(
        &self,
        x: u16,
        y: u16,
        wait: std::time::Duration,
    ) -> Result<i32, EngineTimeout> {
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = cancel.clone();
        // A message still queued when the caller gives up is claimed by the caller (it sets the
        // flag), so the engine writes no arrow keys for it later: a retry cannot move twice.
        let answer = self.ask_claimed(wait, Some(&cancel), |r| Msg::ClickMove(x, y, r, flag))?;
        Ok(answer.unwrap_or(0))
    }

    /// The hyperlink under a cell. Bounded like `click_move`.
    pub fn hyperlink_at(&self, x: u16, y: u16) -> Result<Option<String>, EngineTimeout> {
        self.hyperlink_at_within(x, y, ENGINE_REPLY_TIMEOUT)
    }

    fn hyperlink_at_within(
        &self,
        x: u16,
        y: u16,
        wait: std::time::Duration,
    ) -> Result<Option<String>, EngineTimeout> {
        Ok(self.ask(wait, |r| Msg::Hyperlink(x, y, r))?.flatten())
    }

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
        if let Some(pid) = self
            .child
            .locked()
            .process_id()
            .and_then(|pid| i32::try_from(pid).ok())
        {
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

    fn prepare_rejected(&self) {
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

    fn rejected_child_reaped(&self) -> bool {
        self.child.locked().try_wait().ok().flatten().is_some()
    }

    fn join_finished_threads(&mut self) -> bool {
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

/// How long dropping a session waits for its reader and engine threads before detaching them.
const TEARDOWN_JOIN: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) fn screen_fingerprint(text: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(text.trim_end())
}

mod engine_loop;
mod handoff;
mod interest;
mod reap;
mod rejected;
mod report_poll;
#[cfg(test)]
mod tests;
