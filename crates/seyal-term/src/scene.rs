use super::{DividerAxis, DividerHit, PaneView, appearance::Appearance, panels::PanelPlan};

pub(super) type Rect = [f32; 4];
pub(super) type Point = [f32; 2];

pub(super) const TITLE_HEIGHT: f32 = 54.0;
/// Empty margin under the pane grid; the window shows no status row.
const BOTTOM_MARGIN: f32 = 6.0;
/// The pane grid starts right under the title bar: tabs live in the sidebar or in the title bar.
pub(super) const GRID_TOP: f32 = TITLE_HEIGHT;
pub(super) const HEADER_HEIGHT: f32 = 42.0;
/// What each header row after the first adds (`ui.pane_header_lines`).
pub(super) const HEADER_EXTRA_LINE: f32 = 16.0;
/// Space between a card header and the first terminal row.
const HEADER_TEXT_GAP: f32 = 4.0;
pub(super) const PANE_CONTROL_SIZE: f32 = 24.0;
pub(super) const PANE_CONTROL_COUNT: usize = 4;
/// Pop Out sits left of the four standard controls and is the first to go: it needs this much
/// header width (the four others at 230 plus one more control and the margin before the title).
pub(super) const POP_OUT_MIN_WIDTH: f32 = 270.0;
/// The least a floating pane's card is drawn at, in points (clamped to the pane grid), so its
/// header keeps every control and its terminal a usable grid.
pub(super) const FLOAT_MIN_SIZE: [f32; 2] = [280.0, 170.0];

/// How many header controls a header of this width has, always in one row (the last ones win:
/// close, then expand). Narrower headers have fewer rather than wrapping onto a second row, so
/// the header height never depends on the width.
pub(super) fn pane_control_count(width: f32) -> usize {
    match width {
        w if w >= 230.0 => PANE_CONTROL_COUNT,
        w if w >= 160.0 => 2,
        w if w >= 120.0 => 1,
        _ => 0,
    }
}
const PANEL_GAP: f32 = 8.0;
/// The space between the pane cards and the right panel card.
const RIGHT_PANEL_GAP: f32 = 10.0;

/// Points between the right panel's outer edge and the pane grid's: its margin to the window and
/// the gap to the panes (their own half gap included).
pub(super) fn right_panel_overhead(pane_gap: f32) -> f32 {
    PANEL_GAP + (RIGHT_PANEL_GAP - pane_gap * 0.5).max(0.0)
}

pub(super) fn contains([x, y, w, h]: Rect, [px, py]: Point) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub viewport: Rect,
    pub workspace: Rect,
    /// The sidebar on the left and the changes/files panel on the right.
    pub left_panel: Option<Rect>,
    pub right_panel: Option<Rect>,
    scale: f32,
    cell: Point,
    appearance: Appearance,
    /// Margin kept beside the grid where it would touch the window edge (see `with_window_inset`).
    window_inset: f32,
}

pub(super) struct PaneGeometry {
    pub card: Rect,
    pub header: Rect,
    pub content: Rect,
    pub slot: [usize; 2],
    pub size: [usize; 2],
    pub offset: Point,
}

impl Geometry {
    pub(crate) fn new(size: (u32, u32), scale: f32, cell: (f32, f32)) -> Self {
        let width = size.0 as f32 / scale;
        let height = size.1 as f32 / scale;
        let viewport = [0.0, 0.0, width, height];
        let grid_top = GRID_TOP.min(height);
        let grid_height = (height - BOTTOM_MARGIN - grid_top).max(0.0);
        Self {
            viewport,
            workspace: [0.0, grid_top, width.max(0.0), grid_height],
            left_panel: None,
            right_panel: None,
            scale,
            cell: [cell.0, cell.1],
            appearance: Appearance::default(),
            window_inset: 0.0,
        }
    }

