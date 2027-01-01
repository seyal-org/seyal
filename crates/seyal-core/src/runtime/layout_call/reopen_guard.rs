//! Preview a close-undo without consuming retained sessions on a size refusal.

use super::*;

impl Runtime {
    pub(super) fn reopen_placement(
        &self,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        if !crate::agents::lifecycle::tool_placement() {
            return Ok(None);
        }
        let queue = self.undo_closed.locked();
        let Some(last) = queue.back() else {
            return Ok(None);
        };
        let last = last.clone();
        let panes = last.group().map(|group| {
            queue
                .iter()
                .rev()
                .take_while(|entry| entry.group() == Some(group))
                .map(|entry| entry.pane.clone())
                .collect::<Vec<_>>()
        });
        drop(queue);
        // The existing reopen path handles expired entries and stale snapshots. Only a
        // candidate that would have restored is subject to the minimum-size decision.
        let proposed = self.preview_pane_placement(None, |model, _| {
            let restored = match (last.tab_info, panes) {
                (Some(info), Some(panes)) => model.restore_closed_tab(
                    &info.workspace,
                    info.index,
                    last.before,
                    info.kept_empty.as_ref(),
                    panes,
                ),
                _ => model.restore_closed_pane(
                    &last.tab,
                    &last.after,
                    last.before,
                    last.pane.clone(),
                ),
            };
            Ok(if restored.is_ok() {
                last.pane.id
            } else {
                String::new()
            })
        })?;
        Ok(proposed)
    }
}
