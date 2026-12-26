//! Layout and hit testing for workspace navigation.

use super::{Point, Rect, contains};

const SIDEBAR_HEADING_HEIGHT: f32 = 30.0;
const SIDEBAR_TOP_PAD: f32 = 2.0;
/// A tab row (`docs/design/design-system.md` §3): 46 pt, taller if the interface text is.
const TAB_ROW: f32 = 46.0;
/// The "+" button beside the header, and the one that ends the rail's list.
const ADD_SIZE: f32 = 26.0;

#[derive(Clone, Copy)]
pub(in crate::app) struct SidebarMetrics {
    pub padding: f32,
    pub spacing: f32,
    pub text: f32,
    /// The narrow rail: one tile and a short label per tab, no nested panes.
    pub rail: bool,
}

impl Default for SidebarMetrics {
    fn default() -> Self {
        Self {
            padding: 14.0,
            spacing: 2.0,
            text: 14.0,
            rail: false,
        }
    }
}

/// A workspace group header (`ui.sidebar_mode = workspaces`), and the extra room above every
/// header but the first, which separates one group from the next.
pub(in crate::app) const GROUP_ROW: f32 = 32.0;
const GROUP_GAP: f32 = 8.0;
/// How far a tab in a workspace group sits in from the group's header.
pub(in crate::app) const GROUP_INSET: f32 = 12.0;

/// What each row of the list is, for its height and the room above it.
pub(in crate::app) struct RowShape<'a> {
    /// Maps a nested row to the row it is nested under (a pane to its tab, a tab to its
    /// workspace header) and any other row to `None`.
    pub owner: &'a dyn Fn(usize) -> Option<usize>,
    /// Whether a row is a workspace group header.
    pub group: &'a dyn Fn(usize) -> bool,
}

impl RowShape<'_> {
    fn height(&self, i: usize, tab_height: f32) -> f32 {
        if (self.group)(i) {
            GROUP_ROW.min(tab_height)
        } else if self.child(i) {
            CHILD_ROW.min(tab_height)
        } else {
            tab_height
        }
    }

    /// A pane under its tab: short, and close to the row above it. A tab under a workspace
    /// header keeps the full tab row.
    fn child(&self, i: usize) -> bool {
        (self.owner)(i).is_some_and(|owner| !(self.group)(owner))
    }

    /// A tab nested under a workspace header.
    fn in_group(&self, i: usize) -> bool {
        (self.owner)(i).is_some_and(|owner| (self.group)(owner))
    }

    fn gap_before(&self, i: usize, spacing: f32) -> f32 {
        match i {
            0 => 0.0,
            _ if (self.group)(i) => spacing + GROUP_GAP,
            _ if self.child(i) => CHILD_GAP,
            _ => spacing,
        }
    }
}

/// Height of a nested pane row, and the gap above it.
pub(in crate::app) const CHILD_ROW: f32 = 32.0;
const CHILD_GAP: f32 = 2.0;
/// A rail item: the 28 pt tile, its short label and the room around them (62 x 64 pt).
pub(in crate::app) const RAIL_ITEM: f32 = 64.0;
const RAIL_PAD: f32 = 9.0;
const RAIL_GAP: f32 = 4.0;
/// The rail's "+N" tile that ends a tab list with rows out of view: its slot, under the last row.
pub(in crate::app) const RAIL_MORE: f32 = 40.0;

// ----------------------------------------------------------------- layout

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SidebarLayout {
    pub header: Rect,
    pub add: Rect,
    pub label: Rect,
    /// (rect, index into the rows) of the rows that are visible.
    pub rows: Vec<(Rect, usize)>,
    pub visible: usize,
    /// The first row that scrolls (a pinned owner above it is drawn first), and how many rows
    /// the list holds: what the scroll cue shows.
    pub first: usize,
    pub total: usize,
    /// Where the scrolling rows are, under any pinned owner; empty when nothing scrolls.
    pub scroll_area: Rect,
    /// The rail's "+N" tile under a list that overflows: where, and how many tabs are out of view.
    pub more: Option<(Rect, usize)>,
    /// The pinned Agents section under the tab list.
    pub agents: super::AgentsLayout,
    /// The host chip (the tile on the rail) under the section; empty when the sidebar is too short.
    pub host: Rect,
}

/// The footer's height: the chip with its room (the tile's on the rail).
const FOOTER: f32 = 44.0;
const RAIL_FOOTER: f32 = 56.0;

/// Splits the footer off the bottom of the sidebar: the rest, and the chip's rect.
pub(in crate::app) fn split_footer(rect: Rect, rail: bool) -> (Rect, Rect) {
    let [x, y, w, h] = rect;
    let foot = if rail { RAIL_FOOTER } else { FOOTER };
    if h < foot * 3.0 || w < 40.0 {
        return (rect, [0.0; 4]);
    }
    let chip = if rail {
        [x, y + h - foot, w, foot]
    } else {
        [x + 8.0, y + h - foot + 8.0, w - 16.0, foot - 16.0]
    };
    ([x, y, w, h - foot], chip)
}

