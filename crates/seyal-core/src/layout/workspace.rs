//! Model ids, workspaces and tabs: creation, activation, closing.

use super::*;

impl Model {
    /// The next id, only if a durable mark covers it (refused otherwise, and nothing changes).
    pub(super) fn id(&mut self, prefix: &str) -> R<String> {
        self.ids_left(1)?;
        self.next += 1;
        Ok(format!("{prefix}{}", self.next))
    }

    /// Makes sure the next `n` ids are covered by a durable mark, recording a higher one first if
    /// needed. Refused before anything changes when it cannot be recorded.
    pub(super) fn ids_left(&mut self, n: u64) -> R<()> {
        let Some(reserve) = self.ids.reserve.clone() else {
            return Ok(());
        };
        let unavailable = |why: &str| {
            LayoutError::Unavailable(format!("no pane, tab or workspace id can be issued: {why}"))
        };
        let need = self
            .next
            .checked_add(n)
            .ok_or_else(|| unavailable("the id space is used up"))?;
        if need <= self.ids.ceiling {
            return Ok(());
        }
        let to = reserve(need).map_err(|e| match e {
            LayoutError::Unavailable(why) => unavailable(&why),
            other => other,
        })?;
        if to < need {
            return Err(unavailable("the id mark was not raised"));
        }
        self.ids.ceiling = to;
        Ok(())
    }

    /// Makes sure the next `n` ids can be issued; with the model lock held across, the action's
    /// ids that follow cannot be refused (taken before anything changes or starts).
    pub fn ensure_ids(&mut self, n: u64) -> R<()> {
        self.ids_left(n)
    }

    /// Issues a tab id and a pane id together, for an action that takes its ids before it starts
    /// the pane's program: refused as a pair (nothing issued) when the mark cannot cover both.
    /// The pane id is then held for the session (`hold_pane`) and the tab made with
    /// `create_tab_held`; an id left unused is skipped, never issued again.
    pub fn issue_tab_ids(&mut self) -> R<(String, String)> {
        self.ids_left(2)?;
        // The pane first, as when it was reserved at its program's start.
        let pane = self.id("p")?;
        Ok((self.id("t")?, pane))
    }

    /// Issues a pane id for a pane whose program starts before the pane is placed (held for its
    /// session with `hold_pane` when it is).
    pub fn issue_pane_id(&mut self) -> R<String> {
        self.id("p")
    }

    /// Holds an id from `issue_tab_ids` for the pane that will be created for `session`.
    pub(crate) fn hold_pane(&mut self, session: &str, pane: &str) {
        self.reserved.insert(session.into(), pane.into());
    }

    /// From now on ids are issued only under a durable mark, raised through `reserve`. The ids
    /// issued so far are taken as covered (the mark or the layout on disk already holds them).
    pub fn limit_ids(&mut self, reserve: IdReserve) {
        self.ids = IdLimit {
            ceiling: self.next,
            reserve: Some(reserve),
        };
    }

    /// The highest number any pane, tab or workspace id has used.
    pub fn id_mark(&self) -> u64 {
        self.next
    }

    /// Makes sure no id at or below `mark` is issued again (ids seen by an earlier run whose
    /// layout file was lost, damaged or never saved). Never lowers the counter.
    pub fn raise_id_mark(&mut self, mark: u64) {
        self.next = self.next.max(mark);
    }

    /// Picks the id of the pane that will be created for `session`.
    pub fn reserve_pane(&mut self, session: &str) -> R<String> {
        let id = self.id("p")?;
        self.reserved.insert(session.into(), id.clone());
        Ok(id)
    }

    /// The pane id reserved for `session`, while its pane is not created yet.
    pub(crate) fn reserved_pane(&self, session: &str) -> Option<&str> {
        self.reserved.get(session).map(String::as_str)
    }

    /// The session an id is held for while its pane is not in the layout (a hidden agent, or a
    /// pane about to be created). One session holds one id, so the record is as small as the
    /// sessions are many.
    pub(crate) fn held_session(&self, pane: &str) -> Option<&str> {
        self.reserved
            .iter()
            .find(|(_, held)| held.as_str() == pane)
            .map(|(session, _)| session.as_str())
    }

    /// Whether the session has a pane in the layout or an id held for it (it is not detached).
    pub(crate) fn seats_session(&self, session: &str) -> bool {
        self.panes.iter().any(|p| p.session == session) || self.reserved.contains_key(session)
    }

