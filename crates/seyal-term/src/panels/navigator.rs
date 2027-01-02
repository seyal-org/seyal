//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, StateMark, Status, opt, plain};
use crate::app::tabstrip;
use crate::app::window_tabs::{Slot, WindowTab, WindowTabs};
use serde_json::Value;
use std::collections::HashMap;

/// A workspace group header (`ui.sidebar_mode = workspaces`): every workspace is listed, with
/// its tabs nested under it while the group is open.
#[derive(Debug, PartialEq)]
pub(in crate::app) struct WorkspaceRow {
    pub id: String,
    pub name: String,
    /// Its position in the model, for the palette colour when it has no colour of its own.
    pub index: usize,
    /// Its own `#RRGGBB` colour, when set.
    pub color: Option<super::UiColor>,
    pub active: bool,
    /// Its tabs are listed under it.
    pub expanded: bool,
    pub tab_count: usize,
    /// Tabs whose verified status needs the person.
    pub waiting: usize,
    /// The most urgent verified status among its panes.
    pub status: Option<Status>,
    /// Its ⌥⌘N quick slot.
    pub quick_slot: Option<u8>,
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct TabRow {
    pub id: String,
    pub workspace: String,
    pub title: String,
    pub active: bool,
    pub expanded: bool,
    pub pane_count: usize,
    pub status: Option<Status>,
    pub state_mark: Option<StateMark>,
    pub has_projection: bool,
    /// A live pane of it runs an agent, whether or not the activity list names it.
    pub has_agent: bool,
    pub persistent_disclosure: bool,
    /// A tab of the window, not of Core's layout (`window_tabs`): no panes, no directory.
    pub window: bool,
    /// What a window tab says under its name (a review: the project and its files).
    pub detail: Option<String>,
    /// The tilde-abbreviated path of the tab's focused pane.
    pub directory: Option<String>,
    /// The foreground program of the tab's focused pane.
    pub process: Option<String>,
    /// What the tile stands for when that is not `process` (see `PaneRow::tile`).
    pub tile: Option<String>,
    /// The environment label the tab shows (CONN-004): a protected pane's first, else the
    /// focused pane's.
    pub environment: Option<crate::app::environment_tag::EnvTag>,
    /// The git branch of the tab's focused pane.
    pub branch: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum TreeDepth {
    /// The active workspace's tabs.
    Tabs,
    /// Those tabs, with the active tab's panes under it.
    #[default]
    Panes,
    /// Every workspace as a group header, its tabs nested under it.
    Workspaces,
}

impl TreeDepth {
    pub(in crate::app) fn parse(value: &str) -> Self {
        match value {
            "tabs" => Self::Tabs,
            "workspaces" => Self::Workspaces,
            _ => Self::Panes,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct TerminalRow {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub focused: bool,
    pub cwd: Option<String>,
    pub has_custom_title: bool,
    pub process: Option<String>,
    pub tile: Option<String>,
    pub status: Option<Status>,
}

/// One order for drawing, clicking and keyboard navigation.
impl TerminalRow {
    pub(in crate::app) fn label(&self, show_cwd: bool) -> &str {
        if show_cwd || self.has_custom_title {
            &self.title
        } else {
            "Terminal"
        }
    }
}

#[derive(Debug, PartialEq)]
pub(in crate::app) enum NavigatorRow {
    Workspace(WorkspaceRow),
    Tab(TabRow),
    Pane(TerminalRow),
}

impl NavigatorRow {
    pub(in crate::app) fn target(&self) -> crate::app::accessibility::NavigationTarget {
        use crate::app::accessibility::NavigationTarget;
        match self {
            Self::Workspace(row) => NavigationTarget::Workspace(row.id.clone()),
            Self::Tab(row) => NavigationTarget::Tab(row.id.clone()),
            Self::Pane(row) => NavigationTarget::Pane(row.id.clone()),
        }
    }

    pub(in crate::app) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Workspace(a), Self::Workspace(b)) => a.id == b.id,
            (Self::Tab(a), Self::Tab(b)) => a.id == b.id,
            (Self::Pane(a), Self::Pane(b)) => a.id == b.id,
            _ => false,
        }
    }
}

/// The sidebar's rows: the active workspace's tabs, and under the tabs that are open their
/// panes. Other workspaces are in the title-bar dropdown (`workspaces.rs`). At
/// [`TreeDepth::Workspaces`] every workspace is a group header with its tabs nested under it
/// (no panes); the group is open when it is active or was opened, and not folded
/// (`workspace.collapse`).
#[cfg(test)]
pub(in crate::app) fn navigator_rows(
    layout: &Value,
    panes: &[PaneRow],
    depth: TreeDepth,
    tab_disclosure: &mut HashMap<String, bool>,
) -> Vec<NavigatorRow> {
    navigator_rows_with(layout, panes, depth, tab_disclosure, &WindowTabs::default())
}

/// [`navigator_rows`] with the window's own tabs standing among the active workspace's.
pub(in crate::app) fn navigator_rows_with(
    layout: &Value,
    panes: &[PaneRow],
    depth: TreeDepth,
    tab_disclosure: &mut HashMap<String, bool>,
    windows: &WindowTabs,
) -> Vec<NavigatorRow> {
    let model = &layout["model"];
    let pane_values = model["panes"].as_array().map_or(&[][..], Vec::as_slice);
    let source = Source {
        layout_panes: pane_values
            .iter()
            .filter_map(|pane| Some((pane["id"].as_str()?, pane)))
            .collect(),
        live: panes
            .iter()
            .map(|pane| (pane.pane.as_str(), pane))
            .collect(),
        windows,
    };
    let active_workspace = model["active_workspace"].as_u64().unwrap_or(0) as usize;
    let workspaces = model["workspaces"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut out = Vec::new();
    let mut kept = HashMap::new();
    if depth == TreeDepth::Workspaces {
        for (index, workspace) in workspaces.iter().enumerate() {
            let Some(id) = workspace["id"].as_str() else {
                continue;
            };
            let active = index == active_workspace;
            let tabs = workspace["tabs"].as_array().map_or(&[][..], Vec::as_slice);
            let mut rows = Vec::new();
            source.tabs(
                workspace,
                active,
                depth,
                tab_disclosure,
                &mut kept,
                &mut rows,
            );
            let tab_statuses = || {
                rows.iter().filter_map(|row| match row {
                    NavigatorRow::Tab(tab) => tab.status.map(|status| (tab, status)),
                    _ => None,
                })
            };
            let expanded =
                workspace["collapsed"] != true && (active || workspace["disclosure_set"] == true);
            out.push(NavigatorRow::Workspace(WorkspaceRow {
                id: id.to_owned(),
                name: opt(&workspace["name"], 120)
                    .unwrap_or_else(|| crate::app::DEFAULT_WORKSPACE_NAME.into()),
                index,
                color: workspace["color"]
                    .as_str()
                    .and_then(crate::app::appearance::hex_color),
                active,
                expanded,
                tab_count: tabs.len(),
                waiting: tab_statuses()
                    .filter(|(_, status)| status.needs_you())
                    .count(),
                status: tab_statuses()
                    .max_by_key(|(tab, status)| {
                        tab.state_mark
                            .as_ref()
                            .map_or((false, status.priority()), StateMark::rank)
                    })
                    .map(|(_, status)| status),
                quick_slot: workspace["quick_slot"]
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .filter(|n| (1..=9).contains(n)),
            }));
            if expanded {
                out.extend(rows);
            }
        }
    } else if let Some(workspace) = workspaces.get(active_workspace) {
        source.tabs(workspace, true, depth, tab_disclosure, &mut kept, &mut out);
    }
    *tab_disclosure = kept;
    out
}

/// What the rows are projected from: the layout's panes and the live pane metadata.
struct Source<'a> {
    layout_panes: HashMap<&'a str, &'a Value>,
    live: HashMap<&'a str, &'a PaneRow>,
    /// The window's own tabs, listed among the active workspace's.
    windows: &'a WindowTabs,
}

impl Source<'_> {
    fn directory<'s>(&'s self, id: &str) -> Option<&'s str> {
        self.live
            .get(id)
            .and_then(|row| row.cwd.as_deref())
            .or_else(|| self.layout_panes.get(id)?.get("cwd")?.as_str())
    }

    /// The rows of one workspace's tabs, each followed by its panes when it is open.
    /// `active` is whether the workspace is the active one: only there is a tab selected.
    fn tabs(
        &self,
        workspace: &Value,
        active: bool,
        depth: TreeDepth,
        tab_disclosure: &HashMap<String, bool>,
        kept: &mut HashMap<String, bool>,
        out: &mut Vec<NavigatorRow>,
    ) {
        let windows = if active { self.windows } else { &NO_WINDOWS };
        let Some(id) = workspace["id"].as_str() else {
            return;
        };
        let name = opt(&workspace["name"], 120).unwrap_or_else(|| "Workspace".into());
        let active_tab = workspace["active_tab"].as_u64().unwrap_or(0) as usize;
        let tabs = workspace["tabs"].as_array().map_or(&[][..], Vec::as_slice);
        let live = &self.live;
        // A pane row is named by its folder alone; the tab row shows the whole path.
        let leaf_title = |path: &str| plain(&tabstrip::cwd_name(path), 256);
        let core_ids: Vec<String> = tabs
            .iter()
            .filter_map(|tab| tab["id"].as_str().map(str::to_owned))
            .collect();
        for slot in windows.merged(&core_ids) {
            let index = match slot {
                Slot::Window(at) => {
                    if let Some(window) = windows.tab_at(at) {
                        out.push(NavigatorRow::Tab(window_row(window, id, windows)));
                    }
                    continue;
                }
                Slot::Core(index) => index,
            };
            let tab = &tabs[index];
            let Some(tab_id) = tab["id"].as_str() else {
                continue;
            };
            let persistent_disclosure = tab.get("collapsed").is_some();
            let disclosed = if persistent_disclosure {
                tab["collapsed"].as_bool().map(|collapsed| !collapsed)
            } else {
                let disclosed = tab_disclosure.get(tab_id).copied();
                if let Some(disclosed) = disclosed {
                    kept.insert(tab_id.to_owned(), disclosed);
                }
                disclosed
            };
            let selected = active && index == active_tab && windows.front_id().is_none();
            let mut ids = Vec::new();
            tabstrip::collect(&tab["root"], &mut ids);
            // A tab with one pane has nothing to nest: no tree, no disclosure.
            let tab_expanded = depth == TreeDepth::Panes
                && ids.len() > 1
                && ids.iter().any(|id| {
                    live.get(id.as_str())
                        .is_none_or(|pane| pane.agent.is_none())
                })
                && disclosed.unwrap_or(selected);
            let agents = || ids.iter().filter_map(|id| live.get(id.as_str()));
            let status = agents()
                .filter_map(|row| row.agent_status().map(|status| (*row, status)))
                .max_by_key(|(row, status)| row.agent_rank(*status));
            let state_mark = status.and_then(|(row, _)| row.agent_mark().cloned());
            let has_projection =
                agents().any(|row| row.agent.as_ref().is_some_and(|agent| agent.has_projection));
            let lead = tab["focus"]
                .as_str()
                .filter(|focus| ids.iter().any(|id| id == focus))
                .or_else(|| ids.first().map(String::as_str));
            out.push(NavigatorRow::Tab(TabRow {
                id: tab_id.to_owned(),
                workspace: id.to_owned(),
                title: tabstrip::title_with_pane(
                    tab,
                    index,
                    lead.and_then(|id| {
                        tabstrip::naming_dir(
                            live.get(id).and_then(|pane| pane.project.as_deref()),
                            self.directory(id),
                        )
                    }),
                    lead.and_then(|id| live.get(id).copied()),
                ),
                active: selected,
                expanded: tab_expanded,
                pane_count: ids.len(),
                status: status.map(|(_, status)| status),
                state_mark,
                has_projection,
                has_agent: ids.iter().any(|id| {
                    live.get(id.as_str())
                        .is_some_and(|pane| pane.agent.is_some())
                }),
                persistent_disclosure,
                window: false,
                detail: None,
                directory: lead
                    .and_then(|id| self.directory(id))
                    .map(tabstrip::tilde_path),
                process: lead.and_then(|id| live.get(id)?.process.clone()),
                tile: lead.and_then(|id| live.get(id)?.tile.clone()),
                environment: ids
                    .iter()
                    .filter_map(|id| live.get(id.as_str())?.environment.clone())
                    .find(|tag| tag.protected)
                    .or_else(|| lead.and_then(|id| live.get(id)?.environment.clone())),
                branch: lead.and_then(|id| live.get(id)?.branch.clone()),
            }));
            if !tab_expanded {
                continue;
            }
            for id in ids {
                if live.get(id.as_str()).is_some_and(|row| row.agent.is_some()) {
                    continue;
                }
                let Some(pane) = self.layout_panes.get(id.as_str()) else {
                    continue;
                };
                let live = live.get(id.as_str()).copied();
                let cwd = self.directory(&id);
                let custom = opt(&pane["title_override"], 120);
                let has_custom_title = custom.is_some();
                let title = custom
                    .or_else(|| cwd.map(leaf_title))
                    .unwrap_or_else(|| "Terminal".into());
                let focused = selected && tab["focus"] == id;
                out.push(NavigatorRow::Pane(TerminalRow {
                    title,
                    workspace: name.clone(),
                    focused,
                    cwd: cwd.map(str::to_owned),
                    has_custom_title,
                    process: live.and_then(|row| row.process.clone()),
                    tile: live.and_then(|row| row.tile.clone()),
                    status: live.and_then(PaneRow::agent_status),
                    id,
                }));
            }
        }
    }
}

static NO_WINDOWS: WindowTabs = WindowTabs::none();

/// The row of a window tab: a name and nothing of a pane.
fn window_row(window: &WindowTab, workspace: &str, windows: &WindowTabs) -> TabRow {
    TabRow {
        id: window.kind.id(),
        workspace: workspace.to_owned(),
        title: windows.title_of(window),
        active: windows.front_id() == Some(window.kind.id().as_str()),
        expanded: false,
        pane_count: 0,
        status: None,
        state_mark: None,
        has_projection: false,
        has_agent: false,
        persistent_disclosure: false,
        window: true,
        detail: Some(window.detail.clone()).filter(|text| !text.is_empty()),
        directory: None,
        process: None,
        tile: window.kind.glyph().map(str::to_owned),
        environment: None,
        branch: None,
    }
}
