//! Hover details for agent rows and for tabs. The tab card lists a tab's panes while the
//! pointer rests on its sidebar row or title-bar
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
const TILE: f32 = super::icon_metrics::TILE_ROW;
const HEAD: f32 = 22.0;
const SUB: f32 = 15.0;
const ROW: f32 = 26.0;
/// More panes than this are summed up in one last line.
const MAX_ROWS: usize = 6;
const MORE: f32 = 20.0;

pub(super) struct PaneLine {
    pub name: String,
    /// The program in the pane, shown at the right of the line.
    pub process: Option<String>,
    pub tile: Option<String>,
    pub status: Option<String>,
}

pub(super) struct Card {
    pub title: String,
    pub subtitle: String,
    pub panes: Vec<PaneLine>,
}

impl Card {
    /// The card of tab `id` in the active workspace.
    pub(super) fn of(app: &App, id: &str) -> Option<Self> {
        // A window tab holds no panes: the card says what the page is.
        if let Some(kind) = super::window_tabs::WindowTabKind::from_id(id) {
            return app.window_tabs.get(id).map(|_| Self {
                title: kind.title(),
                subtitle: app
                    .review_tab_about(id)
                    .unwrap_or_else(|| kind.about().to_owned()),
                panes: Vec::new(),
            });
        }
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
                    process: meta
                        .and_then(|row| row.process.as_deref())
                        .map(process_tile::program_name)
                        .filter(|p| !p.is_empty())
                        .map(|p| panels::plain(&p, 40)),
                    tile: meta.and_then(|row| row.tile.clone().or_else(|| row.process.clone())),
                    // The state the pane's icon shows: its own report, else its agent's state.
                    status: meta
                        .and_then(panels::PaneRow::agent_status)
                        .or_else(|| app.panels.pane_agent_status(pane))
                        .map(state_word)
                        .or_else(|| {
                            meta.filter(|row| row.agent.is_some())
                                .map(|_| "unknown".into())
                        }),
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

/// The state a line names after its program, in the design's lower-case words.
fn state_word(status: Status) -> String {
    status.label().to_lowercase()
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

/// The full agent detail card beside the sidebar row.
pub(super) fn draw_agent(
    scene: &mut UiScene,
    row: Rect,
    viewport: Rect,
    title: &str,
    (word, status): (String, Status),
    details: &[String],
    colors: ChromeColors,
) -> Point {
    const PREFERRED_WIDTH: f32 = 360.0;
    const TEXT_SIZE: f32 = 13.0;
    const DETAIL_SIZE: f32 = 12.0;
    const LINE: f32 = 18.0;
    const STATUS_GAP: f32 = 8.0;
    const STATUS_HEIGHT: f32 = 18.0;

    let available = (viewport[2] - 16.0).max(0.0);
    let mut width = PREFERRED_WIDTH.min(available);
    let text_width = |width: f32| (width - 2.0 * PAD).max(0.0);
    let waiting = (status == Status::Waiting && word != status.word()).then_some(word.as_str());
    let detail_gap = if details.is_empty() && waiting.is_none() {
        0.0
    } else {
        8.0
    };
    let chrome_height = 2.0 * PAD + STATUS_GAP + STATUS_HEIGHT + detail_gap;
    let max_lines = ((viewport[3] - 16.0 - chrome_height) / LINE).max(1.0) as usize;
    let details_at = |width| {
        waiting
            .into_iter()
            .chain(details.iter().map(String::as_str))
            .flat_map(|line| kit::wrap_lines(line, text_width(width), DETAIL_SIZE, max_lines + 1))
            .take(max_lines + 1)
            .collect::<Vec<_>>()
    };
    let mut detail_lines = details_at(width);
    let title_lines = kit::wrap_lines(title, text_width(width), TEXT_SIZE, max_lines + 1).len();
    if title_lines + detail_lines.len() > max_lines {
        // A short window can use more room beside the sidebar to keep details in view.
        let beside = viewport[0] + viewport[2] - row[0] - row[2] - 18.0;
        width = width.max(beside.min(available));
        detail_lines = details_at(width);
    }
    let inner = text_width(width);
    let wait_lines = waiting.map_or(0, |word| {
        kit::wrap_lines(word, inner, DETAIL_SIZE, max_lines).len()
    });
    let title_budget = max_lines.saturating_sub(wait_lines).max(1);
    let lines = kit::wrap_lines(title, inner, TEXT_SIZE, title_budget);
    detail_lines.truncate(max_lines.saturating_sub(lines.len()));
    let title_height = lines.len() as f32 * LINE;
    let bounds = place(
        row,
        false,
        [
            width,
            chrome_height + title_height + detail_lines.len() as f32 * LINE,
        ],
        viewport,
    );
    let [x, y, _, _] = bounds;
    kit::popover_surface(scene, bounds, Radius::HoverCard, colors);
    for (index, line) in lines.iter().enumerate() {
        chrome::label(
            scene,
            [x + PAD, y + PAD + index as f32 * LINE, inner, LINE],
            line,
            TEXT_SIZE,
            colors.text,
            true,
        );
    }
    let status_y = y + PAD + title_height + STATUS_GAP;
    let chip_word = if waiting.is_some() {
        status.word()
    } else {
        &word
    };
    chrome::status_pill_words(
        scene,
        [
            x + PAD,
            status_y,
            panels::agents::tag_width(chip_word).min(inner),
            STATUS_HEIGHT,
        ],
        status,
        chip_word,
        colors,
    );
    for (index, line) in detail_lines.iter().enumerate() {
        chrome::label(
            scene,
            [
                x + PAD,
                status_y + STATUS_HEIGHT + detail_gap + index as f32 * LINE,
                inner,
                LINE,
            ],
            line,
            DETAIL_SIZE,
            tokens::text_secondary(colors.dark),
            false,
        );
    }
    [x, y]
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
        None,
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
        12.0,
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
            None,
            surface,
            colors,
        );
        let text_x = x + PAD + TILE + 6.0;
        // One line: the name, then the program with its state ("cargo test · running").
        let state = pane.status.as_deref().filter(|_| appearance.show_status);
        let right = match (&pane.process, state) {
            (Some(process), Some(state)) if appearance.show_process => {
                Some(format!("{process} \u{b7} {state}"))
            }
            (Some(process), None) if appearance.show_process => Some(process.clone()),
            (_, Some(state)) => Some(state.to_owned()),
            _ => None,
        };
        let right_w = right
            .as_deref()
            .map_or(0.0, |s| kit::text_width(s, 12.0) + 6.0)
            .min((x + w - PAD - text_x) * 0.55);
        chrome::label(
            scene,
            [
                text_x,
                row_y,
                (x + w - PAD - text_x - right_w - 6.0).max(0.0),
                ROW - 4.0,
            ],
            &pane.name,
            12.0,
            colors.text,
            false,
        );
        if let Some(right) = right {
            scene.text(UiText {
                rect: [x + w - PAD - right_w, row_y, right_w, ROW - 4.0],
                text: right,
                color: tokens::text_secondary(dark),
                size: 12.0,
                align_right: true,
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
            12.0,
            tokens::text_secondary(dark),
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn p04d_agent_hover_keeps_both_dependencies_in_a_long_wait_label() {
        let label = "Waiting for compile-the-linux-release-build, check-the-website-links";
        let mark = super::super::appearance::StateMark::parse(&json!({
            "state_id":"waiting", "state_word":label
        }))
        .unwrap();
        assert_eq!(mark.word, label);
        let app = App::with_runtime(None, Runtime::new());
        let mut scene = UiScene::default();
        draw_agent(
            &mut scene,
            [8.0, 120.0, 242.0, 62.0],
            [0.0, 0.0, 640.0, 178.0],
            &"A long task title can use up the whole hover card. ".repeat(6),
            (mark.word, mark.status),
            &[],
            app.chrome_colors(),
        );
        let text = scene
            .texts()
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>();
        let status = text.iter().position(|line| *line == "Waiting").unwrap();
        assert_eq!(
            text[status + 1..]
                .concat()
                .split_whitespace()
                .collect::<String>(),
            label.split_whitespace().collect::<String>(),
            "{text:?}"
        );
    }

    #[test]
    fn a_long_agent_title_uses_the_width_available_in_a_short_window() {
        let app = App::with_runtime(None, Runtime::new());
        let mut scene = UiScene::default();
        let title = "W".repeat(256);
        draw_agent(
            &mut scene,
            [8.0, 120.0, 242.0, 62.0],
            [0.0, 0.0, 1000.0, 250.0],
            &title,
            ("Working".into(), Status::Working),
            &[],
            app.chrome_colors(),
        );
        let text = scene.texts();
        let (status, title_rows) = text.split_last().unwrap();
        assert_eq!(status.text, "Working");
        assert_eq!(
            title_rows
                .iter()
                .map(|row| row.text.as_str())
                .collect::<String>(),
            title
        );
        assert!(text.iter().all(|row| row.rect[1] + row.rect[3] <= 250.0));
    }
}
