//! Drawing for the Recently Closed flavor of the shared palette list.

use serde_json::Value;

use crate::app::{
    appearance::ChromeColors,
    gpu::{UiRect, UiScene, UiText},
    icon_metrics::{TILE_LABEL_GAP, TILE_TWO_LINE},
    kit::{self, Leading, RowSpec, RowState},
    process_tile::TileKind,
    tokens,
};

pub(in crate::app) const RETENTION: &str = "Kept for 7 days";

/// The header collapses to a single field on compact windows.
pub(in crate::app) fn retention(
    scene: &mut UiScene,
    header: UiRect,
    chrome: ChromeColors,
    scale: f32,
) -> f32 {
    let [x, y, w, h] = header;
    if w < 370.0 * scale {
        return 0.0;
    }
    let reserved = 115.0 * scale;
    scene.text(UiText {
        rect: [x + w - reserved, y, reserved - 18.0, h],
        text: RETENTION.into(),
        color: tokens::text_secondary(chrome.dark),
        size: 12.0 * scale,
        align_right: true,
        ..Default::default()
    });
    reserved
}

pub(in crate::app) fn row_height(scale: f32) -> f32 {
    kit::ROW_TWO_LINE * scale
}

pub(in crate::app) fn row(
    scene: &mut UiScene,
    rect: UiRect,
    row: &Value,
    selected: bool,
    chrome: ChromeColors,
    scale: f32,
) {
    let available = row["available"] == true;
    let description = row["description"].as_str().unwrap_or("");
    let outcome = row["badge"].as_str().unwrap_or("");
    // Give the recovery outcome a whole line when the trailing column cannot fit it.
    let wide = rect[2] >= 440.0 * scale;
    let detail = if !available {
        row["reason"].as_str().unwrap_or("Unavailable")
    } else if wide && !description.is_empty() {
        description
    } else {
        outcome
    };
    // The same mark the sidebar and the palette's agent choosers resolve: the agent glyph in the
    // manifest's agent hue, and the shell's own tile for a terminal.
    let agent = crate::app::process_tile::agent_token("agent");
    let tile = match row["icon"].as_str() {
        Some("agent") => TileKind::Process(Some(agent.as_str())),
        Some("host") => TileKind::Servers,
        Some("layout") => TileKind::Action("layout"),
        _ => TileKind::Process(None),
    };
    let ink = kit::menu_row(
        scene,
        rect,
        &RowSpec {
            detail: Some(""),
            leading: Leading::Tile(tile),
            ..RowSpec::new("")
        },
        match (available, selected) {
            (_, true) => RowState::Selected,
            (false, false) => RowState::Disabled,
            (true, false) => RowState::Normal,
        },
        chrome,
    );
    let [x, y, w, h] = rect;
    let left = x + 12.0 + TILE_TWO_LINE + TILE_LABEL_GAP;
    let trailing = if available && wide {
        (kit::text_width(outcome, 12.0 * scale) + 16.0).min(w * 0.48)
    } else {
        0.0
    };
    let width = (x + w - 12.0 - trailing - left).max(0.0);
    scene.text(UiText {
        rect: [left, y + 4.0 * scale, width, 20.0 * scale],
        text: row["title"].as_str().unwrap_or("").into(),
        color: ink.title,
        size: 13.0 * scale,
        medium: true,
        clip: Some(rect),
        ..Default::default()
    });
    scene.text(UiText {
        rect: [left, y + 24.0 * scale, width, 16.0 * scale],
        text: detail.into(),
        color: ink.detail,
        size: 12.0 * scale,
        clip: Some(rect),
        ..Default::default()
    });
    if trailing > 0.0 {
        scene.text(UiText {
            rect: [x + w - trailing, y, (trailing - 12.0).max(0.0), h],
            text: outcome.into(),
            color: ink.hint,
            size: 12.0 * scale,
            align_right: true,
            ..Default::default()
        });
    }
}
