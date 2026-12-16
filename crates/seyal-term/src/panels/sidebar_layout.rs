//! Layout and hit testing for workspace navigation and activity.

use super::{Point, Rect, contains};

const SIDEBAR_HEADING_HEIGHT: f32 = 28.0;
const SIDEBAR_TOP_PAD: f32 = 3.0;

#[derive(Clone, Copy)]
pub(in crate::app) struct SidebarMetrics {
    pub padding: f32,
    pub spacing: f32,
    pub text: f32,
    pub overview: bool,
}

impl Default for SidebarMetrics {
    fn default() -> Self {
        Self {
            padding: 7.0,
            spacing: 7.0,
            text: 14.0,
            overview: false,
        }
    }
}

// ----------------------------------------------------------------- layout

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SidebarLayout {
    pub header: Rect,
    pub add: Rect,
    pub label: Rect,
    /// (rect, index into the rows) of the rows that are visible.
    pub rows: Vec<(Rect, usize)>,
    pub visible: usize,
    /// Where the activity lines go; `lines` of them fit.
    pub activity: Rect,
}

impl SidebarLayout {
    /// Shrink the activity block to `lines` lines on the bottom edge: a short list leaves the gap
    /// above the cards, not below them.
    pub(in crate::app) fn pinned(mut self, lines: usize) -> Self {
        let used = (lines as f32 * ACT_LINE).min(self.activity[3]);
        self.activity[1] += self.activity[3] - used;
        self.activity[3] = used;
        self
    }
}

/// Height of one activity line.
pub(in crate::app) const ACT_LINE: f32 = 32.0;

#[cfg(test)]
pub(in crate::app) fn sidebar_layout(rect: Rect, row_count: usize, first: usize) -> SidebarLayout {
    sidebar_layout_with(
        rect,
        row_count,
        first,
        false,
        SidebarMetrics::default(),
        &|_| None,
    )
}

/// Reserve the activity viewport based on window height so the divider stays in place as
/// workspaces and agents are added, removed, or collapsed.
///
/// A list longer than its window keeps one slot for the workspace that owns the first scrolled
/// row (`owner` maps a row to it), so tabs and panes never lose their workspace. `visible` is
/// then the number of rows that scroll, one less than the slots.
pub(in crate::app) fn sidebar_layout_with(
    rect: Rect,
    row_count: usize,
    first: usize,
    show_activity: bool,
    metrics: SidebarMetrics,
    owner: &dyn Fn(usize) -> Option<usize>,
) -> SidebarLayout {
    let [x, y, w, h] = rect;
    let pad = metrics.padding;
    let row_height = if metrics.overview {
        metrics.text * 3.0 + 7.0
    } else {
        metrics.text * 2.0 + 9.0
    };
    let pitch = row_height + metrics.spacing;
    let heading_height = SIDEBAR_HEADING_HEIGHT.max(metrics.text + 8.0);
    let rows_top = y + heading_height + 5.0;
    let inner = (w - 2.0 * pad).max(0.0);
    let header = [
        x + pad,
        y + SIDEBAR_TOP_PAD,
        (inner - 28.0).max(0.0),
        heading_height,
    ];
    let add = [
        x + w - pad - 25.0,
        y + SIDEBAR_TOP_PAD,
        25.0,
        heading_height,
    ];
    let label = [x + pad, rows_top, inner, 12.0];
    let bottom = y + h - 8.0;
    let gap = 14.0;
    let room = (bottom - rows_top - gap).max(0.0);
    let activity_lines = if show_activity {
        let preferred = ((room * 0.4) / ACT_LINE).floor().max(3.0);
        let available = ((room - pitch) / ACT_LINE).floor().max(0.0);
        preferred.min(available)
    } else {
        0.0
    };
    let act_h = activity_lines * ACT_LINE;
    let act_top = bottom - act_h;
    let slots = ((act_top - gap - rows_top) / pitch).floor().max(0.0) as usize;
    let visible = if row_count > slots {
        slots.saturating_sub(1).max(1).min(slots)
    } else {
        slots
    };
    let first = first.min(row_count.saturating_sub(visible));
    let pinned = (first > 0 && visible < slots)
        .then(|| owner(first).filter(|&workspace| workspace < first))
        .flatten();
    let indexes = pinned
        .into_iter()
        .chain((first..row_count).take(slots - usize::from(pinned.is_some())));
    let rows = indexes
        .enumerate()
        .map(|(i, index)| {
            (
                [x + pad, rows_top + i as f32 * pitch, inner, row_height],
                index,
            )
        })
        .collect();
    SidebarLayout {
        header,
        add,
        label,
        rows,
        visible,
        activity: [x + pad, act_top, inner, act_h],
    }
}

pub(in crate::app) struct WorkspaceRowLayout {
    pub(in crate::app) title: Rect,
    pub(in crate::app) count: Rect,
    /// The chevron target at the leading edge, before the icon; empty on rows that cannot expand.
    pub(in crate::app) disclosure: Rect,
}

/// Where a workspace row's chevron, icon and title sit. The chevron offset is the tab row's
/// (indented one level), so the chevrons line up down the tree.
pub(in crate::app) const ROW_CHEVRON_X: f32 = 10.0;
pub(in crate::app) const ROW_ICON_X: f32 = 26.0;
pub(in crate::app) const ROW_TITLE_X: f32 = 38.0;

pub(in crate::app) fn workspace_row_layout(
    [x, y, width, height]: Rect,
    tabs: usize,
    text_size: f32,
    expandable: bool,
) -> WorkspaceRowLayout {
    let title_x = x + ROW_TITLE_X;
    let right = (x + width - 7.0).max(title_x);
    let disclosure_width = if expandable { 18.0 } else { 0.0 };
    let digits = tabs.checked_ilog10().unwrap_or(0) + 1;
    let count_width = digits as f32 * (text_size - 2.0) * 0.66;
    let count_width = if right - title_x >= count_width + 12.0 {
        count_width
    } else {
        0.0
    };
    let count_x = right - count_width;
    WorkspaceRowLayout {
        title: [title_x, y, (count_x - title_x - 3.0).max(0.0), height],
        count: [count_x, y, count_width, height],
        disclosure: [
            x + ROW_CHEVRON_X - disclosure_width * 0.5,
            y,
            disclosure_width,
            height,
        ],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SidebarHit {
    Row(usize),
    NewWorkspace,
}

pub(in crate::app) fn sidebar_hit(layout: &SidebarLayout, point: Point) -> Option<SidebarHit> {
    layout
        .rows
        .iter()
        .find(|(r, _)| contains(*r, point))
        .map(|(_, i)| SidebarHit::Row(*i))
        .or_else(|| contains(layout.add, point).then_some(SidebarHit::NewWorkspace))
}
