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

/// Height of a nested pane row, and the gap above it.
pub(in crate::app) const CHILD_ROW: f32 = 32.0;
const CHILD_GAP: f32 = 2.0;
/// A rail item: the 32 pt tile, its short label and the room around them (62 x 64 pt).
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
    /// The pinned agents and processes section under the tab list.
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
    owner: &dyn Fn(usize) -> Option<usize>,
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
            .map(|i| {
                if owner(i).is_some() {
                    CHILD_ROW.min(tab_height) + if i == 0 { 0.0 } else { CHILD_GAP }
                } else {
                    tab_height + if i == 0 { 0.0 } else { spacing }
                }
            })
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
pub(in crate::app) fn sidebar_layout_with(
    rect: Rect,
    row_count: usize,
    first: usize,
    metrics: SidebarMetrics,
    owner: &dyn Fn(usize) -> Option<usize>,
) -> SidebarLayout {
    let [x, y, w, h] = rect;
    let rail = metrics.rail;
    let pad = if rail { RAIL_PAD } else { metrics.padding };
    let tab_height = if rail {
        RAIL_ITEM
    } else {
        (metrics.text * 2.0 + 9.0).max(TAB_ROW)
    };
    let spacing = if rail { RAIL_GAP } else { metrics.spacing };
    let height_of = |i: usize| {
        if owner(i).is_some() {
            CHILD_ROW.min(tab_height)
        } else {
            tab_height
        }
    };
    let gap_before = |i: usize| match i {
        0 => 0.0,
        _ if owner(i).is_some() => CHILD_GAP,
        _ => spacing,
    };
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
        rows.push(([x + pad, cursor, inner, row_height], index));
        cursor += row_height;
    }
    let mut more = None;
    if rail {
        if scrolls {
            let hidden = row_count.saturating_sub(rows.len());
            let at = [x + pad, cursor + RAIL_GAP, inner, RAIL_MORE];
            more = Some((at, hidden));
            cursor = at[1] + at[3];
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
    /// A row of the agents and processes section.
    Agent(super::AgentItem),
    /// The section's header: folds or opens it.
    AgentsHeader,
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
