//! Drawing of the inline pane-close strip and the undo toast (see `pane_close.rs`).

use super::{CLEAR, Colors, button, shape, text};
use crate::app::App;
use crate::app::gpu::{UiColor, UiScene};
use crate::app::kit::{ButtonKind, focus_ring};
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
    colors.chrome.danger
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
        let (accent, _) = amber(colors);
        let red = danger(colors);
        let bar = if strip.irreversible { red } else { accent };
        // The card's own surface with an amber bar on its left edge; it covers the terminal's top.
        shape(scene, l.rect, colors.surface, colors.border, 0.0, 14.0);
        shape(
            scene,
            [l.rect[0], l.rect[1], 4.0, l.rect[3]],
            bar,
            CLEAR,
            0.0,
            0.0,
        );
        for line in &l.title {
            text(scene, line.rect, &line.text, colors.primary, 15.0, true);
        }
        if let Some(icon) = l.icon {
            shape(scene, icon, CLEAR, bar, 10.0, 0.0);
            text(
                scene,
                [icon[0] + 7.0, icon[1], icon[2] - 7.0, icon[3]],
                "!",
                bar,
                13.0,
                true,
            );
        }
        if let Some(esc) = l.esc {
            shape(scene, esc, CLEAR, colors.border, 5.0, 0.0);
            text(
                scene,
                [esc[0] + 8.0, esc[1], esc[2] - 8.0, esc[3]],
                "esc",
                colors.muted,
                12.0,
                false,
            );
        }
        for line in &l.lead {
            text(scene, line.rect, &line.text, colors.primary, 13.0, false);
        }
        for row in &l.rows {
            text(scene, row.label, &row.text, colors.muted, 13.0, false);
            for line in &row.body {
                text(scene, line.rect, &line.text, colors.primary, 13.0, false);
            }
        }
        for line in &l.request {
            text(scene, line.rect, &line.text, accent, 13.0, true);
        }
        // Keep is the default (the accent ring marks it); Close is the red button.
        for (rect, label, kind, focused) in [
            (
                l.keep,
                &l.keep_label,
                ButtonKind::Secondary,
                strip.focus == Focus::Keep,
            ),
            (
                l.close,
                &l.close_label,
                ButtonKind::Destructive,
                strip.focus == Focus::Close,
            ),
        ] {
            button(scene, rect, label, kind, focused, false, colors);
        }
        if strip.focus == Focus::Link
            && let Some(r) = l.link
        {
            focus_ring(scene, r, colors.chrome);
        }
        if let Some(link) = l.link {
            text(
                scene,
                [link[0], link[1], link[2], link[3]],
                "Don\u{2019}t ask again",
                colors.blue_text,
                13.0,
                false,
            );
            if link[2] >= 220.0 {
                text(
                    scene,
                    [link[0] + 118.0, link[1], link[2] - 118.0, link[3]],
                    "\u{b7} opens Settings",
                    colors.muted,
                    13.0,
                    false,
                );
            }
        } else if let Some(r) = l.no_skip {
            text(
                scene,
                r,
                "No \u{201c}don\u{2019}t ask again\u{201d} for this one",
                colors.muted,
                12.0,
                false,
            );
        }
        if let Some(note) = &l.note {
            text(scene, note.rect, &note.text, colors.muted, 12.0, false);
        }
    }
    if let Some(t) = &app.undo_toast {
        let now = Instant::now();
        let (enter, dy) = t.slide(now, app.motion_allowed());
        let mut workspace = geometry.workspace;
        workspace[1] += dy;
        let layout = ToastLayout::new(workspace, t.toast.can_undo, &t.toast.body);
        let a = t.opacity(now, app.motion_allowed()) * enter;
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
        for (i, line) in layout.body.iter().enumerate() {
            text(
                scene,
                [
                    r[0] + 16.0,
                    r[1] + 34.0 + i as f32 * 16.0,
                    r[2] - 32.0,
                    16.0,
                ],
                line,
                fade(colors.muted, a),
                12.0,
                false,
            );
        }
        if let Some(u) = layout.undo {
            shape(scene, u, fade(colors.blue, a), CLEAR, 8.0, 0.0);
            let key = crate::app::kit::format_chord(
                if crate::app::kit::MAC {
                    "cmd+shift+t"
                } else {
                    "ctrl+shift+z"
                },
                crate::app::kit::MAC,
            );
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
