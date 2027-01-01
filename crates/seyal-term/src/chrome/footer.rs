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
    // The badge stands 26 from the edge (`draw_chip_badge`), so the words end before it.
    let right = if badge > 0.0 {
        x + w - 26.0 - badge
    } else {
        x + w - 8.0
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_words_end_before_the_forward_count() {
        let chip = Chip {
            label: "orders-db".into(),
            link: Some(Link::Connected),
            historical: false,
            forwards: 1,
            context: false,
        };
        let mut scene = UiScene::default();
        let colors = ChromeColors::new(seyal_protocol::screen::Rgb(30, 31, 36), false);
        draw_connections_footer(
            &mut scene,
            [16.0, 700.0, 300.0, 36.0],
            &chip,
            false,
            false,
            colors,
        );
        let texts = scene.texts();
        let place = texts
            .iter()
            .find(|t| t.text == "orders-db")
            .expect("the place");
        let count = texts.iter().find(|t| t.text == "1").expect("the count");
        assert!(
            place.rect[0] + place.rect[2] <= count.rect[0] - 4.0,
            "{:?} {:?}",
            place.rect,
            count.rect
        );
    }
}
