//! The undo queue of closed panes and tabs: a closed tab's panes are kept as one group that is
//! reopened, evicted and expired whole.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone)]
pub(super) struct ClosedPane {
    pub(super) pane: Pane,
    pub(super) tab: String,
    pub(super) before: Tab,
    pub(super) after: Tab,
    pub(super) expires: Instant,
    /// Set when the whole tab was closed: one entry per pane shares it, so one reopen brings the
    /// tab back with all of them.
    pub(super) tab_info: Option<ClosedTab>,
}

/// Where a closed tab sat, and what is left of it when it stayed as the workspace's empty tab.
#[derive(Clone)]
pub(super) struct ClosedTab {
    pub(super) workspace: String,
    pub(super) index: usize,
    /// `Some` when the tab stayed behind empty (`mux.last_tab_behavior`): reopening fills it again.
    pub(super) kept_empty: Option<Tab>,
    /// One id per close, shared by the group's entries: two closes of one tab stay two groups.
    pub(super) group: u64,
}

const MAX_UNDO_CLOSED: usize = 16;

static NEXT_GROUP: AtomicU64 = AtomicU64::new(1);

/// A fresh id for one closed-tab group, so two closes of the same tab never merge.
pub(super) fn next_group() -> u64 {
    NEXT_GROUP.fetch_add(1, Ordering::Relaxed)
}

impl ClosedPane {
    fn group(&self) -> Option<u64> {
        self.tab_info.as_ref().map(|info| info.group)
    }
}

/// Removes every entry of closed-tab group `group` from `q`, keeping the others in order.
fn take_group(q: &mut VecDeque<ClosedPane>, group: u64) -> Vec<ClosedPane> {
    let (taken, rest): (Vec<_>, Vec<_>) = std::mem::take(q)
        .into_iter()
        .partition(|c| c.group() == Some(group));
    *q = rest.into();
    taken
}

/// Pops the oldest entries until the queue fits, a closed tab's group always whole.
fn evict_overflow(q: &mut VecDeque<ClosedPane>) -> Vec<ClosedPane> {
    let mut gone = Vec::new();
    while q.len() > MAX_UNDO_CLOSED {
        let Some(first) = q.pop_front() else { break };
        if let Some(group) = first.group() {
            gone.extend(take_group(q, group));
        }
        gone.push(first);
    }
    gone
}

impl Runtime {
    fn end_evicted(&self, evicted: Vec<ClosedPane>) {
        for old in evicted {
            self.end_session(&old.pane.session);
            self.prune_session_meta(&old.pane.session);
        }
    }

    /// Keeps one closed pane for the undo window; the oldest entries go when the queue is full.
    pub(super) fn keep_closed_pane(&self, entry: ClosedPane) {
        let evicted = {
            let mut q = self.undo_closed.locked();
            q.push_back(entry);
            evict_overflow(&mut q)
        };
        self.end_evicted(evicted);
    }

    /// Keeps the sessions of a closed tab for the undo window, as one group that one reopen brings
    /// back. The oldest groups go first when the queue is full, always whole.
    pub(super) fn keep_closed_tab(&self, entries: Vec<ClosedPane>) {
        let evicted = {
            let mut q = self.undo_closed.locked();
            q.extend(entries);
            evict_overflow(&mut q)
        };
        self.end_evicted(evicted);
    }

    /// The undo entries of panes closed one by one out of `tab`, regrouped as the closed tab's own,
    /// when together they are exactly the panes its layout had. When the panes of the tab changed
    /// along the way, only the newest entry is regrouped, if its own tab was that one pane. The
    /// group shares one expiry, the earliest of its entries. Anything else stays where it is.
    pub(super) fn take_closed_panes_of_tab(&self, tab: &str, place: &ClosedTab) -> Vec<ClosedPane> {
        let mut q = self.undo_closed.locked();
        let mine = |c: &ClosedPane| c.tab == tab && c.tab_info.is_none();
        let panes_of = |c: &ClosedPane| {
            let mut ids = Vec::new();
            if let Some(root) = &c.before.root {
                root.panes(&mut ids);
            }
            ids.sort();
            ids
        };
        let Some(first) = q.iter().find(|c| mine(c)) else {
            return Vec::new();
        };
        let wanted = panes_of(first);
        let mut have: Vec<String> = q
            .iter()
            .filter(|c| mine(c))
            .map(|c| c.pane.id.clone())
            .collect();
        have.sort();
        let (before, taken) = if wanted == have {
            let before = first.before.clone();
            let (taken, rest): (Vec<_>, Vec<_>) =
                std::mem::take(&mut *q).into_iter().partition(|c| mine(c));
            *q = rest.into();
            (before, taken)
        } else {
            let Some(at) = q.iter().rposition(mine) else {
                return Vec::new();
            };
            if panes_of(&q[at]) != [q[at].pane.id.clone()] {
                return Vec::new();
            }
            let Some(newest) = q.remove(at) else {
                return Vec::new();
            };
            (newest.before.clone(), vec![newest])
        };
        let expires = taken.iter().map(|c| c.expires).min();
        taken
            .into_iter()
            .map(|mut c| {
                c.before = before.clone();
                c.tab_info = Some(place.clone());
                if let Some(expires) = expires {
                    c.expires = expires;
                }
                c
            })
            .collect()
    }

