//! A floating pane: one pane of a tab lifted out of the tiling to sit above it as a card.
//! Its rectangle is stored as fractions of the tab area. The pane stays in the split tree, so
//! docking puts it back exactly where it was.

use super::*;

/// Smallest share of the tab area a floating pane may take, per axis.
pub(crate) const FLOAT_MIN: [f32; 2] = [0.2, 0.2];

/// Keeps a rectangle inside the tab area at no less than the minimum size.
pub(crate) fn clamp_float_rect(r: [f32; 4]) -> [f32; 4] {
    let w = r[2].clamp(FLOAT_MIN[0], 1.0);
    let h = r[3].clamp(FLOAT_MIN[1], 1.0);
    [r[0].clamp(0.0, 1.0 - w), r[1].clamp(0.0, 1.0 - h), w, h]
}

impl Tab {
    /// The panes Columns mode lays out in a row: every pane but a live floating one.
    pub(super) fn column_panes(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(r) = &self.root {
            r.panes(&mut ids);
        }
        if ids.len() > 1
            && let Some(float) = &self.floating
        {
            ids.retain(|id| id != &float.pane);
        }
        ids
    }

    /// The first visible column. The stored scroll position can name a column that floating a
    /// pane (or closing one) removed, which would leave only offscreen tiles, so it is read
    /// against the columns there are.
    pub(super) fn column_offset(&self, columns: usize) -> usize {
        self.scroll_offset.min(columns.saturating_sub(1))
    }

    fn tiled_count(&self) -> usize {
        let mut ids = Vec::new();
        if let Some(r) = &self.root {
            r.panes(&mut ids);
        }
        ids.len()
    }

    /// The floating pane, only while it is still one of at least two panes of this tab.
    pub fn live_float(&self) -> Option<&Floating> {
        let f = self.floating.as_ref()?;
        let mut ids = Vec::new();
        if let Some(r) = &self.root {
            r.panes(&mut ids);
        }
        (ids.len() >= 2 && ids.contains(&f.pane)).then_some(f)
    }

    /// The split tree without the floating pane: what the tiles are laid out from.
    pub(super) fn tiled_root(&self) -> Option<Node> {
        match (&self.root, self.live_float()) {
            (Some(r), Some(f)) => r.clone().remove(&f.pane),
            (r, _) => r.clone(),
        }
    }
}

impl Model {
    /// Docks every floating pane that is no longer one of at least two panes of its tab (the
    /// others were closed or moved away), and keeps the stored rectangles in bounds.
    pub fn heal_floats(&mut self) {
        for t in self.workspaces.iter_mut().flat_map(|w| &mut w.tabs) {
            if t.live_float().is_none() {
                t.floating = None;
            } else if let Some(f) = &mut t.floating {
                f.rect = clamp_float_rect(f.rect);
            }
            if t.layout_mode == LayoutMode::Columns {
                t.scroll_offset = t.column_offset(t.column_panes().len());
            }
        }
    }

    /// Pops a pane out of the tiling. A tab with one pane has nothing to pop out of. A pane
    /// already floating in the tab is docked first (one floating pane per tab). `rect` is the
    /// card's place; without it the card sits over the pane's own tile, slightly smaller.
    pub fn float_pane(&mut self, pane: &str, rect: Option<[f32; 4]>) -> R<[f32; 4]> {
        if let Some(r) = rect {
            check_rect(r)?;
        }
        let t = self.tab_of_pane(pane)?;
        if t.tiled_count() < 2 {
            return Err(LayoutError::Invalid(
                "a tab with one pane has nothing to pop out of; split it first".into(),
            ));
        }
        if t.live_float().is_some_and(|f| f.pane == pane) {
            return Err(LayoutError::Invalid("pane is already floating".into()));
        }
        t.floating = None;
        let rect = clamp_float_rect(match rect {
            Some(r) => r,
            None => {
                let mut tiles = Vec::new();
                if let Some(root) = &t.root {
                    root.rects(0., 0., 1., 1., &mut tiles);
                }
                let [x, y, w, h] = tiles
                    .iter()
                    .find(|(id, _)| id == pane)
                    .map_or([0.25, 0.25, 0.5, 0.5], |(_, r)| *r);
                let (nw, nh) = ((w * 0.9).max(0.3), (h * 0.9).max(0.3));
                [x + (w - nw) / 2., y + (h - nh) / 2., nw, nh]
            }
        });
        t.floating = Some(Floating {
            pane: pane.into(),
            rect,
        });
        if t.layout_mode == LayoutMode::Columns {
            t.scroll_offset = t.column_offset(t.column_panes().len());
        }
        t.zoomed = None;
        t.zoomed_by = None;
        t.set_focus(pane);
        Ok(rect)
    }

