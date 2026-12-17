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
        api::{Engine, KeyPress, MouseEvent, Screen, Scroll, Select, Theme, WheelEvent},
        vt::VtEngine,
    },
    pty::{self, Child, Pty},
};

/// Output chunks queued between the PTY reader and the engine.
const OUTPUT_QUEUE: usize = 32;
/// Chunks of PTY input queued between the engine thread and the thread that writes them.
const INPUT_QUEUE: usize = 64;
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
    Output(Vec<u8>),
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
    Theme(Option<Theme>),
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
    /// When the screen last changed (None: never).
    changed: Option<std::time::Instant>,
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
    /// Set on drop so the post-EOF reap loop ends.
    closing: Arc<std::sync::atomic::AtomicBool>,
    /// Tells the engine thread to stop even when its queue is full (a `Stop` message would not fit).
    stop: Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// The child is the user's login shell (started with no argv), which sends prompt marks;
    /// any other child may print marks of its own, and that says nothing about a shell.
    login_shell: bool,
}

/// A copy of the screen and the generation it belongs to.
pub struct Snapshot {
    /// Shared, immutable: cloning a snapshot copies a pointer, not the grid.
    pub screen: Arc<Screen>,
    pub generation: u64,
    /// The child has exited and its output is drained.
    pub exited: bool,
    /// The program's output ended. The child may still be running (`exited` is false then).
    pub output_ended: bool,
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
            let _ = tx.send(Msg::Output(replay.to_vec()));
        }
        let tap: Arc<Mutex<Option<Tap>>> = Arc::new(Mutex::new(None));
        let reader_tap = tap.clone();
        let child = Arc::new(Mutex::new(spawned.child));
        let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine_stop = stop.clone();
        let (reap_child, reap_closing) = (child.clone(), closing.clone());
        let reader_thread =
            thread::Builder::new()
                .name("seyal-pty-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; READ_CHUNK];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                {
                                    let mut g = reader_tap.locked();
                                    if g.as_mut().is_some_and(|t| !t(&buf[..n])) {
                                        *g = None;
                                    }
                                }
                                if out.send(Msg::Output(buf[..n].to_vec())).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    if out.send(Msg::Eof).is_ok() {
                        reap_after_eof(&reap_child, &reap_closing, &out);
                    }
                })?;

        let mut writer = spawn_input_writer(spawned.writer)?;
        let state = shared.clone();
        // The engine is not `Send`: it is created, used and dropped on its own thread.
        let (ready_tx, ready) = mpsc::channel::<Result<(), String>>();
        let engine_thread = thread::Builder::new().name("seyal-engine".into()).spawn(
            move || match VtEngine::new(cols, rows) {
                Ok(mut engine) => {
                    let _ = ready_tx.send(Ok(()));
                    run(&mut engine, &rx, &mut writer, &state, &wake, &engine_stop);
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
            closing,
            stop,
            threads: vec![reader_thread, engine_thread],
            login_shell,
        })
    }

    /// Fire-and-forget messages block while the engine queue is full: that is the back-pressure.
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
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
            match self.tx.try_send(msg) {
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
        self.send(Msg::Output(bytes));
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
    /// A paste with Enter submit as one atomic PTY operation (from automation).
    pub fn paste_and_submit_automated(&self, text: String) {
        self.send(Msg::PasteAndSubmit(text));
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
        self.send(Msg::Theme(theme));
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
        self.pty.locked().resize_with_cell_size(cols, rows, cell)?;
        self.send(Msg::Resize(cols, rows, cell));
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
            exited: s.exited,
            output_ended: s.eof,
        }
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

    /// Clipboard writes a program requested since the last call.
    pub fn take_clipboard(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.0.locked().clipboard)
    }

    /// Whether the program has bracketed paste on (as of the last published screen).
    pub fn bracketed_paste(&self) -> bool {
        self.shared.0.locked().bracketed
    }

    /// In-band status payloads (OSC 7501) received since the last call. Untrusted text.
    pub fn take_status(&self) -> Vec<String> {
        self.shared.0.locked().status.drain(..).collect()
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
        let _ = self.child.locked().kill();
        self.stop_engine();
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
        let _ = self.child.locked().kill();
        self.stop_engine();
        // Closing the PTY ends the reader; the engine thread stops on Stop or channel close.
        for t in self.threads.drain(..) {
            let _ = t.join();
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

/// Starts the thread that owns the PTY writer and returns the queue feeding it. The thread ends
/// when the engine drops the queue or a write fails. It is deliberately not joined: while the
/// child holds a full input buffer it can sit in `write` until process exit (a dead child does not
/// wake it), and joining it would hang `Session::drop`. At most one such thread (and `INPUT_QUEUE`
/// chunks of input) is held per session.
fn spawn_input_writer(mut sink: Box<dyn Write + Send>) -> Result<Box<dyn Write + Send>> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    thread::Builder::new()
        .name("seyal-pty-write".into())
        .spawn(move || {
            while let Ok(chunk) = rx.recv() {
                if sink.write_all(&chunk).and_then(|()| sink.flush()).is_err() {
                    break;
                }
            }
        })?;
    Ok(Box::new(InputQueue(tx)))
}

fn run(
    engine: &mut VtEngine,
    rx: &Receiver<Msg>,
    writer: &mut Box<dyn Write + Send>,
    shared: &(Mutex<Shared>, Condvar),
    wake: &dyn Fn(),
    stop: &std::sync::atomic::AtomicBool,
) {
    let mut done = false;
    let mut carried = false;
    let mut pending: Option<Msg> = None;
    let mut last_publish = std::time::Instant::now();
    let mut awaiting_input_echo = false;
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
            match m {
                Msg::Output(bytes) => {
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
                Msg::Theme(t) => {
                    let _ = engine.set_theme(t.as_ref());
                    dirty = true;
                }
                Msg::StartTheme(t) => {
                    let _ = engine.set_theme(Some(&t));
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
        let status = engine.take_status();
        if !status.is_empty() {
            let mut s = shared.0.locked();
            for body in status {
                if s.status.len() >= 64 {
                    s.status.pop_front();
                }
                s.status.push_back(body);
            }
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
            let mut s = shared.0.locked();
            s.screen = Arc::new(screen);
            s.shell_phase = engine.shell_phase();
            s.generation += 1;
            s.changed = Some(std::time::Instant::now());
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::{Duration, Instant},
    };

    fn text(s: &Screen) -> String {
        s.rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| if c.text.is_empty() { " " } else { &c.text })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn wait_for(s: &Session, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
        while Instant::now() < end {
            if text(&s.snapshot().screen).contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[cfg(unix)]
    #[test]
    fn explicit_child_working_directory_is_applied() {
        let dir = crate::test_support::root().join(format!("seyal-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let argv = vec!["/bin/pwd".to_owned()];
        let session = Session::spawn_with_env_cwd(&argv, 400, 24, Some(&dir), &[], || {}).unwrap(); // wide: a long path must not wrap
        assert!(
            wait_for(&session, &dir.to_string_lossy()),
            "{}",
            text(&session.snapshot().screen)
        );
        let _ = crate::test_support::remove_own(dir);
    }

    #[test]
    fn runs_a_command_and_publishes_output() {
        let woke = Arc::new(AtomicU64::new(0));
        let w = woke.clone();
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "printf 'héllo \\344\\270\\226\\n'; exit 3".into(),
        ];
        let mut s = Session::spawn(&argv, 40, 5, move || {
            w.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        assert!(wait_for(&s, "héllo 世"));
        // The wake runs just after the snapshot is published, so allow it a moment.
        let wake_by = Instant::now() + Duration::from_secs(2);
        while woke.load(Ordering::Relaxed) == 0 && Instant::now() < wake_by {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(woke.load(Ordering::Relaxed) > 0);
        let end = Instant::now() + Duration::from_secs(5);
        while !s.snapshot().exited && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(s.snapshot().exited);
        assert_eq!(s.exit_status(), Some(3));
    }

    #[test]
    fn resize_reaches_the_program() {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "sleep 0.3; stty size; sleep 5".into(),
        ];
        let s = Session::spawn(&argv, 40, 5, || {}).unwrap();
        s.resize(50, 8).unwrap();
        assert!(wait_for(&s, "8 50"));
    }

    /// With the engine stalled (its wake callback is held) a flooding program fills the output
    /// queue, so a `Stop` message cannot be queued: ending the session must still return. It once
    /// hung (the stop was lost and the engine waited for a message that never came).
    #[test]
    fn terminating_and_dropping_a_session_whose_output_queue_is_full_returns() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        for terminate_first in [false, true] {
            let argv = [
                "/bin/sh".to_string(),
                "-c".into(),
                "yes 0123456789abcdef | head -c 500000000".into(),
            ];
            let released = Arc::new(AtomicBool::new(false));
            let gate = released.clone();
            let s = Session::spawn(&argv, 80, 24, move || {
                while !gate.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(1));
                }
            })
            .unwrap();
            // Declared after `s`, so it drops first: whichever way this iteration ends (a failed
            // assertion included), the engine's gate opens before `s` is dropped. Without it a
            // failing iteration hung forever: dropping `s` joins the engine thread, which was
            // still waiting for a gate only the rest of the test would have opened.
            struct Release(Arc<AtomicBool>);
            impl Drop for Release {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
            let _release = Release(released.clone());
            let chunks = Arc::new(AtomicU64::new(0));
            let counter = chunks.clone();
            s.set_tap(Some(Box::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                true
            })));
            // The reader has stopped making progress with the queue full: it has produced at least
            // as many chunks as the queue holds and the count has not moved for 300 ms. (If a slow
            // machine fools this the test ends a session that is not stalled, which also has to
            // work. The bar is the queue's size, not a number above it: how many chunks the
            // engine took before it stalled varies with scheduling, and a bar the count could
            // never reach under load made the loop run to its deadline.)
            let end = Instant::now() + Duration::from_secs(60);
            let (mut last, mut since) = (0, Instant::now());
            loop {
                let now = chunks.load(Ordering::SeqCst);
                if now != last {
                    (last, since) = (now, Instant::now());
                }
                if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "the output queue never filled (chunks seen: {last})"
                );
                thread::sleep(Duration::from_millis(5));
            }
            // The engine is released only after the stop has been attempted (a pause, not a
            // synchronisation: a slow machine can only make the pause too short, in which case the
            // session is simply ended without a full queue).
            let (tx, rx) = std::sync::mpsc::channel();
            thread::spawn(move || {
                if terminate_first {
                    s.terminate();
                }
                drop(s);
                let _ = tx.send(());
            });
            thread::sleep(Duration::from_millis(300));
            released.store(true, Ordering::SeqCst);
            rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| {
                panic!("ending a session with a full queue hung (terminate first: {terminate_first})")
            });
        }
    }

    /// A stalled engine (held in its wake callback) cannot hang `click_move` or `hyperlink_at`:
    /// each reports `EngineTimeout`. Before, both waited on `rx.recv()` with no bound.
    #[test]
    fn click_move_and_hyperlink_at_time_out_when_the_engine_is_stalled() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "echo hi; sleep 30".into(),
        ];
        let released = Arc::new(AtomicBool::new(false));
        let (gate, entered) = (released.clone(), Arc::new(AtomicBool::new(false)));
        let inside = entered.clone();
        let s = Session::spawn(&argv, 40, 5, move || {
            inside.store(true, Ordering::SeqCst);
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        struct Release(Arc<AtomicBool>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release = Release(released.clone());
        let end = Instant::now() + Duration::from_secs(60);
        while !entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < end,
                "the engine never reached its wake callback"
            );
            thread::sleep(Duration::from_millis(2));
        }
        let wait = Duration::from_millis(100);
        assert_eq!(s.click_move_within(1, 1, wait), Err(EngineTimeout));
        assert_eq!(s.hyperlink_at_within(1, 1, wait), Err(EngineTimeout));
        // Released, the engine answers again.
        released.store(true, Ordering::SeqCst);
        assert!(s.click_move_within(1, 1, Duration::from_secs(30)).is_ok());
        assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
    }

    /// F04/#58: a child that never reads its input (raw mode, no echo) fills the kernel input
    /// buffer. Writing it on the engine thread once stalled the session (every engine request
    /// timed out) and hung `drop`; the writes now run on their own thread, so the engine keeps
    /// answering and the session ends while the child is still holding unread input.
    #[cfg(unix)]
    #[test]
    fn child_that_never_reads_input_does_not_stall_the_engine_or_the_drop() {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "stty raw -echo; echo ready; exec sleep 60".into(),
        ];
        let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
        assert!(wait_for(&s, "ready"));
        // Far more than the kernel buffer and `INPUT_QUEUE` hold: the excess is dropped.
        for _ in 0..(INPUT_QUEUE * 4) {
            s.write_raw(vec![b'x'; 16 * 1024]);
        }
        assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(10)).is_ok());
        assert!(s.resize(100, 30).is_ok());
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            drop(s);
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(60))
            .expect("dropping a session whose child holds unread input hung");
    }

    /// The same with a child that keeps writing: the engine queue is full, so queuing the request
    /// itself must be bounded too (it once blocked in `send` forever).
    #[test]
    fn engine_requests_time_out_when_the_queue_is_full_and_the_engine_stalled() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "yes 0123456789abcdef | head -c 8000000; sleep 30".into(),
        ];
        let released = Arc::new(AtomicBool::new(false));
        let gate = released.clone();
        let s = Arc::new(
            Session::spawn(&argv, 80, 24, move || {
                while !gate.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(1));
                }
            })
            .unwrap(),
        );
        struct Release(Arc<AtomicBool>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release = Release(released.clone());
        let chunks = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counter = chunks.clone();
        s.set_tap(Some(Box::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        })));
        // Wait until the reader has filled the queue and stopped.
        let end = Instant::now() + Duration::from_secs(60);
        let (mut last, mut since) = (0, Instant::now());
        loop {
            let now = chunks.load(Ordering::SeqCst);
            if now != last {
                (last, since) = (now, Instant::now());
            }
            if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
                break;
            }
            assert!(Instant::now() < end, "the output queue never filled");
            thread::sleep(Duration::from_millis(5));
        }
        // Run the requests off-thread: the failure deadline is the receive timeout, not a stopwatch
        // around the call.
        let (tx, rx) = std::sync::mpsc::channel();
        let me = s.clone();
        thread::spawn(move || {
            let wait = Duration::from_millis(100);
            // The same bounded path serves all seven callers; the timed variants take `wait`, the
            // public ones their 5 s default, so run those through the shared `ask` directly.
            let r = vec![
                me.click_move_within(1, 1, wait).is_err(),
                me.hyperlink_at_within(1, 1, wait).is_err(),
                me.ask(wait, |r| Msg::Search("x".into(), false, 1, r))
                    .is_err(),
                me.ask(wait, |r| Msg::JumpPrompt(1, r)).is_err(),
                me.ask(wait, Msg::Copy).is_err(),
                me.ask(wait, |r| Msg::Image(1, r)).is_err(),
                me.ask(wait, |r| Msg::History(0, 10, false, false, r))
                    .is_err(),
            ];
            let _ = tx.send(r);
        });
        let r = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("a request to a full, stalled engine hung");
        assert_eq!(r, vec![true; 7], "every kind of request times out: {r:?}");
        released.store(true, Ordering::SeqCst);
    }

    /// The shell side of the click tests: a prompt with its OSC 133 marks, some typed text, then
    /// raw bytes copied into `file` (so the arrow keys the engine writes can be counted).
    fn click_argv(file: &std::path::Path) -> [String; 3] {
        [
            "/bin/sh".to_string(),
            "-c".into(),
            format!(
                "printf '\\033]133;A\\007$ \\033]133;B\\007abcdef'; stty raw -echo; dd of={} bs=1 count=15 2>/dev/null; sleep 30",
                file.display()
            ),
        ]
    }

    /// A click that timed out must not move the cursor later (a retry would move it twice), and a
    /// normal click does: five Left keys (15 bytes) for five cells.
    #[test]
    fn a_click_that_timed_out_writes_nothing_and_a_normal_click_moves_the_cursor() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = crate::test_support::unique_dir("click-cancel");
        // 1. Stalled engine: the click times out, then the engine is released.
        let stalled = dir.join("stalled");
        let released = Arc::new(AtomicBool::new(false));
        let gate = released.clone();
        let s = Session::spawn(&click_argv(&stalled), 40, 5, move || {
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        struct Release(Arc<AtomicBool>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release = Release(released.clone());
        thread::sleep(Duration::from_millis(300)); // the shell's output reaches the stalled engine
        assert_eq!(
            s.click_move_within(3, 0, Duration::from_millis(100)),
            Err(EngineTimeout)
        );
        released.store(true, Ordering::SeqCst);
        // Ordered after the abandoned click: once this answers, the click was handled (skipped).
        assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
        thread::sleep(Duration::from_millis(200));
        assert_eq!(
            std::fs::metadata(&stalled).map(|m| m.len()).unwrap_or(0),
            0,
            "an abandoned click wrote keys"
        );
        // 2. Normal engine: the same click moves the cursor.
        let normal = dir.join("normal");
        let t = Session::spawn(&click_argv(&normal), 40, 5, || {}).unwrap();
        assert!(wait_for(&t, "abcdef"));
        assert_eq!(t.click_move_within(3, 0, Duration::from_secs(30)), Ok(-5));
        let end = Instant::now() + Duration::from_secs(30);
        while std::fs::metadata(&normal).map(|m| m.len()).unwrap_or(0) < 15 {
            assert!(Instant::now() < end, "the arrow keys never arrived");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(&normal).unwrap(), b"\x1b[D".repeat(5));
    }

    #[test]
    fn heavy_output_is_bounded_and_drop_cleans_up() {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "yes 0123456789abcdef | head -c 50000000; echo DONE".into(),
        ];
        let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
        assert!(wait_for(&s, "DONE"));
        drop(s); // must return: threads joined, child gone
    }
}

