//! Agent placement in a split or a new tab.

use super::*;
use crate::agents::launch::{Origin, Resolved};
use crate::runtime::params;
use serde::{Deserialize, Serialize};

use serde_json::json;

/// Where `agent.start` puts the new agent.
#[derive(Deserialize, Default, Clone)]
pub(crate) struct Place {
    pub workspace: Option<String>,
    /// `tab`, `split` or `auto`; none keeps the older behaviour (a tab only when `workspace` is given).
    pub placement: Option<String>,
    /// The pane the new one relates to (split target, workspace to use); default is the focused pane.
    pub anchor: Option<String>,
    /// Working directory of the new agent: an existing absolute path (not `dir`).
    pub cwd: Option<String>,
    /// Split direction for `split` ONLY (not a folder): right (default) or down.
    pub dir: Option<String>,
    /// Whether the new pane or tab takes focus. Default: yes for a person, no when an agent asked.
    pub focus: Option<bool>,
    /// The agent that asked for this one (set by `agent.start`, never read from a caller).
    #[serde(skip)]
    pub request_parent: Option<String>,
}

/// See [`Runtime::caller_agent`].
pub(crate) struct CallerAgent {
    pub name: String,
    pub pane: String,
    pub session: String,
}

pub(crate) struct Placed {
    pub session: String,
    pub pane: Option<String>,
    pub placement: Option<PlacementResult>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlacementReason {
    Placed,
    MinimumSize,
    SizeUnknown,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PaneCells {
    pub columns: u16,
    pub lines: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PlacementWhere {
    Pane { pane: String },
    Layout { tab: String },
    Unplaced,
    Headless,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PlacementResult {
    pub reason: PlacementReason,
    pub needed: PaneCells,
    pub available: Option<PaneCells>,
    pub placed: PlacementWhere,
}

impl Runtime {
    pub(crate) fn setting_u64(&self, key: &str, default: u64) -> u64 {
        self.settings
            .locked()
            .get(key)
            .and_then(|v| v.as_u64())
            .unwrap_or(default)
    }

    /// (workspace, tab, tab name, panes in that tab) of a pane that is tiled in a tab.
    pub(crate) fn tab_of_pane_id(&self, pane: &str) -> Option<(String, String, String, usize)> {
        let m = self.model.locked();
        for w in &m.workspaces {
            for t in &w.tabs {
                let Some(root) = &t.root else { continue };
                let mut ids = Vec::new();
                root.panes(&mut ids);
                if ids.iter().any(|i| i == pane) {
                    return Some((w.id.clone(), t.id.clone(), t.name.clone(), ids.len()));
                }
            }
        }
        None
    }

    /// The tiled pane with the most area in the tab of `anchor`; `anchor` wins a tie.
    fn largest_pane(&self, anchor: &str) -> Option<String> {
        let m = self.model.locked();
        let tab = m
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut ids = Vec::new();
                    r.panes(&mut ids);
                    ids.iter().any(|i| i == anchor)
                })
            })?
            .id
            .clone();
        let rects = m.tab_rects(&tab).ok()?;
        let area = |r: &[f32; 4]| r[2] * r[3];
        let best = rects.iter().map(|(_, r)| area(r)).fold(0.0_f32, f32::max);
        let near = |a: f32| (a - best).abs() < 1e-4;
        rects
            .iter()
            .find(|(id, r)| id == anchor && near(area(r)))
            .or_else(|| rects.iter().find(|(_, r)| near(area(r))))
            .map(|(id, _)| id.clone())
    }

    /// Whether the tab of `anchor` already shows an agent of the request `parent` belongs to
    /// beside that request's lead.
    fn request_tab_is_full(&self, anchor: &str, parent: Option<&str>) -> bool {
        let Some(parent) = parent else { return false };
        let agents = self.agents.locked();
        let Some(root) = agents.get(parent).map(|a| a.run.root.clone()) else {
            return false;
        };
        let m = self.model.locked();
        let Some(tab) = m.tab_id_of_pane(anchor) else {
            return false;
        };
        let Ok(tab) = m.tab_ref(&tab) else {
            return false;
        };
        let mut ids = Vec::new();
        if let Some(r) = &tab.root {
            r.panes(&mut ids);
        }
        ids.iter()
            .filter_map(|id| m.panes.iter().find(|p| &p.id == id))
            .filter_map(|p| agents.values().find(|a| a.session == p.session))
            .any(|a| a.run.root == root && a.run.id != root)
    }

