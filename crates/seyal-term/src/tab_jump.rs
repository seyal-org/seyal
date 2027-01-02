//! Every tab of every workspace as one list: what the tab-overflow dropdown and the palette's
//! jump rows show (name, `workspace`, `~/path · program`, status). A projection of Core's layout
//! and the pane metadata the sidebar already reads; nothing here owns state, and activating a tab
//! is the existing `tab.activate` action.

use super::appearance::Status;
use super::{App, tabstrip};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TabEntry {
    pub id: String,
    pub workspace_id: String,
    pub workspace: String,
    /// The tab is in the workspace the window shows.
    pub in_active_workspace: bool,
    /// The tab's position in its workspace (its ⌘N is `index + 1` while it is in the active one).
    pub index: usize,
    pub title: String,
    /// The tilde-abbreviated working directory of the tab's focused pane.
    pub directory: Option<String>,
    /// The foreground program of that pane, as the manifest names it.
    pub process: Option<String>,
    pub status: Option<Status>,
}

impl TabEntry {
    /// `~/path · program`: the second line of an overflow row.
    pub(super) fn detail(&self) -> String {
        match (self.directory.as_deref(), self.program().as_deref()) {
            (Some(path), Some(program)) => format!("{path} \u{b7} {program}"),
            (Some(text), None) => text.to_owned(),
            (None, Some(program)) => program.to_owned(),
            (None, None) => String::new(),
        }
    }

    /// `workspace · ~/path`: the subtitle of a palette jump row.
    pub(super) fn located(&self) -> String {
        match self.directory.as_deref() {
            Some(path) => format!("{} \u{b7} {path}", self.workspace),
            None => self.workspace.clone(),
        }
    }

    /// The program's bare name, unless it only repeats the tab's own name.
    pub(super) fn program(&self) -> Option<String> {
        self.process
            .as_deref()
            .map(super::process_tile::program_name)
            .filter(|program| !program.is_empty() && !self.title.eq_ignore_ascii_case(program))
    }

    /// The key that switches to this tab: ⌘1–⌘9 count the tabs of the active workspace only.
    pub(super) fn quick_slot(&self) -> Option<usize> {
        (self.in_active_workspace && self.index < 9).then_some(self.index + 1)
    }

    /// Whether `query` (lower case) is in the tab's name, workspace, path or program.
    pub(super) fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [
                Some(self.title.as_str()),
                Some(self.workspace.as_str()),
                self.directory.as_deref(),
                self.process.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|text| crate::app::form::fold(text).contains(query))
    }
}

/// The pane a tab is read from: its focused pane, else its first.
fn lead_pane<'a>(tab: &'a serde_json::Value, leaves: &'a [String]) -> Option<&'a str> {
    tab["focus"]
        .as_str()
        .filter(|focus| leaves.iter().any(|leaf| leaf == focus))
        .or_else(|| leaves.first().map(String::as_str))
}

/// The tilde-abbreviated working directory of the tab's focused pane.
pub(super) fn directory_of(app: &App, tab: &serde_json::Value) -> Option<String> {
    let mut leaves = Vec::new();
    tabstrip::collect(&tab["root"], &mut leaves);
    let lead = lead_pane(tab, &leaves)?;
    app.panels
        .pane_metadata(lead)
        .and_then(|row| row.cwd.as_deref())
        .or_else(|| {
            app.last_layout["model"]["panes"]
                .as_array()?
                .iter()
                .find(|pane| pane["id"] == lead)?["cwd"]
                .as_str()
        })
        .map(tabstrip::tilde_path)
}

/// The folder an unrenamed tab is named after: the project of its focused pane (the nearest
/// ancestor with a project marker, found by Core) when there is one, else the folder the pane
/// is in.
fn naming_dir_of(app: &App, tab: &serde_json::Value) -> Option<String> {
    let mut leaves = Vec::new();
    tabstrip::collect(&tab["root"], &mut leaves);
    let lead = lead_pane(tab, &leaves)?;
    let row = app.panels.pane_metadata(lead);
    let cwd = row.and_then(|row| row.cwd.as_deref()).or_else(|| {
        app.last_layout["model"]["panes"]
            .as_array()?
            .iter()
            .find(|pane| pane["id"] == lead)?["cwd"]
            .as_str()
    });
    tabstrip::naming_dir(row.and_then(|row| row.project.as_deref()), cwd).map(str::to_owned)
}

