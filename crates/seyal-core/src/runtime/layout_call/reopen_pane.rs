//! Restore a retained pane, creating a tab if its original tab was removed.

use super::*;
use crate::runtime::closed_tabs::ClosedPane;

impl Runtime {
    pub(super) fn reopen_held_pane(&self) -> Result<Flow, ErrorBody> {
        self.expire_closed();
        loop {
            let Some(closed) = self.next_held_pane() else {
                return Err(err("not_found", "no closed pane is available to reopen"));
            };
            let placement = self.reopen_placement(&closed)?;
            if let Some(refusal) = placement.as_ref().filter(|result| result.refused()) {
                return answer(json!({"placement": refusal}));
            }
            if closed.tab_info.is_some() {
                let Some(entry) = self.take_held_pane(&closed) else {
                    continue;
                };
                if let Some(back) = self.reopen_tab(entry)? {
                    return Ok(Flow::Settled(placement_reply(back, placement)));
                }
                continue;
            }
            let sessions = self.sessions.locked();
            let Some(entry) = self.take_held_pane(&closed) else {
                continue;
            };
            if !sessions.contains_key(&entry.pane.session) {
                drop(sessions);
                self.prune_session_meta(&entry.pane.session);
                return Err(err("not_found", "closed pane session has expired"));
            }
            let restore = restore_live_pane(&mut self.model.locked(), &entry);
            if let Err(e) = restore {
                drop(sessions);
                self.undo_closed.locked().push_back(entry);
                return Err(e);
            }
            let back = json!({"pane":entry.pane.id,"session":entry.pane.session});
            return Ok(Flow::Settled(placement_reply(back, placement)));
        }
    }

    fn next_held_pane(&self) -> Option<ClosedPane> {
        let model = self.model.locked();
        self.undo_closed
            .locked()
            .iter()
            .rev()
            .find(|entry| !entry.tab_removed || model.tab_ref(&entry.tab).is_err())
            .cloned()
    }

    fn take_held_pane(&self, entry: &ClosedPane) -> Option<ClosedPane> {
        let mut queue = self.undo_closed.locked();
        let index = queue.iter().rposition(|held| {
            held.pane.session == entry.pane.session && held.expires == entry.expires
        })?;
        queue.remove(index)
    }
}

pub(super) fn restore_live_pane(model: &mut Model, entry: &ClosedPane) -> Result<(), ErrorBody> {
    if model.tab_ref(&entry.tab).is_ok() {
        return model
            .restore_closed_pane(
                &entry.tab,
                &entry.after,
                entry.before.clone(),
                entry.pane.clone(),
            )
            .map_err(le);
    }
    let mut updated = model.clone();
    let active = updated.active_workspace;
    let workspace = if updated.workspaces.iter().any(|w| w.id == entry.workspace) {
        entry.workspace.clone()
    } else {
        updated
            .workspaces
            .get(active)
            .map(|w| w.id.clone())
            .map_or_else(|| updated.create_workspace("Restored").map_err(le), Ok)?
    };
    let (id, _) = updated.issue_tab_ids().map_err(le)?;
    let name = entry
        .pane
        .title_override
        .as_deref()
        .unwrap_or(&entry.before.name);
    let mut tab = Tab::blank(id, name);
    tab.root = Some(crate::layout::Node::Pane {
        pane: entry.pane.id.clone(),
    });
    tab.focus = Some(entry.pane.id.clone());
    let mut pane = entry.pane.clone();
    pane.selected = false;
    updated
        .restore_closed_tab(&workspace, usize::MAX, tab, None, vec![pane])
        .map_err(le)?;
    if updated.active_workspace != active {
        updated.clear_selection();
    }
    *model = updated;
    Ok(())
}