#[cfg(test)]
mod throughput {
    use super::*;
    use std::time::{Duration, Instant};

    /// Not an assertion of speed; prints the rate so regressions are visible. Run with --nocapture.
    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn output_throughput() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000; echo FINISHED".into()];
        let t = Instant::now();
        let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end
            && !s.snapshot().screen.rows.iter().any(|r| {
                r.iter()
                    .map(|c| c.text.as_str())
                    .collect::<String>()
                    .contains("FINISHED")
            })
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "throughput: {:.1} MiB/s ({:.2}s)",
            200_000_000.0 / 1048576.0 / secs,
            secs
        );
    }
}

#[cfg(test)]
mod feed_rate {
    use crate::engine::{api::Engine, vt::VtEngine};

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn engine_feed_rate() {
        let mut e = VtEngine::new(80, 24).unwrap();
        let line =
            b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678\n";
        let chunk: Vec<u8> = line
            .iter()
            .copied()
            .cycle()
            .take(16 * 1024 / line.len() * line.len())
            .collect();
        let t = std::time::Instant::now();
        let mut n = 0usize;
        while n < 200_000_000 {
            e.feed(&chunk);
            n += chunk.len();
        }
        eprintln!(
            "engine feed: {:.1} MiB/s",
            n as f64 / 1048576.0 / t.elapsed().as_secs_f64()
        );
    }
}

#[cfg(test)]
mod pty_rate {
    use std::io::Read;

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn raw_pty_read_rate() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000".into()];
        let mut sp = crate::pty::spawn(&argv, 80, 24, None, &[]).unwrap();
        let mut buf = vec![0u8; 1 << 20];
        let (mut total, mut reads) = (0usize, 0usize);
        let t = std::time::Instant::now();
        while let Ok(n) = sp.reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            total += n;
            reads += 1;
        }
        eprintln!(
            "raw pty: {:.1} MiB/s, avg read {} bytes",
            total as f64 / 1048576.0 / t.elapsed().as_secs_f64(),
            total / reads.max(1)
        );
    }
}
