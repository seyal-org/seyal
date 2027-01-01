//! Preview a close-undo without consuming retained sessions on a size refusal.

use super::*;
use crate::runtime::closed_tabs::ClosedPane;

impl Runtime {
    pub(super) fn reopen_placement(
        &self,
        last: &ClosedPane,
    ) -> Result<Option<crate::agents::lifecycle::PlacementResult>, ErrorBody> {
        if !self.tool_placement() {
            return Ok(None);
        }
        let queue = self.undo_closed.locked();
        let last = last.clone();
        let panes = last.group().map(|group| {
            queue
                .iter()
                .filter(|entry| entry.group() == Some(group))
                .map(|entry| entry.pane.clone())
                .collect::<Vec<_>>()
        });
        drop(queue);
        // The existing reopen path handles expired entries and stale snapshots. Only a
        // candidate that would have restored is subject to the minimum-size decision.
        let proposed = self.preview_pane_placement(|model, _| {
            let restored = match (&last.tab_info, panes) {
                (Some(info), Some(panes)) => model
                    .restore_closed_tab(
                        &info.workspace,
                        info.index,
                        last.before.clone(),
                        info.kept_empty.as_ref(),
                        panes,
                    )
                    .map_err(le),
                _ => reopen_pane::restore_live_pane(model, &last),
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
