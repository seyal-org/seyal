//! The Agents list on the compact rail: one tile for each row, and the "+N" tile.

use super::*;

/// What did not fit on the rail: a tile that counts it, centred in `rect`.
pub(in crate::app) fn rail_more_tile(
    scene: &mut UiScene,
    rect: Rect,
    hidden: usize,
    colors: ChromeColors,
) {
    use crate::app::tokens;
    let size = crate::app::icon_metrics::TILE_RAIL;
    let tile = [
        rect[0] + (rect[2] - size) * 0.5,
        rect[1] + (rect[3] - size.min(rect[3])) * 0.5,
        size,
        size.min(rect[3]),
    ];
    shape(scene, tile, 9.0, tokens::tray(colors.dark), NONE);
    scene.text(UiText {
        rect: tile,
        text: format!("+{hidden}"),
        size: 12.0,
        color: tokens::text_on_tray(colors.dark),
        weight: true,
        align_center: true,
        ..Default::default()
    });
}

pub(super) fn draw_rail_agent(
    scene: &mut UiScene,
    rect: Rect,
    item: Item,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &crate::app::appearance::Appearance,
) {
    use crate::app::tokens;
    if item.fold_lead().is_some() {
        // The finished agents of a request: a tile with the mark of a finished agent.
        if contains(rect, pointer) {
            shape(scene, rect, 12.0, tokens::row_hover(colors.dark), NONE);
        }
        let size = crate::app::icon_metrics::TILE_RAIL;
        let tile = [
            rect[0] + (rect[2] - size) * 0.5,
            rect[1] + (rect[3] - size) * 0.5,
            size,
            size,
        ];
        shape(scene, tile, 9.0, tokens::tray(colors.dark), NONE);
        crate::app::kit::state_mark(
            scene,
            [tile[0] + size * 0.5, tile[1] + size * 0.5],
            Status::Completed,
            crate::app::kit::MarkSize::Rail,
            colors,
        );
        return;
    }
    let Some(agent) = state.activity.agents.get(item.0) else {
        return;
    };
    if state.show_typing_outline(agent) {
        crate::app::kit::row_focus_ring(scene, rect, colors);
    } else if contains(rect, pointer) {
        shape(scene, rect, 12.0, tokens::row_hover(colors.dark), NONE);
    }
    let process = agent_tile(state, agent);
    let status = PanelsState::agent_status(agent)
        .map(|status| crate::app::kit::lifecycle_mark(status).unwrap_or(status));
    let size = crate::app::icon_metrics::TILE_RAIL;
    let at = [
        rect[0] + (rect[2] - size) * 0.5,
        rect[1] + (rect[3] - size) * 0.5,
    ];
    // The rail carries the shared state silhouette.
    super::draw::tile(
        scene,
        at,
        size,
        Some(&process),
        status,
        colors.sidebar,
        colors,
        appearance,
    );
}
