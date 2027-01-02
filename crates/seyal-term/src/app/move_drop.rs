//! Where a dragged pane or tab lands among the tabs: onto a tab (it joins it) or between two
//! tabs (it gets a tab of its own there), in the title bar and in the sidebar alike. Also the
//! drop of a dragged tab on a pane. Every drop ends in [`App::move_layout`].

use super::gpu::{UiColor, UiText};
use super::move_pick::Source;
use super::panels::NavigatorRow;
use super::*;
use super::{kit, tokens};

/// The separator of a gap preview: `workspace<US>index`.
const US: char = '\u{1f}';

/// Where the pointer is among the tabs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TabSpot {
    Onto(String),
    Gap { workspace: String, index: usize },
}

/// The outer part of a tab that means "between", as a share of its length.
const EDGE: f32 = 0.25;

/// Onto, or the gap before or after, for `fraction` along a tab of position `index`.
pub(super) fn spot_in(id: &str, workspace: &str, index: usize, fraction: f32) -> TabSpot {
    let gap = |index| TabSpot::Gap {
        workspace: workspace.to_owned(),
        index,
    };
    if fraction < EDGE {
        gap(index)
    } else if fraction > 1.0 - EDGE {
        gap(index + 1)
    } else {
        TabSpot::Onto(id.to_owned())
    }
}

impl App {
    /// (workspace id, position) of tab `id` in the layout.
    fn tab_place(&self, id: &str) -> Option<(String, usize)> {
        self.last_layout["model"]["workspaces"]
            .as_array()?
            .iter()
            .find_map(|w| {
                let at = w["tabs"].as_array()?.iter().position(|t| t["id"] == id)?;
                Some((w["id"].as_str()?.to_owned(), at))
            })
    }

    /// The tab, or gap between tabs, under `point` in the title bar or the sidebar.
    pub(super) fn tab_spot_at(&self, point: Point) -> Option<TabSpot> {
        let geometry = self.geometry();
        let fits = |rect: Rect, vertical: bool, id: &str| {
            let (at, len) = if vertical {
                (point[1] - rect[1], rect[3])
            } else {
                (point[0] - rect[0], rect[2])
            };
            let (workspace, index) = self.tab_place(id)?;
            Some(spot_in(id, &workspace, index, at / len.max(1.0)))
        };
        if contains(chrome::window_drag_strip(self, geometry), point) {
            let toolbar = Toolbar::new(self, geometry.viewport[2]);
            return toolbar
                .tab_slots()
                .into_iter()
                .find(|(rect, _)| contains(*rect, point))
                .and_then(|(rect, id)| fits(rect, false, &id));
        }
        let rect = geometry.left_panel.filter(|rect| contains(*rect, point))?;
        let layout = self.panels.sidebar_view(rect);
        layout
            .rows
            .iter()
            .find(|(row, _)| contains(*row, point))
            .and_then(|(row, index)| match self.panels.navigator.get(*index)? {
                NavigatorRow::Tab(tab) => fits(*row, true, &tab.id),
                _ => None,
            })
    }