    /// (session, pane id) of every id held for a session.
    pub(crate) fn held_entries(&self) -> Vec<(String, String)> {
        self.reserved
            .iter()
            .map(|(s, p)| (s.clone(), p.clone()))
            .collect()
    }

    /// Every id held for a session (hidden agents and panes about to be created).
    pub(crate) fn held_ids(&self) -> Vec<String> {
        self.reserved.values().cloned().collect()
    }

    /// Whether `pane` is where `session` sits: a pane of the layout, or the id held for it.
    pub(crate) fn pane_seats(&self, pane: &str, session: &str) -> bool {
        self.panes
            .iter()
            .any(|p| p.id == pane && p.session == session)
            || self.reserved_pane(session) == Some(pane)
    }

    /// Takes over an id a predecessor held for an adopted session (live update).
    pub(crate) fn adopt_held(&mut self, session: &str, pane: &str) {
        if !self.panes.iter().any(|p| p.session == session) {
            if let Some(n) = pane.strip_prefix('p').and_then(|n| n.parse::<u64>().ok()) {
                self.raise_id_mark(n);
            }
            self.reserved.insert(session.into(), pane.into());
        }
    }

    /// Forgets a reservation (the session ended before its pane existed).
    pub fn release_pane(&mut self, session: &str) {
        self.reserved.remove(session);
    }

    /// Ids a pane for `session` needs: none if one was reserved for it.
    pub(super) fn pane_ids_needed(&self, session: &str) -> u64 {
        u64::from(!self.reserved.contains_key(session))
    }

    pub(super) fn pane_id_for(&mut self, session: &str) -> R<String> {
        self.ids_left(self.pane_ids_needed(session))?;
        match self.reserved.remove(session) {
            Some(id) => Ok(id),
            None => self.id("p"),
        }
    }

    pub fn create_workspace(&mut self, name: &str) -> R<String> {
        let id = self.id("w")?;
        // The new workspace is shown, so explicit broadcast membership does not follow.
        self.clear_selection();
        self.workspaces.push(Workspace {
            id: id.clone(),
            name: name.into(),
            color: None,
            tabs: vec![],
            active_tab: 0,
            collapsed: false,
            disclosure_set: false,
            quick_slot: None,
            cwd: None,
            env: Default::default(),
        });
        self.active_workspace = self.workspaces.len() - 1;
        Ok(id)
    }

    pub(crate) fn ws_mut(&mut self, id: &str) -> R<&mut Workspace> {
        self.workspaces
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace {id}")))
    }

    pub fn activate_workspace(&mut self, id: &str) -> R<()> {
        let index = self
            .workspaces
            .iter()
            .position(|workspace| workspace.id == id)
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace {id}")))?;
        if self.active_workspace != index {
            // Explicit broadcast membership never follows the user into another workspace.
            for p in &mut self.panes {
                p.selected = false;
            }
        }
        self.active_workspace = index;
        Ok(())
    }

    /// The tab a pane is in.
    pub fn tab_id_of_pane(&self, pane: &str) -> Option<String> {
        self.workspaces.iter().flat_map(|w| &w.tabs).find_map(|t| {
            let mut ids = Vec::new();
            if let Some(r) = &t.root {
                r.panes(&mut ids);
            }
            (ids.iter().any(|p| p == pane)).then(|| t.id.clone())
        })
    }

    /// The pane with focus in the shown tab, if any.
    pub fn focused_pane(&self) -> Option<String> {
        self.workspaces
            .get(self.active_workspace)
            .and_then(|w| w.tabs.get(w.active_tab))
            .and_then(|t| t.focus.clone())
    }

    /// Drops every multifocus selection (detach, session change).
    pub fn clear_selection(&mut self) -> usize {
        let n = self.panes.iter().filter(|p| p.selected).count();
        for p in &mut self.panes {
            p.selected = false;
        }
        n
    }

    pub fn activate_tab(&mut self, id: &str) -> R<()> {
        for (workspace_index, workspace) in self.workspaces.iter_mut().enumerate() {
            if let Some(tab_index) = workspace.tabs.iter().position(|tab| tab.id == id) {
                if self.active_workspace != workspace_index {
                    for p in &mut self.panes {
                        p.selected = false;
                    }
                }
                self.active_workspace = workspace_index;
                workspace.active_tab = tab_index;
                return Ok(());
            }
        }
        nf("tab", id)
    }

