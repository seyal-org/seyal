//! Compose pane and tab moves without allocating a session.

use super::*;

impl Model {
    pub(crate) fn empty_move_tab(&mut self, workspace: &str, name: Option<&str>) -> R<String> {
        let title = name.unwrap_or("Terminal");
        check_name(title)?;
        self.ws_mut(workspace)?;
        let id = self.id("t")?;
        let mut tab = Tab::blank(id.clone(), title);
        tab.name_is_custom = name.is_some();
        self.ws_mut(workspace)?.tabs.push(tab);
        Ok(id)
    }

    /// Edge placement is a tiled operation. A docked target and the BSP view make the
    /// resulting left/right/top/bottom relation visible.
    pub(crate) fn prepare_edge_move(
        &mut self,
        tab: &str,
        target: &str,
        source: Option<&str>,
    ) -> R<()> {
        let tab = self.tab_mut(tab)?;
        tab.layout_mode = LayoutMode::Bsp;
        tab.previous_root = None;
        tab.zoomed = None;
        tab.zoomed_by = None;
        if tab
            .floating
            .as_ref()
            .is_some_and(|f| f.pane == target || source == Some(f.pane.as_str()))
        {
            tab.floating = None;
        }
        Ok(())
    }

    pub(crate) fn unzoom_move_target(&mut self, tab: &str) -> R<()> {
        let tab = self.tab_mut(tab)?;
        tab.zoomed = None;
        tab.zoomed_by = None;
        Ok(())
    }

    pub(crate) fn move_pane_beside(&mut self, pane: &str, target: &str, edge: &str) -> R<()> {
        let source = self.tab_of_pane(pane)?.id.clone();
        let destination = self.tab_of_pane(target)?.id.clone();
        if source == destination {
            return self.retile_pane(pane, target, edge);
        }
        {
            let tab = self.tab_of_pane(target)?;
            let moved = Node::Pane { pane: pane.into() };
            let root = tab
                .root
                .as_mut()
                .ok_or_else(|| LayoutError::NotFound(format!("no pane {target}")))?;
            root.insert_branch(target, &moved, edge)?;
            tab.set_focus(pane);
        }
        self.remove_moved_pane(&source, pane)?;
        Ok(())
    }

    pub(crate) fn merge_tab(
        &mut self,
        source: &str,
        destination: &str,
        beside: Option<(&str, &str)>,
    ) -> R<()> {
        if source == destination {
            return Err(LayoutError::Invalid(
                "a tab cannot be merged into itself".into(),
            ));
        }
        let source_tab = self.tab_ref(source)?;
        let root = source_tab
            .root
            .clone()
            .ok_or_else(|| LayoutError::Invalid("the source tab has no panes".into()))?;
        let focus = source_tab.focus.clone();
        let tab = self.tab_mut(destination)?;
        match (beside, &mut tab.root) {
            (Some((target, edge)), Some(existing)) => {
                existing.insert_branch(target, &root, edge)?
            }
            (Some((target, _)), None) => return nf("pane", target),
            (None, existing) => Node::append_branch(existing, root)?,
        }
        if let Some(pane) = focus {
            tab.set_focus(&pane);
        }
        self.tab_mut(source)?.root = None;
        self.close_tab(source)?;
        Ok(())
    }

    pub(crate) fn retain_move_view(&mut self, original: &Model, target: &str) {
        // Moving a tab can update both workspaces' active tabs. Restore their identities
        // where the previous tab still exists, and keep the source's fallback otherwise.
        self.active_workspace = original.active_workspace;
        for (before, after) in original.workspaces.iter().zip(&mut self.workspaces) {
            if let Some(tab) = before.tabs.get(before.active_tab)
                && let Some(index) = after.tabs.iter().position(|entry| entry.id == tab.id)
            {
                after.active_tab = index;
            }
        }
        if let (Ok(before), Ok(after)) = (original.tab_ref(target), self.tab_mut(target))
            && let Some(focus) = &before.focus
            && let Some(root) = &after.root
            && root.depth_of(focus).is_some()
        {
            after.focus.clone_from(&before.focus);
            after.focus_history.clone_from(&before.focus_history);
        }
    }
}
