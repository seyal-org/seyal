//! Drawing of the pane-close dialog and the undo toast (see `pane_close.rs`), on the kit.

use super::{Colors, remember_box, text};
use crate::app::App;
use crate::app::gpu::{UiScene, UiShape};
use crate::app::kit::{
    self, ButtonKind, ButtonState, CapSurface, Radius, keycap, pill_button, popover_surface,
    text_width,
};
use crate::app::motion::{self, Curve};
use crate::app::pane_close::{Focus, Layout, TOAST_TEXT_X, TOAST_TILE, ToastLayout};
use crate::app::process_tile::TileKind;
use crate::app::scene::Geometry;
use std::time::Instant;

/// The dialog: a scrim, then the panel on the kit's dialog surface.
fn draw_dialog(app: &App, scene: &mut UiScene, l: &Layout, colors: &Colors) {
    let Some(strip) = &app.strip else { return };
    let start = scene.len();
    scene.shape(UiShape {
        rect: l.scrim,
        fill: colors.backdrop,
        border_width: Some(0.0),
        ..UiShape::default()
    });
    let panel_start = scene.len();
    popover_surface(scene, l.rect, Radius::Dialog, colors.chrome);
    kit::glyph_tile(
        scene,
        [l.tile[0], l.tile[1]],
        l.tile[2],
        TileKind::Process(strip.program.as_deref()),
        None,
        colors.surface,
        colors.chrome,
    );
    for line in &l.title {
        text(scene, line.rect, &line.text, colors.primary, 14.0, true);
    }
    for line in &l.lead {
        text(scene, line.rect, &line.text, colors.muted, 12.5, false);
    }
    for line in &l.request {
        text(
            scene,
            line.rect,
            &line.text,
            colors.chrome.danger,
            12.5,
            true,
        );
    }
    for line in &l.details {
        text(scene, line.rect, &line.text, colors.muted, 12.5, false);
    }
    if let Some(hint) = &l.hint {
        let mid = hint.rect[1] + hint.rect[3] * 0.5;
        let before_w = text_width(&hint.before, 12.5) + 6.0;
        text(
            scene,
            [hint.rect[0], hint.rect[1], before_w, hint.rect[3]],
            &hint.before,
            colors.muted,
            12.5,
            false,
        );
        let cap = keycap(
            scene,
            hint.rect[0] + before_w,
            mid,
            &hint.chord,
            CapSurface::Plain,
            colors.chrome,
        );
        let after_x = hint.rect[0] + before_w + cap + 6.0;
        text(
            scene,
            [
                after_x,
                hint.rect[1],
                (hint.rect[0] + hint.rect[2] - after_x).max(0.0),
                hint.rect[3],
            ],
            &hint.after,
            colors.muted,
            12.5,
            false,
        );
        for line in &hint.more {
            text(scene, line.rect, &line.text, colors.muted, 12.5, false);
        }
    }
    let state = |focus: Focus| ButtonState {
        focused: strip.focus == focus,
        ..ButtonState::default()
    };
    pill_button(
        scene,
        l.keep,
        &l.keep_label,
        ButtonKind::Secondary,
        state(Focus::Keep),
        None,
        colors.chrome,
    );
    pill_button(
        scene,
        l.close,
        &l.close_label,
        if strip.irreversible || strip.action == "pane.close" {
            ButtonKind::Destructive
        } else {
            ButtonKind::Primary
        },
        state(Focus::Close),
        None,
        colors.chrome,
    );
    if let Some(rect) = l.remember {
        remember_box(
            scene,
            rect,
            strip.dont_ask,
            strip.focus == Focus::Remember,
            colors,
        );
    }
    // The entry: the scrim fades, the panel drops in on the spring (the design's `drop`).
    let age = strip_age(app, strip.opened);
    let p = Curve::SPRING.at(age);
    scene.fade_from(start, p.clamp(0.0, 1.0));
    let centre = [l.rect[0] + l.rect[2] * 0.5, l.rect[1] + l.rect[3] * 0.5];
    scene.transform_from(panel_start, centre, -10.0 * (1.0 - p), 0.97 + 0.03 * p);
}

/// How far into its entry the dialog is, 0 to 1 (1 without motion).
fn strip_age(app: &App, opened: Instant) -> f32 {
    if !app.motion_allowed() {
        return 1.0;
    }
    (opened.elapsed().as_secs_f32() / motion::DROP.as_secs_f32()).clamp(0.0, 1.0)
}

fn draw_toast(app: &App, scene: &mut UiScene, geometry: &Geometry, colors: &Colors) {
    let Some(t) = &app.undo_toast else { return };
    let now = Instant::now();
    let (enter, dy) = t.slide(now, app.motion_allowed());
    let layout = ToastLayout::new(
        geometry.workspace,
        t.toast.can_undo,
        &t.toast.body,
        app.toast_undo_chord(t).as_deref(),
    );
    let a = t.opacity(now, app.motion_allowed()) * enter;
    let start = scene.len();
    let r = layout.rect;
    popover_surface(scene, r, Radius::Popover, colors.chrome);
    kit::glyph_tile(
        scene,
        [r[0] + 13.0, r[1] + 13.0],
        TOAST_TILE,
        TileKind::Notice,
        None,
        colors.surface,
        colors.chrome,
    );
    let text_w = (r[2] - TOAST_TEXT_X - 14.0).max(0.0);
    text(
        scene,
        [r[0] + TOAST_TEXT_X, r[1] + 11.0, text_w, 18.0],
        &t.toast.title,
        colors.primary,
        13.0,
        true,
    );
    for (i, line) in layout.body.iter().enumerate() {
        text(
            scene,
            [
                r[0] + TOAST_TEXT_X,
                r[1] + 30.0 + i as f32 * 16.0,
                text_w,
                16.0,
            ],
            line,
            colors.muted,
            12.0,
            false,
        );
    }
    if let Some(u) = layout.undo {
        pill_button(
            scene,
            u,
            "Undo",
            ButtonKind::Primary,
            ButtonState::default(),
            layout.undo_chord.as_deref(),
            colors.chrome,
        );
    }
    pill_button(
        scene,
        layout.dismiss,
        "Dismiss",
        ButtonKind::Secondary,
        ButtonState::default(),
        None,
        colors.chrome,
    );
    // The entry: translate 14 and scale .96 on the spring, fading with `a`.
    scene.fade_from(start, a);
    let centre = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    let scale = if enter < 1.0 {
        0.96 + 0.04 * enter
    } else {
        1.0
    };
    scene.transform_from(start, centre, dy, scale);
}

pub(super) fn draw(app: &App, scene: &mut UiScene, geometry: &Geometry, colors: &Colors) {
    if app.strip.is_some()
        && let Some(l) = app.strip_layout()
    {
        draw_dialog(app, scene, &l, colors);
    }
    draw_toast(app, scene, geometry, colors);
}