    /// Keeps the grid `inset` points from the window's left and right edges where no panel sits
    /// there, so a pane's bottom corner lies inside the rounded window corner. 0 is flush.
    pub(super) fn with_window_inset(mut self, inset: f32) -> Self {
        self.window_inset = inset.max(0.0);
        self
    }

    pub(super) fn with_appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    /// Gives the panels their width and shrinks the pane grid to what is left. The right panel is
    /// a card [`RIGHT_PANEL_GAP`] points from the panes (their own half gap included).
    pub(crate) fn with_panels(mut self, plan: PanelPlan) -> Self {
        let [_, top, _, height] = self.workspace;
        let width = self.viewport[2];
        let inset = self.window_inset;
        let mut left = inset;
        let mut right = width - inset;
        if plan.left > 0.0 {
            let sidebar_top = TITLE_HEIGHT.min(self.viewport[3]);
            self.left_panel = Some([0.0, sidebar_top, plan.left, self.viewport[3] - sidebar_top]);
            left = plan.left;
        }
        if plan.right > 0.0 {
            let panel_x = width - plan.right - PANEL_GAP;
            right = panel_x - (right_panel_overhead(self.appearance.metrics.pane_gap) - PANEL_GAP);
            self.right_panel = Some([panel_x, top, plan.right, height]);
        }
        self.workspace = [left, top, (right - left).max(0.0), height];
        self
    }

    /// The chrome-coloured margin under the pane grid, across the width between the panels (to
    /// the window edge where no panel is).
    pub(super) fn status_line(self) -> Rect {
        let top = self.workspace[1] + self.workspace[3];
        let [x, _, w, _] = self.workspace;
        let left = if self.left_panel.is_some() { x } else { 0.0 };
        let right = if self.right_panel.is_some() {
            x + w
        } else {
            self.viewport[2]
        };
        [left, top, (right - left).max(0.0), self.viewport[3] - top]
    }

    /// A floating pane's fractions of the pane grid, widened to the least card size and kept
    /// inside the grid. This is what every drawing, hit test and terminal size uses for it, so a
    /// small window never shrinks the card past a usable size.
    pub(crate) fn float_rect(self, rect: Rect) -> Rect {
        let [_, _, w, h] = self.workspace;
        let rect = rect.map(|v| if v.is_finite() { v } else { 0.0 });
        if w <= 0.0 || h <= 0.0 {
            return rect;
        }
        let rw = rect[2].max(FLOAT_MIN_SIZE[0] / w).clamp(0.0, 1.0);
        let rh = rect[3].max(FLOAT_MIN_SIZE[1] / h).clamp(0.0, 1.0);
        [
            rect[0].clamp(0.0, 1.0 - rw),
            rect[1].clamp(0.0, 1.0 - rh),
            rw,
            rh,
        ]
    }

    /// The rectangle a pane view is shown at, in fractions of the pane grid.
    pub(crate) fn view_rect(self, view: &PaneView) -> Rect {
        if view.floating {
            self.float_rect(view.rect)
        } else {
            view.rect
        }
    }

    /// The geometry of a pane view, a floating one at its clamped size.
    pub(crate) fn view(self, view: &PaneView) -> PaneGeometry {
        self.pane(self.view_rect(view))
    }

