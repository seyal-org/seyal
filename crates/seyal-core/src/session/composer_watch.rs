//! Track changes to an admitted composer across published screens, including changes
//! that are painted and then cleared before the next agent sample.
use super::{Screen, Session};
use crate::sync::LockExt;

pub(crate) enum ScreenMatch {
    Current,
    Stale,
    ComposerChanged,
}

#[derive(Clone, Copy)]
pub(super) struct ComposerWatch {
    upper: usize,
    pub(super) changed: u64,
}

impl ComposerWatch {
    pub(super) fn changed_in(self, before: &Screen, after: &Screen) -> bool {
        before.cols != after.cols
            || before.rows.len() != after.rows.len()
            || before.scroll.offset != after.scroll.offset
            || before.cursor != after.cursor
            || before.alt_screen != after.alt_screen
            || before.rows.get(self.upper..) != after.rows.get(self.upper..)
            || (self.upper..before.rows.len()).any(|i| {
                before.wrapped.get(i).copied().unwrap_or(false)
                    != after.wrapped.get(i).copied().unwrap_or(false)
            })
    }
}

impl Session {
    pub(crate) fn watch_composer(&self, generation: u64, upper: usize) -> Option<u64> {
        let mut shared = self.shared.0.locked();
        if let Some(watch) = shared.composer_watch
            && watch.upper == upper
        {
            return (watch.changed <= generation).then_some(watch.changed);
        }
        if shared.generation != generation {
            return None;
        }
        shared.composer_watch = Some(ComposerWatch {
            upper,
            changed: generation,
        });
        Some(generation)
    }
}
