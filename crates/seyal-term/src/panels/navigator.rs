//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, folder_name, opt, plain};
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
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct TerminalRow {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub focused: bool,
}

/// One order for drawing, clicking and keyboard navigation.
#[derive(Debug, PartialEq)]
pub(in crate::app) enum NavigatorRow {
    Workspace(WorkspaceRow),
    Pane(TerminalRow),
}

impl NavigatorRow {
    pub(in crate::app) fn target(&self) -> crate::app::accessibility::NavigationTarget {
        use crate::app::accessibility::NavigationTarget;
        match self {
            Self::Workspace(row) => NavigationTarget::Workspace(row.id.clone()),
            Self::Pane(row) => NavigationTarget::Pane(row.id.clone()),
        }
    }

    pub(in crate::app) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Workspace(a), Self::Workspace(b)) => a.id == b.id,
            (Self::Pane(a), Self::Pane(b)) => a.id == b.id,
            _ => false,
        }
    }
}

pub(in crate::app) fn navigator_rows(layout: &Value, panes: &[PaneRow]) -> Vec<NavigatorRow> {
    let model = &layout["model"];
    let layout_panes: HashMap<_, _> = model["panes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pane| Some((pane["id"].as_str()?, pane)))
        .collect();
    let live: HashMap<_, _> = panes
        .iter()
        .map(|pane| (pane.pane.as_str(), pane))
        .collect();
    let active_workspace = model["active_workspace"].as_u64().unwrap_or(0);
    let mut out = Vec::new();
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
        let expanded = workspace["collapsed"] != true;
        out.push(NavigatorRow::Workspace(WorkspaceRow {
            id: id.to_owned(),
            name: name.clone(),
            directory: opt(&workspace["cwd"], 256),
            active,
            expanded,
        }));
        if !expanded {
            continue;
        }
        let active_tab = workspace["active_tab"].as_u64().unwrap_or(0);
        for (index, tab) in workspace["tabs"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let selected = active && index as u64 == active_tab;
            let mut ids = Vec::new();
            tabstrip::collect(&tab["root"], &mut ids);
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
                }));
            }
        }
    }
    out
}