    pub(crate) fn pane(self, rect: Rect) -> PaneGeometry {
        let [x, y, w, h] = self.workspace;
        // A non-finite fraction from a client counts as 0, so no clamp sees a NaN bound.
        let rect = rect.map(|v| if v.is_finite() { v } else { 0.0 });
        let left = rect[0].clamp(0.0, 1.0);
        let top = rect[1].clamp(0.0, 1.0);
        let right = (rect[0] + rect[2]).clamp(left, 1.0);
        let bottom = (rect[1] + rect[3]).clamp(top, 1.0);
        // Every card edge keeps half the gap: between cards that adds up to the whole gap, and
        // at the grid's edge it leaves room for the focus ring around a rounded card.
        let inset = |_: f32, direction: f32| direction * self.appearance.metrics.pane_gap * 0.5;
        let card_x = x + left * w + inset(left, 1.0);
        let card_y = y + top * h + inset(top, 1.0);
        let card_w = (x + right * w + inset(right, -1.0) - card_x).max(0.0);
        let card_h = (y + bottom * h + inset(bottom, -1.0) - card_y).max(0.0);
        let card = [card_x, card_y, card_w, card_h];
        let first_line = HEADER_HEIGHT.max(self.appearance.metrics.text_size + 5.0);
        // One row by default: detail shares the title's row. `ui.pane_header_lines` adds rows
        // under it (`chrome::header`), and the terminal starts below the last.
        let header_height = if self.appearance.show_header {
            first_line + f32::from(self.appearance.header_lines.clamp(1, 3) - 1) * HEADER_EXTRA_LINE
        } else {
            0.0
        };
        // The side inset is the setting; the bottom keeps 4 less (18 and 14 by default). Under a
        // header the text starts a few points below it, with none the full inset applies.
        let padding = self.appearance.metrics.pane_padding;
        let bottom = (padding - 4.0).max(0.0);
        let top = if self.appearance.show_header {
            HEADER_TEXT_GAP.min(padding)
        } else {
            padding
        };
        let header = [card_x, card_y, card_w, card_h.min(header_height)];
        let origin = [
            ((card_x + padding) * self.scale).ceil(),
            ((card_y + header_height + top) * self.scale).ceil(),
        ];
        let end = [
            ((card_x + card_w - padding) * self.scale).floor(),
            ((card_y + card_h - bottom) * self.scale).floor(),
        ];
        let slot = std::array::from_fn(|i| (origin[i] / self.cell[i]).floor() as usize);
        let size = std::array::from_fn(|i| {
            ((end[i] - origin[i]) / self.cell[i]).floor().max(0.0) as usize
        });
        let offset = std::array::from_fn(|i| origin[i] - slot[i] as f32 * self.cell[i]);
        let content = [
            origin[0] / self.scale,
            origin[1] / self.scale,
            size[0] as f32 * self.cell[0] / self.scale,
            size[1] as f32 * self.cell[1] / self.scale,
        ];
        PaneGeometry {
            card,
            header,
            content,
            slot,
            size,
            offset,
        }
    }

    pub(crate) fn terminal_cell(self, pane: &PaneGeometry, pointer: Point) -> (u16, u16) {
        let cell = |axis: usize| {
            (((pointer[axis] - pane.content[axis]) * self.scale / self.cell[axis]).floor() as usize)
                .min(pane.size[axis].saturating_sub(1)) as u16
        };
        (cell(0), cell(1))
    }

    /// Logical rectangle of `len` cells starting at cell (x, y) of a pane's content.
    pub(crate) fn span_rect(self, pane: &PaneGeometry, x: u16, y: u16, len: u16) -> Rect {
        [
            pane.content[0] + f32::from(x) * self.cell[0] / self.scale,
            pane.content[1] + f32::from(y) * self.cell[1] / self.scale,
            f32::from(len) * self.cell[0] / self.scale,
            self.cell[1] / self.scale,
        ]
    }