    /// The pane in front of the person: the active tab's focus.
    fn focused_pane(&self) -> Option<String> {
        let m = self.model.locked();
        let w = m.workspaces.get(m.active_workspace)?;
        w.tabs.get(w.active_tab)?.focus.clone()
    }

    fn active_tab_and_focus(&self) -> (Option<String>, Option<String>) {
        let m = self.model.locked();
        let Some(w) = m.workspaces.get(m.active_workspace) else {
            return (None, None);
        };
        let t = w.tabs.get(w.active_tab);
        (t.map(|t| t.id.clone()), t.and_then(|t| t.focus.clone()))
    }

    /// Creates the session and its pane or tab for a new agent.
    pub(crate) fn place_agent(
        self: &Arc<Self>,
        name: &str,
        launch: &Resolved,
        pl: &Place,
        automatic_name: bool,
    ) -> Result<Placed, ErrorBody> {
        let argv = &launch.argv;
        // The admitted agent.start also places a manifest command. Caller-provided argv
        // still needs the direct layout action. Both paths keep the original caller's gate.
        let place = |method, params| match launch.origin {
            Origin::Kind | Origin::Resume => self.call_implied(method, params),
            Origin::Explicit => self.call(method, params),
        };
        if let Some(c) = &pl.cwd
            && !(std::path::Path::new(c).is_absolute() && std::path::Path::new(c).is_dir())
        {
            return Err(err(
                "invalid_params",
                "cwd must be an existing absolute directory",
            ));
        }
        // `dir` is the split direction, never a folder: a path there is a mistake for `cwd`.
        if let Some(d) = pl.dir.as_deref()
            && !matches!(d, "right" | "down")
        {
            return Err(err(
                "invalid_params",
                "dir is the split direction (right or down); use cwd for the working directory",
            ));
        }
        let mode = match (pl.placement.as_deref(), &pl.workspace) {
            (Some(m @ ("tab" | "split" | "auto")), _) => m,
            (Some(_), _) => {
                return Err(err("invalid_params", "placement is tab, split or auto"));
            }
            (None, Some(_)) => "tab",
            (None, None) => {
                // No place asked for: a session of its own, shown nowhere until attached.
                let cwd = pl.cwd.as_deref().map(std::path::Path::new);
                let session = self.new_session_held(argv, cwd)?;
                return Ok(Placed {
                    session,
                    pane: None,
                    placement: None,
                });
            }
        };
        // A hidden agent has no pane to place beside: its helper is hidden too, in the same
        // request, and the person shows it with the pager (`agent.show`).
        if self.placement_source_is_held() {
            let cwd = pl.cwd.as_deref().map(std::path::Path::new);
            let session = self.new_session_held(argv, cwd)?;
            return Ok(Placed {
                session,
                pane: None,
                placement: None,
            });
        }
        let (before_tab, before_focus) = self.active_tab_and_focus();
        let source = self.placement_source_pane();
        let anchor = if let Some(source) = &source {
            if self.tab_of_pane_id(source).is_none() {
                return Err(err("not_found", "the source pane is no longer attached"));
            }
            Some(source.clone())
        } else {
            pl.anchor
                .clone()
                .filter(|a| self.tab_of_pane_id(a).is_some())
                .or_else(|| self.focused_pane())
        };
        let cap = self.setting_u64("agents.auto_tab_cap", 4) as usize;
        let anchor_tab = anchor.as_deref().and_then(|a| self.tab_of_pane_id(a));
        let in_tab = match (mode, &anchor, &anchor_tab) {
            ("split", Some(_), Some(_)) => true,
            ("auto", Some(_), Some((_, _, _, n))) => cap == 0 || *n < cap,
            ("split" | "auto", ..) if pl.workspace.is_none() => {
                return Err(err(
                    "invalid_params",
                    "split and auto need a pane to split; none is focused",
                ));
            }
            _ => false,
        };
        let mut placement = None;
        // One request keeps one tab: the lead and one agent beside it. The next agent of the
        // same request runs without a pane of its own; `agent.show` brings it to the right pane.
        if in_tab
            && self.tool_placement()
            && anchor
                .as_deref()
                .is_some_and(|a| self.request_tab_is_full(a, pl.request_parent.as_deref()))
        {
            let cwd = pl.cwd.as_deref().map(std::path::Path::new);
            let session = self.new_session_held(argv, cwd)?;
            return Ok(Placed {
                session,
                pane: None,
                placement: Some(PlacementResult {
                    reason: PlacementReason::MinimumSize,
                    needed: PaneCells {
                        columns: self.setting_u64("agents.min_pane_columns", 50) as u16,
                        lines: self.setting_u64("agents.min_pane_lines", 10) as u16,
                    },
                    available: None,
                    placed: PlacementWhere::Headless,
                }),
            });
        }
        let made = if in_tab {
            let Some(pane) = anchor.clone() else {
                return Err(err(
                    "invalid_params",
                    "split and auto need a pane to split; none is focused",
                ));
            };
            if mode == "split" {
                // `dir` was validated to be right or down on entry.
                let dir = pl.dir.as_deref().unwrap_or("right");
                Self::with_agent_split(|| {
                    place(
                        "pane.split",
                        json!({"pane": pane, "dir": dir, "argv": argv, "cwd": pl.cwd}),
                    )
                })?
            } else {
                // Split the biggest pane (the anchor on a tie), so a tab fills as a grid
                // instead of the anchor being halved again and again.
                let target = if source.is_some() {
                    pane
                } else {
                    self.largest_pane(&pane).unwrap_or(pane)
                };
                let scheme =
                    (self.setting_str("agents.auto_scheme") != "tab").then_some("longest_side");
                Self::with_agent_split(|| {
                    place(
                        "pane.split_auto",
                        json!({"pane": target, "argv": argv, "cwd": pl.cwd, "scheme": scheme}),
                    )
                })?
            }
        } else {
            let workspace = match pl
                .workspace
                .clone()
                .or_else(|| anchor_tab.as_ref().map(|t| t.0.clone()))
            {
                Some(w) => Some(w),
                None if source.is_some() => {
                    return Err(err(
                        "not_found",
                        "the source workspace is no longer attached",
                    ));
                }
                None => {
                    let m = self.model.locked();
                    m.workspaces.get(m.active_workspace).map(|w| w.id.clone())
                }
            };
            let workspace = match workspace {
                Some(id) => json!(id),
                None => self.call("workspace.create", json!({"name":"main"}))?["workspace"].clone(),
            };
            place(
                "tab.create",
                json!({"workspace": workspace, "name": name, "argv": argv, "cwd": pl.cwd}),
            )?
        };
        let made = if !made["placement"].is_null() {
            let mut outcome: PlacementResult = params(made["placement"].clone())?;
            if placement_refused(&made) && made["session"].is_null() {
                let cwd = pl.cwd.as_deref().map(std::path::Path::new);
                let session = self.new_session_held(argv, cwd)?;
                outcome.placed = PlacementWhere::Headless;
                placement = Some(outcome);
                json!({"session": session})
            } else {
                placement = Some(outcome);
                made
            }
        } else {
            made
        };
        if automatic_name && let Some(tab) = made["tab"].as_str() {
            // A tab named only after its agent is not a name somebody typed: the window shows the
            // agent's task title there, as in the agent row and the pane header.
            let mut model = self.model.locked();
            for tab in model
                .workspaces
                .iter_mut()
                .flat_map(|ws| ws.tabs.iter_mut())
                .filter(|t| t.id == tab)
            {
                tab.name_is_custom = false;
            }
        }
        let session = made["session"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| err("internal", "agent placement returned no session"))?
            .to_owned();
        let pane = made["pane"].as_str().map(String::from);
        if let Some(p) = &pane {
            let _ = self.set_agent_placement_title(p, name, automatic_name);
            if let Some(a) = &anchor {
                self.x_inner(|i| i.pane_parent.insert(p.clone(), a.clone()));
            }
            if pl.focus == Some(false) {
                if let Some(t) = &before_tab {
                    // Restoring the view the caller's own authorized spawn disturbed.
                    let _ = crate::access::as_embedding(|| {
                        self.call("tab.activate", json!({"tab": t}))
                    });
                }
                if let Some(f) = &before_focus {
                    let _ =
                        crate::access::as_embedding(|| self.call("pane.focus", json!({"pane": f})));
                }
            } else {
                let _ = crate::access::as_embedding(|| self.call("pane.focus", json!({"pane": p})));
            }
        }
        Ok(Placed {
            session,
            pane,
            placement,
        })
    }
}

/// Direct layout actions use a typed no-op when a tool's proposal cannot fit.
pub(crate) fn placement_refused(reply: &serde_json::Value) -> bool {
    reply["placement"]["reason"] == "minimum_size"
}
