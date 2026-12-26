//! Layout schemes and geometry: auto-split, master/stack, columns, gaps and resizing.

use super::{tree::choose_insertion, *};

impl Model {
    /// `grid` is the tab area in cells (columns, rows); without it a typical window is assumed.
    pub fn auto_split(&mut self, pane: &str, session: &str, grid: Option<(u16, u16)>) -> R<String> {
        self.auto_split_with(pane, session, grid, None)
    }

    /// Like `auto_split`, with the insertion scheme given instead of the tab's own.
    pub fn auto_split_with(
        &mut self,
        pane: &str,
        session: &str,
        grid: Option<(u16, u16)>,
        scheme: Option<InsertScheme>,
    ) -> R<String> {
        let tab_id = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| {
                t.root.as_ref().is_some_and(|r| {
                    let mut ids = Vec::new();
                    r.panes(&mut ids);
                    ids.iter().any(|id| id == pane)
                })
            })
            .map(|t| t.id.clone())
            .ok_or_else(|| LayoutError::NotFound(format!("no tiled pane {pane}")))?;
        let rect = self
            .tab_rects(&tab_id)?
            .into_iter()
            .find(|(id, _)| id == pane)
            .map(|(_, r)| r)
            .ok_or_else(|| {
                LayoutError::Invalid(format!("pane {pane} has no visible split rectangle"))
            })?;
        let tab = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab_id)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab_id}")))?;
        let mut panes = Vec::new();
        if let Some(root) = &tab.root {
            root.panes(&mut panes);
        }
        let depth = tab
            .root
            .as_ref()
            .map_or(0, |r| r.depth_of(pane).unwrap_or(0));
        let preselect = tab.split_preselect;
        let (dir, before) = match preselect {
            Some(d) => (d, false),
            None => choose_insertion(
                scheme.unwrap_or(tab.insert_scheme),
                panes.len(),
                depth,
                rect,
                grid,
            ),
        };
        let id = self.split(pane, dir, 0.5, session)?;
        if before {
            // The new pane goes first (left or above): swap the two children of the new split.
            for w in &mut self.workspaces {
                for t in &mut w.tabs {
                    if t.id == tab_id
                        && let Some(root) = &mut t.root
                    {
                        root.swap_new_first(&id);
                    }
                }
            }
        }
        Ok(id)
    }

    pub fn set_insert_scheme(&mut self, tab: &str, scheme: InsertScheme) -> R<()> {
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        t.insert_scheme = scheme;
        Ok(())
    }

    pub fn set_split_preselect(&mut self, tab: &str, dir: Option<Dir>) -> R<()> {
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        t.split_preselect = dir;
        Ok(())
    }

    pub fn rotate_split(&mut self, pane: &str) -> R<()> {
        fn go(n: &mut Node, p: &str) -> bool {
            if let Node::Split { dir, a, b, .. } = n {
                let mut ids = Vec::new();
                a.panes(&mut ids);
                let mut other = Vec::new();
                b.panes(&mut other);
                if ids.iter().chain(other.iter()).any(|x| x == p) {
                    if go(a, p) || go(b, p) {
                        return true;
                    }
                    *dir = match dir {
                        Dir::Right => Dir::Down,
                        Dir::Down => Dir::Right,
                    };
                    return true;
                }
            }
            false
        }
        let t = self.tab_of_pane(pane)?;
        if t.root.as_mut().is_some_and(|r| go(r, pane)) {
            Ok(())
        } else {
            Err(LayoutError::Invalid("pane has no split to rotate".into()))
        }
    }

    pub fn set_master_stack(&mut self, tab: &str, ratio: f32) -> R<()> {
        self.set_master_stack_in(tab, ratio, false)
    }

    /// Master-stack with the master on the left (`top` false) or on top (`top` true, for a
    /// portrait viewport) and the other panes stacked beside it.
    pub fn set_master_stack_in(&mut self, tab: &str, ratio: f32, top: bool) -> R<()> {
        let (master_dir, stack_dir) = if top {
            (Dir::Down, Dir::Right)
        } else {
            (Dir::Right, Dir::Down)
        };
        if !(0.2..=0.8).contains(&ratio) {
            return Err(LayoutError::Invalid(
                "master ratio must be within 0.2..=0.8".into(),
            ));
        }
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        if t.layout_mode == LayoutMode::MasterStack && ratio == t.master_ratio {
            let mut restored = t.previous_root.take();
            if let Some(current) = &t.root {
                let mut now = Vec::new();
                let mut was = Vec::new();
                current.panes(&mut now);
                if let Some(root) = &restored {
                    root.panes(&mut was);
                }
                for id in now.into_iter().filter(|id| !was.contains(id)) {
                    restored = Some(match restored {
                        Some(root) => Node::Split {
                            dir: Dir::Right,
                            ratio: 0.5,
                            a: Box::new(root),
                            b: Box::new(Node::Pane { pane: id }),
                        },
                        None => Node::Pane { pane: id },
                    });
                }
            }
            t.root = restored;
            t.layout_mode = LayoutMode::Bsp;
            return Ok(());
        }
        if t.layout_mode == LayoutMode::MasterStack {
            t.master_ratio = ratio;
            if let Some(Node::Split { ratio: current, .. }) = &mut t.root {
                *current = ratio;
            }
            return Ok(());
        }
        let Some(root) = t.root.clone() else {
            return Err(LayoutError::Invalid(
                "master-stack needs tiled panes".into(),
            ));
        };
        let mut ids = Vec::new();
        root.panes(&mut ids);
        if ids.len() < 2 {
            return Err(LayoutError::Invalid(
                "master-stack needs at least two panes".into(),
            ));
        }
        let mut stack = Node::Pane {
            pane: ids[1].clone(),
        };
        for id in ids.iter().skip(2) {
            stack = Node::Split {
                dir: stack_dir,
                ratio: 0.5,
                a: Box::new(stack),
                b: Box::new(Node::Pane { pane: id.clone() }),
            };
        }
        // The chain above is left-leaning, so a flat `1/(n-1)` ratio gives the panes wildly
        // unequal shares (the deepest pane keeps half the stack). Setting each split's ratio from
        // its pane counts makes every stacked pane the same size.
        stack.equalize_area();
        t.previous_root = Some(root);
        t.root = Some(Node::Split {
            dir: master_dir,
            ratio,
            a: Box::new(Node::Pane {
                pane: ids[0].clone(),
            }),
            b: Box::new(stack),
        });
        t.master_ratio = ratio;
        t.layout_mode = LayoutMode::MasterStack;
        Ok(())
    }

    pub fn set_columns(&mut self, tab: &str, width: f32) -> R<()> {
        if !(0.2..=1.0).contains(&width) {
            return Err(LayoutError::Invalid(
                "column width must be within 0.2..=1.0".into(),
            ));
        }
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        t.layout_mode = LayoutMode::Columns;
        t.column_width = width;
        Ok(())
    }

    pub fn scroll_columns(&mut self, tab: &str, offset: isize) -> R<usize> {
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        let columns = t.column_panes().len();
        let max = columns.saturating_sub(1);
        t.scroll_offset =
            ((t.column_offset(columns) as i128) + (offset as i128)).clamp(0, max as i128) as usize;
        Ok(t.scroll_offset)
    }

    pub fn resize(&mut self, pane: &str, ratio: f32) -> R<()> {
        if !(0.05..=0.95).contains(&ratio) {
            return Err(LayoutError::Invalid(
                "ratio must be within 0.05..0.95".into(),
            ));
        }
        fn go(n: &mut Node, pane: &str, ratio: f32, float: Option<&str>) -> bool {
            match n {
                Node::Split { ratio: r, a, b, .. } => {
                    let mut ids = Vec::new();
                    a.panes(&mut ids);
                    let mut right = Vec::new();
                    b.panes(&mut right);
                    if !ids.iter().chain(right.iter()).any(|p| p == pane) {
                        return false;
                    }
                    if go(a, pane, ratio, float) || go(b, pane, ratio, float) {
                        return true;
                    }
                    // A split holding the floating pane is no border: the one above is.
                    let is_float =
                        |n: &Node| matches!(n, Node::Pane { pane } if Some(pane.as_str()) == float);
                    if is_float(a) || is_float(b) {
                        return false;
                    }
                    if ids.iter().any(|p| p == pane) {
                        *r = ratio;
                    } else {
                        *r = 1.0 - ratio;
                    }
                    true
                }
                _ => false,
            }
        }
        let t = self.tab_of_pane(pane)?;
        let float = t.live_float().map(|f| f.pane.clone());
        if float.as_deref() == Some(pane) {
            return Err(LayoutError::Invalid(
                "a floating pane has no split to resize; use pane.float_rect".into(),
            ));
        }
        if t.root
            .as_mut()
            .is_some_and(|n| go(n, pane, ratio, float.as_deref()))
        {
            Ok(())
        } else {
            Err(LayoutError::Invalid("pane has no resizable split".into()))
        }
    }

    pub fn tab_rects(&self, tab: &str) -> R<Vec<(String, [f32; 4])>> {
        for w in &self.workspaces {
            if let Some(t) = w.tabs.iter().find(|t| t.id == tab) {
                let mut out = vec![];
                if let Some(z) = &t.zoomed {
                    out.push((z.clone(), [0.0, 0.0, 1.0, 1.0]));
                    return Ok(out);
                }
                let float = t.live_float();
                if t.layout_mode == LayoutMode::Columns {
                    let panes = t.column_panes();
                    let offset = t.column_offset(panes.len());
                    for (i, pane) in panes.into_iter().enumerate() {
                        let x = (i as isize - offset as isize) as f32 * t.column_width;
                        out.push((pane, [x, 0.0, t.column_width, 1.0]));
                    }
                } else if let Some(r) = t.tiled_root() {
                    r.rects(0.0, 0.0, 1.0, 1.0, &mut out);
                }
                if let Some(f) = float {
                    out.push((f.pane.clone(), f.rect));
                }
                return Ok(out);
            }
        }
        nf("tab", tab)
    }

    pub fn selected_visible_panes(&self) -> R<Vec<String>> {
        let w = self
            .workspaces
            .get(self.active_workspace)
            .ok_or_else(|| LayoutError::Invalid("no active workspace".into()))?;
        let t = w
            .tabs
            .get(w.active_tab)
            .ok_or_else(|| LayoutError::Invalid("active workspace has no active tab".into()))?;
        let visible: std::collections::HashSet<String> = self
            .tab_rects(&t.id)?
            .into_iter()
            .filter(|(_, r)| r[0] < 1. && r[1] < 1. && r[0] + r[2] > 0. && r[1] + r[3] > 0.)
            .map(|(id, _)| id)
            .collect();
        Ok(self
            .panes
            .iter()
            .filter(|p| p.selected && visible.contains(&p.id))
            .map(|p| p.id.clone())
            .collect())
    }

    pub fn set_gap_cells(&mut self, tab: &str, gap: u16) -> R<()> {
        if gap > 64 {
            return Err(LayoutError::Invalid(
                "gap must be within 0..=64 cells".into(),
            ));
        }
        let t = self
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        t.gap_cells = gap;
        Ok(())
    }

    pub fn tab_rects_for_grid(
        &self,
        tab: &str,
        cols: u16,
        rows: u16,
    ) -> R<Vec<(String, [f32; 4])>> {
        if cols == 0 || rows == 0 {
            return Err(LayoutError::Invalid(
                "grid dimensions must be nonzero".into(),
            ));
        }
        let t = self
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find(|t| t.id == tab)
            .ok_or_else(|| LayoutError::NotFound(format!("no tab {tab}")))?;
        if t.zoomed.is_some() {
            return self.tab_rects(tab);
        }
        let float = t.live_float().map(|f| (f.pane.clone(), f.rect));
        if t.layout_mode == LayoutMode::Columns {
            let mut out = self.tab_rects(tab)?;
            if float.is_some() {
                out.pop();
            }
            let gap = t.gap_cells as f32 / cols as f32;
            for (_, r) in &mut out {
                let min_width = 1. / cols as f32;
                if r[2] + f32::EPSILON < min_width {
                    return Err(LayoutError::Invalid(
                        "column width is smaller than one cell".into(),
                    ));
                }
                let actual_gap = gap.min((r[2] - min_width).max(0.));
                r[0] += actual_gap / 2.;
                r[2] -= actual_gap;
            }
            out.extend(float);
            return Ok(out);
        }
        if t.gap_cells == 0 {
            return self.tab_rects(tab);
        }
        let Some(root) = t.tiled_root() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        root.rects_gap(
            [0., 0., 1., 1.],
            [
                t.gap_cells as f32 / cols as f32,
                t.gap_cells as f32 / rows as f32,
            ],
            [1. / cols as f32, 1. / rows as f32],
            &mut out,
        );
        if out.iter().any(|(_, r)| {
            r[2] + f32::EPSILON < 1. / cols as f32 || r[3] + f32::EPSILON < 1. / rows as f32
        }) {
            return Err(LayoutError::Invalid(
                "layout cannot fit every pane within one cell".into(),
            ));
        }
        out.extend(float);
        Ok(out)
    }

    pub fn resize_percent(
        &mut self,
        pane: &str,
        percent: u8,
        available: u16,
        min_cells: u16,
    ) -> R<f32> {
        if !(5..=95).contains(&percent) || available == 0 || min_cells > available / 2 {
            return Err(LayoutError::Invalid(
                "percent or available cells violate minimum pane size".into(),
            ));
        }
        let min = min_cells as f32 / available as f32;
        let ratio = (percent as f32 / 100.).clamp(min, 1. - min);
        self.resize(pane, ratio)?;
        Ok(ratio)
    }

    pub fn resize_cells(
        &mut self,
        pane: &str,
        cells: u16,
        available: u16,
        min_cells: u16,
    ) -> R<f32> {
        if available == 0
            || min_cells > available / 2
            || cells < min_cells
            || cells > available - min_cells
        {
            return Err(LayoutError::Invalid(
                "cell size violates available or minimum pane geometry".into(),
            ));
        }
        let ratio = cells as f32 / available as f32;
        self.resize(pane, ratio)?;
        Ok(ratio)
    }
}
