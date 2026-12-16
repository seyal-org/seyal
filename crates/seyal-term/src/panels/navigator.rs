//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, Status, opt, plain};
use crate::app::tabstrip;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub(in crate::app) struct WorkspaceRow {
    pub id: String,
    pub name: String,
    pub directory: Option<String>,
    pub active: bool,
    pub expanded: bool,
    pub index: usize,
    pub color: Option<super::UiColor>,
    pub tab_count: usize,
    pub active_tab: Option<String>,
    pub focused_pane: Option<String>,
    pub status: Option<Status>,
    /// One entry per distinct state among the workspace's panes, most urgent first; see
    /// [`dot_states`].
    pub states: Vec<Status>,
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
    pub persistent_disclosure: bool,
}

/// The states that earn a dot on a workspace row: needs you, failed, working, background work.
/// Approval and input count as needs you and running as working; background work is its own
/// muted dot that does not need you; idle and finished panes show nothing. Each appears once.
pub(in crate::app) fn dot_states(statuses: impl IntoIterator<Item = Status>) -> Vec<Status> {
    let present: Vec<Status> = statuses
        .into_iter()
        .filter_map(|status| match status {
            Status::AwaitingInput | Status::Approval => Some(Status::AwaitingInput),
            Status::Failed => Some(Status::Failed),
            Status::Working | Status::Running => Some(Status::Working),
            Status::Background(_) => Some(Status::Background(None)),
            _ => None,
        })
        .collect();
    [
        Status::AwaitingInput,
        Status::Failed,
        Status::Working,
        Status::Background(None),
    ]
    .into_iter()
    .filter(|status| present.contains(status))
    .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum TreeDepth {
    Workspaces,
    Tabs,
    #[default]
    Panes,
}

impl TreeDepth {
    pub(in crate::app) fn parse(value: &str) -> Self {
        match value {
            "workspaces" => Self::Workspaces,
            "tabs" => Self::Tabs,
            _ => Self::Panes,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct TerminalRow {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub workspace_index: usize,
    pub workspace_color: Option<super::UiColor>,
    pub focused: bool,
    pub cwd: Option<String>,
    pub has_custom_title: bool,
    pub process: Option<String>,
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

pub(in crate::app) fn navigator_rows(
    layout: &Value,
    panes: &[PaneRow],
    depth: TreeDepth,
    tab_disclosure: &mut HashMap<String, bool>,
) -> Vec<NavigatorRow> {
    let model = &layout["model"];
    let pane_values = model["panes"].as_array().map_or(&[][..], Vec::as_slice);
    let layout_panes: HashMap<_, _> = pane_values
        .iter()
        .filter_map(|pane| Some((pane["id"].as_str()?, pane)))
        .collect();
    let live: HashMap<_, _> = panes
        .iter()
        .map(|pane| (pane.pane.as_str(), pane))
        .collect();
    let mut workspace_states: HashMap<&str, Vec<Status>> = HashMap::new();
    for row in panes {
        if let Some(status) = row.agent_status() {
            workspace_states
                .entry(row.workspace.as_str())
                .or_default()
                .push(status);
        }
    }
    let mut workspace_statuses = HashMap::new();
    if depth == TreeDepth::Workspaces {
        for row in panes {
            if let Some(status) = row.agent_status() {
                let current = workspace_statuses
                    .entry(row.workspace.as_str())
                    .or_insert(status);
                if status.priority() > current.priority() {
                    *current = status;
                }
            }
        }
    }
    let active_workspace = model["active_workspace"].as_u64().unwrap_or(0);
    let mut out = Vec::new();
    let mut kept = HashMap::new();
    for (workspace_index, workspace) in model["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(id) = workspace["id"].as_str() else {
            continue;
        };
        let name = opt(&workspace["name"], 120).unwrap_or_else(|| "Workspace".into());
        let active = workspace_index as u64 == active_workspace;
        let workspace_color = workspace["color"]
            .as_str()
            .and_then(crate::app::appearance::hex_color);
        let active_tab = workspace["active_tab"].as_u64().unwrap_or(0) as usize;
        let tabs = workspace["tabs"].as_array().map_or(&[][..], Vec::as_slice);
        let expanded = depth != TreeDepth::Workspaces
            && workspace["collapsed"] != true
            && (active || workspace["disclosure_set"] == true);
        out.push(NavigatorRow::Workspace(WorkspaceRow {
            id: id.to_owned(),
            name: name.clone(),
            directory: opt(&workspace["cwd"], 256),
            active,
            expanded,
            index: workspace_index,
            color: workspace_color,
            tab_count: tabs.len(),
            focused_pane: tabs
                .get(active_tab)
                .and_then(|tab| tab["focus"].as_str())
                .map(str::to_owned),
            status: workspace_statuses.get(id).copied(),
            states: dot_states(workspace_states.get(id).into_iter().flatten().copied()),
            active_tab: tabs
                .get(active_tab)
                .and_then(|tab| tab["id"].as_str())
                .map(str::to_owned),
        }));
        for (index, tab) in tabs.iter().enumerate() {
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
            if !expanded {
                continue;
            }
            let selected = active && index == active_tab;
            let tab_expanded = depth == TreeDepth::Panes && disclosed.unwrap_or(selected);
            let mut ids = Vec::new();
            tabstrip::collect(&tab["root"], &mut ids);
            let directory = |id: &str| {
                live.get(id)
                    .and_then(|row| row.cwd.as_deref())
                    .or_else(|| layout_panes.get(id)?.get("cwd")?.as_str())
            };
            let status = ids
                .iter()
                .filter_map(|id| live.get(id.as_str())?.agent_status())
                .max_by_key(|status| status.priority());
            out.push(NavigatorRow::Tab(TabRow {
                id: tab_id.to_owned(),
                workspace: id.to_owned(),
                title: tabstrip::tab_title(tab, index),
                active: selected,
                expanded: tab_expanded,
                pane_count: ids.len(),
                status,
                persistent_disclosure,
            }));
            if !tab_expanded {
                continue;
            }
            for id in ids {
                let Some(pane) = layout_panes.get(id.as_str()) else {
                    continue;
                };
                let live = live.get(id.as_str()).copied();
                let cwd = directory(&id);
                let custom = opt(&pane["title_override"], 120);
                let has_custom_title = custom.is_some();
                let title = custom
                    .or_else(|| {
                        cwd.map(|path| {
                            if tabstrip::is_home_path(path) {
                                "Home".to_owned()
                            } else {
                                plain(&crate::app::display_cwd(path), 256)
                            }
                        })
                    })
                    .unwrap_or_else(|| "Terminal".into());
                let focused = selected && tab["focus"] == id;
                out.push(NavigatorRow::Pane(TerminalRow {
                    id,
                    title,
                    workspace: name.clone(),
                    workspace_index,
                    workspace_color,
                    focused,
                    cwd: cwd.map(str::to_owned),
                    has_custom_title,
                    process: live.and_then(|row| row.process.clone()),
                    status: live.and_then(PaneRow::agent_status),
                }));
            }
        }
    }
    *tab_disclosure = kept;
    out
}
