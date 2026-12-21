//! A running terminal session: a child on a PTY, a VT engine, and a published screen.
//!
//! One engine thread owns the (non-`Send`) engine. A reader thread feeds it PTY output through a
//! bounded channel, so a flooding program is slowed by backpressure instead of growing memory.
//! Clients get coalesced screen snapshots and a wake callback; they never touch the engine.

use crate::sync::LockExt;
use std::{
    io::{Read, Write},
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
        vt::VtEngine,
    },
    pty::{self, Child, Pty},
};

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
/// Minimum gap between screen publications while output keeps arriving.
const PUBLISH_GAP: std::time::Duration = std::time::Duration::from_millis(8);
/// The longest wait between reap checks for a child that outlives its output.
const REAP_MAX_GAP: std::time::Duration = std::time::Duration::from_millis(200);
const READ_CHUNK: usize = 64 * 1024;
/// The longest a program's synchronized update may hold the screen back. A program that never
/// ends one (or sends garbage) is shown anyway after this.
const SYNC_MAX: std::time::Duration = std::time::Duration::from_millis(1000);

enum Msg {
    Output(Vec<u8>, std::time::Instant),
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
    Stop,
}

impl Msg {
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

/// What clients read: the latest screen and counters.
#[derive(Default)]
struct Shared {
    screen: Arc<Screen>,
    shell_phase: ShellPhase,
    /// Bumps whenever `screen` changes.
    generation: u64,
    /// The child has exited and its output is drained: `eof && exit.is_some()`. End of output
    /// alone proves nothing (a child can close its terminal and keep running).
    exited: bool,
    /// The PTY reached end of file.
    eof: bool,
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
    tx: SyncSender<Msg>,
    tap: Arc<Mutex<Option<Tap>>>,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    pty: Mutex<Pty>,
    /// When a human last typed or pasted (automated `write_raw` does not count).
    human: Mutex<Option<std::time::Instant>>,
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
    /// The child is the user's login shell (started with no argv), which sends prompt marks;
    /// any other child may print marks of its own, and that says nothing about a shell.
    login_shell: bool,
}

/// A copy of the screen and the generation it belongs to.
pub struct Snapshot {
    /// Shared, immutable: cloning a snapshot copies a pointer, not the grid.
    pub screen: Arc<Screen>,
    pub generation: u64,
    pub(crate) output_at: Option<std::time::Instant>,
    pub(crate) viewport_baseline: Option<(std::time::Instant, u64)>,
    deferred_work_screen: Option<DeferredWorkScreen>,
    pub(crate) reports_pending: bool,
    /// The child has exited and its output is drained.
    pub exited: bool,
    /// The program's output ended. The child may still be running (`exited` is false then).
    pub output_ended: bool,
}

pub(crate) struct FileReportPoll<'a> {
    shared: &'a Mutex<Shared>,
    had_backlog: bool,
    complete_lines_remaining: Option<bool>,
}

impl FileReportPoll<'_> {
    pub(crate) fn had_backlog(&self) -> bool {
        self.had_backlog
    }

    pub(crate) fn finish(mut self, complete_lines_remaining: bool) {
        self.complete_lines_remaining = Some(complete_lines_remaining);
    }
}

