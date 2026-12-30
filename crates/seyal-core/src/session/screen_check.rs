//! Gate control actions on the live terminal screen.

use super::*;

impl Session {
    pub(crate) fn matches_screen(&self, generation: u64, exited: bool) -> bool {
        self.matches_screen_where(exited, |current, _, _| exact_screen(current, generation))
    }

    pub(crate) fn matches_screen_where(
        &self,
        exited: bool,
        screen_check: impl FnOnce(u64, Option<u64>, &Screen) -> ScreenMatch,
    ) -> bool {
        self.watch();
        let mut shared = self.shared.0.locked();
        shared.exited == exited
            && shared.screen_ready_for_input()
            && shared.check_screen(screen_check)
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
}
