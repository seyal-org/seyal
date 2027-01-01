//! Evaluate affected panes against the live PTY grid before publishing a layout change.

use super::{PaneCells, PlacementReason, PlacementResult, PlacementWhere};
use crate::sync::LockExt;
use crate::{
    layout::{Model, Tab},
    runtime::Runtime,
};
use std::collections::BTreeMap;

type Grid = (u16, u16);
type Rect = [f32; 4];

#[derive(Default)]
pub(crate) struct PlacementProbe<'a> {
    pub pane: Option<&'a str>,
    /// A new tab's explicitly requested grid, or the initial grid when no view exists.
    pub grid: Option<Grid>,
}

struct TabGrid {
    workspace: String,
    grid: Option<Grid>,
}

impl Runtime {
    pub(crate) fn autobalance(&self) -> bool {
        self.settings
            .locked()
            .get("layout.autobalance")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// The only size policy for a tool's layout proposal. A pane already small may stay at
    /// its present size. A new pane, a pane moved to a different tab, or any pane made smaller
    /// must meet both minimums. Compare settled trees so balancing and gaps are accounted for.
    pub(crate) fn placement_guard(
        &self,
        before: &Model,
        after: &Model,
        probe: PlacementProbe<'_>,
    ) -> Option<PlacementResult> {
        if !super::tool_placement() {
            return None;
        }
        let needed = PaneCells {
            columns: self.setting_u64("agents.min_pane_columns", 50) as u16,
            lines: self.setting_u64("agents.min_pane_lines", 10) as u16,
        };
        let previous: BTreeMap<_, _> = tabs(before)
            .map(|(workspace, tab)| (tab.id.as_str(), (workspace, tab)))
            .collect();
        let changed: Vec<_> = tabs(after)
            .filter(|(workspace, tab)| {
                previous
                    .get(tab.id.as_str())
                    .is_none_or(|(old_workspace, old)| {
                        old_workspace != workspace
                            || old.root != tab.root
                            || old.layout_mode != tab.layout_mode
                            || old.column_width != tab.column_width
                            || old.gap_cells != tab.gap_cells
                            || old.floating != tab.floating
                    })
            })
            .collect();
        if changed.is_empty() {
            return None;
        }

        let sessions = before
            .panes
            .iter()
            .map(|p| (p.id.as_str(), p.session.as_str()))
            .collect::<BTreeMap<_, _>>();
        let tab_grids: BTreeMap<_, _> = tabs(before)
            .map(|(workspace, tab)| {
                let grid = self.placement_tab_grid(before, tab, &sessions);
                (
                    tab.id.as_str(),
                    TabGrid {
                        workspace: workspace.to_owned(),
                        grid,
                    },
                )
            })
            .collect();
        let active_grid = before
            .workspaces
            .get(before.active_workspace)
            .and_then(|workspace| workspace.tabs.get(workspace.active_tab))
            .and_then(|tab| tab_grids.get(tab.id.as_str())?.grid);
        let mut passed = None;
        for (workspace, tab) in changed {
            let fallback = || {
                before
                    .workspaces
                    .iter()
                    .find(|w| w.id == workspace)
                    .and_then(|w| w.tabs.get(w.active_tab))
                    .and_then(|t| tab_grids.get(t.id.as_str())?.grid)
                    .or(active_grid)
            };
            let measured = tab_grids
                .get(tab.id.as_str())
                .filter(|view| view.workspace == workspace)
                .and_then(|view| view.grid);
            let grid = match (measured, probe.grid) {
                (Some(grid), _) => grid,
                (None, Some(requested)) => {
                    fallback().map_or(requested, |view| min_grid(view, requested))
                }
                (None, None) => fallback().unwrap_or((80, 24)),
            };
            let rects = placement_rects(after, tab, grid);
            let old = previous.get(tab.id.as_str()).and_then(|(_, tab)| {
                let old_grid = tab_grids.get(tab.id.as_str())?.grid?;
                Some((old_grid, placement_rects(before, tab, old_grid)))
            });

            for (pane, rect) in rects {
                let available = cells(rect, grid);
                let shrank = old
                    .as_ref()
                    .and_then(|(grid, rects)| Some(cells(*rects.get(&pane)?, *grid)))
                    .is_none_or(|old| {
                        available.columns < old.columns || available.lines < old.lines
                    });
                if !shrank {
                    continue;
                }
                if available.columns < needed.columns || available.lines < needed.lines {
                    return Some(PlacementResult {
                        reason: PlacementReason::MinimumSize,
                        needed,
                        available,
                        placed: PlacementWhere::Unplaced,
                    });
                }
                let is_new = probe.pane == Some(pane.as_str());
                if is_new || passed.is_none() {
                    passed = Some(PlacementResult {
                        reason: PlacementReason::Placed,
                        needed: needed.clone(),
                        available,
                        placed: if is_new {
                            PlacementWhere::Pane { pane }
                        } else {
                            PlacementWhere::Layout {
                                tab: tab.id.clone(),
                            }
                        },
                    });
                }
            }
        }
        passed
    }

    /// Keep the tab's last known grid while a topology edit is waiting for the client to
    /// resize its PTYs. A stale full-width PTY must never imply a larger tab after a split.
    pub(crate) fn seed_placement_grid(&self, tab: &str, session: &str) {
        if let Some(grid) = self
            .session(session)
            .and_then(|session| session.placement_grid())
        {
            self.store_placement_grid(tab.to_owned(), grid, None);
        }
    }

    pub(crate) fn observe_placement_resize(&self, session: &str, size: Grid) {
        if super::tool_placement() {
            return;
        }
        let basis = {
            let model = self.model.locked();
            let Some(pane) = model.panes.iter().find(|pane| pane.session == session) else {
                return;
            };
            let Some(tab) = model.tab_id_of_pane(&pane.id) else {
                return;
            };
            let Some(rect) = model
                .tab_rects(&tab)
                .ok()
                .and_then(|rects| rects.into_iter().find(|(id, _)| id == &pane.id))
                .map(|(_, rect)| rect)
            else {
                return;
            };
            (tab, rect)
        };
        self.store_placement_grid(basis.0, size, Some(basis.1));
    }

    fn store_placement_grid(&self, tab: String, grid: Grid, rect: Option<Rect>) {
        let cap = self.max_sessions();
        let model = self.model.locked();
        let mut cache = self.st.placement_grids.locked();
        if cache.len() >= cap {
            cache.retain(|id, _| model.tab_ref(id).is_ok_and(|tab| tab.root.is_some()));
        }
        if let Some(rect) = rect {
            let previous = cache.get(&tab).copied().unwrap_or(grid);
            let estimate = full_grid(grid, rect);
            // A resize already queued by the client may describe the previous topology.
            // Only a full-span pane can show growth on that axis without extrapolation.
            let bounded = |estimated: u16, previous: u16, share: f32| {
                if share >= 1.0 {
                    estimated
                } else {
                    estimated.min(previous)
                }
            };
            cache.insert(
                tab,
                (
                    bounded(estimate.0, previous.0, rect[2]),
                    bounded(estimate.1, previous.1, rect[3]),
                ),
            );
        } else {
            cache.entry(tab).or_insert(grid);
        }
    }

    fn placement_tab_grid(
        &self,
        model: &Model,
        tab: &Tab,
        sessions: &BTreeMap<&str, &str>,
    ) -> Option<Grid> {
        let basis = self.st.placement_grids.locked().get(&tab.id).copied();
        let measured = model
            .tab_rects(&tab.id)
            .ok()?
            .into_iter()
            .filter(|(_, r)| r[0] < 1.0 && r[0] + r[2] > 0.0 && r[2] > 0.0 && r[3] > 0.0)
            .filter_map(|(pane, r)| {
                let size = self
                    .session(sessions.get(pane.as_str())?)?
                    .placement_grid()?;
                if size.0 == 0 || size.1 == 0 {
                    return None;
                }
                // Measuring a restored tab before a client sizes it cannot establish the
                // whole-tab grid. Its PTYs still have their startup sizes.
                Some(if basis.is_some() {
                    full_grid(size, r)
                } else {
                    size
                })
            })
            .reduce(min_grid);
        match (basis, measured) {
            (Some(basis), Some(live)) => Some(min_grid(basis, live)),
            (basis, measured) => measured.or(basis),
        }
    }
}

impl PlacementResult {
    pub(crate) fn refused(&self) -> bool {
        matches!(self.reason, PlacementReason::MinimumSize)
    }