    pub fn close_workspace(&mut self, id: &str) -> R<Vec<String>> {
        let i = self
            .workspaces
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace {id}")))?;
        // Re-resolve the active workspace by identity after the removal: removing a workspace that
        // sits before the active one must not shift focus to a different workspace.
        let active_id = self
            .workspaces
            .get(self.active_workspace)
            .map(|w| w.id.clone());
        let w = self.workspaces.remove(i);
        let mut gone = vec![];
        for t in &w.tabs {
            gone.extend(self.tab_panes(t));
        }
        self.panes.retain(|p| !gone.contains(&p.id));
        self.active_workspace = active_id
            .and_then(|aid| self.workspaces.iter().position(|w| w.id == aid))
            .unwrap_or_else(|| {
                self.active_workspace
                    .min(self.workspaces.len().saturating_sub(1))
            });
        Ok(gone)
    }

    /// The workspace whose tabs hold `pane`.
    pub fn workspace_of_pane(&self, pane: &str) -> Option<String> {
        self.workspaces
            .iter()
            .find(|w| {
                w.tabs.iter().any(|t| {
                    t.root.as_ref().is_some_and(|r| {
                        let mut ids = Vec::new();
                        r.panes(&mut ids);
                        ids.iter().any(|id| id == pane)
                    })
                })
            })
            .map(|w| w.id.clone())
    }

    /// Closes `id` when none of its tabs holds a pane and another workspace remains; returns its
    /// id when it did. Sessions are not touched: an empty workspace has none.
    pub fn close_workspace_if_empty(&mut self, id: &str) -> Option<String> {
        let empty = self
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .is_some_and(|w| w.tabs.iter().all(|t| t.root.is_none()));
        (empty && self.workspaces.len() > 1 && self.close_workspace(id).is_ok())
            .then(|| id.to_owned())
    }

