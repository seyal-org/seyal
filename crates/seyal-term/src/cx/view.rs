//! The Connections view: it covers the pane area; the sidebar and title bar stay. So far its
//! header; the pages come into this file's `State`, `key`, `draw` and `click`.

use std::path::Path;

use serde_json::Value;
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey};

use super::{A11Y_VIEW, App, UiRect, UiScene, contains, pane_area, panels, view_rect};
use crate::app::gpu::{UiShape, UiText};
use crate::app::{kit, tokens};

pub(super) const TITLE: &str = "Connections";
const DONE: &str = "Done";

const HEAD: f32 = 48.0;

#[derive(Default)]
pub(in crate::app) struct State {}

/// The `Done` link and its keycap, at the right of the header.
pub(in crate::app) fn done_rect([x, y, w, _]: UiRect) -> UiRect {
    let width = kit::text_width(DONE, 13.0) + 8.0 + kit::keycap_width("esc");
    [x + w - width - 16.0, y + (HEAD - 24.0) * 0.5, width, 24.0]
}

pub(super) fn opened(app: &mut App) {
    app.cx.view = State::default();
}

/// A key. False leaves it to the shared keys (Esc closes).
pub(super) fn key(_app: &mut App, _key: &WinitKey, _text: Option<&str>) -> bool {
    false
}

pub(super) fn text(_app: &mut App, _line: &str) {}

pub(super) fn click(app: &mut App) {
    let [_, _, width, height] = app.geometry().viewport;
    if contains(
        done_rect(view_rect(app, width, height)),
        app.logical_pointer(),
    ) {
        app.cx_close();
    }
}

pub(super) fn right_click(_app: &mut App) {}

pub(super) fn hover(_app: &mut App) {}

pub(super) fn wheel(_app: &mut App, _delta: MouseScrollDelta) {}

pub(super) fn drop_file(_app: &mut App, _path: &Path) {}

pub(super) fn answered(_app: &mut App, _name: &str, _value: &Value) -> bool {
    false
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    scene.start_overlay();
    scene.start_popover();
    // The whole pane area is covered, so nothing of a pane shows round the view.
    scene.shape(UiShape {
        rect: pane_area(&app.geometry(), width, height),
        fill: colors.canvas,
        ..UiShape::default()
    });
    let view = view_rect(app, width, height);
    let [x, y, w, h] = view;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    scene.shape(UiShape {
        rect: view,
        fill: colors.surface,
        border: colors.border,
        border_width: Some(0.5),
        radii: [colors.metrics.pane_radius; 4],
        ..UiShape::default()
    });
    scene.text(UiText {
        rect: [
            x + 16.0,
            y + (HEAD - 20.0) * 0.5,
            (w - 140.0).max(0.0),
            20.0,
        ],
        text: TITLE.to_owned(),
        color: colors.text,
        size: 15.0,
        weight: true,
        ..UiText::default()
    });
    let done = done_rect(view);
    let label = kit::text_width(DONE, 13.0);
    scene.text(UiText {
        rect: [done[0], done[1] + 3.0, label + 2.0, 18.0],
        text: DONE.to_owned(),
        color: colors.accent,
        size: 13.0,
        ..UiText::default()
    });
    kit::keycap(
        scene,
        done[0] + label + 8.0,
        done[1] + done[3] * 0.5,
        "esc",
        kit::CapSurface::Plain,
        colors,
    );
    scene.shape(UiShape {
        rect: [x, y + HEAD, w, 0.5],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
}

pub(super) fn accessible(_app: &App) -> panels::AccessiblePanel {
    panels::AccessiblePanel {
        id: A11Y_VIEW,
        label: TITLE.into(),
        rows: vec![(A11Y_VIEW + 1, DONE.into(), false)],
    }
}

pub(super) fn accessible_click(app: &mut App, node: accesskit::NodeId) {
    if node.0 == A11Y_VIEW + 1 {
        app.cx_close();
    }
}