    /// The line that shows a gap: along the edge between the two tabs it sits between.
    pub(super) fn gap_line(&self, workspace: &str, index: usize) -> Option<Rect> {
        let geometry = self.geometry();
        let tabs: Vec<String> = self.last_layout["model"]["workspaces"]
            .as_array()?
            .iter()
            .find(|w| w["id"] == workspace)?["tabs"]
            .as_array()?
            .iter()
            .filter_map(|t| t["id"].as_str().map(str::to_owned))
            .collect();
        if let Some(rect) = geometry.left_panel.filter(|_| !self.panels.tabs_titlebar) {
            let layout = self.panels.sidebar_view(rect);
            let of = |id: &String| {
                layout.rows.iter().find_map(|(row, i)| {
                    matches!(self.panels.navigator.get(*i), Some(NavigatorRow::Tab(t)) if &t.id == id)
                        .then_some(*row)
                })
            };
            let y = match (
                index.checked_sub(1).and_then(|i| tabs.get(i)),
                tabs.get(index),
            ) {
                (Some(before), _) => of(before).map(|r| r[1] + r[3]),
                (None, Some(after)) => of(after).map(|r| r[1]),
                _ => None,
            }?;
            return Some([rect[0] + 8.0, y - 1.5, rect[2] - 16.0, 3.0]);
        }
        let slots = Toolbar::new(self, geometry.viewport[2]).tab_slots();
        let of = |id: &String| slots.iter().find(|(_, s)| s == id).map(|(r, _)| *r);
        let x = match (
            index.checked_sub(1).and_then(|i| tabs.get(i)),
            tabs.get(index),
        ) {
            (Some(before), _) => of(before).map(|r| r[0] + r[2]),
            (None, Some(after)) => of(after).map(|r| r[0]),
            _ => None,
        }?;
        let strip = chrome::window_drag_strip(self, geometry);
        Some([x - 1.5, strip[1] + 4.0, 3.0, strip[3] - 8.0])
    }

    /// A dragged pane over the tabs: where it would land, if anywhere.
    pub(super) fn pane_drop_over_tabs(&self, point: Point) -> Option<(String, String)> {
        Some(match self.tab_spot_at(point)? {
            TabSpot::Onto(tab) => (tab, "tab".into()),
            TabSpot::Gap { workspace, index } => (format!("{workspace}{US}{index}"), "gap".into()),
        })
    }

