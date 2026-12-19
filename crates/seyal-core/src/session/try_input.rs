//! Input that never waits: for a caller that holds a lock while it hands text to the terminal.
//! The engine's queue is bounded, so a plain send waits for a busy engine.

use super::{Msg, Session};

impl Session {
    /// `write_raw`; `false`, with nothing sent, when the queue is full or the engine has ended.
    pub(crate) fn try_write_raw(&self, text: String) -> bool {
        self.tx.try_send(Msg::Raw(text.into_bytes())).is_ok()
    }

    /// `paste_and_submit_automated`, refused like [`Session::try_write_raw`].
    pub(crate) fn try_paste_and_submit(&self, text: String) -> bool {
        self.tx.try_send(Msg::PasteAndSubmit(text)).is_ok()
    }
}