    /// Brings back the tab whose last entry is `last`, with every pane it had. All of its sessions
    /// must still be alive: a tab with a pane missing is dropped instead of coming back half.
    /// `Ok(None)` means the group could not be restored into the layout as it is now and was
    /// dropped with its sessions, so older entries are not held back by it.
    pub(super) fn reopen_tab(&self, last: ClosedPane) -> Result<Option<Value>, ErrorBody> {
        let Some(group_id) = last.group() else {
            return Err(err("not_found", "no closed tab to reopen"));
        };
        let mut group = vec![last];
        {
            let mut q = self.undo_closed.locked();
            while q.back().is_some_and(|c| c.group() == Some(group_id)) {
                group.extend(q.pop_back());
            }
        }
        group.reverse();
        let end_all = |group: &[ClosedPane]| {
            for c in group {
                self.end_session(&c.pane.session);
                self.prune_session_meta(&c.pane.session);
            }
        };
        let live = {
            let sessions = self.sessions.locked();
            group.iter().all(|c| sessions.contains_key(&c.pane.session))
        };
        if !live {
            end_all(&group);
            return Err(err("not_found", "closed tab session has expired"));
        }
        let Some(info) = group[0].tab_info.clone() else {
            return Err(err("not_found", "no closed tab to reopen"));
        };
        let tab = group[0].before.clone();
        let panes = group.iter().map(|c| c.pane.clone()).collect::<Vec<_>>();
        let restored = self.model.locked().restore_closed_tab(
            &info.workspace,
            info.index,
            tab.clone(),
            info.kept_empty.as_ref(),
            panes,
        );
        if restored.is_err() {
            // The workspace is gone or the tab changed: this group can never come back.
            end_all(&group);
            return Ok(None);
        }
        self.save_layout();
        Ok(Some(json!({
            "tab": tab.id,
            "panes": group.iter().map(|c| c.pane.id.clone()).collect::<Vec<_>>(),
            "pane": group[0].pane.id,
            "session": group[0].pane.session,
        })))
    }

    /// Drops the undo entries of panes that were closed out of `tabs`, which no longer exist, and
    /// those of closed tabs that sat in `workspace`, which no longer exists either, and ends their
    /// kept sessions. Without this a later `pane.reopen` would fail on the missing tab and hold
    /// back older entries until they expire.
    pub(super) fn forget_undo_in_tabs(&self, tabs: &[String], workspace: Option<&str>) {
        let gone = {
            let mut queue = self.undo_closed.locked();
            let mut ids = Vec::new();
            queue.retain(|c| {
                let drop = tabs.contains(&c.tab)
                    || workspace
                        .is_some_and(|w| c.tab_info.as_ref().is_some_and(|i| i.workspace == w));
                if drop {
                    ids.push(c.pane.session.clone());
                }
                !drop
            });
            ids
        };
        for id in &gone {
            self.end_session(id);
        }
    }

    /// Ends the entries whose window has passed; a closed tab's group goes whole.
    pub(super) fn expire_closed(&self) {
        let now = Instant::now();
        let expired = {
            let mut queue = self.undo_closed.locked();
            let groups: Vec<u64> = queue
                .iter()
                .filter(|c| c.expires <= now)
                .filter_map(ClosedPane::group)
                .collect();
            let mut ids = Vec::new();
            queue.retain(|c| {
                let dead = c.expires <= now || c.group().is_some_and(|g| groups.contains(&g));
                if dead {
                    ids.push(c.pane.session.clone());
                }
                !dead
            });
            ids
        };
        for id in expired {
            self.end_session_inner(&id, true);
        }
    }
}

#[cfg(test)]
#[path = "closed_tabs_tests.rs"]
mod tests;