/// The height the tab list needs to show every row: what [`sidebar_layout_with`] keeps for its
/// heading (or the rail's top), the rows, and the room it leaves above the section under it.
pub(in crate::app) fn list_height(
    row_count: usize,
    metrics: SidebarMetrics,
    shape: &RowShape<'_>,
) -> f32 {
    let rail = metrics.rail;
    let tab_height = if rail {
        RAIL_ITEM
    } else {
        (metrics.text * 2.0 + 9.0).max(TAB_ROW)
    };
    let spacing = if rail { RAIL_GAP } else { metrics.spacing };
    // An empty list keeps a line for "No tabs yet".
    let empty = if row_count == 0 && !rail { 20.0 } else { 0.0 };
    let rows: f32 = empty
        + (0..row_count)
            .map(|i| shape.height(i, tab_height) + shape.gap_before(i, spacing))
            .sum::<f32>();
    let top = if rail {
        SIDEBAR_TOP_PAD + 4.0
    } else {
        SIDEBAR_HEADING_HEIGHT.max(metrics.text + 8.0) + 7.0
    };
    let rail_add = if rail { ADD_SIZE + RAIL_GAP + 4.0 } else { 0.0 };
    top + rows + rail_add + if rail { 14.0 } else { 6.0 } + 8.0
}

#[cfg(test)]
pub(in crate::app) fn sidebar_layout(rect: Rect, row_count: usize, first: usize) -> SidebarLayout {
    sidebar_layout_with(rect, row_count, first, SidebarMetrics::default(), &|_| None)
}

/// The tab list's rows that fit in `rect`.
///
/// `owner` maps a nested pane row to the tab row above it (and a tab row to `None`). Nested rows
/// are shorter than tab rows. A list longer than its window keeps one slot for the tab that owns
/// the first scrolled row, so panes never lose their tab. `visible` is then the number of rows
/// that scroll.
#[cfg(test)]
pub(in crate::app) fn sidebar_layout_with(
    rect: Rect,
    row_count: usize,
    first: usize,
    metrics: SidebarMetrics,
    owner: &dyn Fn(usize) -> Option<usize>,
) -> SidebarLayout {
    sidebar_layout_shaped(
        rect,
        row_count,
        first,
        metrics,
        &RowShape {
            owner,
            group: &|_| false,
        },
    )
}

