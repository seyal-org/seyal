//! The card that lists a tab's panes while the pointer rests on its sidebar row or title-bar
//! capsule (`ui.tab_hover_delay_ms`): the tab's name, how many panes it has, and for each pane its
//! tile, name, folder and status. A projection of Core's layout and the pane rows the sidebar
//! already reads; it owns no state, takes no input and goes when the pointer leaves or clicks.

use super::appearance::Status;
use super::chrome::{self, Toolbar};
use super::gpu::UiText;
use super::kit::{self, Radius};
use super::scene::Geometry;
use super::*;

pub(super) const WIDTH: f32 = 250.0;
const PAD: f32 = 12.0;
const TILE: f32 = 20.0;
const HEAD: f32 = 22.0;
const SUB: f32 = 15.0;
const ROW: f32 = 38.0;
/// More panes than this are summed up in one last line.
const MAX_ROWS: usize = 6;
const MORE: f32 = 20.0;

pub(super) struct PaneLine {
    pub name: String,
    pub path: Option<String>,
    pub tile: Option<String>,
    pub status: Option<Status>,
}

pub(super) struct Card {
    pub title: String,
    pub subtitle: String,
    pub panes: Vec<PaneLine>,
}

impl Card {
    /// The card of tab `id` in the active workspace.
    pub(super) fn of(app: &App, id: &str) -> Option<Self> {
        let model = &app.last_layout["model"];
        let (index, tab) = active_workspace_tabs(&app.last_layout)
            .iter()
            .enumerate()
            .find(|(_, tab)| tab["id"] == id)?;
        let mut ids = Vec::new();
        tabstrip::collect(&tab["root"], &mut ids);
        let panes: Vec<PaneLine> = ids
            .iter()
            .map(|pane| {
                let layout_pane = model["panes"]
                    .as_array()
                    .and_then(|all| all.iter().find(|p| p["id"] == pane.as_str()));
                let meta = app.panels.pane_metadata(pane);
                let cwd = meta
                    .and_then(|row| row.cwd.as_deref())
                    .or_else(|| layout_pane?["cwd"].as_str());
                let name = layout_pane
                    .and_then(|p| p["title_override"].as_str())
                    .filter(|t| !t.trim().is_empty())
                    .map(str::to_owned)
                    .or_else(|| cwd.map(tabstrip::cwd_name))
                    .unwrap_or_else(|| "Terminal".to_owned());
                PaneLine {
                    name: panels::plain(&name, 80),
                    path: cwd.map(|c| panels::plain(&tabstrip::tilde_path(c), 200)),
                    tile: meta.and_then(|row| row.tile.clone().or_else(|| row.process.clone())),
                    status: meta.and_then(panels::PaneRow::agent_status),
                }
            })
            .collect();
        let workspace = model["active_workspace"]
            .as_u64()
            .and_then(|i| model["workspaces"].get(i as usize))
            .and_then(|w| w["name"].as_str())
            .unwrap_or("");
        let count = panes.len();
        Some(Self {
            title: panels::plain(&super::tab_jump::title_of(app, tab, index), 80),
            subtitle: format!(
                "{count} pane{} \u{b7} {}",
                if count == 1 { "" } else { "s" },
                panels::plain(workspace, 60)
            ),
            panes,
        })
    }

    fn shown(&self) -> usize {
        self.panes.len().min(MAX_ROWS)
    }

    /// The card's size.
    pub(super) fn size(&self) -> [f32; 2] {
        let more = if self.panes.len() > MAX_ROWS {
            MORE
        } else {
            0.0
        };
        [
            WIDTH,
            PAD + HEAD + SUB + 10.0 + self.shown() as f32 * ROW + more + PAD - 4.0,
        ]
    }
}

/// Where the card goes: under a title-bar capsule, or beside a sidebar row.
fn place(anchor: Rect, below: bool, size: [f32; 2], viewport: Rect) -> Rect {
    let (x, y) = if below {
        (anchor[0], anchor[1] + anchor[3] + 8.0)
    } else {
        (anchor[0] + anchor[2] + 10.0, anchor[1])
    };
    let x = x
        .min(viewport[0] + viewport[2] - size[0] - 8.0)
        .max(viewport[0] + 8.0);
    let y = y
        .min(viewport[1] + viewport[3] - size[1] - 8.0)
        .max(viewport[1] + 4.0);
    [x, y, size[0], size[1]]
}