/// The title a tab shows everywhere: its name, or for a tab nobody renamed its project (else
/// its focused pane's folder).
pub(super) fn title_of(app: &App, tab: &serde_json::Value, index: usize) -> String {
    let mut leaves = Vec::new();
    tabstrip::collect(&tab["root"], &mut leaves);
    let lead = lead_pane(tab, &leaves).and_then(|pane| app.panels.pane_metadata(pane));
    tabstrip::title_with_pane(tab, index, naming_dir_of(app, tab).as_deref(), lead)
}

/// The tabs of the active workspace, or of every workspace with `all`, in layout order.
pub(super) fn tabs(app: &App, all: bool) -> Vec<TabEntry> {
    let model = &app.last_layout["model"];
    let active = model["active_workspace"].as_u64().unwrap_or(0) as usize;
    let mut out = Vec::new();
    for (slot, workspace) in model["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if !all && slot != active {
            continue;
        }
        let workspace_id = workspace["id"].as_str().unwrap_or_default();
        let workspace_name = workspace["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .map_or_else(
                || super::DEFAULT_WORKSPACE_NAME.to_owned(),
                |name| super::panels::plain(name, 60),
            );
        // The active workspace's list has the window's own tabs among Core's.
        let listed: Vec<serde_json::Value> = if slot == active {
            app.shown_tabs()
        } else {
            workspace["tabs"].as_array().cloned().unwrap_or_default()
        };
        for (index, tab) in listed.iter().enumerate() {
            let Some(id) = tab["id"].as_str() else {
                continue;
            };
            let directory = directory_of(app, tab);
            let window = tab["window"] == true;
            out.push(TabEntry {
                id: id.to_owned(),
                workspace_id: workspace_id.to_owned(),
                workspace: workspace_name.clone(),
                in_active_workspace: slot == active,
                index,
                title: super::panels::plain(&title_of(app, tab, index), 60),
                directory,
                process: app.panels.tab_process(id).map(str::to_owned),
                status: app.panels.tab_status(id).filter(|_| !window),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> TabEntry {
        TabEntry {
            id: "t1".into(),
            workspace_id: "w1".into(),
            workspace: "seyal".into(),
            in_active_workspace: true,
            index: 1,
            title: "bench".into(),
            directory: Some("~/code/seyal/bench".into()),
            process: Some("/usr/bin/hyperfine".into()),
            status: None,
        }
    }

    #[test]
    fn the_second_line_is_the_path_then_the_program() {
        let tab = entry();
        assert_eq!(tab.detail(), "~/code/seyal/bench \u{b7} hyperfine");
        assert_eq!(tab.located(), "seyal \u{b7} ~/code/seyal/bench");
        let mut bare = entry();
        bare.process = None;
        assert_eq!(bare.detail(), "~/code/seyal/bench");
        bare.directory = None;
        assert_eq!(bare.detail(), "");
    }

    #[test]
    fn a_program_named_like_the_tab_is_not_repeated() {
        let mut tab = entry();
        tab.title = "hyperfine".into();
        assert_eq!(tab.program(), None);
    }

    #[test]
    fn a_quick_slot_exists_only_in_the_active_workspace_up_to_nine() {
        let mut tab = entry();
        assert_eq!(tab.quick_slot(), Some(2));
        tab.index = 9;
        assert_eq!(tab.quick_slot(), None);
        tab.index = 0;
        tab.in_active_workspace = false;
        assert_eq!(tab.quick_slot(), None);
    }

    #[test]
    fn a_query_matches_name_workspace_path_and_program() {
        let tab = entry();
        for hit in ["bench", "seyal", "code/seyal", "hyper", ""] {
            assert!(tab.matches(hit), "{hit}");
        }
        assert!(!tab.matches("nothing"));
    }
}
