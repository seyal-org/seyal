//! Drawing of the move picker inside the shared palette card: each row's small picture of where
//! the pane lands, the preview on the right and the footer words. Pure drawing; the rows and
//! their meaning come from `move_pick`.

use serde_json::Value;

use super::gpu::{UiRect, UiScene, UiText};
use super::kit::{self, Leading, RowSpec, RowState};
use super::move_pick::{MovePick, Shape};
use super::process_tile::TileKind;
use super::tokens;
use super::{appearance::ChromeColors, chrome};

/// A window narrower than this leaves the preview out.
pub(super) const PREVIEW_AT: f32 = 900.0;
pub(super) const PREVIEW_HEIGHT: f32 = 230.0;
const PICTURE: [f32; 2] = [26.0, 18.0];

fn picture(
    scene: &mut UiScene,
    at: [f32; 2],
    size: [f32; 2],
    shape: Shape,
    moved: UiColor,
    other: UiColor,
) {
    for (unit, is_moved) in shape.picture() {
        let rect = [
            at[0] + unit[0] * size[0],
            at[1] + unit[1] * size[1],
            unit[2] * size[0],
            unit[3] * size[1],
        ];
        let radius = (size[1] * 0.16).max(2.0);
        chrome::shape(
            scene,
            rect,
            radius,
            if is_moved { moved } else { other },
            [0; 4],
        );
    }
}

type UiColor = [u8; 4];

/// One destination row.
pub(super) fn row(
    scene: &mut UiScene,
    rect: UiRect,
    row: &Value,
    mover: &MovePick,
    selected: bool,
    chrome_colors: ChromeColors,
) {
    let Some(entry) = row["pick"]
        .as_u64()
        .and_then(|at| mover.entries.get(at as usize))
    else {
        return;
    };
    let available = row["available"] != false;
    let tab = entry.shape == Shape::Tab;
    let detail = if available {
        entry.detail.as_str()
    } else {
        entry.reason.unwrap_or("")
    };
    let spec = RowSpec {
        subtitle: (!detail.is_empty()).then_some(detail),
        hint: selected.then_some("\u{21b5}"),
        leading: if tab {
            Leading::Tile(TileKind::Process(entry.process.as_deref()))
        } else {
            Leading::Gap(38)
        },
        ..RowSpec::new(&entry.title)
    };
    let state = match (available, selected) {
        (_, true) => RowState::Selected,
        (false, false) => RowState::Disabled,
        _ => RowState::Normal,
    };
    let ink = kit::menu_row(scene, rect, &spec, state, chrome_colors);
    if !tab {
        let mid = rect[1] + rect[3] * 0.5;
        let mut dim = ink.title;
        dim[3] /= 2;
        picture(
            scene,
            [rect[0] + 12.0, mid - PICTURE[1] * 0.5],
            PICTURE,
            entry.shape,
            ink.title,
            dim,
        );
    }
}

/// The preview of the selected destination: the picture and what it says.
pub(super) fn preview(
    scene: &mut UiScene,
    area: UiRect,
    mover: &MovePick,
    selected: Option<&Value>,
    chrome_colors: ChromeColors,
) {
    let [x, y, w, h] = area;
    scene.shape(crate::app::gpu::UiShape {
        rect: [x, y, 1.0, h],
        fill: tokens::line(chrome_colors.dark),
        border_width: Some(0.0),
        ..Default::default()
    });
    let Some(entry) = selected
        .and_then(|row| row["pick"].as_u64())
        .and_then(|at| mover.entries.get(at as usize))
    else {
        return;
    };
    let size = [(w - 48.0).clamp(60.0, 150.0), 100.0];
    let at = [x + (w - size[0]) * 0.5, y + 28.0];
    let mut other = tokens::text_tertiary(chrome_colors.dark);
    other[3] = 90;
    picture(scene, at, size, entry.shape, chrome_colors.accent, other);
    scene.text(UiText {
        rect: [x + 8.0, at[1] + size[1] + 16.0, w - 16.0, 20.0],
        text: entry.caption.clone(),
        color: chrome_colors.text,
        size: 13.0,
        align_center: true,
        ..Default::default()
    });
    scene.text(UiText {
        rect: [x + 8.0, at[1] + size[1] + 38.0, w - 16.0, 18.0],
        text: "It keeps running while it moves".into(),
        color: tokens::text_secondary(chrome_colors.dark),
        size: 12.0,
        align_center: true,
        ..Default::default()
    });
}

/// The footer: move, the arrows that put the pane beside the reference pane, and leaving it.
pub(super) fn footer(scene: &mut UiScene, footer: UiRect, chrome_colors: ChromeColors) {
    let mid = footer[1] + footer[3] * 0.5;
    let mut x = footer[0] + 16.0;
    for (cap, label) in [
        ("\u{21b5}", "move"),
        ("\u{2190}\u{2192}", "beside this pane"),
    ] {
        let cap_w = kit::keycap(scene, x, mid, cap, kit::CapSurface::Plain, chrome_colors);
        let label_w = kit::text_width(label, 12.0) + 4.0;
        scene.text(UiText {
            rect: [x + cap_w + 6.0, mid - 9.0, label_w, 18.0],
            text: label.to_owned(),
            color: tokens::text_tertiary(chrome_colors.dark),
            size: 12.0,
            ..Default::default()
        });
        x += cap_w + 6.0 + label_w + 14.0;
    }
    let label = "leave it here";
    let label_w = kit::text_width(label, 12.0) + 4.0;
    let cap_w = kit::keycap_width("esc");
    let start = footer[0] + footer[2] - 16.0 - label_w - 6.0 - cap_w;
    if start > x {
        kit::keycap(
            scene,
            start,
            mid,
            "esc",
            kit::CapSurface::Plain,
            chrome_colors,
        );
        scene.text(UiText {
            rect: [start + cap_w + 6.0, mid - 9.0, label_w, 18.0],
            text: label.to_owned(),
            color: tokens::text_tertiary(chrome_colors.dark),
            size: 12.0,
            ..Default::default()
        });
    }
}
