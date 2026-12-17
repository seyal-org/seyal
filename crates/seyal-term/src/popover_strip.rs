//! Drawing of the inline pane-close strip and the undo toast (see `pane_close.rs`).

use super::{CLEAR, Colors, shape, text};
use crate::app::App;
use crate::app::gpu::{UiColor, UiScene};
use crate::app::pane_close::{Focus, ToastLayout};
use crate::app::scene::Geometry;
use std::time::Instant;

fn amber(colors: &Colors) -> (UiColor, UiColor) {
    if colors.surface[0] > 200 {
        ([150, 88, 8, 255], [255, 241, 214, 255])
    } else {
        ([236, 178, 84, 255], [56, 43, 24, 255])
    }
}

fn danger(colors: &Colors) -> UiColor {
    if colors.surface[0] > 200 {
        [196, 43, 58, 255]
    } else {
        [236, 108, 118, 255]
    }
}

fn fade(color: UiColor, alpha: f32) -> UiColor {
    [
        color[0],
        color[1],
        color[2],
        (f32::from(color[3]) * alpha) as u8,
    ]
}

pub(super) fn draw(app: &App, scene: &mut UiScene, geometry: &Geometry, colors: &Colors) {
    if let Some(strip) = &app.strip
        && let Some(l) = app.strip_layout()
    {
        let (accent, tint) = amber(colors);
        let red = danger(colors);
        let bar = if strip.irreversible { red } else { accent };
        shape(scene, l.rect, tint, colors.border, 0.0, 14.0);
        shape(
            scene,
            [l.rect[0], l.rect[1], 4.0, l.rect[3]],
            bar,
            CLEAR,
            0.0,
            0.0,
        );
        text(scene, l.title, &strip.title, colors.primary, 15.0, true);
        shape(scene, l.esc, CLEAR, colors.border, 5.0, 0.0);
        text(
            scene,
            [l.esc[0] + 8.0, l.esc[1], l.esc[2] - 8.0, l.esc[3]],
            "esc",
            colors.muted,
            12.0,
            false,
        );
        text(scene, l.lead, &strip.lead, colors.primary, 13.0, false);
        for (rect, (label, body)) in l.rows.iter().zip(&strip.rows) {
            text(
                scene,
                [rect[0], rect[1], 104.0, rect[3]],
                label,
                colors.muted,
                13.0,
                true,
            );
            text(
                scene,
                [
                    rect[0] + 108.0,
                    rect[1],
                    (rect[2] - 108.0).max(0.0),
                    rect[3],
                ],
                body,
                colors.primary,
                13.0,
                false,
            );
        }
        if let (Some(rect), Some(line)) = (l.request, &strip.request) {
            text(scene, rect, line, accent, 13.0, true);
        }
        // Keep: the default, filled.
        shape(scene, l.keep, colors.blue, CLEAR, 8.0, 0.0);
        text(
            scene,
            [l.keep[0] + 14.0, l.keep[1], l.keep[2] - 14.0, l.keep[3]],
            "Keep  \u{21b5}",
            colors.on_blue,
            14.0,
            true,
        );
        // Close: outlined red, never filled and never the default.
        shape(scene, l.close, CLEAR, red, 8.0, 0.0);
        text(
            scene,
            [l.close[0] + 14.0, l.close[1], l.close[2] - 14.0, l.close[3]],
            &strip.close_label,
            red,
            14.0,
            true,
        );
        let ring = match strip.focus {
            Focus::Keep => Some(l.keep),
            Focus::Close => Some(l.close),
            Focus::Link => l.link,
        };
        if let Some(r) = ring {
            shape(
                scene,
                [r[0] - 3.0, r[1] - 3.0, r[2] + 6.0, r[3] + 6.0],
                CLEAR,
                colors.blue,
                11.0,
                0.0,
            );
        }
        if let Some(link) = l.link {
            text(
                scene,
                [link[0], link[1], link[2], link[3]],
                "Don\u{2019}t ask again \u{b7} opens Settings",
                colors.blue_text,
                13.0,
                false,
            );
        } else {
            text(
                scene,
                [l.rect[0] + l.rect[2] - 260.0, l.keep[1], 240.0, l.keep[3]],
                "No \u{201c}don\u{2019}t ask again\u{201d} for this one",
                colors.muted,
                12.0,
                false,
            );
        }
        text(
            scene,
            l.note,
            "Typing in this pane is paused until you answer.",
            colors.muted,
            12.0,
            false,
        );
    }
    if let Some(t) = &app.undo_toast {
        let layout = ToastLayout::new(geometry.workspace, t.toast.can_undo);
        let a = t.opacity(Instant::now(), app.motion_allowed());
        let green: UiColor = if colors.surface[0] > 200 {
            [27, 122, 70, 255]
        } else {
            [96, 200, 140, 255]
        };
        let r = layout.rect;
        shape(
            scene,
            r,
            fade(colors.surface, a),
            fade(colors.border, a),
            12.0,
            18.0 * a,
        );
        shape(
            scene,
            [r[0], r[1] + 8.0, 4.0, r[3] - 16.0],
            fade(green, a),
            CLEAR,
            2.0,
            0.0,
        );
        text(
            scene,
            [r[0] + 16.0, r[1] + 10.0, r[2] - 32.0, 22.0],
            &t.toast.title,
            fade(colors.primary, a),
            14.0,
            true,
        );
        text(
            scene,
            [r[0] + 16.0, r[1] + 34.0, r[2] - 32.0, 36.0],
            &t.toast.body,
            fade(colors.muted, a),
            12.0,
            false,
        );
        if let Some(u) = layout.undo {
            shape(scene, u, fade(colors.blue, a), CLEAR, 8.0, 0.0);
            let key = if cfg!(target_os = "macos") {
                "\u{2318}\u{21e7}T"
            } else {
                "Ctrl+Shift+Z"
            };
            text(
                scene,
                [u[0] + 12.0, u[1], u[2] - 12.0, u[3]],
                format!("Undo  {key}"),
                fade(colors.on_blue, a),
                13.0,
                true,
            );
        }
        let d = layout.dismiss;
        shape(scene, d, CLEAR, fade(colors.border, a), 8.0, 0.0);
        text(
            scene,
            [d[0] + 12.0, d[1], d[2] - 12.0, d[3]],
            "Dismiss",
            fade(colors.primary, a),
            13.0,
            false,
        );
    }
}
