//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, Status, folder_name, opt, plain};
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
    pub tab_count: usize,
    pub active_tab: Option<String>,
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
    pub focused: bool,
    pub cwd: Option<String>,
    pub process: Option<String>,
    pub status: Option<Status>,
}

/// One order for drawing, clicking and keyboard navigation.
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
    let active_workspace = model["active_workspace"].as_u64().unwrap_or(0);
    let mut out = Vec::new();
    let mut kept = HashMap::new();
    for (index, workspace) in model["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(id) = workspace["id"].as_str() else {
            continue;
        };
        let name = opt(&workspace["name"], 120).unwrap_or_else(|| "Workspace".into());
        let active = index as u64 == active_workspace;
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
            index,
            tab_count: tabs.len(),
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
            let status = ids
                .iter()
                .filter_map(|id| live.get(id.as_str())?.status)
                .filter(|status| status.priority() > 0)
                .max_by_key(|status| status.priority());
            out.push(NavigatorRow::Tab(TabRow {
                id: tab_id.to_owned(),
                workspace: id.to_owned(),
                title: tabstrip::tab_title(tab, pane_values, tab["focus"].as_str()),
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
                let live = live.get(id.as_str());
                let cwd = live
                    .and_then(|row| row.cwd.as_deref())
                    .or_else(|| pane["cwd"].as_str());
                let home = cwd.is_some_and(tabstrip::is_home_path);
                let home_folder = cwd.filter(|_| home).map(folder_name);
                let specific = |s: &str| {
                    !(tabstrip::is_generic(s)
                        || home && (s == "~" || home_folder.as_deref() == Some(s)))
                };
                let title = opt(&pane["title_override"], 120)
                    .or_else(|| live.map(|row| &row.title).filter(|s| specific(s)).cloned())
                    .or_else(|| opt(&pane["title"], 120).filter(|s| *s != id && specific(s)))
                    .or_else(|| live.and_then(|row| row.process.clone()))
                    .or_else(|| {
                        cwd.filter(|_| !home)
                            .map(tabstrip::cwd_name)
                            .map(|s| plain(&s, 120))
                    })
                    .or_else(|| opt(&tab["name"], 120).filter(|s| !tabstrip::is_generic(s)))
                    .unwrap_or_else(|| if home { "Home" } else { "Terminal" }.into());
                let focused = selected && tab["focus"] == id;
                out.push(NavigatorRow::Pane(TerminalRow {
                    id,
                    title,
                    workspace: name.clone(),
                    focused,
                    cwd: cwd.map(str::to_owned),
                    process: live.and_then(|row| row.process.clone()),
                    status: live.and_then(|row| row.status),
                }));
            }
        }
    }
    *tab_disclosure = kept;
    out
}
