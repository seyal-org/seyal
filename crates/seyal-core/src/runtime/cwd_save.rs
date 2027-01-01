//! Saving the layout when shells have moved to other directories.

use std::sync::{Arc, atomic::Ordering};

use super::Runtime;
use crate::{layout::Model, session::Session};

impl Runtime {
    /// Saves the layout when a shell has moved to another directory since it was last saved, so
    /// a restart brings shells back where they were (directories are not layout changes).
    pub(crate) fn save_if_cwd_changed(&self) {
        if self.state_file.is_none() {
            return;
        }
        // Take each pane's session handle under the locks, then release them before resolving any
        // cwd on the filesystem: a hung mount must not be awaited holding the model or session
        // lock. (`sessions` is tried against the order while the model lock is held, as `note_cwds`
        // does, and only to clone the handles — no filesystem work runs under either lock.)
        let handles: Vec<(String, Arc<Session>)> = {
            let model = self.model.locked();
            let Ok(sessions) = self.sessions.try_lock() else {
                return;
            };
            model
                .panes
                .iter()
                .filter_map(|p| {
                    sessions
                        .get(&p.session)
                        .map(|s| (p.id.clone(), Arc::clone(s)))
                })
                .collect()
        };
        let resolved: Vec<_> = handles
            .into_iter()
            .filter_map(|(id, s)| crate::runtime::state::verified_cwd(&s).map(|c| (id, s, c)))
            .collect();
        if let Some((out, ticket)) = self.apply_cwds(&resolved) {
            self.write_layout(out, ticket);
        }
    }

    /// Applies cwds resolved with no lock held to the panes still running that session, and
    /// returns the snapshot to save if any moved. Its ticket is taken under the model lock, so it
    /// never overwrites a later change.
    pub(super) fn apply_cwds(
        &self,
        resolved: &[(String, Arc<Session>, String)],
    ) -> Option<(Model, u64)> {
        let mut model = self.model.locked();
        let sessions = self.sessions.try_lock().ok()?;
        let mut moved = false;
        for (id, s, cwd) in resolved {
            if let Some(p) = model.panes.iter_mut().find(|p| &p.id == id)
                && sessions
                    .get(&p.session)
                    .is_some_and(|now| Arc::ptr_eq(now, s))
                && p.cwd.as_deref() != Some(cwd.as_str())
            {
                p.cwd = Some(cwd.clone());
                moved = true;
            }
        }
        moved.then(|| {
            (
                model.clone(),
                self.save_ticket.fetch_add(1, Ordering::SeqCst) + 1,
            )
        })
    }

    /// Records each pane's current working directory in the snapshot being saved. The session
    /// handles are taken under the table lock (a non-blocking try: a busy table keeps the previous
    /// values) and that lock is released before any filesystem work, because resolving a cwd can
    /// block on a hung network mount and must not freeze the session table (nor, through callers,
    /// the model lock).
    /// A hidden agent has no pane, so the saved layout would forget it (a cold restart restores
    /// sessions only through panes). The copy that is written gives each one a tab of its own
    /// in its lead's workspace, holding the id it keeps while hidden: an ordinary tab and pane
    /// for every reader, 1.0.0 included. The running layout is not touched.
    pub(super) fn add_hidden_agents(&self, snap: &mut Model) {
        let held = snap.held_entries();
        if held.is_empty() {
            return;
        }
        // (session, name, lead's session) of the agents that are alive.
        let rows: Vec<(String, String, String)> = {
            let Ok(agents) = self.agents.try_lock() else {
                return;
            };
            agents
                .values()
                .map(|a| {
                    let lead = agents
                        .values()
                        .find(|l| l.run.id == a.run.root)
                        .map_or_else(|| a.session.clone(), |l| l.session.clone());
                    (a.session.clone(), a.name.clone(), lead)
                })
                .collect()
        };
        let live: std::collections::HashSet<String> = match self.sessions.try_lock() {
            Ok(s) => s.keys().cloned().collect(),
            Err(_) => return,
        };
        snap.limit_ids(std::sync::Arc::new(Ok));
        for (session, _pane) in held {
            let Some((_, name, lead)) = rows.iter().find(|r| r.0 == session) else {
                continue;
            };
            if !live.contains(&session) {
                continue;
            }
            let workspace = snap
                .panes
                .iter()
                .find(|p| p.session == *lead)
                .and_then(|p| snap.workspace_of_pane(&p.id))
                .or_else(|| {
                    snap.workspaces
                        .get(snap.active_workspace)
                        .map(|w| w.id.clone())
                });
            let Some(workspace) = workspace else { continue };
            let active = (
                snap.active_workspace,
                snap.workspaces
                    .get(snap.active_workspace)
                    .map(|w| w.active_tab),
            );
            if let Ok((_, pane)) = snap.create_tab(&workspace, name, &session) {
                let _ = snap.set_title_with_provenance(
                    &pane,
                    Some(name.clone()),
                    Some(crate::agents::titles::AgentPlacementTitle::Generated),
                );
            }
            // The tab in front stays the one the person has.
            snap.active_workspace = active.0;
            if let (Some(w), Some(t)) = (snap.workspaces.get_mut(active.0), active.1) {
                w.active_tab = t;
            }
        }
    }

    pub(super) fn note_cwds(&self, snap: &mut Model) {
        let handles: Vec<(usize, Arc<Session>)> = {
            let Ok(sessions) = self.sessions.try_lock() else {
                return;
            };
            snap.panes
                .iter()
                .enumerate()
                .filter_map(|(i, p)| sessions.get(&p.session).map(|s| (i, Arc::clone(s))))
                .collect()
        };
        for (i, s) in handles {
            if let Some(c) = crate::runtime::state::verified_cwd(&s) {
                snap.panes[i].cwd = Some(c);
            }
        }
    }
}
