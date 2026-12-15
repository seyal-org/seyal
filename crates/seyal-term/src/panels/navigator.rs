//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, opt, plain};
use crate::app::tabstrip::tab_title;
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub(in crate::app) struct WorkspaceRow {
    pub id: String,
    pub name: String,
    pub tabs: usize,
    pub active: bool,
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct TabRow {
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// One order for drawing, clicking and keyboard navigation.
#[derive(Debug, PartialEq)]
pub(in crate::app) enum NavigatorRow {
    Workspace(WorkspaceRow),
    Tab(TabRow),
    Pane(usize),
}

pub(in crate::app) fn navigator_rows(layout: &Value, panes: &[PaneRow]) -> Vec<NavigatorRow> {
    let model = &layout["model"];
    let layout_panes = model["panes"].as_array().map_or(&[][..], Vec::as_slice);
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
        let tabs = workspace["tabs"].as_array();
        let active = index as u64 == active_workspace;
        out.push(NavigatorRow::Workspace(WorkspaceRow {
            id: id.to_owned(),
            name: opt(&workspace["name"], 120).unwrap_or_else(|| "Workspace".into()),
            tabs: tabs.map_or(0, Vec::len),
            active,
        }));
        if !active {
            continue;
        }
        let active_tab = workspace["active_tab"].as_u64().unwrap_or(0);
        for (index, tab) in tabs.into_iter().flatten().enumerate() {
            let Some(id) = tab["id"].as_str() else {
                continue;
            };
            let active = index as u64 == active_tab;
            let focused = if active { tab["focus"].as_str() } else { None };
            out.push(NavigatorRow::Tab(TabRow {
                id: id.to_owned(),
                name: plain(&tab_title(tab, layout_panes, focused), 120),
                active,
            }));
            if active {
                out.extend(
                    panes
                        .iter()
                        .enumerate()
                        .filter(|(_, pane)| pane.tab == id)
                        .map(|(index, _)| NavigatorRow::Pane(index)),
                );
            }
        }
    }
    out
}
