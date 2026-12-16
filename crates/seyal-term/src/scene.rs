use super::{DividerAxis, DividerHit, PaneView, appearance::Appearance, panels::PanelPlan};

pub(super) type Rect = [f32; 4];
pub(super) type Point = [f32; 2];

pub(super) const TITLE_HEIGHT: f32 = 34.0;
const TAB_STRIP_HEIGHT: f32 = 31.0;
/// Empty margin under the pane grid; the window shows no status row.
const BOTTOM_MARGIN: f32 = 6.0;
pub(super) const TABS_TOP: f32 = TITLE_HEIGHT;
pub(super) const GRID_TOP: f32 = TABS_TOP + TAB_STRIP_HEIGHT;
pub(super) const HEADER_HEIGHT: f32 = 29.0;
pub(super) const PANE_CONTROL_SIZE: f32 = 24.0;
pub(super) const PANE_CONTROL_COUNT: usize = 4;

/// Width a header keeps for the pane icon and title next to a single row of controls.
const HEADER_TITLE_MIN: f32 = 96.0;

/// Controls sit in one row only when the title keeps room beside them; narrower headers stack
/// them in two (then one) columns so the title and cwd stay readable.
pub(super) fn pane_control_columns(width: f32) -> usize {
    let fit = ((width / PANE_CONTROL_SIZE) as usize).clamp(1, PANE_CONTROL_COUNT);
    if width >= PANE_CONTROL_COUNT as f32 * PANE_CONTROL_SIZE + HEADER_TITLE_MIN {
        PANE_CONTROL_COUNT
    } else {
        fit.min(2)
    }
}
const PANEL_GAP: f32 = 8.0;

