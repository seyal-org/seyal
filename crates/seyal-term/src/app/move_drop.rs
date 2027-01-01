//! Where a dragged pane or tab lands among the tabs: onto a tab (it joins it) or between two
//! tabs (it gets a tab of its own there), in the title bar and in the sidebar alike. Also the
//! drop of a dragged tab on a pane. Every drop ends in [`App::move_layout`].

use super::move_pick::Source;
use super::panels::NavigatorRow;
use super::*;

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
        if let Some(back) = self.tab_drag.as_mut().and_then(|d| d.from.take()) {
            self.focus_tab(back, None);
            self.refresh_layout();
        }
        let geometry = self.geometry();
        self.drop_preview = if contains(chrome::window_drag_strip(self, geometry), point) {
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
                Some(TabSpot::Onto(tab)) if tab != source => Some((tab, "tab".into())),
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
                let index = index.parse().unwrap_or(0);
                // Its own place among the tabs of a workspace: the move is a reorder or a
                // change of workspace, and the tab keeps its panes.
                let home = self.tab_place(match &source {
                    Source::Tab(id) => id,
                    Source::Pane(_) => "",
                });
                if home
                    .as_ref()
                    .is_some_and(|(w, at)| w == workspace && (index == *at || index == at + 1))
                {
                    return true;
                }
                let index = home
                    .filter(|(w, at)| w == workspace && *at < index)
                    .map_or(index, |_| index - 1);
                self.move_layout(
                    &source,
                    json!({"kind":"new_tab","workspace":workspace,"index":index}),
                    &format!("{name} moved"),
                );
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

    fn tab_title(&self, id: &str) -> String {
        tab_jump::tabs(self, true)
            .into_iter()
            .find(|t| t.id == id)
            .map_or_else(|| "another tab".into(), |t| t.title)
    }

    /// The drop of a dragged pane header on the tabs, in its destination's words.
    pub(super) fn drop_pane_on_tabs(&mut self, source: &str, target: &str, kind: &str) {
        let name = panels::plain(&self.move_pane_name(source), 60);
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
        self.move_layout(
            &source,
            json!({"kind":"new_tab","workspace":workspace,"index":index.parse().unwrap_or(0)}),
            &format!("{name} has its own tab"),
        );
    }

    /// The accent line of a gap preview and the banner of a tab drop.
    pub(super) fn draw_move_drop(&self, scene: &mut UiScene, colors: ChromeColors) {
        let Some((target, kind)) = &self.drop_preview else {
            return;
        };
        if kind == "gap"
            && let Some((workspace, index)) = target.split_once(US)
            && let Some(line) = self.gap_line(workspace, index.parse().unwrap_or(0))
        {
            chrome::shape(scene, line, 1.5, colors.accent, [0; 4]);
            return;
        }
        if self.tab_drag.as_ref().is_some_and(|d| d.moved)
            && !matches!(kind.as_str(), "gap" | "tab" | "newtab")
        {
            let text = format!("Drop to open the tab beside {}", self.move_pane_name(target));
            chrome::banner(scene, self.geometry().workspace, colors, &text);
        }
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
