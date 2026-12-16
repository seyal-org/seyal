//! Expanding and folding the sidebar tree from a click or a key.

use super::*;

/// Two clicks on one row closer together than this are a double click: the second does not
/// toggle again (winit does not expose the system interval).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    pub(super) fn toggle_workspace_disclosure(&mut self, index: usize) {
        if let Some(NavigatorRow::Workspace(workspace)) = self.panels.navigator.get(index) {
            let (id, collapse) = (workspace.id.clone(), workspace.expanded);
            self.panels.sidebar_sel = index;
            self.panels.focus = Some(PanelFocus::Sidebar);
            self.action(
                "workspace.collapse",
                json!({"workspace":id,"collapsed":collapse}),
            );
        }
    }

    pub(super) fn toggle_tab_disclosure(&mut self, index: usize) {
        if let Some(NavigatorRow::Tab(tab)) = self.panels.navigator.get(index) {
            let expand = !tab.expanded;
            self.panels.sidebar_sel = index;
            self.panels.focus = Some(PanelFocus::Sidebar);
            self.set_tab_disclosure(index, expand);
        }
    }

    pub(super) fn set_tab_disclosure(&mut self, index: usize, expanded: bool) {
        if self.panels.tree_depth != TreeDepth::Panes {
            return;
        }
        if let Some(NavigatorRow::Tab(tab)) = self.panels.navigator.get(index) {
            if tab.persistent_disclosure {
                let params =
                    json!({"workspace":tab.workspace, "tab":tab.id, "collapsed":!expanded});
                self.action("workspace.collapse", params);
            } else {
                // An older daemon would ignore the tab argument and fold the whole workspace.
                self.panels.tab_disclosure.insert(tab.id.clone(), expanded);
                self.refresh_navigator();
            }
        }
    }

    /// Records a click on a row body; true when it repeats the previous one within a double click.
    fn repeated_row_click(&mut self, id: &str) -> bool {
        let now = Instant::now();
        let repeat = self
            .last_row_click
            .as_ref()
            .is_some_and(|(at, last)| last == id && now.duration_since(*at) < DOUBLE_CLICK);
        self.last_row_click = Some((now, id.to_owned()));
        repeat
    }

    /// A click on the body of a workspace row selects it and opens it; clicking the workspace that
    /// is already selected folds it or opens it again.
    pub(super) fn click_workspace_row(&mut self, index: usize) {
        let Some(NavigatorRow::Workspace(workspace)) = self.panels.navigator.get(index) else {
            return;
        };
        let (id, was_active, expanded) =
            (workspace.id.clone(), workspace.active, workspace.expanded);
        let repeat = self.repeated_row_click(&id);
        self.activate_sidebar_row(index);
        // A row click hands the keyboard to the terminal pane it selects, expanded or not.
        self.panels.focus = None;
        if repeat || self.panels.tree_depth == TreeDepth::Workspaces {
            return;
        }
        let collapse = if was_active { expanded } else { false };
        if was_active || !expanded {
            self.action(
                "workspace.collapse",
                json!({"workspace":id,"collapsed":collapse}),
            );
        }
    }

    /// The same for a tab row that has panes beneath it.
    pub(super) fn click_tab_row(&mut self, index: usize) {
        let Some(NavigatorRow::Tab(tab)) = self.panels.navigator.get(index) else {
            return;
        };
        let (id, was_active, expanded) = (tab.id.clone(), tab.active, tab.expanded);
        let repeat = self.repeated_row_click(&id);
        self.activate_sidebar_row(index);
        self.panels.focus = None;
        if repeat || self.panels.tree_depth != TreeDepth::Panes || (!was_active && expanded) {
            return;
        }
        let index = self
            .panels
            .navigator
            .iter()
            .position(|row| matches!(row, NavigatorRow::Tab(t) if t.id == id))
            .unwrap_or(index);
        self.set_tab_disclosure(index, if was_active { !expanded } else { true });
    }
}