/// [`sidebar_layout_with`] for a list that may hold workspace group headers. A scrolled list
/// pins the owner of its first row: a pane's tab, or a tab's workspace header.
pub(in crate::app) fn sidebar_layout_shaped(
    rect: Rect,
    row_count: usize,
    first: usize,
    metrics: SidebarMetrics,
    shape: &RowShape<'_>,
) -> SidebarLayout {
    let owner = shape.owner;
    let [x, y, w, h] = rect;
    let rail = metrics.rail;
    let pad = if rail { RAIL_PAD } else { metrics.padding };
    let tab_height = if rail {
        RAIL_ITEM
    } else {
        (metrics.text * 2.0 + 9.0).max(TAB_ROW)
    };
    let spacing = if rail { RAIL_GAP } else { metrics.spacing };
    let height_of = |i: usize| shape.height(i, tab_height);
    let gap_before = |i: usize| shape.gap_before(i, spacing);
    let heading_height = SIDEBAR_HEADING_HEIGHT.max(metrics.text + 8.0);
    // The rail has no header: its list starts at the top and the "+" ends it.
    let rows_top = y + if rail {
        SIDEBAR_TOP_PAD + 4.0
    } else {
        heading_height + 7.0
    };
    let inner = (w - 2.0 * pad).max(0.0);
    let add_size = ADD_SIZE.min(inner);
    let mut add = [
        x + w - pad - add_size,
        y + SIDEBAR_TOP_PAD + (heading_height - add_size) * 0.5,
        add_size,
        add_size,
    ];
    let header = if rail {
        [x + pad, y + SIDEBAR_TOP_PAD, 0.0, heading_height]
    } else {
        [
            x + pad,
            y + SIDEBAR_TOP_PAD,
            (inner - add_size - 4.0).max(0.0),
            heading_height,
        ]
    };
    let label = [x + pad, rows_top, inner, 12.0];
    let bottom = y + h - 8.0;
    // Room kept above the section below.
    let gap = if rail { 14.0 } else { 6.0 };
    // The rail's "+" sits under its last item and keeps its room.
    let rail_add = if rail { ADD_SIZE + RAIL_GAP + 4.0 } else { 0.0 };
    let available = (bottom - gap - rows_top - rail_add).max(0.0);
    // How many rows from `from` fit in `room`.
    let fit = |from: usize, room: f32| {
        let mut used = 0.0;
        let mut count = 0;
        for i in from..row_count {
            let need = height_of(i) + if count > 0 { gap_before(i) } else { 0.0 };
            if used + need > room {
                break;
            }
            used += need;
            count += 1;
        }
        count
    };
    let everything_fits = {
        let total: f32 = (0..row_count).map(|i| height_of(i) + gap_before(i)).sum();
        total <= available
    };
    // What the list can show, in rows of the usual height: the page size for scrolling.
    let capacity = (available / (tab_height + spacing)).floor().max(0.0) as usize;
    let (first, visible, shown, pinned) = if everything_fits {
        (0, row_count.max(capacity), row_count, None)
    } else {
        // One tab row's room stays free for the pinned owner of the first scrolled row; the rail
        // keeps the slot of its "+N" tile instead.
        let room = if rail {
            available - RAIL_MORE - RAIL_GAP
        } else {
            available - tab_height - CHILD_GAP
        }
        .max(0.0);
        let mut used = 0.0;
        let mut count = 0;
        for i in (0..row_count).rev() {
            let need = height_of(i) + if count > 0 { gap_before(i + 1) } else { 0.0 };
            if used + need > room && count > 0 {
                break;
            }
            used += need;
            count += 1;
        }
        let first = first.min(row_count.saturating_sub(count.max(1)));
        let pinned = if first > 0 {
            owner(first).filter(|&tab| tab < first)
        } else {
            None
        };
        let visible = fit(first, room).max(1);
        // Without a pinned tab the held-back room is used too.
        let shown = if pinned.is_some() || rail {
            visible
        } else {
            fit(first, available)
        };
        (first, visible, shown, pinned)
    };
    let mut rows = Vec::new();
    let mut cursor = rows_top;
    let scrolls = !everything_fits;
    if let Some(tab) = pinned {
        rows.push(([x + pad, cursor, inner, height_of(tab)], tab));
        cursor += height_of(tab) + CHILD_GAP;
    }
    let scroll_top = cursor;
    for index in first..(first + shown).min(row_count) {
        if index > first {
            cursor += gap_before(index);
        }
        let row_height = height_of(index);
        // A tab in a workspace group sits in from its header.
        let inset = if shape.in_group(index) {
            GROUP_INSET.min(inner * 0.25)
        } else {
            0.0
        };
        rows.push(([x + pad + inset, cursor, inner - inset, row_height], index));
        cursor += row_height;
    }
    let mut more = None;
    if rail {
        if scrolls {
            let hidden = row_count.saturating_sub(rows.len());
            // The "+N" tile counts tabs out of view. A short rail can fail to fit a full
            // tile even when every tab is already shown.
            if hidden > 0 {
                let at = [x + pad, cursor + RAIL_GAP, inner, RAIL_MORE];
                more = Some((at, hidden));
                cursor = at[1] + at[3];
            }
        }
        let top = if rows.is_empty() {
            rows_top
        } else {
            cursor + RAIL_GAP + 4.0
        };
        add = [x + (w - add_size) * 0.5, top, add_size, add_size];
    }
    // The scroll cues span the sidebar's width, so the thumb sits in the margin beside the rows
    // and never over a row's content or selection.
    let scroll_area = if scrolls && !rail {
        [x, scroll_top, w, (cursor - scroll_top).max(0.0)]
    } else {
        [0.0; 4]
    };
    SidebarLayout {
        header,
        add,
        label,
        rows,
        visible,
        first,
        total: row_count,
        scroll_area,
        more,
        agents: Default::default(),
        host: [0.0; 4],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SidebarHit {
    Row(usize),
    NewTab,
    /// A row of the Agents section.
    Agent(super::AgentItem),
    /// The section's header: folds or opens it.
    AgentsHeader,
    ViewActivity,
    /// The strip between the tabs and the section that resizes it.
    AgentsDivider,
    /// The host chip in the footer: opens Connections.
    Host,
}

pub(in crate::app) fn sidebar_hit(layout: &SidebarLayout, point: Point) -> Option<SidebarHit> {
    let agents = &layout.agents;
    if layout.host[2] > 0.0 && contains(layout.host, point) {
        return Some(SidebarHit::Host);
    }
    if contains(agents.divider, point) {
        return Some(SidebarHit::AgentsDivider);
    }
    if contains(agents.header, point) {
        return Some(SidebarHit::AgentsHeader);
    }
    if agents
        .activity_link
        .is_some_and(|rect| contains(rect, point))
    {
        return Some(SidebarHit::ViewActivity);
    }
    if let Some((_, item)) = agents.rows.iter().find(|(r, _)| contains(*r, point)) {
        return Some(SidebarHit::Agent(*item));
    }
    layout
        .rows
        .iter()
        .find(|(r, _)| contains(*r, point))
        .map(|(_, i)| SidebarHit::Row(*i))
        .or_else(|| contains(layout.add, point).then_some(SidebarHit::NewTab))
}
