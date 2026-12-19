//! Workspace navigation is a projection of Core's layout and pane metadata.

use super::{PaneRow, Status, opt, plain};
use crate::app::tabstrip;
use serde_json::Value;
use std::collections::HashMap;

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
    /// The tilde-abbreviated path of the tab's focused pane.
    pub directory: Option<String>,
    /// The foreground program of the tab's focused pane.
    pub process: Option<String>,
    /// What the tile stands for when that is not `process` (see `PaneRow::tile`).
    pub tile: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum TreeDepth {
    /// Tabs only.
    Tabs,
    #[default]
    Panes,
}

impl TreeDepth {
    pub(in crate::app) fn parse(value: &str) -> Self {
        match value {
            // "workspaces" is the older name of the same depth: workspaces now live in the
            // title-bar dropdown, so the sidebar has nothing above tabs to show.
            "workspaces" | "tabs" => Self::Tabs,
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
    Tab(TabRow),
    Pane(TerminalRow),
}

impl NavigatorRow {
    pub(in crate::app) fn target(&self) -> crate::app::accessibility::NavigationTarget {
        use crate::app::accessibility::NavigationTarget;
        match self {
            Self::Tab(row) => NavigationTarget::Tab(row.id.clone()),
            Self::Pane(row) => NavigationTarget::Pane(row.id.clone()),
        }
    }

    pub(in crate::app) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tab(a), Self::Tab(b)) => a.id == b.id,
            (Self::Pane(a), Self::Pane(b)) => a.id == b.id,
            _ => false,
        }
    }
}

/// The sidebar's rows: the active workspace's tabs, and under the tabs that are open their
/// panes. Other workspaces are in the title-bar dropdown (`workspaces.rs`).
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
    let active_workspace = model["active_workspace"].as_u64().unwrap_or(0) as usize;
    let mut out = Vec::new();
    let mut kept = HashMap::new();
    let Some(workspace) = model["workspaces"]
        .as_array()
        .and_then(|workspaces| workspaces.get(active_workspace))
    else {
        *tab_disclosure = kept;
        return out;
    };
    let Some(id) = workspace["id"].as_str() else {
        *tab_disclosure = kept;
        return out;
    };
    let name = opt(&workspace["name"], 120).unwrap_or_else(|| "Workspace".into());
    let active_tab = workspace["active_tab"].as_u64().unwrap_or(0) as usize;
    let tabs = workspace["tabs"].as_array().map_or(&[][..], Vec::as_slice);
    let directory = |id: &str| {
        live.get(id)
            .and_then(|row| row.cwd.as_deref())
            .or_else(|| layout_panes.get(id)?.get("cwd")?.as_str())
    };
    // A pane row is named by its folder alone; the tab row shows the whole path.
    let leaf_title = |path: &str| plain(&tabstrip::cwd_name(path), 256);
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
        let selected = index == active_tab;
        let mut ids = Vec::new();
        tabstrip::collect(&tab["root"], &mut ids);
        // A tab with one pane has nothing to nest: no tree, no disclosure.
        let tab_expanded =
            depth == TreeDepth::Panes && ids.len() > 1 && disclosed.unwrap_or(selected);
        let status = ids
            .iter()
            .filter_map(|id| live.get(id.as_str())?.agent_status())
            .max_by_key(|status| status.priority());
        let lead = tab["focus"]
            .as_str()
            .filter(|focus| ids.iter().any(|id| id == focus))
            .or_else(|| ids.first().map(String::as_str));
        out.push(NavigatorRow::Tab(TabRow {
            id: tab_id.to_owned(),
            workspace: id.to_owned(),
            title: tabstrip::tab_title_in(
                tab,
                index,
                lead.and_then(|id| {
                    tabstrip::naming_dir(live.get(id)?.project.as_deref(), directory(id))
                }),
            ),
            active: selected,
            expanded: tab_expanded,
            pane_count: ids.len(),
            status,
            persistent_disclosure,
            directory: lead.and_then(directory).map(tabstrip::tilde_path),
            process: lead.and_then(|id| live.get(id)?.process.clone()),
            tile: lead.and_then(|id| live.get(id)?.tile.clone()),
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
                .or_else(|| cwd.map(leaf_title))
                .unwrap_or_else(|| "Terminal".into());
            let focused = selected && tab["focus"] == id;
            out.push(NavigatorRow::Pane(TerminalRow {
                id,
                title,
                workspace: name.clone(),
                focused,
                cwd: cwd.map(str::to_owned),
                has_custom_title,
                process: live.and_then(|row| row.process.clone()),
                tile: live.and_then(|row| row.tile.clone()),
                status: live.and_then(PaneRow::agent_status),
            }));
        }
    }
    *tab_disclosure = kept;
    out
}