pub(super) fn draw(
    app: &App,
    scene: &mut UiScene,
    toolbar: &Toolbar,
    geometry: &Geometry,
    tab: &str,
    colors: ChromeColors,
) {
    let Some(card) = Card::of(app, tab) else {
        return;
    };
    // The capsule when the tab is in the title bar, else its sidebar row.
    let anchor = toolbar
        .tab_slots()
        .into_iter()
        .find(|(_, id)| id == tab)
        .map(|(rect, _)| (rect, true))
        .or_else(|| {
            let rect = geometry.left_panel?;
            let layout = app.panels.sidebar_view(rect);
            layout.rows.iter().find_map(|&(row, index)| {
                matches!(
                    app.panels.navigator.get(index),
                    Some(panels::NavigatorRow::Tab(t)) if t.id == tab
                )
                .then_some((row, false))
            })
        });
    let Some((anchor, below)) = anchor else {
        return;
    };
    let [x, y, w, _] = place(anchor, below, card.size(), geometry.viewport);
    kit::popover_surface(scene, [x, y, w, card.size()[1]], Radius::HoverCard, colors);
    let appearance = &app.appearance;
    let surface = kit::surface_fill(colors);
    let dark = colors.dark;
    let first = card.panes.first();
    process_tile::draw(
        scene,
        [x + PAD, y + PAD],
        TILE,
        first
            .and_then(|p| p.tile.as_deref())
            .filter(|_| appearance.show_process_icon),
        first
            .and_then(|p| p.status)
            .filter(|_| appearance.show_status),
        surface,
        colors,
    );
    chrome::label(
        scene,
        [
            x + PAD + TILE + 8.0,
            y + PAD,
            w - 2.0 * PAD - TILE - 8.0,
            TILE,
        ],
        &card.title,
        13.0,
        colors.text,
        true,
    );
    chrome::label(
        scene,
        [x + PAD, y + PAD + HEAD, w - 2.0 * PAD, SUB],
        &card.subtitle,
        11.5,
        tokens::text_secondary(dark),
        false,
    );
    let rule = y + PAD + HEAD + SUB + 6.0;
    chrome::shape(
        scene,
        [x + PAD, rule, w - 2.0 * PAD, 1.0],
        0.0,
        tokens::line(dark),
        [0; 4],
    );
    let mut row_y = rule + 6.0;
    for pane in card.panes.iter().take(MAX_ROWS) {
        process_tile::draw(
            scene,
            [x + PAD, row_y + 2.0],
            TILE - 2.0,
            pane.tile
                .as_deref()
                .filter(|_| appearance.show_process_icon),
            pane.status.filter(|_| appearance.show_status),
            surface,
            colors,
        );
        let text_x = x + PAD + TILE + 6.0;
        let status = pane
            .status
            .filter(|_| appearance.show_status)
            .map(|s| s.label());
        let status_w = status
            .as_deref()
            .map_or(0.0, |s| kit::text_width(s, 11.0) + 6.0);
        chrome::label(
            scene,
            [
                text_x,
                row_y,
                (x + w - PAD - text_x - status_w).max(0.0),
                18.0,
            ],
            &pane.name,
            12.0,
            colors.text,
            false,
        );
        if let Some(status) = status {
            scene.text(UiText {
                rect: [x + w - PAD - status_w, row_y, status_w, 18.0],
                text: status,
                color: tokens::text_tertiary(dark),
                size: 11.0,
                align_right: true,
                ..UiText::default()
            });
        }
        if let Some(path) = pane.path.as_deref().filter(|_| appearance.show_cwd) {
            scene.text(UiText {
                rect: [text_x, row_y + 17.0, x + w - PAD - text_x, 15.0],
                text: path.to_owned(),
                color: tokens::text_tertiary(dark),
                size: 11.0,
                ellipsize_middle: true,
                ..UiText::default()
            });
        }
        row_y += ROW;
    }
    if card.panes.len() > MAX_ROWS {
        chrome::label(
            scene,
            [x + PAD, row_y, w - 2.0 * PAD, MORE],
            &format!("+{} more", card.panes.len() - MAX_ROWS),
            11.5,
            tokens::text_tertiary(dark),
            false,
        );
    }
}