    pub(crate) fn size(&self) -> Grid {
        (self.available.columns, self.available.lines)
    }

    pub(crate) fn set_pane(&mut self, pane: &str) {
        self.placed = PlacementWhere::Pane { pane: pane.into() };
    }
}

fn tabs(model: &Model) -> impl Iterator<Item = (&str, &Tab)> {
    model
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().map(|t| (w.id.as_str(), t)))
}

fn placement_rects(model: &Model, tab: &Tab, grid: Grid) -> BTreeMap<String, Rect> {
    let mut unzoomed;
    let model = if tab.zoomed.is_some() {
        unzoomed = model.clone();
        if let Some(tab) = unzoomed
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|entry| entry.id == tab.id)
        {
            tab.zoomed = None;
        }
        &unzoomed
    } else {
        model
    };
    match model.tab_rects_for_grid(&tab.id, grid.0, grid.1) {
        Ok(rects) => rects.into_iter().collect(),
        Err(_) => model
            .tab_rects(&tab.id)
            .unwrap_or_default()
            .into_iter()
            .map(|(id, _)| (id, [0.0; 4]))
            .collect(),
    }
}

fn full_grid(size: Grid, rect: Rect) -> Grid {
    let full = |cells, fraction: f32| (f32::from(cells) / fraction + 0.001).floor() as u16;
    (full(size.0, rect[2]), full(size.1, rect[3]))
}

fn min_grid(a: Grid, b: Grid) -> Grid {
    (a.0.min(b.0), a.1.min(b.1))
}

fn cells(rect: Rect, grid: Grid) -> PaneCells {
    let count = |dimension, fraction: f32| (f32::from(dimension) * fraction + 0.001).floor() as u16;
    PaneCells {
        columns: count(grid.0, rect[2]),
        lines: count(grid.1, rect[3]),
    }
}
