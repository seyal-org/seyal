//! Typed actions for the layout operations in `layout/ext.rs` and workspace and tab lookups.
//! Each changes or reads the one layout model under its lock; changes are saved and announced
//! like every other layout action.

use crate::sync::LockExt;
use std::{collections::HashMap, path::PathBuf, sync::Arc};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    layout::LayoutError,
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
};

const MAX_ENV: usize = 32;

fn template_host<'a>(
    meta: Option<&'a crate::runtime::state::SessMeta>,
    saved_host: Option<&'a str>,
) -> &'a str {
    let Some(meta) = meta.filter(|meta| !meta.endpoint_unknown) else {
        return "unknown";
    };
    meta.pane_origin
        .as_ref()
        .map(|origin| origin.label.as_str())
        .or(meta.host.as_deref())
        .or(saved_host)
        .unwrap_or("local")
}

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "workspace.list",
        description: "Workspaces with name, colour, tab count, active tab, collapsed state, quick slot and start directory",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "workspace.get",
        description: "One workspace and its tabs",
        scope: "read",
        params: "{workspace}",
    },
    ActionSpec {
        name: "workspace.rename",
        description: "Rename a workspace; its id stays",
        scope: "control",
        params: "{workspace, name}",
    },
    ActionSpec {
        name: "tab.list",
        description: "Tabs of a workspace (or all) with their panes, focus and zoom",
        scope: "read",
        params: "{workspace?}",
    },
    ActionSpec {
        name: "tab.get",
        description: "One tab",
        scope: "read",
        params: "{tab}",
    },
    ActionSpec {
        name: "tab.autobalance",
        description: "Override layout.autobalance for one tab (on or off); omit on to follow the setting again",
        scope: "control",
        params: "{tab, on?}",
    },
    ActionSpec {
        name: "pane.break_out",
        description: "Move a pane into a new tab of its workspace and show that tab; the session keeps running",
        scope: "control",
        params: "{pane, name?}",
    },
    ActionSpec {
        name: "pane.nudge",
        description: "Swap a pane with its neighbour in a direction; both keep their processes",
        scope: "control",
        params: "{pane, direction:left|right|up|down}",
    },
    ActionSpec {
        name: "pane.split_preview",
        description: "Where the next split of a pane would put the existing and the new pane, without opening one",
        scope: "read",
        params: "{pane, dir?:right|down|left|up, ratio?}",
    },
    ActionSpec {
        name: "pane.neighbors",
        description: "The panes touching each side of a pane, its rectangle and which tab edges it reaches",
        scope: "read",
        params: "{pane}",
    },
    ActionSpec {
        name: "pane.reveal",
        description: "Show and focus a pane exactly: its workspace and tab and unzoomed if another pane hides it",
        scope: "control",
        params: "{pane, expected_session?:string}",
    },
    ActionSpec {
        name: "pane.icon",
        description: "Set or clear the short symbol shown in a pane's header",
        scope: "control",
        params: "{pane, icon?}",
    },
    ActionSpec {
        name: "pane.titles",
        description: "The title each pane shows: a manual title, else term.title_template filled in, with where it came from",
        scope: "read",
        params: "{tab?}",
    },
    ActionSpec {
        name: "sidebar.rows",
        description: "The sidebar's rows (workspaces, their tabs and agents) with ui.sidebar_row filled in, plus the sidebar's width, text size and state, so every client draws the same list",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "pane.zoom_toggle",
        description: "Zoom a pane to the full view, or put it back exactly where it was (the layout tree and ratios are never touched); defaults to the focused pane. Adding, closing or moving a pane ends the zoom",
        scope: "control",
        params: "{pane?}",
    },
    ActionSpec {
        name: "pane.float",
        description: "Pop a pane out of the tiling to float above it as a card (one per tab; a tab with one pane refuses). rect is [x, y, width, height] as fractions of the tab, clamped inside it with a minimum size; without it the card sits over the pane's own tile. The shell keeps running; the pane keeps its place in the tiling for pane.dock",
        scope: "control",
        params: "{pane, rect?:[x,y,w,h]}",
    },
    ActionSpec {
        name: "pane.dock",
        description: "Return a floating pane to its place in the tiling; the shell keeps running",
        scope: "control",
        params: "{pane}",
    },
    ActionSpec {
        name: "pane.float_rect",
        description: "Move or resize the floating pane (what dragging its header or edges does); rect is [x, y, width, height] as fractions of the tab, clamped inside it with a minimum size, and the stored rect is returned",
        scope: "control",
        params: "{pane, rect:[x,y,w,h]}",
    },
    ActionSpec {
        name: "pane.float_toggle",
        description: "Pop a pane out of the tiling, or dock it when it already floats; defaults to the focused pane",
        scope: "control",
        params: "{pane?}",
    },
    ActionSpec {
        name: "pane.resize_edge",
        description: "Move the shared border on one side of a pane by cells (what dragging a border does); both sides keep the minimum size and the cells actually moved are reported",
        scope: "control",
        params: "{pane, edge:left|right|up|down, delta_cells, cols, rows, min_cells?}",
    },
    ActionSpec {
        name: "layout.columns.cycle",
        description: "Set scrolling-column width to the next preset of mux.column_presets",
        scope: "control",
        params: "{tab}",
    },
    ActionSpec {
        name: "workspace.defaults",
        description: "Set the workspace swatch (#RRGGBB or empty to reset) and the start directory or environment of new shells. Save just the swatch by workspace name with config:true.",
        scope: "control",
        params: "{workspace, cwd?, env?:object, color?, config?:bool}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

fn le(e: LayoutError) -> ErrorBody {
    e.into_error()
}

/// A variable name a workspace may set: not one that changes how programs load or reach core.
pub(crate) fn env_name_ok(n: &str) -> bool {
    let first = n
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first
        && n.len() <= 64
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !n.starts_with("LD_")
        && !n.starts_with("DYLD_")
        && !crate::childenv::is_socket_var(std::ffi::OsStr::new(n))
        && !matches!(
            n,
            "PATH" | "HOME" | "SHELL" | "TERM" | "IFS" | "PS4" | "BASH_ENV" | "ENV"
        )
}

/// A variable name a workspace keeps for every shell started in it afterwards. Stricter than
/// [`env_name_ok`], which judges one explicit spawn (the caller could as well pass the program):
/// a saved default is applied to later shells, so it also refuses the safety floor of
/// `childenv::is_refused_env_name` (`SEYAL_` names, shell and runtime start-up variables) and
/// the names of `env.refused_names` (`extra`).
pub(crate) fn workspace_env_name_ok(n: &str, extra: &[String]) -> bool {
    env_name_ok(n) && !crate::childenv::is_refused_env_name_with(n, extra)
}

/// The directory and variables a new shell in `workspace` starts with.
pub(crate) fn workspace_start(
    rt: &Runtime,
    workspace: &str,
) -> (Option<PathBuf>, Vec<(String, String)>) {
    let extra = rt.refused_env_extra();
    let m = rt.model.locked();
    match m.workspaces.iter().find(|w| w.id == workspace) {
        Some(w) => (
            w.cwd.as_ref().map(PathBuf::from),
            // A saved layout from before the list was longer is kept as it is but not applied.
            w.env
                .iter()
                .filter(|(k, _)| workspace_env_name_ok(k, &extra))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        None => (None, Vec::new()),
    }
}

#[derive(Deserialize, Default)]
struct A {
    workspace: Option<String>,
    tab: Option<String>,
    pane: Option<String>,
    expected_session: Option<String>,
    name: Option<String>,
    color: Option<String>,
    #[serde(default)]
    config: bool,
    direction: Option<String>,
    dir: Option<String>,
    icon: Option<String>,
    cwd: Option<String>,
    env: Option<std::collections::BTreeMap<String, String>>,
    ratio: Option<f32>,
    on: Option<bool>,
    edge: Option<String>,
    delta_cells: Option<i32>,
    cols: Option<u16>,
    rows: Option<u16>,
    min_cells: Option<u16>,
    rect: Option<[f32; 4]>,
}

fn need<T>(v: Option<T>, what: &str) -> Result<T, ErrorBody> {
    v.ok_or_else(|| err("invalid_params", format!("missing {what}")))
}

impl Runtime {
    pub(crate) fn layout_ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        let a: A = params(p)?;
        let shape_before = self.model.locked().shapes();
        let before = self.layout_before(m);
        let changed = |out: Value| -> CallResult {
            let default = self
                .settings
                .locked()
                .get("layout.autobalance")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            self.model.locked().settle_topology(&shape_before, default);
            self.model.locked().remember_active_tab();
            self.save_layout();
            let (kind, _) = m.split_once('.').unwrap_or(("layout", ""));
            if self.layout_changed(&before) {
                self.emit(&format!("{kind}.changed"), json!({"action": m}));
            }
            Ok(out)
        };
        match m {
            "workspace.list" => Ok(json!(self.workspace_color_summaries())),
            "workspace.get" => {
                let id = need(a.workspace, "workspace")?;
                let model = self.model.locked();
                let mut workspace = model
                    .workspace_summaries()
                    .into_iter()
                    .find(|w| w["workspace"] == id.as_str())
                    .ok_or_else(|| err("not_found", format!("no workspace {id}")))?;
                let tabs = model.tab_summaries(Some(&id)).map_err(le)?;
                drop(model);
                self.apply_workspace_color_view(std::slice::from_mut(&mut workspace));
                Ok(json!({"workspace": workspace, "tabs": tabs}))
            }
            "workspace.rename" => {
                let (id, name) = (need(a.workspace, "workspace")?, need(a.name, "name")?);
                self.model
                    .locked()
                    .rename_workspace(&id, &name)
                    .map_err(le)?;
                changed(json!({"workspace": id, "name": name}))
            }
            "tab.list" => Ok(json!(
                self.model
                    .locked()
                    .tab_summaries(a.workspace.as_deref())
                    .map_err(le)?
            )),
            "tab.get" => {
                let id = need(a.tab, "tab")?;
                let model = self.model.locked();
                let t = model
                    .tab_summaries(None)
                    .map_err(le)?
                    .into_iter()
                    .find(|t| t["tab"] == id.as_str())
                    .ok_or_else(|| err("not_found", format!("no tab {id}")))?;
                let tab = model.tab_ref(&id).map_err(le)?;
                Ok(
                    json!({"tab": t, "layout_mode": tab.layout_mode, "gap_cells": tab.gap_cells,
                    "autobalance": tab.autobalance,
                    "zoomed_by": tab.zoomed_by}),
                )
            }
            "tab.autobalance" => {
                self.model
                    .locked()
                    .set_autobalance(&need(a.tab, "tab")?, a.on)
                    .map_err(le)?;
                changed(Value::Null)
            }
            "pane.break_out" => {
                let tab = self
                    .model
                    .locked()
                    .break_out_pane_with_name(&need(a.pane, "pane")?, a.name.as_deref())
                    .map_err(le)?;
                changed(json!({"tab": tab}))
            }
            "pane.nudge" => {
                let swapped = self
                    .model
                    .locked()
                    .nudge(&need(a.pane, "pane")?, &need(a.direction, "direction")?)
                    .map_err(le)?;
                changed(json!({"swapped_with": swapped}))
            }
            "pane.split_preview" => Ok(self
                .model
                .locked()
                .split_preview(
                    &need(a.pane, "pane")?,
                    a.dir.as_deref(),
                    a.ratio.unwrap_or(0.5),
                )
                .map_err(le)?),
            "pane.neighbors" => Ok(self
                .model
                .locked()
                .neighbors(&need(a.pane, "pane")?)
                .map_err(le)?),
            "pane.reveal" => {
                let pane_id = need(a.pane, "pane")?;
                let out = {
                    let mut model = self.model.locked();
                    let pane = model
                        .panes
                        .iter()
                        .find(|pane| pane.id == pane_id)
                        .ok_or_else(|| err("not_found", format!("no pane {pane_id}")))?;
                    if a.expected_session
                        .as_deref()
                        .is_some_and(|expected| expected != pane.session)
                    {
                        return Err(err(
                            "conflict",
                            "the pane session changed; reopen the request",
                        ));
                    }
                    if crate::pane_spawn::origin().is_none() {
                        self.check_owned_pane(pane)?;
                    }
                    model.reveal(&pane_id).map_err(le)?
                };
                changed(out)
            }
            "pane.icon" => {
                let pane = need(a.pane, "pane")?;
                if let Some(i) = &a.icon
                    && (i.is_empty() || i.chars().count() > 8 || i.chars().any(char::is_control))
                {
                    return Err(err(
                        "invalid_params",
                        "icon is 1..=8 characters without controls",
                    ));
                }
                let mut model = self.model.locked();
                let p = model
                    .panes
                    .iter_mut()
                    .find(|x| x.id == pane)
                    .ok_or_else(|| err("not_found", format!("no pane {pane}")))?;
                p.icon = a.icon;
                drop(model);
                changed(Value::Null)
            }
            "pane.titles" => Ok(json!(self.pane_titles(a.tab.as_deref())?)),
            "sidebar.rows" => {
                let tpl = self.setting_str("ui.sidebar_row");
                let fill =
                    |name: &str, state: &str, tabs: usize, kind: &str, host: &str| -> String {
                        tpl.replace("{name}", name)
                            .replace("{state}", state)
                            .replace("{tabs}", &tabs.to_string())
                            .replace("{kind}", kind)
                            .replace("{host}", host)
                            .chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .take(200)
                            .collect::<String>()
                            .trim()
                            .to_string()
                    };
                let mut rows = Vec::new();
                for w in self.workspace_color_summaries() {
                    let name = w["name"].as_str().unwrap_or("");
                    let tabs = w["tabs"].as_u64().unwrap_or(0) as usize;
                    rows.push(json!({"kind": "workspace", "id": w["workspace"], "text": fill(name, "", tabs, "workspace", "local"),
                        "active": w["active"], "collapsed": w["collapsed"], "slot": w["slot"], "color": w["color"]}));
                }
                let agents: Vec<_> = self
                    .agents
                    .locked()
                    .values()
                    .map(|a| {
                        (
                            a.name.clone(),
                            a.last_state.to_string_lower().to_string(),
                            a.kind.clone(),
                            a.last_wait.map(|w| w.as_str()),
                            a.session.clone(),
                        )
                    })
                    .collect();
                let mut agents = agents;
                agents.sort();
                for (name, state, kind, wait, session) in agents {
                    let text = fill(
                        &name,
                        &state,
                        0,
                        &kind,
                        template_host(self.st.meta.locked().get(&session), None),
                    );
                    rows.push(json!({"kind": "agent", "id": name, "text": text,
                        "indicator": crate::activity::indicator_with_wait(self, &state, wait)}));
                }
                Ok(
                    json!({"state": self.setting_str("ui.sidebar"), "width": self.setting_int("ui.sidebar_width"),
                    "text_size": self.setting_int("ui.text_size"), "rows": rows}),
                )
            }
            "pane.zoom_toggle" => {
                let mut model = self.model.locked();
                let pane = match a.pane {
                    Some(p) => p,
                    None => model
                        .focused_pane()
                        .ok_or_else(|| err("invalid_state", "no focused pane to zoom"))?,
                };
                let tab = model
                    .tab_id_of_pane(&pane)
                    .ok_or_else(|| err("not_found", format!("no pane {pane}")))?;
                let on = model.tab_ref(&tab).map_err(le)?.zoomed.as_deref() != Some(pane.as_str());
                let by = crate::runtime::state::current_ctx()
                    .and_then(|c| c["client"].as_str().map(String::from));
                model.zoom_by(&pane, on, by).map_err(le)?;
                if on {
                    model.focus(&pane).map_err(le)?;
                }
                drop(model);
                changed(json!({"pane": pane, "tab": tab, "zoomed": on}))
            }
            "pane.float" => {
                let pane = need(a.pane, "pane")?;
                let mut model = self.model.locked();
                let rect = model.float_pane(&pane, a.rect).map_err(le)?;
                let tab = model.tab_id_of_pane(&pane);
                drop(model);
                changed(json!({"pane": pane, "tab": tab, "floating": true, "rect": rect}))
            }
            "pane.dock" => {
                let pane = need(a.pane, "pane")?;
                let mut model = self.model.locked();
                model.dock_pane(&pane).map_err(le)?;
                let tab = model.tab_id_of_pane(&pane);
                drop(model);
                changed(json!({"pane": pane, "tab": tab, "floating": false}))
            }
            "pane.float_rect" => {
                let pane = need(a.pane, "pane")?;
                let rect = self
                    .model
                    .locked()
                    .set_float_rect(&pane, need(a.rect, "rect")?)
                    .map_err(le)?;
                changed(json!({"pane": pane, "rect": rect}))
            }
            "pane.float_toggle" => {
                let mut model = self.model.locked();
                let pane = match a.pane {
                    Some(p) => p,
                    None => model
                        .focused_pane()
                        .ok_or_else(|| err("invalid_state", "no focused pane to pop out"))?,
                };
                let floating = model.toggle_float(&pane).map_err(le)?;
                let tab = model.tab_id_of_pane(&pane);
                drop(model);
                changed(json!({"pane": pane, "tab": tab, "floating": floating}))
            }
            "pane.resize_edge" => {
                let min = a.min_cells.unwrap_or_else(|| {
                    self.settings
                        .locked()
                        .get("mux.minimum_pane_cells")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(8) as u16
                });
                let grid = (need(a.cols, "cols")?, need(a.rows, "rows")?);
                if grid.0 == 0 || grid.1 == 0 {
                    return Err(err("invalid_params", "cols and rows must be nonzero"));
                }
                let out = self
                    .model
                    .locked()
                    .resize_edge(
                        &need(a.pane, "pane")?,
                        &need(a.edge, "edge")?,
                        need(a.delta_cells, "delta_cells")?,
                        grid,
                        min,
                    )
                    .map_err(le)?;
                changed(out)
            }
            "layout.columns.cycle" => {
                let presets: Vec<f32> = self
                    .setting_str("mux.column_presets")
                    .split(',')
                    .filter_map(|x| x.trim().parse::<f32>().ok())
                    .filter(|w| (0.2..=1.0).contains(w))
                    .collect();
                if presets.is_empty() {
                    return Err(err(
                        "invalid_state",
                        "mux.column_presets has no valid width",
                    ));
                }
                let tab = need(a.tab, "tab")?;
                let mut model = self.model.locked();
                let now = model.tab_ref(&tab).map_err(le)?.column_width;
                let next = presets
                    .iter()
                    .copied()
                    .find(|w| *w > now + 1e-4)
                    .unwrap_or(presets[0]);
                model.set_columns(&tab, next).map_err(le)?;
                drop(model);
                changed(json!({"width": next, "presets": presets}))
            }
            "workspace.defaults" => {
                let id = need(a.workspace, "workspace")?;
                if let Some(color) = &a.color
                    && !color.is_empty()
                    && !crate::settings::is_rgb_hex(color)
                {
                    return Err(err("invalid_params", "color must be #RRGGBB or empty"));
                }
                if let Some(c) = &a.cwd
                    && !(std::path::Path::new(c).is_absolute() && std::path::Path::new(c).is_dir())
                {
                    return Err(err(
                        "invalid_params",
                        "cwd must be an existing absolute directory",
                    ));
                }
                if let Some(env) = &a.env {
                    if env.len() > MAX_ENV {
                        return Err(err(
                            "invalid_params",
                            format!("at most {MAX_ENV} variables"),
                        ));
                    }
                    let extra = self.refused_env_extra();
                    if let Some((k, _)) = env.iter().find(|(k, v)| {
                        !workspace_env_name_ok(k, &extra) || v.len() > 4096 || v.contains('\0')
                    }) {
                        return Err(err(
                            "invalid_params",
                            format!(
                                "{k}: names are [A-Za-z_][A-Za-z0-9_]* and may not change PATH, HOME, SHELL, TERM, shell or runtime start-up variables, loader variables or any SEYAL_ variable; values at most 4096 bytes"
                            ),
                        ));
                    }
                }
                let _config_gate = if a.config {
                    use crate::userconfig_edit::{WORKSPACE_COLORS, gate};
                    let color = a
                        .color
                        .as_ref()
                        .filter(|_| a.cwd.is_none() && a.env.is_none())
                        .ok_or_else(|| {
                            err(
                                "invalid_params",
                                "config:true saves a workspace colour only",
                            )
                        })?;
                    let gate = gate();
                    let name = self.model.locked().ws_mut(&id).map_err(le)?.name.clone();
                    self.edit_toml(
                        WORKSPACE_COLORS,
                        &[(
                            &name,
                            (!color.is_empty()).then(|| toml_edit::value(color.as_str())),
                        )],
                    )?;
                    Some(gate)
                } else {
                    None
                };
                let mut model = self.model.locked();
                let w = model.ws_mut(&id).map_err(le)?;
                if a.cwd.is_some() {
                    w.cwd = a.cwd;
                }
                if let Some(env) = a.env {
                    w.env = env;
                }
                if let Some(color) = a.color {
                    // Portable colours are owned by TOML. Clearing the selected workspace's
                    // older local value lets the named preference take effect immediately.
                    w.color = (!a.config && !color.is_empty()).then_some(color);
                }
                drop(model);
                changed(Value::Null)
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn workspace_color_summaries(&self) -> Vec<Value> {
        let mut summaries = self.model.locked().workspace_summaries();
        self.apply_workspace_color_view(&mut summaries);
        summaries
    }

    /// What each pane's header shows, and why.
    pub(crate) fn pane_titles(&self, tab: Option<&str>) -> Result<Vec<Value>, ErrorBody> {
        self.pane_titles_inner(tab, false)
    }

    /// Sidebar titles also carry a display version for agent rows when the OSC title has a spinner.
    pub(crate) fn panel_titles(&self) -> Result<Vec<Value>, ErrorBody> {
        self.pane_titles_inner(None, true)
    }

    fn pane_titles_inner(&self, tab: Option<&str>, panel: bool) -> Result<Vec<Value>, ErrorBody> {
        let template = {
            let t = self.setting_str("term.title_template");
            if t.is_empty() {
                "{title}".to_string()
            } else {
                t
            }
        };
        let panes: Vec<_> = {
            let m = self.model.locked();
            if let Some(id) = tab {
                m.tab_ref(id).map_err(le)?;
            }
            let mut names = HashMap::new();
            let mut ids = Vec::new();
            for w in &m.workspaces {
                for t in w.tabs.iter().filter(|t| tab.is_none_or(|id| t.id == id)) {
                    if let Some(root) = &t.root {
                        root.panes(&mut ids);
                        names.extend(
                            ids.drain(..)
                                .map(|id| (id, (w.name.as_str(), t.name.as_str()))),
                        );
                    }
                }
            }
            m.panes
                .iter()
                .filter_map(|p| {
                    let location = names.get(&p.id).copied();
                    if tab.is_some() && location.is_none() {
                        return None;
                    }
                    let (workspace, tab) = location.unwrap_or_default();
                    Some((p.clone(), workspace.to_owned(), tab.to_owned()))
                })
                .collect()
        };
        let meta = self.st.meta.locked().clone();
        let resting = if panel {
            self.x_inner(|inner| {
                inner
                    .manifest
                    .active
                    .manifest
                    .kinds
                    .values()
                    .flat_map(|kind| kind.resting_title_marks.iter().copied())
                    .collect::<std::collections::HashSet<_>>()
            })
        } else {
            Default::default()
        };
        let mut out = Vec::new();
        for (p, ws, tb) in panes {
            let session = self.session(&p.session);
            let screen = session.as_ref().map(|s| s.snapshot().screen);
            let title = screen.as_ref().map(|s| s.title.clone()).unwrap_or_default();
            let cwd = screen
                .as_ref()
                .and_then(|s| s.cwd.clone())
                .unwrap_or_default();
            let cwd_base = cwd.rsplit('/').next().unwrap_or("").to_string();
            // An unknown location is never "local" (#431).
            let md = meta.get(&p.session);
            let host = template_host(md, p.saved_host.as_ref().map(|saved| saved.label.as_str()));
            let fill_title = |terminal_title: &str| {
                let filled = template
                    .replace("{title}", terminal_title)
                    .replace("{cwd}", &cwd)
                    .replace("{cwd_base}", &cwd_base)
                    .replace("{session}", &p.session)
                    .replace("{workspace}", &ws)
                    .replace("{tab}", &tb)
                    .replace("{host}", host);
                let bounded: String = filled
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(200)
                    .collect();
                bounded.trim().to_owned()
            };
            let (text, source) = match &p.title_override {
                Some(t) => (t.clone(), "manual"),
                None => {
                    let filled = fill_title(&title);
                    if filled.is_empty() {
                        (p.id.clone(), "none")
                    } else {
                        (filled, "template")
                    }
                }
            };
            let mut row = json!({"pane": p.id, "session": p.session, "title": text, "source": source,
                "icon": p.icon, "terminal_title": title, "cwd": (!cwd.is_empty()).then_some(&cwd),
                "saved_host": p.saved_host});
            if panel {
                row["title_mark"] = json!(title_mark(&title, |mark| resting.contains(&mark)));
            }
            if panel && source == "template" && template.contains("{title}") {
                let clean = title_after_spinner(&title).unwrap_or(&title);
                let clean = if let Some((task, suffix)) = clean.rsplit_once(" | ") {
                    let verified = session
                        .as_ref()
                        .filter(|_| md.is_some_and(|m| m.endpoint() == "local"))
                        .and_then(|s| crate::runtime::state::verified_cwd(s));
                    // panel.state can reuse this lookup when it builds the folder row.
                    row["verified_cwd"] = json!(verified);
                    let folder = verified.as_deref().unwrap_or(&cwd);
                    if !task.trim().is_empty()
                        && std::path::Path::new(folder)
                            .file_name()
                            .and_then(|name| name.to_str())
                            == Some(suffix.trim())
                    {
                        task.trim_end()
                    } else {
                        clean
                    }
                } else {
                    clean
                };
                if clean != title {
                    let agent_title = fill_title(clean);
                    if agent_title != text {
                        row["agent_title"] = json!(agent_title);
                    }
                }
            }
            out.push(row);
        }
        Ok(out)
    }
}

/// Infer activity from a recognised status glyph before an OSC title.
fn title_mark(title: &str, resting: impl FnOnce(char) -> bool) -> Option<&'static str> {
    let title = title.trim_start();
    let (prefix, _) = title.split_once(char::is_whitespace).unwrap_or((title, ""));
    let mut chars = prefix.chars();
    let (Some(mark), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if resting(mark) {
        Some("idle")
    } else {
        title_after_spinner(title).map(|_| "working")
    }
}

/// Recognises a standalone progress or status symbol a program puts in front of its OSC title,
/// before the user's template is expanded. It goes by the kind of character (braille dots,
/// geometric shapes, dingbats, miscellaneous symbols, the middle dot), never by which program
/// prints it, so any program's spinner frame is recognised. Seyal draws its own status icon, so
/// the title's symbol would be a second one.
fn title_after_spinner(title: &str) -> Option<&str> {
    let title = title.trim_start();
    let (prefix, rest) = title.split_once(char::is_whitespace).unwrap_or((title, ""));
    let mut chars = prefix.chars();
    let (Some(mark), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let symbol = matches!(
        mark,
        '\u{2800}'..='\u{28FF}' // braille patterns
        | '\u{25A0}'..='\u{25FF}' // geometric shapes
        | '\u{2600}'..='\u{27BF}' // miscellaneous symbols and dingbats
        | '\u{00B7}'
    );
    symbol.then(|| rest.trim_start())
}

#[cfg(test)]
mod spinner_tests {
    use super::title_after_spinner;

    #[test]
    fn a_title_mark_says_busy_or_resting() {
        let title_mark = |text| super::title_mark(text, |mark| mark == '✳');
        assert_eq!(title_mark("⠂ Fix links"), Some("working"));
        assert_eq!(title_mark("◐ Fix links"), Some("working"));
        assert_eq!(title_mark("✳ Fix links"), Some("idle"));
        assert_eq!(title_mark("Fix links"), None);
    }

    #[test]
    fn an_agents_spinner_mark_is_not_part_of_the_shown_title() {
        for (title, rest) in [
            ("✳ Fix links", "Fix links"),
            ("⠂ Fix links", "Fix links"),
            ("⠋ Fix links", "Fix links"),
            ("✶ Fix links", "Fix links"),
            ("· Fix links", "Fix links"),
            ("◐ Fix links", "Fix links"),
            ("◓ Fix links", "Fix links"),
        ] {
            assert_eq!(title_after_spinner(title), Some(rest), "{title}");
        }
        for plain in ["Fix links", "- Fix", "ab Fix", "✳Fix", "*", ""] {
            assert_eq!(title_after_spinner(plain), None, "{plain}");
        }
    }
}

#[cfg(test)]
mod title_profile_tests {
    use super::*;

    #[test]
    fn a_resting_title_mark_comes_from_the_active_profile() {
        let rt = Runtime::new();
        let manifest = json!({"version":1,"kinds":{"fixture":{"resting_title_marks":["◆"]}}});
        rt.call("agent.manifest_load", json!({"json":manifest.to_string()}))
            .unwrap();
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"fixture","kind":"fixture","placement":"tab",
                    "argv":["/bin/sh","-c","printf '\\033]0;◆ Fixture title\\007'; exec sleep 30"],
                }),
            )
            .unwrap();
        let session = rt.get(started["session"].as_str().unwrap()).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let generation = session.generation();
            let titles = rt.panel_titles().unwrap();
            if let Some(row) = titles
                .iter()
                .find(|row| row["terminal_title"] == "◆ Fixture title")
            {
                assert_eq!(row["title_mark"], "idle");
                break;
            }
            assert!(std::time::Instant::now() < end, "title not published");
            session.wait_change(generation, std::time::Duration::from_millis(25));
        }
    }
}