    pub(crate) fn divider_at(self, views: &[PaneView], pointer: Point) -> Option<DividerHit> {
        let [x, y, w, h] = self.workspace;
        if !contains(self.workspace, pointer) {
            return None;
        }
        // A floating card sits over the tiles; it has no dividers and hides the ones under it.
        let tiles: Vec<&PaneView> = views.iter().filter(|view| !view.floating).collect();
        let over_card = views
            .iter()
            .filter(|view| view.floating)
            .any(|view| contains(self.pane(self.float_rect(view.rect)).card, pointer));
        if over_card {
            return None;
        }
        for (index, first) in tiles.iter().enumerate() {
            for second in tiles.iter().skip(index + 1) {
                for (axis, origin, length) in [(0, x, w), (1, y, h)] {
                    let across = 1 - axis;
                    let (a, b) = if first.rect[axis] <= second.rect[axis] {
                        (first, second)
                    } else {
                        (second, first)
                    };
                    let a_end = a.rect[axis] + a.rect[axis + 2];
                    let a_card = self.pane(a.rect).card;
                    let b_card = self.pane(b.rect).card;
                    let across_start = a_card[across].max(b_card[across]);
                    let across_end = (a_card[across] + a_card[across + 2])
                        .min(b_card[across] + b_card[across + 2]);
                    let seam = origin + (a_end + b.rect[axis]) * 0.5 * length;
                    let gap = (b.rect[axis] - a_end) * length;
                    if !(-0.5..=48.0).contains(&gap)
                        || !(across_start..across_end).contains(&pointer[across])
                        || (pointer[axis] - seam).abs() > 4.0 + gap * 0.5
                    {
                        continue;
                    }
                    let ratio =
                        a.rect[axis + 2] / (a.rect[axis + 2] + b.rect[axis + 2]).max(f32::EPSILON);
                    let span = (b.rect[axis] + b.rect[axis + 2] - a.rect[axis]) * length;
                    return Some(DividerHit {
                        pane: a.pane.clone(),
                        axis: if axis == 0 {
                            DividerAxis::Vertical
                        } else {
                            DividerAxis::Horizontal
                        },
                        percent: (ratio * 100.0).round().clamp(5.0, 95.0) as u8,
                        available_cells: (span * self.scale / self.cell[axis]).round() as u16,
                        position: seam,
                    });
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::appearance::HeaderDensity;
    use super::*;

    #[test]
    fn every_pane_header_density_is_one_row_and_keeps_the_terminal_in_place() {
        let base = Geometry::new((2360, 1480), 2.0, (16.0, 32.0)).pane([0.0, 0.0, 0.5, 1.0]);
        for header in [
            HeaderDensity::Minimal,
            HeaderDensity::Compact,
            HeaderDensity::Detailed,
        ] {
            let mut appearance = Appearance::default();
            appearance.header = header;
            let pane = Geometry::new((2360, 1480), 2.0, (16.0, 32.0))
                .with_appearance(appearance)
                .pane([0.0, 0.0, 0.5, 1.0]);
            assert_eq!(pane.header, base.header, "{header:?}: same header row");
            assert_eq!(pane.content, base.content, "{header:?}: same terminal area");
            assert_eq!(pane.slot, base.slot, "{header:?}: same terminal origin");
            assert_eq!(pane.size, base.size, "{header:?}: no rows lost");
        }
    }

    #[test]
    fn a_non_finite_pane_fraction_does_not_panic() {
        let geometry = Geometry::new((2800, 1600), 2.0, (16.0, 32.0));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let _ = geometry.pane([bad, bad, bad, bad]);
            let _ = geometry.pane([bad, 0.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn the_pane_grid_keeps_clear_of_the_window_corners() {
        // The macOS window's corner radius, used here only to judge the default inset.
        const MACOS_RADIUS: f32 = 16.0;
        let inset = Appearance::default().metrics.window_inset;
        let (width, height) = (1400.0, 800.0);
        let size = (width as u32 * 2, height as u32 * 2);
        let cell = (16.0, 32.0);
        // How far in from the side the rounded window's edge is, `above_bottom` above the bottom.
        let curve = |above_bottom: f32| {
            let r = MACOS_RADIUS;
            r - (r * r - (r - above_bottom).max(0.0).powi(2))
                .max(0.0)
                .sqrt()
        };
        assert_eq!(inset, inset.round(), "a whole point lands on device pixels");
        let panels = [
            PanelPlan::default(),
            PanelPlan {
                left: 0.0,
                right: 300.0,
                rail: false,
            },
            PanelPlan {
                left: 200.0,
                right: 0.0,
                rail: false,
            },
        ];
        for plan in panels {
            let geometry = Geometry::new(size, 2.0, cell)
                .with_window_inset(inset)
                .with_panels(plan);
            let [x, y, w, h] = geometry.workspace;
            let from_bottom = height - (y + h);
            assert!(from_bottom >= BOTTOM_MARGIN - 0.01);
            let sides = [(plan.left == 0.0, x), (plan.right == 0.0, width - (x + w))];
            for (flush, edge) in sides {
                if flush {
                    assert!((edge - inset).abs() < 0.01, "{plan:?}: {edge}");
                    assert!(edge >= curve(from_bottom), "corner of the card is clipped");
                }
            }
            // A zoomed (full-grid) pane's card keeps half the gap inside the workspace, room for
            // the focus ring.
            let pane = geometry.pane([0.0, 0.0, 1.0, 1.0]);
            let half = geometry.appearance.metrics.pane_gap * 0.5;
            assert_eq!(
                pane.card,
                [x + half, y + half, w - 2.0 * half, h - 2.0 * half]
            );
            // The bottom margin reaches the window edge beside the inset grid.
            let margin = geometry.status_line();
            if plan.left == 0.0 {
                assert_eq!(margin[0], 0.0);
            }
            assert!(margin[0] <= x && margin[0] + margin[2] >= x + w);
        }
        // No inset (off, full screen or another platform): flush as before.
        let flush = Geometry::new(size, 2.0, cell)
            .with_window_inset(0.0)
            .with_panels(PanelPlan::default());
        assert_eq!(flush.workspace[0], 0.0);
        assert_eq!(flush.workspace[2], width);
        // Hit testing and the pane share one rectangle.
        let geometry = Geometry::new(size, 2.0, cell)
            .with_window_inset(inset)
            .with_panels(PanelPlan::default());
        let [x, y, w, h] = geometry.workspace;
        assert!(contains(geometry.workspace, [x, y]));
        assert!(!contains(geometry.workspace, [x - 0.5, y]));
        assert!(!contains(geometry.workspace, [x + w, y + h]));
    }

    #[test]
    fn the_terminal_is_inset_18_at_the_sides_and_14_at_the_bottom_under_a_42_point_header() {
        // One-point cells at scale 1, so the content rectangle is exact.
        let geometry = Geometry::new((1000, 800), 1.0, (1.0, 1.0));
        let pane = geometry.pane([0.0, 0.0, 1.0, 1.0]);
        let [cx, cy, cw, ch] = pane.card;
        assert_eq!(pane.header[3], 42.0);
        assert_eq!(pane.content[0] - cx, 18.0);
        assert_eq!(cx + cw - (pane.content[0] + pane.content[2]), 18.0);
        assert_eq!(cy + ch - (pane.content[1] + pane.content[3]), 14.0);
        assert_eq!(pane.content[1] - (cy + 42.0), 4.0);
        // The PTY grid is exactly the content rectangle.
        assert_eq!(
            [pane.size[0] as f32, pane.size[1] as f32],
            [pane.content[2], pane.content[3]]
        );
    }

    #[test]
    fn span_rect_is_the_inverse_of_terminal_cell() {
        for scale in [1.0, 2.0] {
            let geometry = Geometry::new((1600, 1000), scale, (8.0 * scale, 16.0 * scale));
            let pane = geometry.pane([0.0, 0.0, 1.0, 1.0]);
            let rect = geometry.span_rect(&pane, 5, 3, 4);
            let inside = [rect[0] + 1.0, rect[1] + 1.0];
            assert_eq!(geometry.terminal_cell(&pane, inside), (5, 3));
            let last = [rect[0] + rect[2] - 1.0, rect[1] + 1.0];
            assert_eq!(geometry.terminal_cell(&pane, last), (8, 3));
            assert!((rect[2] - 32.0).abs() < 0.01 && (rect[3] - 16.0).abs() < 0.01);
        }
    }
}
