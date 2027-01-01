//! Pane and tab operations: split, close, focus, swap, retile, move and reorder.

use super::*;

impl Model {
    /// Splits `target`, binding the new pane to `session`. Returns the new pane id.
    pub fn split(&mut self, target: &str, dir: Dir, ratio: f32, session: &str) -> R<String> {
        if !(0.05..=0.95).contains(&ratio) {
            return Err(LayoutError::Invalid(
                "ratio must be within 0.05..0.95".into(),
            ));
        }
        let new = self.pane_id_for(session)?;
        let tab = self.tab_of_pane(target)?;
        // Refuse a split that would nest the tree too deeply: splitting `target` places the new
        // pane one level below it, and a tree past MAX_SPLIT_DEPTH makes `layout.get` exceed the
        // protocol's JSON depth limit and become unreadable.
        if let Some(depth) = tab.root.as_ref().and_then(|r| r.depth_of(target)) {
            Node::check_split_depth(depth)?;
        }
        let ok = tab
            .root
            .as_mut()
            .is_some_and(|r| r.split(target, dir, &new, ratio));
        if !ok {
            return Err(LayoutError::Invalid(format!(
                "pane {target} could not be split"
            )));
        }
        tab.set_focus(&new);
        tab.zoomed = None;
        tab.split_preselect = None;
        self.panes.push(Pane {
            id: new.clone(),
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
        Ok(new)
    }

    /// Closes a pane. Returns its session id so the caller can end it, and whether the tab is now empty.
    pub fn close_pane(&mut self, pane: &str) -> R<(String, bool)> {
        let session = self
            .panes
            .iter()
            .find(|p| p.id == pane)
            .map(|p| p.session.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let empty = {
            let tab = self.tab_of_pane(pane)?;
            tab.root = tab.root.take().and_then(|r| r.remove(pane));
            if tab.zoomed.as_deref() == Some(pane) {
                tab.zoomed = None;
            }
            if tab.floating.as_ref().is_some_and(|f| f.pane == pane) {
                tab.floating = None;
            }
            let mut left = vec![];
            if let Some(r) = &tab.root {
                r.panes(&mut left);
            }
            if tab.focus.as_deref() == Some(pane) {
                tab.focus = left.first().cloned();
            }
            let empty = left.is_empty();
            let keep: std::collections::HashSet<String> = left.into_iter().collect();
            tab.previous_root = tab.previous_root.as_ref().and_then(|r| r.retained(&keep));
            tab.focus_history.retain(|id| id != pane);
            empty
        };
        self.panes.retain(|p| p.id != pane);
        Ok((session, empty))
    }

    pub fn restore_closed_pane(
        &mut self,
        tab_id: &str,
        expected: &Tab,
        previous: Tab,
        pane: Pane,
    ) -> R<()> {
        if self.panes.iter().any(|p| p.id == pane.id) {
            return Err(LayoutError::Invalid("pane ID is already in use".into()));
        }
        let tab = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab_id)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab_id}")))?;
        if tab != expected {
            return Err(LayoutError::Invalid(
                "tab changed since the pane was closed".into(),
            ));
        }
        *tab = previous;
        self.panes.push(pane);
        Ok(())
    }

    pub fn focus(&mut self, pane: &str) -> R<()> {
        self.tab_of_pane(pane)?.set_focus(pane);
        Ok(())
    }

    /// Focuses the pane that had focus before the current one in the tab (alternate focus).
    pub fn focus_previous(&mut self, tab: &str) -> R<String> {
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        let mut live = Vec::new();
        if let Some(r) = &t.root {
            r.panes(&mut live);
        }
        while let Some(prev) = t.focus_history.pop() {
            if live.contains(&prev) && t.focus.as_deref() != Some(&prev) {
                t.set_focus(&prev);
                // set_focus recorded the pane we left; that is what makes this an alternation.
                return Ok(prev);
            }
        }
        Err(LayoutError::Invalid("no earlier focus in this tab".into()))
    }

    /// Records the shown tab in the back/forward history (call after any change of tab).
    pub fn remember_active_tab(&mut self) {
        let Some(id) = self
            .workspaces
            .get(self.active_workspace)
            .and_then(|w| w.tabs.get(w.active_tab))
            .map(|t| t.id.clone())
        else {
            return;
        };
        if self.tab_history.get(self.tab_cursor) == Some(&id) {
            return;
        }
        self.tab_history.truncate(self.tab_cursor + 1);
        self.tab_history.push(id);
        if self.tab_history.len() > TAB_HISTORY_MAX {
            self.tab_history.remove(0);
        }
        self.tab_cursor = self.tab_history.len() - 1;
    }

    /// Steps back (`delta < 0`) or forward through the tabs shown, skipping closed ones.
    pub fn tab_history_step(&mut self, delta: isize) -> R<String> {
        self.remember_active_tab();
        let exists = |m: &Self, id: &str| {
            m.workspaces
                .iter()
                .any(|w| w.tabs.iter().any(|t| t.id == id))
        };
        let mut cursor = self.tab_cursor as isize;
        loop {
            cursor += delta.signum();
            let Some(id) = usize::try_from(cursor)
                .ok()
                .and_then(|c| self.tab_history.get(c))
                .cloned()
            else {
                return Err(LayoutError::Invalid("no further tab in the history".into()));
            };
            if exists(self, &id) {
                self.tab_cursor = cursor as usize;
                self.activate_tab(&id)?;
                return Ok(id);
            }
        }
    }

    /// Shows the tab at a zero-based index of the active workspace, or its last tab.
    pub fn select_tab(&mut self, index: Option<usize>, last: bool) -> R<String> {
        let w = self
            .workspaces
            .get_mut(self.active_workspace)
            .ok_or_else(|| LayoutError::Invalid("no active workspace".into()))?;
        if w.tabs.is_empty() {
            return Err(LayoutError::Invalid("workspace has no tabs".into()));
        }
        let i = match (index, last) {
            (Some(_), true) => {
                return Err(LayoutError::Invalid("give index or last, not both".into()));
            }
            (None, true) => w.tabs.len() - 1,
            (Some(i), false) if i < w.tabs.len() => i,
            (Some(_), false) => return Err(LayoutError::Invalid("tab index out of range".into())),
            (None, false) => return Err(LayoutError::Invalid("give index or last".into())),
        };
        w.active_tab = i;
        Ok(w.tabs[i].id.clone())
    }

    pub fn zoom(&mut self, pane: &str, on: bool) -> R<()> {
        let t = self.tab_of_pane(pane)?;
        t.zoomed = on.then(|| pane.to_string());
        Ok(())
    }

    pub fn rename_tab(&mut self, id: &str, name: &str) -> R<()> {
        check_name(name)?;
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == id)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {id}")))?;
        t.name = name.into();
        t.name_is_custom = true;
        Ok(())
    }

