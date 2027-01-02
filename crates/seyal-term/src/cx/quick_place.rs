//! Where the Connections list is: hung above the sidebar's Connections row when the sidebar
//! shows, in the middle of the window when it does not. One list, one card, two places.
//! The rows a server holds under it (`Row::children`) are flattened into the list here.

use super::hosts::Host;
use super::rows::{Item, Mark, Row, Target, Tile};
use super::{App, UiRect, card};
use crate::app::tab_jump;

/// The width of the list beside the sidebar.
const BESIDE_WIDTH: f32 = 440.0;
/// The most it is high, and the least room above it (the window controls and the sidebar's top).
const BESIDE_HEIGHT: f32 = 520.0;
const TOP_LIMIT: f32 = 56.0;
/// The space between the list and the row it hangs from, and from the window's edge.
const GAP: f32 = 8.0;
/// Under this width or height the list would cut what it says: the middle card is used.
const LEAST_WIDTH: f32 = 300.0;
const LEAST_HEIGHT: f32 = 320.0;

/// The card's room and whether it hangs beside the sidebar.
pub(super) struct Room {
    pub rect: UiRect,
    pub beside: bool,
}

pub(super) fn room(app: &App) -> Room {
    let geometry = app.geometry();
    let [_, _, width, height] = geometry.viewport;
    if let Some(rect) = beside(app, &geometry, width, height) {
        return Room { rect, beside: true };
    }
    Room {
        rect: card(width, height),
        beside: false,
    }
}

fn beside(
    app: &App,
    geometry: &crate::app::scene::Geometry,
    width: f32,
    height: f32,
) -> Option<UiRect> {
    let sidebar = geometry.left_panel?;
    let chip = app.panels.sidebar_view(sidebar).host;
    if chip[2] <= 0.0 || height <= TOP_LIMIT + GAP {
        return None;
    }
    // On the rail the list opens to the right of its tile; else above the row.
    let (x, bottom) = if app.panels.rail_shown() {
        (chip[0] + chip[2] + GAP, chip[1] + chip[3])
    } else {
        (chip[0], chip[1] - GAP)
    };
    let w = BESIDE_WIDTH.min(width - x - GAP);
    let h = (bottom - TOP_LIMIT).clamp(0.0, BESIDE_HEIGHT);
    (w >= LEAST_WIDTH && h >= LEAST_HEIGHT).then_some([x, bottom - h, w, h])
}

/// The rows a server holds are listed under it, in order. A server with one pane needs none.
pub(super) fn flatten(list: Vec<Item>) -> Vec<Item> {
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        match item {
            Item::Row(mut row) => {
                let children = std::mem::take(&mut row.children);
                out.push(Item::Row(row));
                out.extend(children.into_iter().map(|c| Item::Row(Box::new(c))));
            }
            other => out.push(other),
        }
    }
    out
}

/// Gives each server that has more than one open pane those panes as rows under it.
pub(super) fn with_panes(app: &App, hosts: &[Host], list: &mut [Item]) {
    for item in list {
        let Item::Row(row) = item else { continue };
        let Target::Host(id) = &row.target else {
            continue;
        };
        let Some(host) = hosts.iter().find(|h| h.id == *id) else {
            continue;
        };
        if host.panes.len() < 2 {
            continue;
        }
        row.children = host
            .panes
            .iter()
            .map(|pane| pane_row(app, host, pane))
            .collect();
    }
}

fn pane_row(app: &App, host: &Host, pane: &super::hosts::PaneRef) -> Row {
    let title = app
        .panels
        .rows
        .iter()
        .find(|r| r.pane == pane.pane)
        .map_or_else(|| "Terminal".to_owned(), |r| r.title.clone());
    let tab = tab_jump::tabs(app, true)
        .into_iter()
        .find(|t| t.id == pane.tab)
        .map_or_else(String::new, |t| t.title);
    let mut row = Row::new(
        Target::Pane {
            host: host.id.clone(),
            pane: pane.pane.clone(),
        },
        Tile::Line(Mark::Dot),
        title.clone(),
        String::new(),
    );
    if !tab.is_empty() {
        row.cap = Some(format!("{tab} tab"));
        row.spoken = format!("{title}, in the tab {tab}");
    }
    row
}
