//! The Connections row at the foot of the sidebar.
use super::*;
use crate::app::{
    connections::{Chip, Link},
    process_tile::TileKind,
};

pub(in crate::app) fn draw_connections_footer(
    scene: &mut UiScene,
    rect: Rect,
    chip: &Chip,
    rail: bool,
    hot: bool,
    colors: ChromeColors,
) {
    let [x, y, w, h] = rect;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    if !rail {
        shape(
            scene,
            [x, y - 8.0, w, 1.0],
            0.0,
            tokens::line(colors.dark),
            NONE,
        );
    }
    if hot {
        shape(scene, rect, 9.0, tokens::hover(colors.dark), NONE);
    }
    let size = if rail {
        super::super::icon_metrics::TILE_RAIL.min(w).min(h)
    } else {
        super::super::icon_metrics::TILE_ROW.min(h)
    };
    let tile_x = if rail { x + (w - size) * 0.5 } else { x + 8.0 };
    kit::glyph_tile(
        scene,
        [tile_x, y + (h - size) * 0.5],
        size,
        TileKind::Host,
        chip.link
            .and_then(Link::status)
            .filter(|_| chip.link != Some(Link::Local)),
        colors.sidebar,
        colors,
    );
    if rail {
        return;
    }
    let badge =
        super::super::connections_forwards::draw_chip_badge(scene, rect, chip.forwards, colors);
    let name = "Connections";
    let title_x = tile_x + size + 9.0;
    let title_w = kit::text_width_w(name, 12.0, kit::Weight::Semibold) + 2.0;
    let right = x + w - badge - 8.0;
    label(
        scene,
        [title_x, y, (right - title_x).max(0.0), h],
        name,
        12.0,
        colors.sidebar_text,
        true,
    );
    let location = if chip.link == Some(Link::Local) {
        LOCAL_HOST
    } else {
        &chip.label
    };
    let detail_x = title_x + title_w + 8.0;
    if right - detail_x > 8.0 {
        scene.text(UiText {
            rect: [detail_x, y, right - detail_x, h],
            text: location.to_owned(),
            color: colors.sidebar_muted,
            size: 11.5,
            align_right: true,
            ..UiText::default()
        });
    }
}