    /// Returns the floating pane to its place in the tiling.
    pub fn dock_pane(&mut self, pane: &str) -> R<()> {
        let t = self.tab_of_pane(pane)?;
        if !t.live_float().is_some_and(|f| f.pane == pane) {
            return Err(LayoutError::Invalid("pane is not floating".into()));
        }
        t.floating = None;
        if t.layout_mode == LayoutMode::Columns
            && let Some(column) = t.column_panes().iter().position(|id| id == pane)
        {
            let visible_columns = (1.0 / t.column_width) as usize;
            let first = column.saturating_sub(visible_columns.saturating_sub(1));
            t.scroll_offset = t.scroll_offset.clamp(first, column);
        }
        t.set_focus(pane);
        Ok(())
    }

    /// Moves or resizes the floating pane; the rectangle is clamped into the tab area.
    pub fn set_float_rect(&mut self, pane: &str, rect: [f32; 4]) -> R<[f32; 4]> {
        check_rect(rect)?;
        let t = self.tab_of_pane(pane)?;
        if !t.live_float().is_some_and(|f| f.pane == pane) {
            return Err(LayoutError::Invalid("pane is not floating".into()));
        }
        let rect = clamp_float_rect(rect);
        if let Some(f) = &mut t.floating {
            f.rect = rect;
        }
        Ok(rect)
    }

    /// Pops the pane out, or docks it when it already floats. Returns whether it floats now.
    pub fn toggle_float(&mut self, pane: &str) -> R<bool> {
        let floating = self
            .tab_of_pane(pane)?
            .live_float()
            .is_some_and(|f| f.pane == pane);
        if floating {
            self.dock_pane(pane)?;
        } else {
            self.float_pane(pane, None)?;
        }
        Ok(!floating)
    }
}

