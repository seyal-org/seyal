//! Messages handled by a session’s VT owner.

use super::*;

pub(super) enum Msg {
    Output(Vec<u8>, std::time::Instant, bool),
    CommandReport(String, std::time::Instant),
    CommandResults(
        crate::engine::vt::command_results::Query,
        mpsc::Sender<crate::engine::vt::command_results::Reply>,
    ),
    ExportCommandResults(mpsc::Sender<serde_json::Value>),
    RestoreCommandResults(serde_json::Value),
    /// Login-shell ownership was established after the PTY engine started.
    LoginShell,
    /// The output side of the PTY ended (the child may still be running).
    Eof,
    /// The child was reaped with this exit code (sent after `Eof`; see `reap_after_eof`).
    ChildExited(u32, Option<String>),
    Key(KeyPress, bool, Option<u64>),
    ApprovalKeys(Vec<KeyPress>, i32),
    Paste(String),
    /// Paste text and submit (send Enter key) as one atomic operation.
    PasteAndSubmit(String, std::time::Duration),
    Raw(Vec<u8>),
    RawAdmitted(
        Vec<u8>,
        mpsc::Sender<std::io::Result<()>>,
        Arc<std::sync::atomic::AtomicBool>,
    ),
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
    /// The input modes and colours the program set, as VT (see `VtEngine::carried_state`).
    CarriedState(mpsc::Sender<String>),
    HistoryReplay(mpsc::Sender<Result<crate::engine::vt::history::Replay, EngineTimeout>>),
    Stop,
}

impl Msg {
    pub(super) fn writes_pty(&self) -> bool {
        matches!(
            self,
            Self::Key(..)
                | Self::ApprovalKeys(..)
                | Self::Paste(_)
                | Self::PasteAndSubmit(..)
                | Self::Raw(_)
                | Self::RawAdmitted(..)
                | Self::Mouse(_)
                | Self::Wheel(_)
                | Self::Focus(_)
                | Self::ClickMove(..)
        )
    }

    pub(super) fn may_move_viewport(&self) -> bool {
        matches!(
            self,
            Self::Key(..)
                | Self::ApprovalKeys(..)
                | Self::PasteAndSubmit(..)
                | Self::Wheel(_)
                | Self::Scroll(_)
                | Self::Resize(..)
                | Self::CellSize(..)
                | Self::JumpPrompt(..)
        )
    }

    pub(super) fn needs_screen_update(&self) -> bool {
        matches!(self, Self::Output(..)) || self.may_move_viewport()
    }
}
