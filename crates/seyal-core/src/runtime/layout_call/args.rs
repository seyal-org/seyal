//! Parameter shapes of the layout actions.

use crate::layout::Dir;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(super) struct Ws {
    pub(super) workspace: String,
    #[serde(default)]
    pub(super) confirm: bool,
    #[serde(default)]
    pub(super) keep_sessions: bool,
}
#[derive(Deserialize)]
pub(super) struct NewWs {
    /// Absent or empty: a generated adjective-noun name.
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) unique_name: bool,
    pub(super) cwd: Option<String>,
    pub(super) env: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub(super) focus: bool,
    pub(super) suppress_initial_notice: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct ActivateWorkspace {
    pub(super) workspace: String,
}
#[derive(Deserialize)]
pub(super) struct ActivateTab {
    pub(super) tab: String,
}
#[derive(Deserialize)]
pub(super) struct RestorePane {
    pub(super) pane: String,
    pub(super) expected_missing_session: Option<String>,
    #[serde(default)]
    pub(super) argv: Vec<String>,
    pub(super) cols: Option<u16>,
    pub(super) rows: Option<u16>,
}
#[derive(Deserialize)]
pub(super) struct NewTab {
    pub(super) workspace: String,
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) argv: Vec<String>,
    pub(super) cols: Option<u16>,
    pub(super) rows: Option<u16>,
    pub(super) cwd: Option<String>,
    pub(super) env: Option<BTreeMap<String, String>>,
}
#[derive(Deserialize)]
pub(super) struct Split {
    pub(super) pane: String,
    pub(super) dir: String,
    pub(super) ratio: Option<f32>,
    #[serde(default)]
    pub(super) argv: Vec<String>,
    pub(super) cwd: Option<String>,
    pub(super) env: Option<BTreeMap<String, String>>,
}
#[derive(Deserialize)]
pub(super) struct P {
    pub(super) pane: String,
    pub(super) expected_session: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct ClosePane {
    pub(super) pane: String,
    #[serde(default)]
    pub(super) confirm: bool,
    /// Also close the pane's workspace when this closes its last pane and another workspace
    /// remains. Off unless asked, so every other caller keeps an empty tab.
    #[serde(default)]
    pub(super) close_empty_workspace: bool,
}
#[derive(Deserialize)]
pub(super) struct TabClose {
    pub(super) tab: String,
    #[serde(default)]
    pub(super) confirm: bool,
}
#[derive(Deserialize)]
pub(super) struct Flag {
    pub(super) pane: String,
    pub(super) on: bool,
}
#[derive(Deserialize)]
pub(super) struct Named {
    pub(super) name: String,
}
#[derive(Deserialize)]
pub(super) struct NamedTab {
    pub(super) name: String,
    pub(super) tab: String,
}
#[derive(Deserialize)]
pub(super) struct SaveTemplate {
    pub(super) name: String,
    pub(super) tab: String,
    pub(super) create_if_absent: Option<bool>,
}
#[derive(Deserialize)]
pub(super) struct TabName {
    pub(super) tab: String,
    pub(super) name: String,
}
#[derive(Deserialize)]
pub(super) struct TabIndex {
    pub(super) tab: String,
    pub(super) index: usize,
}
#[derive(Deserialize)]
pub(super) struct Direction {
    pub(super) direction: String,
}
#[derive(Deserialize)]
pub(super) struct PaneDirection {
    pub(super) pane: String,
    pub(super) direction: String,
    #[serde(default)]
    pub(super) wrap: bool,
}
#[derive(Deserialize)]
pub(super) struct PaneDirectionWrap {
    pub(super) pane: String,
    pub(super) direction: String,
    #[serde(default)]
    pub(super) wrap: bool,
}
#[derive(Deserialize)]
pub(super) struct PaneRatio {
    pub(super) pane: String,
    pub(super) ratio: f32,
}
#[derive(Deserialize)]
pub(super) struct TabOnly {
    pub(super) tab: String,
}
#[derive(Deserialize)]
pub(super) struct Swap {
    pub(super) a: String,
    pub(super) b: String,
}
#[derive(Deserialize)]
pub(super) struct PaneRetile {
    pub(super) pane: String,
    pub(super) target: String,
    pub(super) edge: String,
}
#[derive(Deserialize)]
pub(super) struct WsCollapse {
    pub(super) workspace: String,
    pub(super) tab: Option<String>,
    pub(super) collapsed: bool,
}
#[derive(Deserialize)]
pub(super) struct WsSlot {
    pub(super) workspace: String,
    pub(super) slot: u8,
}
#[derive(Deserialize)]
pub(super) struct Slot {
    pub(super) slot: u8,
    /// Make the workspace, and its first shell once, when the slot is empty.
    #[serde(default)]
    pub(super) create: bool,
}
#[derive(Deserialize)]
pub(super) struct PaneSelection {
    pub(super) pane: String,
    pub(super) selected: bool,
    #[serde(default)]
    pub(super) confirm: bool,
}
#[derive(Deserialize)]
pub(super) struct PaneTitle {
    pub(super) pane: String,
    pub(super) title: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct PaneTab {
    pub(super) pane: String,
    pub(super) tab: String,
}
#[derive(Deserialize)]
pub(super) struct TabWorkspace {
    pub(super) tab: String,
    pub(super) workspace: String,
}
#[derive(Deserialize)]
pub(super) struct Scheme {
    pub(super) tab: String,
    pub(super) scheme: String,
}
#[derive(Deserialize)]
pub(super) struct TabWidth {
    pub(super) tab: String,
    pub(super) width: f32,
}
#[derive(Deserialize)]
pub(super) struct TabScroll {
    pub(super) tab: String,
    pub(super) offset: isize,
}
#[derive(Deserialize)]
pub(super) struct TabMaster {
    pub(super) tab: String,
    pub(super) ratio: f32,
    pub(super) cols: Option<u16>,
    pub(super) rows: Option<u16>,
    pub(super) min_cells: Option<u16>,
    pub(super) orientation: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct Preselect {
    pub(super) tab: String,
    pub(super) dir: Option<Dir>,
}
#[derive(Deserialize)]
pub(super) struct Gap {
    pub(super) tab: String,
    pub(super) gap_cells: u16,
}
#[derive(Deserialize)]
pub(super) struct PercentResize {
    pub(super) pane: String,
    pub(super) percent: Option<u8>,
    pub(super) preset: Option<String>,
    pub(super) available_cells: u16,
    pub(super) min_cells: Option<u16>,
}
#[derive(Deserialize)]
pub(super) struct CellResize {
    pub(super) pane: String,
    pub(super) cells: u16,
    pub(super) available_cells: u16,
    pub(super) min_cells: Option<u16>,
}
#[derive(Deserialize)]
pub(super) struct PaneIndex {
    pub(super) pane: String,
    pub(super) index: usize,
}
#[derive(Deserialize)]
pub(super) struct Grid {
    pub(super) tab: String,
    pub(super) cols: u16,
    pub(super) rows: u16,
}
#[derive(Deserialize)]
pub(super) struct ConfirmPane {
    pub(super) pane: String,
    #[serde(default)]
    pub(super) confirm: bool,
}

/// The `env` of `pane.split` and `tab.create`: at most 32 variables with safe names and values of
/// at most 4096 bytes.
pub(super) fn checked_env(
    env: Option<BTreeMap<String, String>>,
) -> Result<Vec<(String, String)>, crate::proto::ErrorBody> {
    let env: Vec<(String, String)> = env.unwrap_or_default().into_iter().collect();
    if env.len() > 32
        || env
            .iter()
            .any(|(k, v)| !crate::layout_api::env_name_ok(k) || v.len() > 4096 || v.contains('\0'))
    {
        return Err(crate::runtime::err(
            "invalid_params",
            "env: at most 32 variables with safe names and values of at most 4096 bytes",
        ));
    }
    Ok(env)
}
