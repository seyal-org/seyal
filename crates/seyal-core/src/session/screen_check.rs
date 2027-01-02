//! Gate control actions on the live terminal screen.

use super::*;

pub(super) fn exact_screen(generation: u64, expected: u64) -> ScreenMatch {
    if generation == expected {
        ScreenMatch::Current
    } else {
        ScreenMatch::Stale
    }
}

impl Shared {
    pub(super) fn check_screen(
        &mut self,
        check: impl FnOnce(u64, Option<u64>, &Screen) -> ScreenMatch,
    ) -> bool {
        let epoch = self.composer_watch.map(|watch| watch.changed);
        match check(self.generation, epoch, &self.screen) {
            ScreenMatch::Current => true,
            ScreenMatch::Stale => false,
            ScreenMatch::ComposerChanged => {
                if let Some(watch) = &mut self.composer_watch {
                    watch.changed = self.generation;
                }
                false
            }
        }
    }
}

impl Session {
    /// Queue an answer only while the observed screen still permits it and human input is quiet.
    pub(crate) fn try_submit_answer(
        &self,
        keys: &[KeyPress],
        foreground: i32,
        expected_screen: u64,
        grace: std::time::Duration,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(
            Msg::ApprovalKeys(keys.to_vec(), foreground),
            |generation, _, _| exact_screen(generation, expected_screen),
            Some(grace),
        )
        .map(|_| ())
    }

    pub(crate) fn try_submit_raw_checked(
        &self,
        bytes: Vec<u8>,
        screen_check: impl FnOnce(u64, Option<u64>, &Screen) -> ScreenMatch,
        grace: std::time::Duration,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.try_submit(Msg::Raw(bytes), screen_check, Some(grace))
            .map(|_| ())
    }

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