pub(super) fn contains([x, y, w, h]: Rect, [px, py]: Point) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub viewport: Rect,
    pub workspace: Rect,
    pub sidebar: Option<Rect>,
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
    pub(crate) fn new(size: (u32, u32), scale: f32, cell: (f32, f32), activity: bool) -> Self {
        let width = size.0 as f32 / scale;
        let height = size.1 as f32 / scale;
        let viewport = [0.0, 0.0, width, height];
        let area_height = (height - TITLE_HEIGHT).max(0.0);
        let grid_top = GRID_TOP.min(height);
        let grid_height = (height - BOTTOM_MARGIN - grid_top).max(0.0);
        let sidebar = activity.then(|| {
            let w = if width >= 300.0 {
                (width * 0.30).clamp(150.0, 266.0)
            } else {
                (width - 2.0 * PANEL_GAP).max(0.0)
            };
            [width - w - PANEL_GAP, TITLE_HEIGHT, w, area_height]
        });
        let workspace_right = sidebar.map_or(width, |r| r[0]);
        Self {
            viewport,
            workspace: [0.0, grid_top, workspace_right.max(0.0), grid_height],
            sidebar,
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

    /// Gives the panels their width and shrinks the pane grid to what is left. The activity
    /// sidebar, when open, takes the right side instead of the right panel.
    pub(crate) fn with_panels(mut self, plan: PanelPlan) -> Self {
        let [_, top, _, height] = self.workspace;
        let width = self.viewport[2];
        let inset = self.window_inset;
        let mut left = inset;
        let mut right = self.sidebar.map_or(width - inset, |r| r[0]);
        if plan.left > 0.0 {
            let sidebar_top = TITLE_HEIGHT.min(self.viewport[3]);
            self.left_panel = Some([0.0, sidebar_top, plan.left, self.viewport[3] - sidebar_top]);
            left = plan.left;
        }
        if plan.right > 0.0 && self.sidebar.is_none() {
            right = width - plan.right - PANEL_GAP;
            self.right_panel = Some([right, top, plan.right, height]);
        }
        self.workspace = [left, top, (right - left).max(0.0), height];
        self
    }

    pub(super) fn tab_strip(self) -> Rect {
        let top = TABS_TOP.min(self.viewport[3]);
        [
            self.workspace[0],
            top,
            self.workspace[2],
            (self.workspace[1] - top).max(0.0),
        ]
    }

    /// The tab bar's background: the full width between the panels (to the window edge where no
    /// panel is), while the tab slots stay inside `tab_strip`.
    pub(super) fn tab_strip_fill(self) -> Rect {
        let [x, y, w, h] = self.tab_strip();
        let left = if self.left_panel.is_some() { x } else { 0.0 };
        let right = if self.sidebar.is_some() || self.right_panel.is_some() {
            x + w
        } else {
            self.viewport[2]
        };
        [left, y, (right - left).max(0.0), h]
    }

    pub(super) fn status_line(self) -> Rect {
        let top = self.workspace[1] + self.workspace[3];
        let [x, _, w, _] = self.tab_strip_fill();
        [x, top, w, self.viewport[3] - top]
    }

    pub(crate) fn pane(self, rect: Rect) -> PaneGeometry {
        let [x, y, w, h] = self.workspace;
        let left = rect[0].clamp(0.0, 1.0);
        let top = rect[1].clamp(0.0, 1.0);
        let right = (rect[0] + rect[2]).clamp(left, 1.0);
        let bottom = (rect[1] + rect[3]).clamp(top, 1.0);
        let inset = |v: f32, direction: f32| {
            if v == 0.0 || v == 1.0 {
                0.0
            } else {
                direction * self.appearance.metrics.pane_gap * 0.5
            }
        };
        let card_x = x + left * w + inset(left, 1.0);
        let card_y = y + top * h + inset(top, 1.0);
        let card_w = (x + right * w + inset(right, -1.0) - card_x).max(0.0);
        let card_h = (y + bottom * h + inset(bottom, -1.0) - card_y).max(0.0);
        let card = [card_x, card_y, card_w, card_h];
        let control_rows = PANE_CONTROL_COUNT.div_ceil(pane_control_columns(card_w));
        let first_line = HEADER_HEIGHT.max(self.appearance.metrics.text_size + 5.0);
        let header_height = if self.appearance.show_header {
            first_line
                + (control_rows - 1) as f32 * PANE_CONTROL_SIZE
                + self.appearance.header_lines() as f32 * self.appearance.header_detail_height()
        } else {
            0.0
        };
        let padding = self.appearance.metrics.pane_padding;
        let header = [card_x, card_y, card_w, card_h.min(header_height)];
        let origin = [
            ((card_x + padding) * self.scale).ceil(),
            ((card_y + header_height + padding) * self.scale).ceil(),
        ];
        let end = [
            ((card_x + card_w - padding) * self.scale).floor(),
            ((card_y + card_h - padding) * self.scale).floor(),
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
        for (index, first) in views.iter().enumerate() {
            for second in views.iter().skip(index + 1) {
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
    use super::*;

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
            },
            PanelPlan {
                left: 200.0,
                right: 0.0,
            },
        ];
        for (activity, plan) in [false, true]
            .into_iter()
            .flat_map(|a| panels.map(|p| (a, p)))
        {
            let geometry = Geometry::new(size, 2.0, cell, activity)
                .with_window_inset(inset)
                .with_panels(plan);
            let [x, y, w, h] = geometry.workspace;
            let from_bottom = height - (y + h);
            assert!(from_bottom >= BOTTOM_MARGIN - 0.01);
            let sides = [
                (plan.left == 0.0, x),
                (plan.right == 0.0 && !activity, width - (x + w)),
            ];
            for (flush, edge) in sides {
                if flush {
                    assert!((edge - inset).abs() < 0.01, "{plan:?} {activity}: {edge}");
                    assert!(edge >= curve(from_bottom), "corner of the card is clipped");
                }
            }
            // A zoomed (full-grid) pane's card is the workspace itself, and so are its PTY cells.
            let pane = geometry.pane([0.0, 0.0, 1.0, 1.0]);
            assert_eq!(pane.card, geometry.workspace);
            // The bar behind the tabs and the bottom margin reach the window edge beside the
            // inset grid; the tab slots do not.
            let fill = geometry.tab_strip_fill();
            let slots = geometry.tab_strip();
            if plan.left == 0.0 {
                assert_eq!(fill[0], 0.0);
                assert_eq!(slots[0], inset);
            }
            assert!(fill[0] <= slots[0] && fill[0] + fill[2] >= slots[0] + slots[2]);
            assert_eq!(geometry.status_line()[0], fill[0]);
        }
        // No inset (off, full screen or another platform): flush as before.
        let flush = Geometry::new(size, 2.0, cell, false)
            .with_window_inset(0.0)
            .with_panels(PanelPlan::default());
        assert_eq!(flush.workspace[0], 0.0);
        assert_eq!(flush.workspace[2], width);
        assert_eq!(flush.tab_strip_fill(), flush.tab_strip());
        // Hit testing and the pane share one rectangle.
        let geometry = Geometry::new(size, 2.0, cell, false)
            .with_window_inset(inset)
            .with_panels(PanelPlan::default());
        let [x, y, w, h] = geometry.workspace;
        assert!(contains(geometry.workspace, [x, y]));
        assert!(!contains(geometry.workspace, [x - 0.5, y]));
        assert!(!contains(geometry.workspace, [x + w, y + h]));
    }

    #[test]
    fn span_rect_is_the_inverse_of_terminal_cell() {
        for scale in [1.0, 2.0] {
            let geometry = Geometry::new((1600, 1000), scale, (8.0 * scale, 16.0 * scale), false);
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