fn check_rect(r: [f32; 4]) -> R<()> {
    if r.iter().any(|v| !v.is_finite()) || r[2] <= 0. || r[3] <= 0. {
        return Err(LayoutError::Invalid(
            "rect is [x, y, width, height] as finite fractions of the tab, width and height above 0"
                .into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> (Model, String, [String; 3]) {
        let mut m = Model::default();
        let w = m.create_workspace("main").unwrap();
        let (t, a) = m.create_tab(&w, "one", "s1").unwrap();
        let b = m.split(&a, Dir::Right, 0.5, "s2").unwrap();
        let c = m.split(&b, Dir::Down, 0.5, "s3").unwrap();
        (m, t, [a, b, c])
    }

    #[test]
    fn float_lifts_one_pane_over_the_remaining_tiles() {
        let (mut m, t, [a, b, c]) = three();
        let rect = m.float_pane(&c, None).unwrap();
        let rects = m.tab_rects(&t).unwrap();
        assert_eq!(rects.len(), 3);
        // The tiles share the whole area; the card is last, so it draws on top.
        assert_eq!(rects[0], (a.clone(), [0.0, 0.0, 0.5, 1.0]));
        assert_eq!(rects[1], (b.clone(), [0.5, 0.0, 0.5, 1.0]));
        assert_eq!(rects[2], (c.clone(), rect));
        assert_eq!(m.tab_ref(&t).unwrap().focus.as_deref(), Some(c.as_str()));
        m.dock_pane(&c).unwrap();
        let back = m.tab_rects(&t).unwrap();
        assert_eq!(back[1].1, [0.5, 0.0, 0.5, 0.5]);
        assert_eq!(back[2], (c, [0.5, 0.5, 0.5, 0.5]));
    }

    /// Columns mode scrolls over the tiles only: with two full-width columns scrolled to the
    /// second, floating either pane must leave the remaining tile on screen.
    #[test]
    fn floating_a_pane_never_scrolls_the_last_column_offscreen() {
        for floated in [0, 1] {
            let mut m = Model::default();
            let w = m.create_workspace("main").unwrap();
            let (t, a) = m.create_tab(&w, "one", "s1").unwrap();
            let b = m.split(&a, Dir::Right, 0.5, "s2").unwrap();
            let panes = [a, b];
            m.set_columns(&t, 1.0).unwrap();
            assert_eq!(m.scroll_columns(&t, 1).unwrap(), 1);
            m.float_pane(&panes[floated], None).unwrap();
            let tiles: Vec<_> = m
                .tab_rects(&t)
                .unwrap()
                .into_iter()
                .filter(|(id, _)| id != &panes[floated])
                .collect();
            assert_eq!(tiles.len(), 1);
            assert_eq!(tiles[0].1, [0.0, 0.0, 1.0, 1.0], "float {floated}");
            assert_eq!(m.tab_of_pane(&panes[floated]).unwrap().scroll_offset, 0);
            // Scrolling counts the tiles too: there is nowhere to go.
            assert_eq!(m.scroll_columns(&t, 1).unwrap(), 0);

            // Older layouts can have saved the old offset while a pane was floating.
            m.tab_of_pane(&panes[floated]).unwrap().scroll_offset = 1;
            let saved = serde_json::to_value(&m).unwrap();
            let mut restored: Model = serde_json::from_value(saved).unwrap();
            restored.heal_floats();
            assert_eq!(restored.tab_ref(&t).unwrap().scroll_offset, 0);
            assert_eq!(restored.tab_rects(&t).unwrap()[0].1, [0.0, 0.0, 1.0, 1.0]);
            restored.dock_pane(&panes[floated]).unwrap();
            assert_eq!(
                restored.tab_rects(&t).unwrap()[floated],
                (panes[floated].clone(), [0.0, 0.0, 1.0, 1.0])
            );
        }
    }

    #[test]
    fn docking_reveals_the_focused_column() {
        let mut m = Model::default();
        let w = m.create_workspace("main").unwrap();
        let (t, a) = m.create_tab(&w, "one", "s1").unwrap();
        let b = m.split(&a, Dir::Right, 0.5, "s2").unwrap();
        m.set_columns(&t, 1.0).unwrap();
        assert_eq!(m.scroll_columns(&t, 1).unwrap(), 1);
        m.float_pane(&b, None).unwrap();
        m.dock_pane(&b).unwrap();

        let tab = m.tab_ref(&t).unwrap();
        assert!(tab.live_float().is_none());
        assert_eq!(tab.focus.as_deref(), Some(b.as_str()));
        assert_eq!(m.tab_rects(&t).unwrap()[1], (b, [0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn one_pane_refuses_and_a_second_float_docks_the_first() {
        let mut m = Model::default();
        let w = m.create_workspace("main").unwrap();
        let (_, only) = m.create_tab(&w, "one", "s1").unwrap();
        assert!(matches!(
            m.float_pane(&only, None),
            Err(LayoutError::Invalid(e)) if e.contains("one pane")
        ));
        let (m2, t, [a, b, _]) = three();
        let mut m = m2;
        m.float_pane(&a, None).unwrap();
        m.float_pane(&b, None).unwrap();
        assert_eq!(m.tab_ref(&t).unwrap().floating.as_ref().unwrap().pane, b);
        assert!(m.dock_pane(&a).is_err());
    }

    #[test]
    fn rect_is_clamped_inside_the_tab_with_a_minimum_size() {
        let (mut m, _, [a, ..]) = three();
        m.float_pane(&a, None).unwrap();
        assert_eq!(
            m.set_float_rect(&a, [0.9, 0.9, 0.5, 0.5]).unwrap(),
            [0.5, 0.5, 0.5, 0.5]
        );
        assert_eq!(
            m.set_float_rect(&a, [-1.0, -1.0, 0.01, 0.01]).unwrap(),
            [0.0, 0.0, FLOAT_MIN[0], FLOAT_MIN[1]]
        );
        assert_eq!(
            m.set_float_rect(&a, [0.2, 0.3, 4.0, 4.0]).unwrap(),
            [0.0, 0.0, 1.0, 1.0]
        );
        assert!(m.set_float_rect(&a, [f32::NAN, 0.0, 0.5, 0.5]).is_err());
        assert!(m.set_float_rect(&a, [0.0, 0.0, 0.0, 0.5]).is_err());
    }

    #[test]
    fn closing_the_other_tiles_docks_the_card_and_closing_the_card_clears_it() {
        let (mut m, t, [a, b, c]) = three();
        m.float_pane(&c, None).unwrap();
        m.close_pane(&a).unwrap();
        m.close_pane(&b).unwrap();
        m.heal_floats();
        assert!(m.tab_ref(&t).unwrap().floating.is_none());
        assert_eq!(m.tab_rects(&t).unwrap(), vec![(c, [0.0, 0.0, 1.0, 1.0])]);
        let (mut m, t, [a, _, c]) = three();
        m.float_pane(&a, None).unwrap();
        m.close_pane(&a).unwrap();
        assert!(m.tab_ref(&t).unwrap().floating.is_none());
        assert_eq!(m.tab_rects(&t).unwrap().len(), 2);
        let _ = c;
    }

    #[test]
    fn old_snapshots_without_a_float_load_and_round_trip() {
        let (mut m, t, [a, ..]) = three();
        let plain = serde_json::to_value(&m).unwrap();
        assert!(plain.to_string().find("floating").is_none());
        let back: Model = serde_json::from_value(plain).unwrap();
        assert_eq!(back, m);
        m.float_pane(&a, Some([0.1, 0.2, 0.4, 0.5])).unwrap();
        let v = serde_json::to_value(&m).unwrap();
        let back: Model = serde_json::from_value(v).unwrap();
        assert_eq!(back, m);
        assert_eq!(
            back.tab_ref(&t).unwrap().floating.as_ref().unwrap().rect,
            [0.1, 0.2, 0.4, 0.5]
        );
    }

    #[test]
    fn zoom_and_balance_leave_the_float_alone() {
        let (mut m, t, [a, _, c]) = three();
        m.float_pane(&c, None).unwrap();
        m.balance(&t).unwrap();
        assert_eq!(m.tab_rects(&t).unwrap()[0].1, [0.0, 0.0, 0.5, 1.0]);
        m.zoom(&a, true).unwrap();
        assert_eq!(m.tab_rects(&t).unwrap().len(), 1);
        m.zoom(&a, false).unwrap();
        assert_eq!(m.tab_rects(&t).unwrap().len(), 3);
    }

    #[test]
    fn resizing_a_tile_moves_the_visible_border_not_the_hidden_one() {
        // Tree ((a, f), b) with f floating: the only border the tiles show is a | b.
        let mut m = Model::default();
        let w = m.create_workspace("main").unwrap();
        let (t, a) = m.create_tab(&w, "one", "s1").unwrap();
        let f = m.split(&a, Dir::Down, 0.5, "s2").unwrap();
        let b = m.split(&a, Dir::Right, 0.5, "s3").unwrap();
        let _ = b;
        m.float_pane(&f, None).unwrap();
        let before = m.tab_rects(&t).unwrap();
        m.resize(&a, 0.3).unwrap();
        let after = m.tab_rects(&t).unwrap();
        assert_ne!(before[0].1, after[0].1);
        assert!((after[0].1[2] - 0.3).abs() < 1e-6, "{:?}", after[0]);
        assert!(m.resize(&f, 0.3).is_err(), "a card has no split to resize");
    }
}
