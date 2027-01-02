//! Evaluate affected panes against the live PTY grid before publishing a layout change.

use crate::agents::lifecycle::{PaneCells, PlacementReason, PlacementResult, PlacementWhere};
use crate::sync::LockExt;
use crate::{
    layout::{Model, Tab},
    runtime::Runtime,
};
use std::collections::{BTreeMap, BTreeSet};

type Grid = (u16, u16);
type Rect = [f32; 4];

pub(in crate::runtime) enum PlacementTarget<'a> {
    Pane(&'a str),
    Tab(&'a str),
}

pub(crate) struct PlacementGrid {
    grid: Grid,
    rects: Vec<(String, Rect)>,
    pending: BTreeSet<String>,
    sizes: BTreeMap<String, Grid>,
}

impl Runtime {
    /// True when the window reported a tab too narrow for two panes of the smallest readable
    /// width. Without a report (no window) nothing is narrow.
    pub(in crate::runtime) fn tab_is_narrow(&self, tab: &str) -> bool {
        let two = self.setting_u64("agents.min_pane_columns", 50) * 2 + 1;
        self.st
            .placement_grids
            .locked()
            .get(tab)
            .is_some_and(|g| u64::from(g.grid.0) < two)
    }

    pub(crate) fn autobalance(&self) -> bool {
        self.settings
            .locked()
            .get("layout.autobalance")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// The only size policy for a tool's layout proposal, using tabs sized by a client.
    /// A pane already small may stay at its present size. A new pane, a pane moved to a
    /// different tab, or any pane made smaller must meet both minimums.
    pub(super) fn placement_guard(
        &self,
        before: &Model,
        after: &Model,
        target: Option<PlacementTarget<'_>>,
    ) -> Option<PlacementResult> {
        self.placement_with_grid(
            before,
            after,
            target,
            self.placement_minimum()?,
            |session| self.session(session)?.placement_grid(),
        )
    }

    pub(in crate::runtime) fn placement_minimum(&self) -> Option<PaneCells> {
        self.tool_placement().then(|| PaneCells {
            columns: self.setting_u64("agents.min_pane_columns", 50) as u16,
            lines: self.setting_u64("agents.min_pane_lines", 10) as u16,
        })
    }

    pub(in crate::runtime) fn placement_with_grid(
        &self,
        before: &Model,
        after: &Model,
        target: Option<PlacementTarget<'_>>,
        needed: PaneCells,
        session_grid: impl Fn(&str) -> Option<Grid>,
    ) -> Option<PlacementResult> {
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
        let new_pane = match target {
            Some(PlacementTarget::Pane(pane)) => Some(pane),
            _ => None,
        };
        let pane_tab = new_pane.and_then(|pane| after.tab_id_of_pane(pane));
        let target_tab = match target {
            Some(PlacementTarget::Tab(tab)) => Some(tab),
            _ => pane_tab.as_deref(),
        };
        let mut preferred = None;
        let mut other = None;
        for (_, tab) in changed {
            // All affected reports can refuse the edit. On success prefer the destination.
            let tab_is_target = target_tab.is_none_or(|id| id == tab.id);
            let passed = if tab_is_target {
                &mut preferred
            } else {
                &mut other
            };
            let old = previous.get(tab.id.as_str()).and_then(|(_, tab)| {
                Some((
                    *tab,
                    self.placement_tab_grid(before, tab, &sessions, &session_grid)?,
                ))
            });
            let Some(grid) = old.map(|(_, grid)| grid) else {
                // A startup grid and another tab's report tell us nothing about this tab.
                let pane = new_pane.filter(|_| pane_tab.as_deref() == Some(&tab.id));
                if pane.is_some() || (passed.is_none() && tab.root.is_some()) {
                    *passed = Some(PlacementResult {
                        reason: PlacementReason::SizeUnknown,
                        needed: needed.clone(),
                        available: None,
                        placed: match pane {
                            Some(pane) => PlacementWhere::Pane { pane: pane.into() },
                            None => PlacementWhere::Layout {
                                tab: tab.id.clone(),
                            },
                        },
                    });
                }
                continue;
            };
            let rects = placement_rects(after, tab, grid);
            let old = old.map(|(tab, grid)| placement_rects(before, tab, grid));

            for (pane, rect) in rects {
                let available = cells(rect, grid);
                let shrank = old
                    .as_ref()
                    .and_then(|rects| Some(cells(*rects.get(&pane)?, grid)))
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
                        available: Some(available),
                        placed: PlacementWhere::Unplaced,
                    });
                }
                let is_new = new_pane == Some(pane.as_str());
                if is_new || passed.is_none() {
                    *passed = Some(PlacementResult {
                        reason: PlacementReason::Placed,
                        needed: needed.clone(),
                        available: Some(available),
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
        preferred.or(other)
    }

    pub(super) fn agent_split_directions(
        &self,
        pane: &str,
        requested_grid: Option<Grid>,
        scheme: Option<crate::layout::InsertScheme>,
    ) -> Result<(&'static str, &'static str), crate::proto::ErrorBody> {
        use crate::layout::{Dir, split_direction};
        let model = self.model.locked().clone();
        let tab = model
            .tab_id_of_pane(pane)
            .ok_or_else(|| crate::runtime::err("not_found", format!("no tiled pane {pane}")))?;
        let tab = model.tab_ref(&tab).map_err(super::le)?;
        let sessions = model
            .panes
            .iter()
            .map(|p| (p.id.as_str(), p.session.as_str()))
            .collect();
        let grid = requested_grid.or_else(|| {
            self.placement_tab_grid(&model, tab, &sessions, |id| {
                self.session(id)?.placement_grid()
            })
        });
        let (dir, before) = model
            .auto_insertion(pane, grid, scheme)
            .map_err(super::le)?;
        let other = match dir {
            Dir::Right => Dir::Down,
            Dir::Down => Dir::Right,
        };
        Ok((split_direction(dir, before), split_direction(other, before)))
    }

    pub(crate) fn observe_placement_resize(&self, session: &str, size: Grid) {
        if !crate::access::acts_for_person(&crate::access::current()) {
            return;
        }
        let model = self.model.locked();
        let Some(pane) = model.panes.iter().find(|pane| pane.session == session) else {
            return;
        };
        let Some(tab) = model.tab_id_of_pane(&pane.id) else {
            return;
        };
        let pane = pane.id.clone();
        drop(model);
        self.store_placement_grid(&tab, size, &pane);
    }

    /// What the window reports replaces what resizes suggested. Panes are not marked as
    /// measured, so a PTY that has not caught up with the window cannot lower the grid.
    pub(super) fn store_reported_grid(&self, tab: &str, grid: Grid) {
        let model = self.model.locked();
        let Some(rects) = view_rects(&model, tab) else {
            return;
        };
        drop(model);
        self.st.placement_grids.locked().insert(
            tab.to_owned(),
            PlacementGrid {
                grid,
                rects,
                pending: BTreeSet::new(),
                sizes: BTreeMap::new(),
            },
        );
    }

    fn store_placement_grid(&self, tab: &str, size: Grid, pane: &str) {
        let cap = self.max_sessions();
        let model = self.model.locked();
        let Some(rects) = view_rects(&model, tab) else {
            return;
        };
        let mut cache = self.st.placement_grids.locked();
        if cache.len() >= cap {
            cache.retain(|id, _| model.tab_ref(id).is_ok_and(|tab| tab.root.is_some()));
        }
        let Some((_, rect)) = rects.iter().find(|(id, _)| id == pane) else {
            return;
        };
        let estimate = full_grid(size, *rect);
        let Some(basis) = cache.get_mut(tab) else {
            cache.insert(
                tab.to_owned(),
                PlacementGrid {
                    grid: estimate,
                    rects,
                    pending: BTreeSet::new(),
                    sizes: BTreeMap::from([(pane.to_owned(), size)]),
                },
            );
            return;
        };
        if basis.rects != rects {
            basis.pending = rects
                .iter()
                .filter(|(id, rect)| {
                    basis.pending.contains(id)
                        || !basis
                            .rects
                            .iter()
                            .any(|(old_id, old_rect)| old_id == id && old_rect[2..] == rect[2..])
                })
                .map(|(id, _)| id.clone())
                .collect();
            basis
                .sizes
                .retain(|id, _| rects.iter().any(|(pane, _)| pane == id));
            basis.rects = rects;
        }
        // Repeated dimensions from the old shape cannot establish growth. Wait for
        // evidence on each changed pane before lifting the previous whole-tab bound.
        if basis.pending.contains(pane)
            && basis.sizes.get(pane) == Some(&size)
            && (estimate.0 > basis.grid.0 || estimate.1 > basis.grid.1)
        {
            return;
        }
        basis.sizes.insert(pane.to_owned(), size);
        basis.pending.remove(pane);
        basis.grid = if basis.pending.is_empty() {
            estimate
        } else {
            min_grid(basis.grid, estimate)
        };
    }

    fn placement_tab_grid(
        &self,
        model: &Model,
        tab: &Tab,
        sessions: &BTreeMap<&str, &str>,
        session_grid: impl Fn(&str) -> Option<Grid>,
    ) -> Option<Grid> {
        let (grid, reported) = {
            let cache = self.st.placement_grids.locked();
            let basis = cache.get(&tab.id)?;
            (
                basis.grid,
                basis.sizes.keys().cloned().collect::<BTreeSet<_>>(),
            )
        };
        // A managed resize can make a reported pane's live PTY smaller. Startup
        // dimensions of panes the client has never sized cannot constrain the report.
        let grid = view_rects(model, &tab.id)?
            .into_iter()
            .filter(|(pane, _)| reported.contains(pane))
            .filter_map(|(pane, rect)| {
                let size = session_grid(sessions.get(pane.as_str())?)?;
                (size.0 != 0 && size.1 != 0).then(|| full_grid(size, rect))
            })
            .fold(grid, min_grid);
        Some(grid)
    }
}

impl PlacementResult {
    pub(crate) fn refused(&self) -> bool {
        matches!(self.reason, PlacementReason::MinimumSize)
    }

    pub(crate) fn size(&self) -> Option<Grid> {
        self.available
            .as_ref()
            .map(|grid| (grid.columns, grid.lines))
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

fn view_rects(model: &Model, tab: &str) -> Option<Vec<(String, Rect)>> {
    let mut rects = model.tab_rects(tab).ok()?;
    rects.retain(|(_, r)| r[0] < 1.0 && r[0] + r[2] > 0.0 && r[2] > 0.0 && r[3] > 0.0);
    Some(rects)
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