    pub fn close_tab(&mut self, id: &str) -> R<Vec<String>> {
        let (wi, ti) = self
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(wi, w)| w.tabs.iter().position(|t| t.id == id).map(|ti| (wi, ti)))
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {id}")))?;
        // Re-resolve the active tab by identity: closing a tab before the active one (including
        // when a background shell's pane exits and empties its tab) must not move focus to a
        // different tab, or keystrokes would land in the wrong shell.
        let active_tid = self.workspaces[wi]
            .tabs
            .get(self.workspaces[wi].active_tab)
            .map(|t| t.id.clone());
        let tab = self.workspaces[wi].tabs.remove(ti);
        let ids = self.tab_panes(&tab);
        self.panes.retain(|p| !ids.contains(&p.id));
        let w = &mut self.workspaces[wi];
        w.active_tab = active_tid
            .and_then(|aid| w.tabs.iter().position(|t| t.id == aid))
            .unwrap_or_else(|| w.active_tab.min(w.tabs.len().saturating_sub(1)));
        Ok(ids)
    }

    /// Puts a closed tab back with its panes and shows it. `kept_empty` is the empty tab the close
    /// left behind: it is refilled in place, and only while it is still that empty tab.
    pub fn restore_closed_tab(
        &mut self,
        workspace: &str,
        index: usize,
        tab: Tab,
        kept_empty: Option<&Tab>,
        panes: Vec<Pane>,
    ) -> R<()> {
        if panes
            .iter()
            .any(|p| self.panes.iter().any(|q| q.id == p.id))
        {
            return Err(LayoutError::Invalid("pane ID is already in use".into()));
        }
        // Every pane the layout names comes back, and no other: a layout that points at a pane the
        // model does not have would break the tab.
        let mut named = Vec::new();
        if let Some(root) = &tab.root {
            root.panes(&mut named);
        }
        let mut given: Vec<&String> = panes.iter().map(|p| &p.id).collect();
        named.sort();
        given.sort();
        if named.iter().ne(given.iter().copied()) {
            return Err(LayoutError::Invalid(
                "the closed tab's panes do not match its layout".into(),
            ));
        }
        let wi = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace)
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace {workspace}")))?;
        let tabs = &mut self.workspaces[wi].tabs;
        let at = if let Some(expected) = kept_empty {
            let at = tabs
                .iter()
                .position(|t| t.id == tab.id)
                .ok_or_else(|| LayoutError::NotFound(format!("no tab {}", tab.id)))?;
            if &tabs[at] != expected {
                return Err(LayoutError::Invalid(
                    "tab changed since it was closed".into(),
                ));
            }
            tabs[at] = tab;
            at
        } else {
            if tabs.iter().any(|t| t.id == tab.id) {
                return Err(LayoutError::Invalid("tab ID is already in use".into()));
            }
            let at = index.min(tabs.len());
            tabs.insert(at, tab);
            at
        };
        self.workspaces[wi].active_tab = at;
        self.active_workspace = wi;
        self.panes.extend(panes);
        self.remember_active_tab();
        Ok(())
    }

    pub fn close_other_tabs(&mut self, keep_id: &str) -> R<Vec<String>> {
        let wi = self
            .workspaces
            .iter()
            .position(|w| w.tabs.iter().any(|t| t.id == keep_id))
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {keep_id}")))?;
        let workspace = &mut self.workspaces[wi];
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(1);
        for tab in workspace.tabs.drain(..) {
            if tab.id == keep_id {
                kept.push(tab);
            } else {
                if let Some(root) = &tab.root {
                    root.panes(&mut removed);
                }
            }
        }
        workspace.tabs = kept;
        workspace.active_tab = 0;
        self.panes.retain(|p| !removed.contains(&p.id));
        Ok(removed)
    }

    pub fn clear_tab(&mut self, id: &str) -> R<Vec<String>> {
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == id)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {id}")))?;
        let mut ids = Vec::new();
        if let Some(r) = &t.root {
            r.panes(&mut ids);
        }
        t.root = None;
        t.focus = None;
        t.zoomed = None;
        t.previous_root = None;
        t.layout_mode = LayoutMode::Bsp;
        t.scroll_offset = 0;
        t.split_preselect = None;
        self.panes.retain(|p| !ids.contains(&p.id));
        Ok(ids)
    }

    fn tab_panes(&self, t: &Tab) -> Vec<String> {
        let mut v = vec![];
        if let Some(r) = &t.root {
            r.panes(&mut v);
        }
        v
    }

    /// Adds a tab with one pane bound to `session`. Returns (tab id, pane id).
    pub fn create_tab(
        &mut self,
        workspace: &str,
        name: &str,
        session: &str,
    ) -> R<(String, String)> {
        self.create_tab_with_default(workspace, Some(name), "tab", session)
    }

    pub(crate) fn create_tab_with_default(
        &mut self,
        workspace: &str,
        name: Option<&str>,
        default_name: &str,
        session: &str,
    ) -> R<(String, String)> {
        self.create_tab_inner(workspace, name, default_name, session, None)
    }

    /// Like `create_tab_with_default`, with a tab id (and a held pane id) from `issue_tab_ids`.
    pub(crate) fn create_tab_held(
        &mut self,
        workspace: &str,
        name: Option<&str>,
        default_name: &str,
        session: &str,
        tab_id: String,
    ) -> R<(String, String)> {
        self.create_tab_inner(workspace, name, default_name, session, Some(tab_id))
    }

    fn create_tab_inner(
        &mut self,
        workspace: &str,
        name: Option<&str>,
        default_name: &str,
        session: &str,
        tab_id: Option<String>,
    ) -> R<(String, String)> {
        let label = name.unwrap_or(default_name);
        check_name(label)?;
        self.ws_mut(workspace)?;
        // Both ids or neither: a refusal leaves the model as it was.
        let new_ids = u64::from(tab_id.is_none()) + self.pane_ids_needed(session);
        self.ids_left(new_ids)?;
        let tab_id = match tab_id {
            Some(id) => id,
            None => self.id("t")?,
        };
        let pane_id = self.pane_id_for(session)?;
        self.panes.push(Pane {
            id: pane_id.clone(),
            session: session.into(),
            title: String::new(),
            title_override: None,
            agent_placement_title: None,
            objective: None,
            note: None,
            icon: None,
            cwd: None,
            saved_host: None,
            environment: None,
            selected: false,
        });
        let ws = self.ws_mut(workspace)?;
        let mut tab = Tab::blank(tab_id.clone(), label);
        tab.name_is_custom = name.is_some();
        tab.root = Some(Node::Pane {
            pane: pane_id.clone(),
        });
        tab.focus = Some(pane_id.clone());
        ws.tabs.push(tab);
        ws.active_tab = ws.tabs.len() - 1;
        Ok((tab_id, pane_id))
    }

    pub(crate) fn tab_of_pane(&mut self, pane: &str) -> R<&mut Tab> {
        for w in &mut self.workspaces {
            for t in &mut w.tabs {
                let in_tree = t.root.as_ref().is_some_and(|r| {
                    let mut v = vec![];
                    r.panes(&mut v);
                    v.iter().any(|p| p == pane)
                });
                if in_tree {
                    return Ok(t);
                }
            }
        }
        nf("pane", pane)
    }
}