    pub fn navigate_tab(&mut self, delta: isize) -> R<String> {
        let w = self
            .workspaces
            .get_mut(self.active_workspace)
            .ok_or_else(|| LayoutError::Invalid("no active workspace".into()))?;
        if w.tabs.is_empty() {
            return Err(LayoutError::Invalid("workspace has no tabs".into()));
        }
        w.active_tab = (w.active_tab as isize + delta).rem_euclid(w.tabs.len() as isize) as usize;
        Ok(w.tabs[w.active_tab].id.clone())
    }

    pub fn reorder_tab(&mut self, id: &str, to: usize) -> R<()> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| w.tabs.iter().any(|t| t.id == id))
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {id}")))?;
        if to >= w.tabs.len() {
            return Err(LayoutError::Invalid("tab index out of range".into()));
        }
        let Some(from) = w.tabs.iter().position(|t| t.id == id) else {
            return Err(LayoutError::NotFound(format!("no tab {id}")));
        };
        let t = w.tabs.remove(from);
        w.tabs.insert(to, t);
        w.active_tab = to;
        Ok(())
    }

    pub fn cycle_focus(&mut self, pane: &str, delta: isize, wrap: bool) -> R<String> {
        let t = self.tab_of_pane(pane)?;
        let mut ids = Vec::new();
        if let Some(zoomed) = &t.zoomed {
            ids.push(zoomed.clone());
        } else {
            if let Some(r) = &t.root {
                r.panes(&mut ids);
            }
        }
        if ids.is_empty() {
            return Err(LayoutError::Invalid("tab has no visible panes".into()));
        }
        let i = ids.iter().position(|p| p == pane).unwrap_or(0);
        let next = i as isize + delta;
        if !wrap && !(0..ids.len() as isize).contains(&next) {
            return Err(LayoutError::Invalid("pane focus reached the edge".into()));
        }
        let index = if wrap {
            next.rem_euclid(ids.len() as isize)
        } else {
            next
        } as usize;
        let id = ids[index].clone();
        t.set_focus(&id);
        Ok(id)
    }

    pub fn focus_directional(&mut self, pane: &str, direction: &str, wrap: bool) -> R<String> {
        let id = self.directional_target(pane, direction, wrap)?;
        self.focus(&id)?;
        Ok(id)
    }

    /// The pane next to `pane` in a direction (nearest by centre, nothing changes).
    pub fn directional_target(&self, pane: &str, direction: &str, wrap: bool) -> R<String> {
        if !matches!(direction, "left" | "right" | "up" | "down") {
            return Err(LayoutError::Invalid(
                "direction must be left, right, up or down".into(),
            ));
        }
        let tab_id = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut ids = Vec::new();
                    r.panes(&mut ids);
                    ids.iter().any(|id| id == pane)
                })
            })
            .map(|t| t.id.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no tiled pane {pane}")))?;
        let rects = self.tab_rects(&tab_id)?;
        let source = rects
            .iter()
            .find(|(id, _)| id == pane)
            .map(|(_, r)| r)
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let (sx, sy) = (source[0] + source[2] / 2., source[1] + source[3] / 2.);
        let mut candidates: Vec<(f32, String)> = rects
            .iter()
            .filter(|(id, _)| id != pane)
            .filter_map(|(id, r)| {
                let (x, y) = (r[0] + r[2] / 2., r[1] + r[3] / 2.);
                let (dx, dy) = (x - sx, y - sy);
                let primary = match direction {
                    "right" if dx > 0. => dx,
                    "left" if dx < 0. => -dx,
                    "down" if dy > 0. => dy,
                    "up" if dy < 0. => -dy,
                    _ => return None,
                };
                let secondary = if direction == "left" || direction == "right" {
                    dy.abs()
                } else {
                    dx.abs()
                };
                Some((primary + secondary * 2., id.clone()))
            })
            .collect();
        if candidates.is_empty() && wrap {
            candidates = rects
                .iter()
                .filter(|(id, _)| id != pane)
                .map(|(id, r)| {
                    let (x, y) = (r[0] + r[2] / 2., r[1] + r[3] / 2.);
                    let dx = (x - sx).abs();
                    let dy = (y - sy).abs();
                    let edge = match direction {
                        "right" => x,
                        "left" => 1. - x,
                        "down" => y,
                        "up" => 1. - y,
                        _ => f32::INFINITY,
                    };
                    (
                        edge + if direction == "left" || direction == "right" {
                            dy * 2.
                        } else {
                            dx * 2.
                        },
                        id.clone(),
                    )
                })
                .collect();
        }
        let id = candidates
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
            .ok_or_else(|| LayoutError::Invalid("no pane in that direction".into()))?;
        Ok(id)
    }

    pub fn balance(&mut self, tab: &str) -> R<()> {
        // Panes in one row (or column) share it equally: a split's share goes by how many panes
        // each side holds in the same direction, so three in a row are thirds, not 1/2, 1/4, 1/4.
        // A floating pane takes no share of the tiling (weight 0); a split it sits in keeps its
        // ratio, which is the share it gets back when the pane docks.
        fn weight(n: &Node, dir: Dir, float: Option<&str>) -> f32 {
            match n {
                Node::Split { dir: d, a, b, .. } if *d == dir => {
                    weight(a, dir, float) + weight(b, dir, float)
                }
                Node::Pane { pane } if Some(pane.as_str()) == float => 0.0,
                _ => 1.0,
            }
        }
        fn set(n: &mut Node, float: Option<&str>) {
            if let Node::Split { dir, ratio, a, b } = n {
                let (wa, wb) = (weight(a, *dir, float), weight(b, *dir, float));
                if wa > 0.0 && wb > 0.0 {
                    *ratio = wa / (wa + wb);
                }
                set(a, float);
                set(b, float);
            }
        }
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        let float = t.live_float().map(|f| f.pane.clone());
        if let Some(r) = &mut t.root {
            set(r, float.as_deref());
        }
        Ok(())
    }

    pub fn swap_panes(&mut self, a: &str, b: &str) -> R<()> {
        let ta = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut p = Vec::new();
                    r.panes(&mut p);
                    p.contains(&a.to_string())
                })
            })
            .map(|t| t.id.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {a}")))?;
        let tb = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut p = Vec::new();
                    r.panes(&mut p);
                    p.contains(&b.to_string())
                })
            })
            .map(|t| t.id.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {b}")))?;
        if ta != tb {
            return Err(LayoutError::Invalid(
                "pane swaps must stay within one tab".into(),
            ));
        }
        if a == b {
            return Ok(());
        }
        fn swap(n: &mut Node, a: &str, b: &str) {
            match n {
                Node::Pane { pane } if pane == a => *pane = b.into(),
                Node::Pane { pane } if pane == b => *pane = a.into(),
                Node::Split { a: x, b: y, .. } => {
                    swap(x, a, b);
                    swap(y, a, b);
                }
                _ => {}
            }
        }
        for w in &mut self.workspaces {
            for t in &mut w.tabs {
                if let Some(n) = &mut t.root {
                    swap(n, a, b);
                }
            }
        }
        Ok(())
    }

    /// Retile an existing pane beside a target, preserving both process identities.
    pub fn retile_pane(&mut self, pane: &str, target: &str, edge: &str) -> R<()> {
        if pane == target {
            return Ok(());
        }
        let (source_tab, target_tab) = (
            self.tab_of_pane(pane)?.id.clone(),
            self.tab_of_pane(target)?.id.clone(),
        );
        if source_tab != target_tab {
            return Err(LayoutError::Invalid(
                "pane edge drops must stay within one tab".into(),
            ));
        }
        let (dir, before) = match edge {
            "left" => (Dir::Right, true),
            "right" => (Dir::Right, false),
            "top" => (Dir::Down, true),
            "bottom" => (Dir::Down, false),
            _ => {
                return Err(LayoutError::Invalid(
                    "edge must be left, right, top or bottom".into(),
                ));
            }
        };
        let tab = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == source_tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {source_tab}")))?;
        let original = tab
            .root
            .as_ref()
            .ok_or_else(|| LayoutError::Invalid("tab has no tiled panes".into()))?;
        let Some(mut remaining) = original.clone().remove(pane) else {
            return Err(LayoutError::Invalid("cannot move the only pane".into()));
        };
        let target_depth = remaining
            .depth_of(target)
            .ok_or_else(|| LayoutError::NotFound(format!("no target pane {target}")))?;
        Node::check_split_depth(target_depth)?;
        if !remaining.insert_edge(target, pane, dir, before) {
            return Err(LayoutError::NotFound(format!("no target pane {target}")));
        }
        tab.root = Some(remaining);
        Ok(())
    }

    pub fn set_title(&mut self, pane: &str, title: Option<String>) -> R<()> {
        self.set_title_with_provenance(pane, title, None)
    }

    pub(crate) fn set_title_with_provenance(
        &mut self,
        pane: &str,
        title: Option<String>,
        placement_title: Option<super::AgentPlacementTitle>,
    ) -> R<()> {
        if title
            .as_deref()
            .is_some_and(|t| t.len() > MAX_TITLE || t.chars().any(char::is_control))
        {
            return Err(LayoutError::Invalid(format!(
                "title is at most {MAX_TITLE} bytes without control characters"
            )));
        }
        self.tab_of_pane(pane)?;
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == pane) {
            p.title_override = title;
            p.agent_placement_title = placement_title;
        }
        Ok(())
    }

    pub fn set_objective(&mut self, pane: &str, objective: Option<String>) -> R<()> {
        if objective.as_deref().is_some_and(|text| {
            text.trim().is_empty()
                || text.len() > MAX_OBJECTIVE
                || text.chars().any(unsafe_objective_char)
        }) {
            return Err(LayoutError::Invalid(format!(
                "objective is 1..={MAX_OBJECTIVE} bytes without control characters (newlines and tabs are allowed)"
            )));
        }
        self.tab_of_pane(pane)?;
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == pane) {
            p.objective = objective;
        }
        Ok(())
    }

    pub fn set_selected(&mut self, pane: &str, on: bool) -> R<()> {
        self.tab_of_pane(pane)?;
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == pane) {
            p.selected = on;
        }
        Ok(())
    }

    /// The tab `set_tab_broadcast` would change, and the panes (id, session) it would make
    /// receive the same typing (empty when it would turn broadcast off). Changes nothing.
    pub fn tab_broadcast_preview(
        &self,
        tab: Option<&str>,
        on: Option<bool>,
    ) -> R<(String, Vec<(String, String)>)> {
        let mut probe = self.clone();
        let (tab_id, now_on) = probe.set_tab_broadcast(tab, on)?;
        let panes = if now_on {
            probe.tab_selected_panes(&tab_id)
        } else {
            Vec::new()
        };
        Ok((tab_id, panes))
    }

    /// The selected panes (id, session) of a tab.
    pub fn tab_selected_panes(&self, tab: &str) -> Vec<(String, String)> {
        let mut ids = Vec::new();
        if let Some(root) = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| t.id == tab)
            .and_then(|t| t.root.as_ref())
        {
            root.panes(&mut ids);
        }
        self.panes
            .iter()
            .filter(|p| p.selected && ids.contains(&p.id))
            .map(|p| (p.id.clone(), p.session.clone()))
            .collect()
    }

    /// Turns broadcast on or off for every pane of a tab (the shown tab when `tab` is `None`);
    /// `on: None` flips it. Returns the tab and whether broadcast is now on. Membership is the
    /// same `selected` flag `pane.multifocus` sets, so broadcast text and typing share it.
    pub fn set_tab_broadcast(&mut self, tab: Option<&str>, on: Option<bool>) -> R<(String, bool)> {
        let t = match tab {
            Some(id) => self
                .workspaces
                .iter()
                .flat_map(|w| &w.tabs)
                .find(|t| t.id == id)
                .ok_or_else(|| LayoutError::NotFound(format!("no tab {id}")))?,
            None => self
                .workspaces
                .get(self.active_workspace)
                .and_then(|w| w.tabs.get(w.active_tab))
                .ok_or_else(|| LayoutError::Invalid("no active tab".into()))?,
        };
        let mut ids = Vec::new();
        if let Some(r) = &t.root {
            r.panes(&mut ids);
        }
        let tab_id = t.id.clone();
        let all = !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.panes.iter().any(|p| &p.id == id && p.selected));
        let want = on.unwrap_or(!all);
        for p in &mut self.panes {
            if ids.contains(&p.id) {
                p.selected = want;
            }
        }
        Ok((tab_id, want && ids.len() > 1))
    }

    pub fn toggle_workspace(&mut self, id: &str, collapsed: bool) -> R<()> {
        let workspace = self.ws_mut(id)?;
        workspace.collapsed = collapsed;
        workspace.disclosure_set = true;
        Ok(())
    }

    pub fn set_slot(&mut self, slot: u8, workspace: &str) -> R<()> {
        if !(1..=9).contains(&slot) {
            return Err(LayoutError::Invalid("quick slot must be 1..=9".into()));
        }
        if !self.workspaces.iter().any(|w| w.id == workspace) {
            return nf("workspace", workspace);
        }
        for w in &mut self.workspaces {
            if w.quick_slot == Some(slot) {
                w.quick_slot = None;
            }
        }
        self.ws_mut(workspace)?.quick_slot = Some(slot);
        Ok(())
    }

    /// Gives the workspace the lowest quick slot (1 to 9) nobody holds. An explicit slot, or no
    /// free slot, leaves it as it is.
    pub fn assign_free_slot(&mut self, workspace: &str) -> R<Option<u8>> {
        let taken: Vec<u8> = self
            .workspaces
            .iter()
            .filter_map(|w| w.quick_slot)
            .collect();
        let ws = self.ws_mut(workspace)?;
        if ws.quick_slot.is_some() {
            return Ok(ws.quick_slot);
        }
        ws.quick_slot = (1..=9).find(|n| !taken.contains(n));
        Ok(ws.quick_slot)
    }

    /// A workspace for the slot, made (and named `slot N`) if none is assigned. True if made.
    pub fn slot_workspace_or_create(&mut self, slot: u8) -> R<(String, bool)> {
        match self.activate_slot(slot) {
            Ok(id) => Ok((id, false)),
            Err(LayoutError::NotFound(_)) => {
                let id = self.create_workspace(&format!("slot {slot}"))?;
                self.set_slot(slot, &id)?;
                Ok((id, true))
            }
            Err(e) => Err(e),
        }
    }

    pub fn activate_slot(&mut self, slot: u8) -> R<String> {
        if !(1..=9).contains(&slot) {
            return Err(LayoutError::Invalid("quick slot must be 1..=9".into()));
        }
        let id = self
            .workspaces
            .iter()
            .find(|w| w.quick_slot == Some(slot))
            .map(|w| w.id.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace in quick slot {slot}")))?;
        self.activate_workspace(&id)?;
        Ok(id)
    }

    pub fn rename_session(&mut self, session: &str, name: &str) -> R<()> {
        if name.trim().is_empty() || name.len() > 128 || name.contains('\0') {
            return Err(LayoutError::Invalid(
                "session name must be 1..=128 bytes without NUL".into(),
            ));
        }
        self.session_names.insert(session.into(), name.into());
        Ok(())
    }

    pub fn move_tab(&mut self, tab_id: &str, workspace_id: &str) -> R<()> {
        let (from, index) = self
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(wi, w)| {
                w.tabs
                    .iter()
                    .position(|t| t.id == tab_id)
                    .map(|ti| (wi, ti))
            })
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab_id}")))?;
        let to = self
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
            .ok_or_else(|| LayoutError::NotFound(format!("no workspace {workspace_id}")))?;
        if from == to {
            return Ok(());
        }
        let from_active = self.workspaces[from]
            .tabs
            .get(self.workspaces[from].active_tab)
            .map(|t| t.id.clone());
        let mut tab = self.workspaces[from].tabs.remove(index);
        // Re-resolve the source workspace's active tab by identity, so moving a tab from before it
        // does not shift its focus to a different tab.
        let fw = &mut self.workspaces[from];
        fw.active_tab = from_active
            .filter(|aid| aid != tab_id)
            .and_then(|aid| fw.tabs.iter().position(|t| t.id == aid))
            .unwrap_or_else(|| fw.active_tab.min(fw.tabs.len().saturating_sub(1)));
        tab.name = tab.name.clone();
        self.workspaces[to].tabs.push(tab);
        self.workspaces[to].active_tab = self.workspaces[to].tabs.len() - 1;
        self.active_workspace = to;
        Ok(())
    }

    pub fn move_pane(&mut self, pane: &str, target_tab: &str) -> R<()> {
        let (swi, sti) = self
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(wi, w)| {
                w.tabs
                    .iter()
                    .position(|t| {
                        t.root.as_ref().is_some_and(|r| {
                            let mut ids = Vec::new();
                            r.panes(&mut ids);
                            ids.iter().any(|id| id == pane)
                        })
                    })
                    .map(|ti| (wi, ti))
            })
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let (dwi, dti) = self
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(wi, w)| {
                w.tabs
                    .iter()
                    .position(|t| t.id == target_tab)
                    .map(|ti| (wi, ti))
            })
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {target_tab}")))?;
        if (swi, sti) == (dwi, dti) {
            return Err(LayoutError::Invalid(
                "pane is already in the destination tab".into(),
            ));
        }
        let destination = &mut self.workspaces[dwi].tabs[dti];
        Node::append(&mut destination.root, pane.into())?;
        destination.focus = Some(pane.into());
        {
            let t = &mut self.workspaces[swi].tabs[sti];
            t.root = t.root.take().and_then(|r| r.remove(pane));
            let mut remain = Vec::new();
            if let Some(r) = &t.root {
                r.panes(&mut remain);
            }
            if t.focus.as_deref() == Some(pane) {
                t.focus = remain.first().cloned();
            }
            if t.zoomed.as_deref() == Some(pane) {
                t.zoomed = None;
            }
            if t.floating.as_ref().is_some_and(|f| f.pane == pane) {
                t.floating = None;
            }
            let keep = remain.into_iter().collect();
            t.previous_root = t.previous_root.as_ref().and_then(|r| r.retained(&keep));
        }
        Ok(())
    }

    /// Moves a pane out of its tab into a new tab of the same workspace, keeping its session
    /// running. A pane that is alone in its tab has nowhere to be moved out of.
    pub fn break_out_pane(&mut self, pane: &str, name: &str) -> R<String> {
        self.break_out_pane_with_name(pane, Some(name))
    }

    pub(crate) fn break_out_pane_with_name(&mut self, pane: &str, name: Option<&str>) -> R<String> {
        let title = name.unwrap_or("Terminal");
        check_name(title)?;
        let wi = self
            .workspaces
            .iter()
            .position(|w| {
                w.tabs.iter().any(|t| {
                    t.root.as_ref().is_some_and(|r| {
                        let mut ids = Vec::new();
                        r.panes(&mut ids);
                        ids.iter().any(|id| id == pane)
                    })
                })
            })
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let alone = {
            let tab = self.tab_of_pane(pane)?;
            let mut ids = Vec::new();
            if let Some(r) = &tab.root {
                r.panes(&mut ids);
            }
            ids.len() < 2
        };
        if alone {
            return Err(LayoutError::Invalid("pane is alone in its tab".into()));
        }
        let id = self.id("t")?;
        let ws = &mut self.workspaces[wi];
        let mut tab = Tab::blank(id.clone(), title);
        tab.name_is_custom = name.is_some();
        ws.tabs.push(tab);
        let index = ws.tabs.len() - 1;
        if let Err(e) = self.move_pane(pane, &id) {
            self.workspaces[wi].tabs.pop();
            return Err(e);
        }
        self.workspaces[wi].active_tab = index;
        Ok(id)
    }

    pub fn reorder_pane(&mut self, pane: &str, to: usize) -> R<()> {
        let tab = self.tab_of_pane(pane)?;
        let mut ids = Vec::new();
        if let Some(root) = &tab.root {
            root.panes(&mut ids);
        }
        let from = ids
            .iter()
            .position(|id| id == pane)
            .ok_or_else(|| LayoutError::NotFound(format!("no tiled pane {pane}")))?;
        if to >= ids.len() {
            return Err(LayoutError::Invalid("pane index out of range".into()));
        }
        if from == to {
            return Ok(());
        }
        let id = ids.remove(from);
        ids.insert(to, id);
        let focused = tab.focus.clone();
        fn assign(node: &mut Node, ids: &mut std::slice::Iter<'_, String>) -> bool {
            match node {
                Node::Pane { pane } => {
                    if let Some(next) = ids.next() {
                        *pane = next.clone();
                        true
                    } else {
                        false
                    }
                }
                Node::Split { a, b, .. } => assign(a, ids) && assign(b, ids),
            }
        }
        if let Some(root) = &mut tab.root
            && !assign(root, &mut ids.iter())
        {
            return Err(LayoutError::Invalid(
                "pane topology changed during reorder".into(),
            ));
        }
        tab.focus = focused;
        Ok(())
    }
}