impl Drop for FileReportPoll<'_> {
    fn drop(&mut self) {
        let mut shared = self.shared.locked();
        if let Some(remaining) = self.complete_lines_remaining {
            shared.report_file_backlog = remaining;
        }
        shared.reading_report_file = false;
    }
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
        Self::spawn_configured(argv, cols, rows, cwd, env, None, wake)
    }

    /// Like `spawn_with_env_cwd`, with the palette the terminal starts with: in place before the
    /// program's first byte is read, so its first colour query already gets the theme's answer.
    pub fn spawn_themed(
        argv: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
        env: &[(&str, &std::ffi::OsStr)],
        theme: Option<Theme>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_configured(argv, cols, rows, cwd, env, theme, wake)
    }

    /// Like `spawn`, with extra environment variables for the child.
    pub fn spawn_with_env(
        argv: &[String],
        cols: u16,
        rows: u16,
        env: &[(&str, &std::ffi::OsStr)],
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::spawn_configured(argv, cols, rows, None, env, None, wake)
    }

    fn spawn_configured(
        argv: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
        env: &[(&str, &std::ffi::OsStr)],
        theme: Option<Theme>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        let spawned = pty::spawn(argv, cols, rows, cwd, env)?;
        Self::from_spawned(spawned, argv.is_empty(), cols, rows, &[], theme, wake)
    }

    /// Takes over a running child's terminal received from a predecessor daemon. `replay` is VT
    /// text that redraws the old screen before any new output.
    pub fn adopt(
        fd: std::os::fd::OwnedFd,
        pid: i32,
        cols: u16,
        rows: u16,
        replay: &[u8],
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        Self::from_spawned(
            pty::adopt(fd, pid, cols, rows)?,
            false,
            cols,
            rows,
            replay,
            None,
            wake,
        )
    }

    /// What a successor needs to take this session over: master descriptor, size and child pid.
    pub fn handoff_parts(&self) -> Option<(std::os::fd::RawFd, u16, u16, i32)> {
        let pty = self.pty.locked();
        let (cols, rows) = pty.size()?;
        let pid = self.child.locked().process_id()?;
        Some((pty.raw_fd()?, cols, rows, i32::try_from(pid).ok()?))
    }

    fn from_spawned(
        spawned: pty::Spawned,
        login_shell: bool,
        cols: u16,
        rows: u16,
        replay: &[u8],
        theme: Option<Theme>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Session> {
        let (tx, rx) = mpsc::sync_channel::<Msg>(OUTPUT_QUEUE);
        // First in the queue, ahead of anything the program prints.
        if let Some(t) = theme {
            let _ = tx.send(Msg::StartTheme(t));
        }
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));

        let mut reader = spawned.reader;
        let out = tx.clone();
        if !replay.is_empty() {
            let received_at = shared.0.locked().register_output();
            let _ = tx.send(Msg::Output(replay.to_vec(), received_at));
        }
        let tap: Arc<Mutex<Option<Tap>>> = Arc::new(Mutex::new(None));
        let reader_tap = tap.clone();
        let child = Arc::new(Mutex::new(spawned.child));
        let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine_stop = stop.clone();
        let (reap_child, reap_closing) = (child.clone(), closing.clone());
        let reader_state = shared.clone();
        let reader_thread =
            thread::Builder::new()
                .name("seyal-pty-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; READ_CHUNK];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                // Register the chunk before it can enter the engine queue.
                                let received_at = reader_state.0.locked().register_output();
                                {
                                    let mut g = reader_tap.locked();
                                    if g.as_mut().is_some_and(|t| !t(&buf[..n])) {
                                        *g = None;
                                    }
                                }
                                if out
                                    .send(Msg::Output(buf[..n].to_vec(), received_at))
                                    .is_err()
                                {
                                    return;
                                }
                            }
                        }
                    }
                    if out.send(Msg::Eof).is_ok() {
                        reap_after_eof(&reap_child, &reap_closing, &out);
                    }
                })?;

        let (mut writer, writer_thread) = crate::pty_input::spawn_input_writer(spawned.writer)?;
        let state = shared.clone();
        // The engine is not `Send`: it is created, used and dropped on its own thread.
        let (ready_tx, ready) = mpsc::channel::<Result<(), String>>();
        let engine_thread = thread::Builder::new().name("seyal-engine".into()).spawn(
            move || match VtEngine::new(cols, rows) {
                Ok(mut engine) => {
                    let _ = ready_tx.send(Ok(()));
                    run(
                        &mut engine,
                        &rx,
                        &mut writer,
                        &state,
                        &wake,
                        &engine_stop,
                        (cols.max(1), rows.max(1)),
                    );
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                }
            },
        )?;
        ready
            .recv()?
            .map_err(|e| anyhow::anyhow!("terminal engine: {e}"))?;

        Ok(Session {
            tx,
            tap,
            shared,
            pty: Mutex::new(spawned.pty),
            human: Mutex::new(None),
            child,
            child_termination_owned: std::sync::atomic::AtomicBool::new(false),
            rejected_drop_disarmed: std::sync::atomic::AtomicBool::new(false),
            closing,
            stop,
            threads: vec![reader_thread, engine_thread],
            writer_thread: Some(writer_thread),
            login_shell,
        })
    }

    /// Fire-and-forget messages block while the engine queue is full: that is the back-pressure.
    fn send(&self, m: Msg) {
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

    /// Feeds bytes to the terminal emulator as if the program had printed them. The program
    /// itself is not touched; used to clear or reset the emulator without killing the child.
    pub fn inject_output(&self, bytes: Vec<u8>) {
        let received_at = self.shared.0.locked().register_output();
        let _ = self.tx.send(Msg::Output(bytes, received_at));
    }

    pub fn key(&self, press: KeyPress) {
        *self.human.locked() = Some(std::time::Instant::now());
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

    /// OS process ids: the child we started and the foreground process group, where known.
    pub fn pids(&self) -> (Option<u32>, Option<i32>) {
        let child = self.child.locked().process_id();
        let foreground = self.pty.locked().foreground();
        (child, foreground)
    }

    /// The child's pid and the terminal device its programs hold as their controlling terminal.
    pub(crate) fn process_identity(&self) -> (Option<u32>, Option<String>) {
        (
            self.child.locked().process_id(),
            self.pty.locked().tty_name(),
        )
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

    /// Command phase from the same publication as the latest screen, and any reaped child exit.
    pub(crate) fn process_evidence(&self) -> (ShellPhase, Option<u32>) {
        let state = self.shared.0.locked();
        (state.shell_phase, state.exit)
    }

    /// Bytes written to the program as typed input, bypassing key encoding.
    pub fn write_raw(&self, bytes: Vec<u8>) {
        self.send(Msg::Raw(bytes));
    }
    /// Send committed human text while protecting the current draft from automation.
    pub fn type_text(&self, text: String) {
        *self.human.locked() = Some(std::time::Instant::now());
        self.send(Msg::Raw(text.into_bytes()));
    }
    pub fn paste(&self, text: String) {
        *self.human.locked() = Some(std::time::Instant::now());
        self.send(Msg::Paste(text));
    }
    /// A paste that comes from automation: does not count as a person typing.
    pub fn paste_automated(&self, text: String) {
        self.send(Msg::Paste(text));
    }
    /// Enqueue a paste with Enter in one PTY operation without waiting for queue capacity.
    pub(crate) fn try_submit_prompt(
        &self,
        text: String,
        expected_screen: u64,
        protect_draft: bool,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::PasteAndSubmit(text), expected_screen, protect_draft)
    }

    /// Enqueue a line as literal input, including the caller's submit bytes.
    pub(crate) fn try_submit_raw(
        &self,
        bytes: Vec<u8>,
        expected_screen: u64,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::Raw(bytes), expected_screen, true)
    }

    fn try_submit(
        &self,
        msg: Msg,
        expected_screen: u64,
        protect_draft: bool,
    ) -> Result<(), crate::proto::ErrorBody> {
        let human = self.human.locked();
        if protect_draft && human.is_some_and(|at| at.elapsed() < crate::agents::HUMAN_GRACE) {
            return Err(crate::runtime::err(
                "human_active",
                "a person is typing in this session",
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
        self.try_send_screen_update(msg, &mut shared)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => {
                    crate::runtime::err("busy", "terminal input queue is full")
                }
                mpsc::TrySendError::Disconnected(_) => {
                    crate::runtime::err("not_found", "terminal session has ended")
                }
            })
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
    /// `set_default_cursor` for a session just created (it counts as no change of its screen).
    pub fn set_start_cursor(&self, style: CursorStyle, blink: bool) {
        self.send(Msg::StartCursor(style, blink));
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
        let result = self.pty.locked().resize_with_cell_size(cols, rows, cell);
        if result.is_err() || self.tx.send(Msg::Resize(cols, rows, cell)).is_err() {
            self.shared.0.locked().retire_screen_updates(1);
        }
        result?;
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

    pub fn snapshot(&self) -> Snapshot {
        let s = self.shared.0.locked();
        Snapshot {
            screen: Arc::clone(&s.screen),
            generation: s.generation,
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
        self.shared.0.locked().generation
    }

    pub(crate) fn matches_screen(&self, generation: u64, exited: bool) -> bool {
        let shared = self.shared.0.locked();
        shared.generation == generation
            && shared.exited == exited
            && shared.screen_ready_for_input()
    }

    pub(crate) fn begin_file_report_poll(&self) -> Option<FileReportPoll<'_>> {
        let mut shared = self.shared.0.locked();
        if shared.reading_report_file {
            return None;
        }
        shared.reading_report_file = true;
        Some(FileReportPoll {
            shared: &self.shared.0,
            had_backlog: shared.report_file_backlog,
            complete_lines_remaining: None,
        })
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

    /// Ends the child and the session's threads without waiting for them: the child is killed
    /// (a second call, or one after exit, does nothing) and the engine is told to stop. The
    /// threads are joined when the last reference is dropped.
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
        self.stop_engine();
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
        self.stop_engine();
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
    fn stop_engine(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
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
            self.stop_engine();
        }
        // Closing the PTY ends the reader; the engine thread stops on Stop or channel close.
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Fixed capacity for rejected unpublished sessions. Reserving before fork guarantees that
/// admission never has to join a PTY synchronously and cleanup cannot create an unbounded thread
/// per rejection. The runtime's published-session limit is the same bound.
const REJECTED_CAPACITY: usize = 256;

struct RejectedCleaner {
    tx: std::sync::mpsc::SyncSender<Session>,
    reserved: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

static REJECTED_CLEANER: std::sync::OnceLock<std::sync::Arc<RejectedCleaner>> =
    std::sync::OnceLock::new();

pub(crate) struct RejectedPermit {
    cleaner: std::sync::Arc<RejectedCleaner>,
    handed_off: bool,
}

impl RejectedPermit {
    /// Atomically reserves one bounded cleanup slot before child creation.
    pub(crate) fn reserve() -> Option<Self> {
        let cleaner = REJECTED_CLEANER.get_or_init(|| {
            let (cleaner, _) = RejectedCleaner::spawn("seyal-rejected-pty-cleaner");
            cleaner
        });
        Self::reserve_from(std::sync::Arc::clone(cleaner))
    }

    fn reserve_from(cleaner: std::sync::Arc<RejectedCleaner>) -> Option<Self> {
        let mut count = cleaner.reserved.load(std::sync::atomic::Ordering::Acquire);
        loop {
            if count >= REJECTED_CAPACITY {
                return None;
            }
            match cleaner.reserved.compare_exchange_weak(
                count,
                count + 1,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Self {
                        cleaner: std::sync::Arc::clone(&cleaner),
                        handed_off: false,
                    });
                }
                Err(current) => count = current,
            }
        }
    }

    /// Transfers the already-reserved PTY to the single polling owner after signalling it.
    pub(crate) fn dispose(mut self, session: Session) {
        session.prepare_rejected();
        match self.cleaner.tx.send(session) {
            Ok(()) => self.handed_off = true,
            Err(error) => {
                // The static owner cannot normally disconnect. If it does, avoid running the
                // potentially unbounded Session destructor on the rejecting caller.
                std::mem::forget(error.0);
                self.handed_off = true;
            }
        }
    }
}

impl Drop for RejectedPermit {
    fn drop(&mut self) {
        if !self.handed_off {
            self.cleaner
                .reserved
                .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
pub(crate) struct IsolatedRejectedCleaner {
    cleaner: std::sync::Arc<RejectedCleaner>,
}

#[cfg(test)]
impl IsolatedRejectedCleaner {
    pub(crate) fn new() -> Self {
        let (cleaner, _) = RejectedCleaner::spawn("seyal-test-rejected-pty-cleaner");
        Self { cleaner }
    }

    pub(crate) fn reserve(&self) -> Option<RejectedPermit> {
        RejectedPermit::reserve_from(std::sync::Arc::clone(&self.cleaner))
    }

    pub(crate) fn reserved(&self) -> usize {
        self.cleaner
            .reserved
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

impl RejectedCleaner {
    fn spawn(name: &str) -> (std::sync::Arc<Self>, Option<JoinHandle<()>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(REJECTED_CAPACITY);
        let reserved = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cleaner = std::sync::Arc::new(Self {
            tx,
            reserved: std::sync::Arc::clone(&reserved),
        });
        match std::thread::Builder::new()
            .name(name.into())
            .spawn(move || rejected_cleanup_loop(rx, reserved))
        {
            Ok(thread) => (cleaner, Some(thread)),
            Err(_) => {
                cleaner
                    .reserved
                    .store(REJECTED_CAPACITY, std::sync::atomic::Ordering::Release);
                (cleaner, None)
            }
        }
    }
}

fn rejected_cleanup_loop(
    rx: std::sync::mpsc::Receiver<Session>,
    reserved: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let mut sessions = Vec::<Session>::with_capacity(REJECTED_CAPACITY);
    loop {
        let incoming = if sessions.is_empty() {
            rx.recv().ok()
        } else {
            rx.recv_timeout(std::time::Duration::from_millis(10)).ok()
        };
        if let Some(message) = incoming {
            sessions.push(message);
            while let Ok(message) = rx.try_recv() {
                sessions.push(message);
            }
        } else if sessions.is_empty() {
            return;
        }
        let mut i = 0;
        while i < sessions.len() {
            if sessions[i].rejected_child_reaped() && sessions[i].join_finished_threads() {
                sessions.swap_remove(i);
                reserved.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            } else {
                i += 1;
            }
        }
    }
}

/// A signal description from the PTY library, cut to a short bound.
fn bounded_signal(s: &str) -> String {
    s.chars().take(40).collect()
}

/// How many non-blocking child checks the post-EOF reap loop has made in this process (a test
/// observes that idle polling stays bounded).
pub static REAP_CHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// After the output ended, tells the engine when the child is reaped. End of output does not mean
/// the child exited (it can close its terminal and run on), so the session is not reported exited
/// until the child is. Polling is bounded: it only runs while a child outlives its output, starts
/// at 2 ms and backs off to `REAP_MAX_GAP`, and ends when the session is dropped (which kills the
/// child). A child that exits first is found on the first check.
fn reap_after_eof(
    child: &Mutex<Box<dyn Child + Send + Sync>>,
    closing: &std::sync::atomic::AtomicBool,
    out: &SyncSender<Msg>,
) {
    let mut gap = std::time::Duration::from_millis(2);
    loop {
        REAP_CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(status) = child.locked().try_wait().ok().flatten() {
            let _ = out.send(Msg::ChildExited(
                status.exit_code(),
                status.signal().map(bounded_signal),
            ));
            return;
        }
        if closing.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        thread::sleep(gap);
        gap = (gap * 2).min(REAP_MAX_GAP);
    }
}

fn run(
    engine: &mut VtEngine,
    rx: &Receiver<Msg>,
    writer: &mut Box<dyn Write + Send>,
    shared: &(Mutex<Shared>, Condvar),
    wake: &dyn Fn(),
    stop: &std::sync::atomic::AtomicBool,
    (cols, rows): (u16, u16),
) {
    let mut done = false;
    let mut carried = false;
    let mut pending: Option<Msg> = None;
    let mut last_publish = std::time::Instant::now();
    let mut awaiting_input_echo = false;
    let mut output_at = None;
    let mut viewport_changed = false;
    let mut published_view = (cols, usize::from(rows), 0);
    let mut processed_screen_updates = 0;
    let mut carried_status = std::collections::VecDeque::new();
    // Since when the program has been mid synchronized update.
    let mut repaint_since: Option<std::time::Instant> = None;
    while !done {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        let first = match pending.take() {
            Some(m) => m,
            None => match repaint_since.filter(|_| carried) {
                // Something is held back: wake when it must be shown even if nothing arrives.
                Some(since) => match rx.recv_timeout(SYNC_MAX.saturating_sub(since.elapsed())) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => Msg::Tick,
                    Err(_) => break,
                },
                None => match rx.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                },
            },
        };
        let mut dirty = false;
        let mut input_echo = false;
        let mut eof = false;
        let mut msg = Some(first);
        let mut batch = 0;
        // Bound the batch so continuous output still publishes scrolling updates.
        while let Some(m) = msg.take() {
            batch += 1;
            processed_screen_updates += usize::from(m.needs_screen_update());
            viewport_changed |= m.may_move_viewport();
            match m {
                Msg::Output(bytes, received_at) => {
                    output_at = Some(received_at);
                    input_echo |= std::mem::take(&mut awaiting_input_echo);
                    engine.feed(&bytes);
                    let reply = engine.take_replies();
                    if !reply.is_empty() {
                        let _ = writer.write_all(&reply);
                    }
                    dirty = true;
                }
                Msg::Eof => {
                    shared.0.locked().eof = true;
                    eof = true;
                    dirty = true;
                }
                Msg::ChildExited(code, signal) => {
                    let mut s = shared.0.locked();
                    s.exit = Some(code);
                    s.exit_signal = signal;
                    drop(s);
                    eof = true; // publish now, not after a held-back repaint
                    dirty = true;
                }
                Msg::Key(k) => {
                    if let Ok(b) = engine.encode_key(&k) {
                        awaiting_input_echo |= !b.is_empty() && writer.write_all(&b).is_ok();
                    }
                    // Typing returns the view to the live screen.
                    engine.scroll(Scroll::Bottom);
                    dirty = true;
                }
                Msg::Raw(b) => {
                    awaiting_input_echo |= !b.is_empty() && writer.write_all(&b).is_ok();
                }
                Msg::Paste(t) => {
                    if let Ok(b) = engine.encode_paste(&t) {
                        let _ = writer.write_all(&b);
                    }
                }
                Msg::PasteAndSubmit(t) => {
                    // Paste and submit (Enter) as one atomic PTY operation
                    if let Ok(b) = engine.encode_paste(&t) {
                        let _ = writer.write_all(&b);
                    }
                    // Then send Enter as part of the same write sequence
                    if let Ok(b) = engine.encode_key(&KeyPress {
                        key: crate::engine::api::Key::Enter,
                        mods: Default::default(),
                        text: Some("\r".into()),
                    }) {
                        let _ = writer.write_all(&b);
                    }
                    engine.scroll(Scroll::Bottom);
                    dirty = true;
                }
                Msg::Mouse(e) => {
                    if let Ok(b) = engine.encode_mouse(&e) {
                        let _ = writer.write_all(&b);
                    }
                }
                Msg::Wheel(n) => {
                    let b = engine.wheel(n);
                    let _ = writer.write_all(&b);
                    dirty = true;
                }
                Msg::Scroll(s) => {
                    engine.scroll(s);
                    dirty = true;
                }
                Msg::Select(s) => {
                    let _ = engine.select(s);
                    dirty = true;
                }
                Msg::Resize(c, r, cell) => {
                    if let Some((w, h)) = cell
                        && engine.cell_size() != (w, h)
                    {
                        let _ = engine.set_cell_size(w, h);
                    }
                    let _ = engine.resize(c, r);
                    dirty = true;
                }
                Msg::CellSize(w, h) => {
                    if engine.cell_size() != (w, h) {
                        let _ = engine.set_cell_size(w, h);
                        dirty = true;
                    }
                }
                Msg::Image(id, reply) => {
                    let _ = reply.send(engine.image(id));
                }
                Msg::Theme {
                    palette,
                    cursor_style,
                    cursor_blink,
                } => {
                    let _ = engine.set_theme(palette.as_ref());
                    if let Some(style) = cursor_style {
                        let _ = engine.set_default_cursor(style, cursor_blink.unwrap_or(true));
                    } else if let Some(blink) = cursor_blink {
                        let _ = engine.set_default_cursor_blink(blink);
                    }
                    dirty = true;
                }
                Msg::StartTheme(t) => {
                    let _ = engine.set_theme(Some(&t));
                }
                Msg::Cursor(style, blink) => {
                    let _ = engine.set_default_cursor(style, blink);
                    dirty = true;
                }
                Msg::StartCursor(style, blink) => {
                    let _ = engine.set_default_cursor(style, blink);
                }
                Msg::Focus(f) => {
                    let b = engine.focus_report(f);
                    let _ = writer.write_all(&b);
                }
                Msg::Copy(reply) => {
                    let _ = reply.send(engine.selected_text().ok().flatten());
                }
                Msg::Search(q, case, limit, reply) => {
                    let _ = reply.send(engine.search(&q, case, limit).unwrap_or_default());
                }
                Msg::JumpPrompt(dir, reply) => {
                    let moved = engine.jump_prompt(dir);
                    dirty |= moved;
                    let _ = reply.send(moved);
                }
                Msg::ClickMove(x, y, reply, cancel) => {
                    let steps = if cancel.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        0 // the caller gave up first
                    } else {
                        engine
                            .screen()
                            .ok()
                            .and_then(|screen| crate::engine::clickmove::steps(&screen, x, y))
                            .unwrap_or(0)
                    };
                    if steps != 0 {
                        let arrow = KeyPress {
                            key: if steps < 0 {
                                crate::engine::api::Key::Left
                            } else {
                                crate::engine::api::Key::Right
                            },
                            mods: Default::default(),
                            text: None,
                        };
                        if let Ok(one) = engine.encode_key(&arrow) {
                            let _ = writer.write_all(&one.repeat(steps.unsigned_abs() as usize));
                        }
                    }
                    let _ = reply.send(steps);
                }
                Msg::Hyperlink(x, y, reply) => {
                    let _ = reply.send(engine.hyperlink_at(x, y).ok().flatten());
                }
                Msg::Tick => {}
                Msg::History(back, count, styled, unwrap, reply) => {
                    let _ = reply.send(engine.history_text(back, count, styled, unwrap).ok());
                }
                Msg::Stop => done = true,
            }
            if !done && !eof && batch < OUTPUT_QUEUE {
                msg = rx.try_recv().ok();
            }
        }
        let _ = writer.flush();
        for body in engine.take_status() {
            if carried_status.len() >= 64 {
                carried_status.pop_front();
            }
            carried_status.push_back(body);
        }
        // A short gap between read chunks is common even under a flood. Wait on
        // the channel until the next frame deadline instead of rebuilding the
        // screen for each gap. Publish the first output after input immediately
        // so interactive echo does not depend on the host's timer granularity.
        carried |= dirty;
        let until_publish = PUBLISH_GAP.saturating_sub(last_publish.elapsed());
        if carried
            && !input_echo
            && !eof
            && !done
            && !until_publish.is_zero()
            && let Ok(next) = rx.recv_timeout(until_publish)
        {
            pending = Some(next);
            continue;
        }
        let dirty = std::mem::take(&mut carried);
        // A program mid-repaint (synchronized output) is not shown half drawn, for a bounded time.
        let repainting = engine.is_repainting();
        if !repainting {
            repaint_since = None;
        } else if repaint_since.is_none() {
            repaint_since = Some(std::time::Instant::now());
        }
        let forced = repainting && repaint_since.is_some_and(|t| t.elapsed() >= SYNC_MAX);
        if dirty && repainting && !forced {
            carried = true;
        }
        if dirty
            && (eof || !repainting || forced)
            && let Ok(screen) = engine.screen()
        {
            last_publish = std::time::Instant::now();
            let bell = engine.take_bell();
            let clip = engine.take_clipboard();
            let bracketed = engine.bracketed_paste();
            let view = (screen.cols, screen.rows.len(), screen.scroll.offset);
            // Take the baseline after the viewport change and any output in the
            // same publication. Only subsequent output can corroborate readiness.
            let baseline =
                (std::mem::take(&mut viewport_changed) && published_view != view).then(|| {
                    (
                        last_publish,
                        screen_fingerprint(&crate::runtime::screen_text(&screen)),
                    )
                });
            published_view = view;
            let mut s = shared.0.locked();
            s.screen = Arc::new(screen);
            s.shell_phase = engine.shell_phase();
            s.generation += 1;
            s.changed = Some(std::time::Instant::now());
            s.output_at = output_at;
            // A status and the screen that accompanies it become visible together.
            for body in carried_status.drain(..) {
                if s.status.len() >= 64 {
                    s.status.pop_front();
                }
                s.status.push_back(body);
            }
            if baseline.is_some() {
                s.viewport_baseline = baseline;
            }
            s.retire_screen_updates(std::mem::take(&mut processed_screen_updates));
            s.bell |= bell;
            s.bracketed = bracketed;
            let room = crate::engine::api::MAX_CLIPBOARD_QUEUE.saturating_sub(s.clipboard.len());
            s.clipboard.extend(clip.into_iter().take(room));
            s.exited = s.eof && s.exit.is_some();
            drop(s);
            shared.1.notify_all();
            wake();
        } else if eof {
            let mut s = shared.0.locked();
            s.exited = s.eof && s.exit.is_some();
            drop(s);
            shared.1.notify_all();
        } else if !dirty && processed_screen_updates != 0 {
            // A no-op request may finish without a frame. Retire it without
            // replacing the viewport baseline.
            viewport_changed = false;
            shared
                .0
                .locked()
                .retire_screen_updates(std::mem::take(&mut processed_screen_updates));
        }
    }
}

pub(crate) fn screen_fingerprint(text: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(text.trim_end())
}

#[cfg(test)]
mod tests;