    /// A dragged tab over a pane, a tab or a gap: where it would land.
    pub(super) fn tab_drop_preview(&mut self) {
        let Some(drag) = self.tab_drag.as_ref().filter(|d| d.moved) else {
            return;
        };
        let (source, point) = (drag.tab.clone(), self.logical_pointer());
        // A window tab is only moved in the list: no pane, tab or other workspace takes it.
        let window = window_tabs::is_window_id(&source);
        let geometry = self.geometry();
        // The tab that was shown before the press comes back only when the pointer is over a
        // pane; a click that wobbled in the bar or the sidebar keeps the clicked tab.
        if !contains(chrome::window_drag_strip(self, geometry), point)
            && self.pane_at(point).is_some()
            && let Some(back) = self
                .tab_drag
                .as_ref()
                .filter(|d| self.tab == d.tab)
                .and_then(|d| d.from.clone())
        {
            self.focus_tab(back, None);
            self.refresh_layout();
        }
        let geometry = self.geometry();
        self.drop_preview = if contains(chrome::window_drag_strip(self, geometry), point)
            || (window && self.pane_at(point).is_some())
        {
            None
        } else if let Some((view, bounds, point)) = self.pane_at(point) {
            let [left, top, width, height] = bounds.card;
            let edge = mouse::drop_edge((point[0] - left) / width, (point[1] - top) / height);
            // Not over its own tab, and the middle is the whole pane: the tab joins there.
            let own = self.tab_place(&source).is_some_and(|_| {
                self.last_layout["model"]["workspaces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
                    .any(|t| {
                        t["id"] == source.as_str() && {
                            let mut panes = Vec::new();
                            tabstrip::collect(&t["root"], &mut panes);
                            panes.contains(&view.pane)
                        }
                    })
            });
            (!own && edge != "center").then(|| (view.pane.clone(), edge.to_owned()))
        } else {
            match self.tab_spot_at(point) {
                Some(TabSpot::Onto(tab)) if tab != source && !window => Some((tab, "tab".into())),
                Some(TabSpot::Gap { workspace, index }) => {
                    Some((format!("{workspace}{US}{index}"), "gap".into()))
                }
                _ => None,
            }
        };
    }

    /// The release of a dragged tab on a pane, a tab or a gap. True when it moved something.
    pub(super) fn finish_tab_move(&mut self) -> bool {
        let Some(drag) = self.tab_drag.as_ref().filter(|d| d.moved) else {
            return false;
        };
        let source = Source::Tab(drag.tab.clone());
        let Some((target, kind)) = self.drop_preview.take() else {
            return false;
        };
        self.tab_drag = None;
        if let Source::Tab(id) = &source
            && window_tabs::is_window_id(id)
        {
            if kind == "gap" {
                let (workspace, index) = target.split_once(US).unwrap_or(("", "0"));
                self.place_window_tab_at_gap(id, workspace, index.parse().unwrap_or(0));
            }
            return true;
        }
        let name = self
            .panels
            .navigator
            .iter()
            .find_map(|row| match row {
                NavigatorRow::Tab(t) if matches!(&source, Source::Tab(id) if *id == t.id) => {
                    Some(panels::plain(&t.title, 60))
                }
                _ => None,
            })
            .unwrap_or_else(|| "The tab".into());
        match kind.as_str() {
            "tab" => {
                let to = self.tab_title(&target);
                self.move_layout(
                    &source,
                    json!({"kind":"tab","tab":target}),
                    &format!("{name} is in {to}"),
                );
            }
            "gap" => {
                let (workspace, index) = target.split_once(US).unwrap_or(("", "0"));
                if let Source::Tab(id) = &source {
                    self.move_tab_to_gap(id, workspace, index.parse().unwrap_or(0), &name);
                }
            }
            edge => {
                let to = self.move_pane_name(&target);
                self.move_layout(
                    &source,
                    json!({"kind":"beside","pane":target,"edge":edge}),
                    &format!("{name} is beside {to}"),
                );
            }
        }
        true
    }

    /// A tab dropped at the gap `index` of `workspace`. The index counts the tabs as the line
    /// shows them, so a tab that moves later in its own workspace leaves a place behind. At its
    /// own place nothing changes and the clicked tab stays shown.
    fn move_tab_to_gap(&mut self, tab: &str, workspace: &str, index: usize, name: &str) {
        let home = self.tab_place(tab);
        if home
            .as_ref()
            .is_some_and(|(w, at)| w == workspace && (index == *at || index == at + 1))
        {
            self.show_tab(tab);
            return;
        }
        let index = home
            .filter(|(w, at)| w == workspace && *at < index)
            .map_or(index, |_| index - 1);
        self.move_layout(
            &Source::Tab(tab.to_owned()),
            json!({"kind":"new_tab","workspace":workspace,"index":index}),
            &format!("{name} moved"),
        );
    }

    /// The tab, when `pane` is the only pane in it.
    fn tab_of_only_pane(&self, pane: &str) -> Option<String> {
        self.last_layout["model"]["workspaces"]
            .as_array()?
            .iter()
            .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
            .find_map(|t| {
                let mut panes = Vec::new();
                tabstrip::collect(&t["root"], &mut panes);
                if panes.len() == 1 && panes[0] == pane {
                    t["id"].as_str().map(str::to_owned)
                } else {
                    None
                }
            })
    }

    /// Shows `tab` when another one is shown.
    fn show_tab(&mut self, tab: &str) {
        if self.tab != tab {
            self.focus_tab(tab.to_owned(), None);
            self.refresh_layout();
        }
    }

    /// Escape during a drag of a pane or a tab: nothing moves, the view is as before.
    pub(super) fn move_drag_cancel(&mut self) -> bool {
        let pane = self.pane_drag.is_some() && self.pane_drag_moved;
        let tab = self.tab_drag.as_ref().is_some_and(|d| d.moved);
        if !pane && !tab {
            return false;
        }
        if let Some(drag) = self.tab_drag.take()
            && let Some(back) = drag.from.filter(|_| self.tab == drag.tab)
        {
            self.focus_tab(back, None);
            self.refresh_layout();
        }
        if self.pane_drag.take().is_some() {
            self.last_header_click = None;
            if let Some(window) = &self.window {
                window.set_cursor(winit::window::CursorIcon::Default);
            }
        }
        self.pane_drag_start = None;
        self.pane_drag_moved = false;
        self.content_drag = false;
        self.pending_link = None;
        self.drop_preview = None;
        self.force_dirty = true;
        true
    }

    fn tab_title(&self, id: &str) -> String {
        tab_jump::tabs(self, true)
            .into_iter()
            .find(|t| t.id == id)
            .map_or_else(|| "another tab".into(), |t| t.title)
    }

    /// The drop of a dragged pane header on the tabs, in its destination's words.
    pub(super) fn drop_pane_on_tabs(&mut self, source: &str, target: &str, kind: &str) {
        let name = panels::plain(&self.move_pane_name(source), 60);
        let pane_id = source;
        let source = Source::Pane(source.to_owned());
        if kind == "tab" {
            let to = self.tab_title(target);
            self.move_layout(
                &source,
                json!({"kind":"tab","tab":target}),
                &format!("{name} is in {to}"),
            );
            return;
        }
        let (workspace, index) = target.split_once(US).unwrap_or(("", "0"));
        let index = index.parse().unwrap_or(0);
        // A tab's only pane is the tab: it moves as the tab, and a tab name survives.
        if let Some(tab) = self.tab_of_only_pane(pane_id) {
            self.move_tab_to_gap(&tab, workspace, index, &name);
            return;
        }
        self.move_layout(
            &source,
            json!({"kind":"new_tab","workspace":workspace,"index":index}),
            &format!("{name} has its own tab"),
        );
    }

    /// While something is carried: the row that follows the pointer, the dashed place it came
    /// from, the dashed place it will land with its words, and the line of a gap. Drawn only
    /// while a drag is on, so an idle window draws nothing new.
    pub(super) fn draw_move_drop(&self, scene: &mut UiScene, colors: ChromeColors) {
        let geometry = self.geometry();
        let pane_moving = self.pane_drag.is_some() && self.pane_drag_moved;
        let tab_moving = self.tab_drag.as_ref().is_some_and(|d| d.moved);
        if pane_moving || tab_moving {
            self.draw_carried(scene, colors, pane_moving);
        }
        let Some((target, kind)) = &self.drop_preview else {
            return;
        };
        if kind == "gap" {
            if let Some((workspace, index)) = target.split_once(US)
                && let Some(line) = self.gap_line(workspace, index.parse().unwrap_or(0))
            {
                chrome::shape(scene, line, 1.5, colors.accent, [0; 4]);
                let label = "Drop for a new tab";
                let width = kit::text_width(label, 12.0) + 8.0;
                let at = if line[2] > line[3] {
                    [line[0] + 6.0, line[1] + 4.0]
                } else {
                    [line[0] + 6.0, line[1] + line[3] + 2.0]
                };
                chrome::shape(
                    scene,
                    [at[0] - 4.0, at[1] - 1.0, width + 4.0, 18.0],
                    9.0,
                    kit::surface_fill(colors),
                    colors.accent,
                );
                scene.text(UiText {
                    rect: [at[0], at[1], width, 16.0],
                    text: label.into(),
                    color: colors.accent,
                    size: 12.0,
                    ..Default::default()
                });
            }
            return;
        }
        if matches!(kind.as_str(), "tab" | "newtab" | "center") {
            return;
        }
        let Some(view) = self.views.iter().find(|v| &v.pane == target) else {
            return;
        };
        let card = geometry.view(view).card;
        let half = half_rect(card, kind);
        dashed(scene, half, colors.accent);
        if half[2] < 180.0 || half[3] < 90.0 {
            return;
        }
        let carried = if tab_moving {
            self.tab_drag.as_ref().map(|d| self.tab_name(&d.tab))
        } else {
            self.pane_drag.as_ref().map(|p| self.move_pane_name(p))
        }
        .unwrap_or_default();
        let words = format!(
            "Drop to open {carried} beside {}",
            self.move_pane_name(target)
        );
        let mid = half[1] + half[3] * 0.72;
        scene.text(UiText {
            rect: [half[0] + 8.0, mid - 6.0, half[2] - 16.0, 22.0],
            text: words,
            color: colors.text,
            size: 15.0,
            align_center: true,
            ..Default::default()
        });
        scene.text(UiText {
            rect: [half[0] + 8.0, mid + 20.0, half[2] - 16.0, 18.0],
            text: "It keeps running while it moves.".into(),
            color: tokens::text_secondary(colors.dark),
            size: 12.0,
            align_center: true,
            ..Default::default()
        });
    }

    fn tab_name(&self, id: &str) -> String {
        self.tab_title(id)
    }

    /// The carried row at the pointer, and the dashed place it left.
    fn draw_carried(&self, scene: &mut UiScene, colors: ChromeColors, pane: bool) {
        let geometry = self.geometry();
        let (name, detail, process) = if pane {
            let id = self.pane_drag.clone().unwrap_or_default();
            if let Some(view) = self.views.iter().find(|v| v.pane == id) {
                let card = geometry.view(view).card;
                kit::popover_surface(scene, card, kit::Radius::Popover, colors);
                dashed(scene, card, tokens::text_tertiary(colors.dark));
                let name = self.move_pane_name(&id);
                scene.text(UiText {
                    rect: [card[0], card[1] + card[3] * 0.5 - 9.0, card[2], 18.0],
                    text: format!("{name} is moving"),
                    color: tokens::text_secondary(colors.dark),
                    size: 13.0,
                    align_center: true,
                    ..Default::default()
                });
            }
            let row = self.panels.rows.iter().find(|r| r.pane == id);
            let tile = self.panels.pane_tile(&id).map(str::to_owned);
            // The program it runs, else the folder.
            let detail = row
                .and_then(|r| r.process.as_deref())
                .map(|p| process_tile::shown_program(p, tile.as_deref()))
                .filter(|p| !p.is_empty())
                .or_else(|| row.and_then(|r| r.cwd.as_deref()).map(tabstrip::cwd_name))
                .unwrap_or_default();
            (self.move_pane_name(&id), detail, tile)
        } else {
            let id = self
                .tab_drag
                .as_ref()
                .map(|d| d.tab.clone())
                .unwrap_or_default();
            if let Some(rect) = geometry.left_panel.filter(|_| !self.panels.tabs_titlebar) {
                let layout = self.panels.sidebar_view(rect);
                if let Some((row, _)) = layout.rows.iter().find(|(_, i)| {
                    matches!(self.panels.navigator.get(*i), Some(NavigatorRow::Tab(t)) if t.id == id)
                }) {
                    dashed(scene, *row, tokens::text_tertiary(colors.dark));
                }
            }
            let row = self.panels.navigator.iter().find_map(|row| match row {
                NavigatorRow::Tab(t) if t.id == id => Some(t),
                _ => None,
            });
            let tile = self.panels.tab_tile(&id).map(str::to_owned);
            let detail = row
                .map(|t| {
                    let program = t
                        .process
                        .as_deref()
                        .map(|p| process_tile::shown_program(p, t.tile.as_deref()))
                        .filter(|p| !p.is_empty());
                    let branch = t.branch.clone().filter(|b| !b.is_empty());
                    [program, branch]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            (self.tab_name(&id), detail, tile)
        };
        const TILE: f32 = 28.0;
        let text_x = 14.0 + TILE + 10.0;
        let wide = kit::text_width(&name, 13.0).max(kit::text_width(&detail, 12.0));
        let width = (wide + text_x + 14.0).clamp(170.0, 280.0);
        let viewport = geometry.viewport;
        let point = self.logical_pointer();
        let card = [
            (point[0] - width * 0.5).clamp(4.0, (viewport[2] - width - 4.0).max(4.0)),
            (point[1] - 26.0).clamp(4.0, (viewport[3] - 56.0).max(4.0)),
            width,
            52.0,
        ];
        kit::popover_surface(scene, card, kit::Radius::Popover, colors);
        self.draw_tile_at(
            scene,
            [card[0] + 14.0, card[1] + (card[3] - TILE) * 0.5],
            TILE,
            process.as_deref(),
            colors,
        );
        let text_w = width - text_x - 14.0;
        scene.text(UiText {
            rect: [card[0] + text_x, card[1] + 8.0, text_w, 18.0],
            text: name,
            color: colors.text,
            size: 13.0,
            ..Default::default()
        });
        if !detail.is_empty() {
            scene.text(UiText {
                rect: [card[0] + text_x, card[1] + 27.0, text_w, 16.0],
                text: detail,
                color: tokens::text_secondary(colors.dark),
                size: 12.0,
                ..Default::default()
            });
        }
    }

    fn draw_tile_at(
        &self,
        scene: &mut UiScene,
        at: [f32; 2],
        size: f32,
        process: Option<&str>,
        colors: ChromeColors,
    ) {
        process_tile::draw(
            scene,
            at,
            size,
            process.filter(|_| self.appearance.show_process_icon),
            None,
            kit::surface_fill(colors),
            colors,
        );
    }
}

/// The half of a pane a drop on `edge` takes.
pub(super) fn half_rect(card: Rect, edge: &str) -> Rect {
    match edge {
        "left" => [card[0], card[1], card[2] * 0.5, card[3]],
        "right" => [card[0] + card[2] * 0.5, card[1], card[2] * 0.5, card[3]],
        "top" => [card[0], card[1], card[2], card[3] * 0.5],
        "bottom" => [card[0], card[1] + card[3] * 0.5, card[2], card[3] * 0.5],
        _ => card,
    }
}

/// A dashed outline: short strokes along the four sides.
fn dashed(scene: &mut UiScene, [x, y, w, h]: Rect, color: UiColor) {
    const DASH: f32 = 7.0;
    const GAP: f32 = 5.0;
    const WIDTH: f32 = 1.5;
    let mut at = 0.0;
    while at < w {
        let len = DASH.min(w - at);
        for edge in [y, y + h - WIDTH] {
            chrome::shape(scene, [x + at, edge, len, WIDTH], 0.0, color, [0; 4]);
        }
        at += DASH + GAP;
    }
    let mut at = 0.0;
    while at < h {
        let len = DASH.min(h - at);
        for edge in [x, x + w - WIDTH] {
            chrome::shape(scene, [edge, y + at, WIDTH, len], 0.0, color, [0; 4]);
        }
        at += DASH + GAP;
    }
}

impl App {
    /// A pane header dropped on the empty title bar: a tab of its own at the end.
    pub(super) fn drop_pane_in_new_tab(&mut self, source: &str) {
        let name = panels::plain(&self.move_pane_name(source), 60);
        let count = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|w| w["id"] == self.workspace.as_str())
            .and_then(|w| w["tabs"].as_array())
            .map_or(0, Vec::len);
        // A tab's only pane is the tab: it goes to the end as the tab it is.
        if let Some(tab) = self.tab_of_only_pane(source) {
            let workspace = self.workspace.clone();
            self.move_tab_to_gap(&tab, &workspace, count, &name);
            return;
        }
        self.move_layout(
            &Source::Pane(source.to_owned()),
            json!({"kind":"new_tab","workspace":self.workspace,"index":count}),
            &format!("{name} has its own tab"),
        );
    }

    /// A pane header dropped on the side of another pane.
    pub(super) fn drop_pane_beside(&mut self, source: &str, target: &str, edge: &str) {
        let name = panels::plain(&self.move_pane_name(source), 60);
        let to = panels::plain(&self.move_pane_name(target), 60);
        self.move_layout(
            &Source::Pane(source.to_owned()),
            json!({"kind":"beside","pane":target,"edge":edge}),
            &format!("{name} is beside {to}"),
        );
    }
}
