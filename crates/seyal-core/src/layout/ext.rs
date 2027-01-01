//! More layout operations (MUX): autobalance, neighbours, previews, reveal and
//! lookups. Kept apart from the core tree operations in the parent module.

use super::{Dir, LayoutError, Model, Node, R, Tab, nf};

/// The ratio of the split whose border lies on one side of `pane` (a split of `want` direction
/// where the pane is in its first child when `in_first`), and that split's rectangle.
fn find_border<'a>(
    node: &'a mut Node,
    rect: [f32; 4],
    pane: &str,
    want: Dir,
    in_first: bool,
    float: Option<&str>,
) -> Option<(&'a mut f32, [f32; 4])> {
    let Node::Split { dir, ratio, a, b } = node else {
        return None;
    };
    // A split holding the floating pane is no border: the other child has all of its room.
    let is_float = |n: &Node| matches!(n, Node::Pane { pane } if Some(pane.as_str()) == float);
    if is_float(a) || is_float(b) {
        let rest = if is_float(a) { b } else { a };
        return find_border(rest, rect, pane, want, in_first, float);
    }
    let in_a = {
        let mut v = Vec::new();
        a.panes(&mut v);
        v.iter().any(|p| p == pane)
    };
    let [x, y, w, h] = rect;
    let (ra, rb) = match dir {
        Dir::Right => (
            [x, y, w * *ratio, h],
            [x + w * *ratio, y, w * (1. - *ratio), h],
        ),
        Dir::Down => (
            [x, y, w, h * *ratio],
            [x, y + h * *ratio, w, h * (1. - *ratio)],
        ),
    };
    // Prefer the nearest border: look inside the child holding the pane first.
    let inner = if in_a {
        find_border(a, ra, pane, want, in_first, float)
    } else {
        find_border(b, rb, pane, want, in_first, float)
    };
    match inner {
        Some(found) => Some(found),
        None if *dir == want && in_a == in_first => Some((ratio, rect)),
        None => None,
    }
}

/// Marks a master-stack tab in [`Model::shapes`].
const MASTER: char = '*';

impl Model {
    pub(super) fn tab_mut(&mut self, tab: &str) -> R<&mut Tab> {
        self.workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))
    }

    pub fn tab_ref(&self, tab: &str) -> R<&Tab> {
        self.workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))
    }

    pub fn collapse_tab(&mut self, workspace: &str, tab: &str, collapsed: bool) -> R<()> {
        let t = self
            .ws_mut(workspace)?
            .tabs
            .iter_mut()
            .find(|t| t.id == tab)
            .ok_or_else(|| {
                LayoutError::NotFound(format!("no tab {tab} in workspace {workspace}"))
            })?;
        t.collapsed = Some(collapsed);
        Ok(())
    }

    /// Overrides the `layout.autobalance` setting for one tab (`None` goes back to the setting).
    pub fn set_autobalance(&mut self, tab: &str, on: Option<bool>) -> R<()> {
        self.tab_mut(tab)?.autobalance = on;
        if on == Some(true) {
            self.balance(tab)?;
        }
        Ok(())
    }

    /// The shape of every tab's layout (panes and split directions, not ratios), to notice a
    /// topology change. A master-stack tab's starts with [`MASTER`].
    pub fn shapes(&self) -> std::collections::BTreeMap<String, String> {
        fn shape(n: &Node, out: &mut String) {
            match n {
                Node::Pane { pane } => {
                    out.push_str(pane);
                    out.push(',');
                }
                Node::Split { dir, a, b, .. } => {
                    out.push(if *dir == Dir::Right { '(' } else { '[' });
                    shape(a, out);
                    shape(b, out);
                    out.push(')');
                }
            }
        }
        self.workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .map(|t| {
                let mut s = String::new();
                if t.layout_mode == super::LayoutMode::MasterStack {
                    s.push(MASTER);
                }
                if let Some(r) = &t.root {
                    shape(r, &mut s);
                }
                if let Some(f) = t.live_float() {
                    s.push('~');
                    s.push_str(&f.pane);
                }
                (t.id.clone(), s)
            })
            .collect()
    }

    /// After a change: every tab whose shape differs from `before` is unzoomed (a pane added,
    /// removed or moved ends the zoom) and, unless autobalance is off for it, equalized. A tab
    /// whose shape did not change keeps the ratios the person dragged.
    pub fn settle_topology(
        &mut self,
        before: &std::collections::BTreeMap<String, String>,
        default_autobalance: bool,
    ) {
        self.heal_floats();
        let now = self.shapes();
        for (id, shape) in &now {
            if before.get(id) == Some(shape) {
                continue;
            }
            let Ok(t) = self.tab_mut(id) else { continue };
            t.zoomed = None;
            t.zoomed_by = None;
            let balance = t.autobalance.unwrap_or(default_autobalance);
            match t.layout_mode {
                super::LayoutMode::Bsp if balance => {
                    let _ = self.balance(id);
                }
                // One master with its share (the first pane, also when the last one closed), the
                // other panes equal. A tab that only now became master-stack is already so.
                super::LayoutMode::MasterStack if balance => {
                    let was = before.get(id).and_then(|s| s.strip_prefix(MASTER));
                    if let (Some(was), Some(current), Some(root)) =
                        (was, shape.strip_prefix(MASTER), &t.root)
                    {
                        // Rotating a split keeps both its leaves and their grouping. Preserve
                        // the explicit direction instead of rebuilding the previous arrangement.
                        let axes_ignored = |byte| if byte == b'[' { b'(' } else { byte };
                        if was
                            .bytes()
                            .map(axes_ignored)
                            .eq(current.bytes().map(axes_ignored))
                        {
                            continue;
                        }
                        let dir = if was.starts_with('[') {
                            Dir::Down
                        } else {
                            Dir::Right
                        };
                        let mut panes = Vec::new();
                        root.panes(&mut panes);
                        t.root = Node::master_stack(&panes, dir, t.master_ratio);
                    }
                }
                _ => {}
            }
        }
    }

    /// Swaps a pane with its neighbour in a direction; both keep their sessions and the focus
    /// stays with the moved pane.
    pub fn nudge(&mut self, pane: &str, direction: &str) -> R<String> {
        let other = self.directional_target(pane, direction, false)?;
        self.swap_panes(pane, &other)?;
        self.focus(pane)?;
        Ok(other)
    }

    /// Splits `target` with the new pane before it (`left`, `up`) or after it (`right`, `down`).
    /// `ratio` is the share the existing pane keeps.
    pub fn split_toward(
        &mut self,
        target: &str,
        direction: &str,
        ratio: f32,
        session: &str,
    ) -> R<String> {
        let (dir, before) = match direction {
            "right" => (Dir::Right, false),
            "down" => (Dir::Down, false),
            "left" => (Dir::Right, true),
            "up" => (Dir::Down, true),
            _ => {
                return Err(LayoutError::Invalid(
                    "dir must be right, down, left or up".into(),
                ));
            }
        };
        let share = if before { 1. - ratio } else { ratio };
        let id = self.split(target, dir, share, session)?;
        if before {
            let t = self.tab_of_pane(&id)?;
            let mode = t.layout_mode;
            if let Some(root) = &mut t.root {
                let mut panes = Vec::new();
                root.panes(&mut panes);
                // Splitting the master adds to the stack; it does not make the new pane master.
                let of_master = panes.first().is_some_and(|first| first == target);
                if mode != super::LayoutMode::MasterStack || !of_master {
                    root.swap_new_first(&id);
                }
            }
        }
        Ok(id)
    }

    /// Where the next split of `pane` would go, without making it.
    pub fn split_preview(&self, pane: &str, dir: Option<&str>, ratio: f32) -> R<serde_json::Value> {
        let tab_id = self
            .tab_id_of_pane(pane)
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let t = self.tab_ref(&tab_id)?;
        let rect = self
            .tab_rects(&tab_id)?
            .into_iter()
            .find(|(id, _)| id == pane)
            .map(|(_, r)| r)
            .ok_or_else(|| LayoutError::Invalid(format!("pane {pane} is hidden")))?;
        let (dir, pending) = match (dir, t.split_preselect) {
            (Some(d), _) => (d.to_string(), false),
            (None, Some(Dir::Right)) => ("right".into(), true),
            (None, Some(Dir::Down)) => ("down".into(), true),
            (None, None) => ("right".into(), false),
        };
        let [x, y, w, h] = rect;
        let (old, new) = match dir.as_str() {
            "right" => (
                [x, y, w * ratio, h],
                [x + w * ratio, y, w * (1. - ratio), h],
            ),
            "left" => (
                [x + w * (1. - ratio), y, w * ratio, h],
                [x, y, w * (1. - ratio), h],
            ),
            "down" => (
                [x, y, w, h * ratio],
                [x, y + h * ratio, w, h * (1. - ratio)],
            ),
            "up" => (
                [x, y + h * (1. - ratio), w, h * ratio],
                [x, y, w, h * (1. - ratio)],
            ),
            _ => {
                return Err(LayoutError::Invalid(
                    "dir must be right, down, left or up".into(),
                ));
            }
        };
        Ok(
            serde_json::json!({"pane": pane, "dir": dir, "from_preselect": pending,
            "existing": old, "new": new}),
        )
    }

    /// The panes touching each side of `pane`, and its rectangle.
    pub fn neighbors(&self, pane: &str) -> R<serde_json::Value> {
        let tab_id = self
            .tab_id_of_pane(pane)
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let rects = self.tab_rects(&tab_id)?;
        let me = rects
            .iter()
            .find(|(id, _)| id == pane)
            .map(|(_, r)| *r)
            .ok_or_else(|| LayoutError::Invalid(format!("pane {pane} is hidden")))?;
        const EPS: f32 = 1e-3;
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a0.max(b0) < a1.min(b1) - EPS;
        let mut out = serde_json::Map::new();
        for side in ["left", "right", "up", "down"] {
            let ids: Vec<&str> = rects
                .iter()
                .filter(|(id, r)| {
                    id != pane
                        && match side {
                            "left" => {
                                (r[0] + r[2] - me[0]).abs() < EPS + 0.02
                                    && overlap(r[1], r[1] + r[3], me[1], me[1] + me[3])
                            }
                            "right" => {
                                (r[0] - (me[0] + me[2])).abs() < EPS + 0.02
                                    && overlap(r[1], r[1] + r[3], me[1], me[1] + me[3])
                            }
                            "up" => {
                                (r[1] + r[3] - me[1]).abs() < EPS + 0.02
                                    && overlap(r[0], r[0] + r[2], me[0], me[0] + me[2])
                            }
                            _ => {
                                (r[1] - (me[1] + me[3])).abs() < EPS + 0.02
                                    && overlap(r[0], r[0] + r[2], me[0], me[0] + me[2])
                            }
                        }
                })
                .map(|(id, _)| id.as_str())
                .collect();
            out.insert(side.into(), serde_json::json!(ids));
        }
        let edges = serde_json::json!({
            "left": me[0] <= EPS, "top": me[1] <= EPS,
            "right": me[0] + me[2] >= 1. - EPS, "bottom": me[1] + me[3] >= 1. - EPS});
        Ok(
            serde_json::json!({"pane": pane, "tab": tab_id, "rect": me, "neighbors": out, "on_edge": edges}),
        )
    }

    /// Makes `pane` visible and focused: switches to its workspace and tab and unzooms
    /// another pane that would hide it.
    pub fn reveal(&mut self, pane: &str) -> R<serde_json::Value> {
        let tab_id = self
            .tab_id_of_pane(pane)
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        self.activate_tab(&tab_id)?;
        let t = self.tab_mut(&tab_id)?;
        let mut unzoomed = false;
        if t.zoomed.as_deref().is_some_and(|z| z != pane) {
            t.zoomed = None;
            t.zoomed_by = None;
            unzoomed = true;
        }
        t.set_focus(pane);
        Ok(serde_json::json!({"pane": pane, "tab": tab_id, "unzoomed": unzoomed}))
    }

    /// Whether `pane` is in the tab that is showing now (the active tab of the active workspace).
    pub fn pane_is_shown(&self, pane: &str) -> bool {
        let shown = self
            .workspaces
            .get(self.active_workspace)
            .and_then(|w| w.tabs.get(w.active_tab))
            .map(|t| t.id.as_str());
        shown.is_some() && self.tab_id_of_pane(pane).as_deref() == shown
    }

    /// All workspaces as a summary.
    pub fn workspace_summaries(&self) -> Vec<serde_json::Value> {
        self.workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| {
                serde_json::json!({"workspace": w.id, "name": w.name, "active": i == self.active_workspace,
                    "collapsed": w.collapsed, "slot": w.quick_slot, "tabs": w.tabs.len(), "color": w.color,
                    "active_tab": w.tabs.get(w.active_tab).map(|t| t.id.clone()),
                    "cwd": w.cwd, "env_keys": w.env.keys().collect::<Vec<_>>()})
            })
            .collect()
    }

    pub fn tab_summaries(&self, workspace: Option<&str>) -> R<Vec<serde_json::Value>> {
        if let Some(w) = workspace
            && !self.workspaces.iter().any(|x| x.id == w)
        {
            return nf("workspace", w);
        }
        Ok(self
            .workspaces
            .iter()
            .filter(|w| workspace.is_none_or(|x| w.id == x))
            .flat_map(|w| {
                w.tabs.iter().enumerate().map(move |(i, t)| {
                    let mut panes = Vec::new();
                    if let Some(r) = &t.root {
                        r.panes(&mut panes);
                    }
                    serde_json::json!({"tab": t.id, "name": t.name, "workspace": w.id, "index": i,
                        "active": w.tabs.get(w.active_tab).is_some_and(|a| a.id == t.id),
                        "focus": t.focus, "zoomed": t.zoomed, "panes": panes, "collapsed": t.collapsed})
                })
            })
            .collect())
    }

    pub fn rename_workspace(&mut self, id: &str, name: &str) -> R<()> {
        super::check_name(name)?;
        self.ws_mut(id)?.name = name.into();
        Ok(())
    }

    /// Focuses a pane; if another pane is zoomed, `policy` decides: `unzoom` shows the layout
    /// again, `follow` zooms the newly focused pane, `keep` leaves the zoom (the focus is only
    /// recorded). Returns the zoomed pane afterwards.
    pub fn focus_with_zoom_policy(&mut self, pane: &str, policy: &str) -> R<Option<String>> {
        let t = self.tab_of_pane(pane)?;
        if let Some(z) = t.zoomed.clone()
            && z != pane
        {
            match policy {
                "follow" => t.zoomed = Some(pane.into()),
                "keep" => {}
                _ => {
                    t.zoomed = None;
                    t.zoomed_by = None;
                }
            }
        }
        t.set_focus(pane);
        Ok(t.zoomed.clone())
    }

    /// Zooms or un-zooms, remembering which client did it.
    pub fn zoom_by(&mut self, pane: &str, on: bool, by: Option<String>) -> R<()> {
        self.zoom(pane, on)?;
        self.tab_of_pane(pane)?.zoomed_by = if on { by } else { None };
        Ok(())
    }

    /// Chooses the master-stack orientation for a viewport and checks that every pane would keep
    /// at least `min_cells` in each direction. Returns whether the master goes on top.
    pub fn master_stack_fit(
        &self,
        tab: &str,
        ratio: f32,
        grid: (u16, u16),
        min_cells: u16,
        orientation: &str,
    ) -> R<bool> {
        let t = self.tab_ref(tab)?;
        let n = t.root.as_ref().map_or(0, |r| {
            let mut v = Vec::new();
            r.panes(&mut v);
            v.len()
        });
        if n < 2 {
            return Err(LayoutError::Invalid(
                "master-stack needs at least two panes".into(),
            ));
        }
        let (cols, rows) = (f32::from(grid.0), f32::from(grid.1));
        // A cell is about twice as tall as wide: fewer columns than twice the rows is portrait.
        let top = match orientation {
            "top" => true,
            "left" => false,
            "auto" => cols < rows * 2.0,
            _ => {
                return Err(LayoutError::Invalid(
                    "orientation is auto, left or top".into(),
                ));
            }
        };
        let min = f32::from(min_cells);
        let stack = (n - 1) as f32;
        let (master, side, along, across) = if top {
            (rows * ratio, rows * (1. - ratio), cols / stack, cols)
        } else {
            (cols * ratio, cols * (1. - ratio), rows / stack, rows)
        };
        for (what, cells) in [
            ("master", master),
            ("stack", side),
            ("stacked pane", along),
            ("pane", across),
        ] {
            if cells + 1e-3 < min {
                return Err(LayoutError::Invalid(format!(
                    "{what} would be {cells:.0} cells, below the minimum of {min_cells}"
                )));
            }
        }
        Ok(top)
    }

    /// Moves the shared border on `edge` of `pane` by `delta_cells` (positive grows the pane),
    /// keeping both sides at least `min_cells`. Returns the cells actually moved.
    pub fn resize_edge(
        &mut self,
        pane: &str,
        edge: &str,
        delta_cells: i32,
        grid: (u16, u16),
        min_cells: u16,
    ) -> R<serde_json::Value> {
        let tab_id = self
            .tab_id_of_pane(pane)
            .ok_or_else(|| LayoutError::NotFound(format!("no pane {pane}")))?;
        let (want_dir, in_first) = match edge {
            "right" => (Dir::Right, true),
            "left" => (Dir::Right, false),
            "down" => (Dir::Down, true),
            "up" => (Dir::Down, false),
            _ => {
                return Err(LayoutError::Invalid(
                    "edge is left, right, up or down".into(),
                ));
            }
        };
        let t = self.tab_mut(&tab_id)?;
        let float = t.live_float().map(|f| f.pane.clone());
        if float.as_deref() == Some(pane) {
            return Err(LayoutError::Invalid(
                "a floating pane has no shared border; use pane.float_rect".into(),
            ));
        }
        let root = t
            .root
            .as_mut()
            .ok_or_else(|| LayoutError::Invalid("pane is not tiled".into()))?;
        let (ratio, rect) = find_border(
            root,
            [0., 0., 1., 1.],
            pane,
            want_dir,
            in_first,
            float.as_deref(),
        )
        .ok_or_else(|| {
            LayoutError::Invalid("that edge is the edge of the tab, it has no shared border".into())
        })?;
        let total = match want_dir {
            Dir::Right => rect[2] * f32::from(grid.0),
            Dir::Down => rect[3] * f32::from(grid.1),
        };
        if total < f32::from(min_cells) * 2.0 {
            return Err(LayoutError::Invalid(
                "the two sides cannot both keep the minimum size".into(),
            ));
        }
        let before = *ratio * total;
        let sign = if in_first { 1.0 } else { -1.0 };
        let wanted = before + sign * delta_cells as f32;
        let min = f32::from(min_cells);
        let clamped = wanted.clamp(min, total - min);
        *ratio = clamped / total;
        let moved = ((clamped - before) * sign).round() as i32;
        Ok(
            serde_json::json!({"moved_cells": moved, "requested_cells": delta_cells,
            "clamped": moved != delta_cells, "ratio": *ratio}),
        )
    }

    pub fn tab_node(&self, tab: &str) -> R<Option<&Node>> {
        Ok(self.tab_ref(tab)?.root.as_ref())
    }
}
