//! Drawing of the "Close Seyal?" dialog (see `quit.rs` for what it says and how it is operated).

use super::{CLEAR, Colors, column, inset, shape, text};
use crate::app::App;
use crate::app::gpu::{UiColor, UiRect, UiScene};
use crate::app::quit::{Dialog, Focus, Layout, Row, Tone};

struct Palette {
    danger: UiColor,
    amber: UiColor,
    amber_tint: UiColor,
}

fn palette(colors: &Colors) -> Palette {
    if colors.surface[0] > 200 {
        Palette {
            danger: [196, 43, 58, 255],
            amber: [150, 88, 8, 255],
            amber_tint: [255, 241, 214, 255],
        }
    } else {
        Palette {
            danger: [236, 108, 118, 255],
            amber: [236, 178, 84, 255],
            amber_tint: [56, 43, 24, 255],
        }
    }
}

fn ring(scene: &mut UiScene, rect: UiRect, radius: f32, colors: &Colors) {
    shape(
        scene,
        inset(rect, -3.0, -3.0),
        CLEAR,
        colors.blue,
        radius + 3.0,
        0.0,
    );
}

/// A small label in a rounded outline: "Agent", "Working", "Idle", "Needs you".
fn pill(
    scene: &mut UiScene,
    x: f32,
    mid: f32,
    label: &str,
    fill: UiColor,
    ink: UiColor,
    edge: UiColor,
) -> f32 {
    let w = label.chars().count() as f32 * 6.6 + 16.0;
    let rect = [x, mid - 10.0, w, 20.0];
    shape(scene, rect, fill, edge, 6.0, 0.0);
    text(
        scene,
        [x + 8.0, mid - 10.0, w - 8.0, 20.0],
        label,
        ink,
        11.0,
        true,
    );
    x + w + 6.0
}

fn row(
    scene: &mut UiScene,
    rect: UiRect,
    r: &Row,
    inner: [f32; 3],
    colors: &Colors,
    pal: &Palette,
) {
    let needs = matches!(r.state, Some((_, Tone::Needs)));
    if needs {
        shape(scene, rect, pal.amber_tint, CLEAR, 0.0, 0.0);
        shape(
            scene,
            [rect[0], rect[1], 3.0, rect[3]],
            pal.amber,
            CLEAR,
            0.0,
            0.0,
        );
    }
    let mid = rect[1] + 20.0;
    // Marker: a dot for an agent (amber, blue or plain), an outlined square for a program.
    let (mx, my) = (rect[0] + 16.0, mid - 5.0);
    if r.agent {
        let fill = match r.state.as_ref().map(|s| s.1) {
            Some(Tone::Needs) => pal.amber,
            Some(Tone::Working) => colors.blue,
            _ => colors.muted,
        };
        shape(scene, [mx, my, 10.0, 10.0], fill, CLEAR, 5.0, 0.0);
    } else {
        shape(scene, [mx, my, 10.0, 10.0], CLEAR, colors.muted, 3.0, 0.0);
    }
    let label_x = rect[0] + 40.0;
    text(
        scene,
        [label_x, mid - 10.0, inner[0] - 40.0, 20.0],
        &r.label,
        colors.primary,
        14.0,
        true,
    );
    let mut x = label_x + r.label.chars().count() as f32 * 7.8 + 10.0;
    if r.agent {
        x = pill(
            scene,
            x,
            mid,
            "Agent",
            colors.blue_tint,
            colors.blue_text,
            colors.blue,
        );
    }
    if let Some((word, tone)) = &r.state {
        match tone {
            Tone::Needs => pill(scene, x, mid, word, pal.amber_tint, pal.amber, pal.amber),
            Tone::Working => pill(
                scene,
                x,
                mid,
                word,
                colors.blue_tint,
                colors.blue_text,
                colors.blue,
            ),
            Tone::Plain => pill(scene, x, mid, word, CLEAR, colors.muted, colors.border),
        };
    }
    text(
        scene,
        [inner[1], mid - 10.0, inner[2] - inner[1], 20.0],
        &r.place,
        colors.muted,
        13.0,
        false,
    );
    text(
        scene,
        [
            inner[2],
            mid - 10.0,
            (rect[0] + rect[2] - inner[2] - 12.0).max(0.0),
            20.0,
        ],
        &r.folder,
        colors.muted,
        13.0,
        false,
    );
    if let Some(note) = &r.note {
        text(
            scene,
            [label_x, rect[1] + 36.0, rect[2] - 56.0, 18.0],
            note,
            pal.amber,
            13.0,
            false,
        );
    }
    // Row separator.
    shape(
        scene,
        [rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0],
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(d) = &app.quit else { return };
    let l = Layout::new(width, height, d);
    let pal = palette(colors);
    shape(scene, l.panel, colors.surface, colors.border, 15.0, 22.0);
    text(scene, l.title, d.title(), colors.primary, 20.0, true);
    text(scene, l.summary, d.summary(), colors.primary, 14.0, false);

    // The table: header, rows, "and N more".
    let top = l.head[1];
    let bottom = l.more.map_or_else(
        || l.rows.last().map_or(l.head[1] + l.head[3], |r| r[1] + r[3]),
        |m| m[1] + m[3],
    );
    shape(
        scene,
        [l.head[0], top, l.head[2], bottom - top],
        colors.inset,
        colors.border,
        10.0,
        0.0,
    );
    let inner_w = l.head[2];
    let place_x = l.head[0] + inner_w * 0.46;
    let folder_x = l.head[0] + inner_w * 0.74;
    for (label, x) in [
        ("RUNNING", l.head[0] + 40.0),
        ("WORKSPACE \u{203a} TAB", place_x),
        ("FOLDER", folder_x),
    ] {
        text(
            scene,
            [x, l.head[1], 200.0, l.head[3]],
            label,
            colors.muted,
            11.0,
            true,
        );
    }
    shape(
        scene,
        [l.head[0], l.head[1] + l.head[3] - 1.0, inner_w, 1.0],
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
    for (rect, r) in l.rows.iter().zip(&d.rows) {
        row(scene, *rect, r, [inner_w, place_x, folder_x], colors, &pal);
    }
    if let Some(m) = l.more {
        text(
            scene,
            column(inset(m, 12.0, 0.0), 0.0, m[2]),
            format!("and {} more", d.more),
            colors.muted,
            13.0,
            false,
        );
    }
    if let (Some(idle), Some(line)) = (l.idle, d.idle_line()) {
        text(scene, idle, line, colors.muted, 13.0, false);
    }

    // The two choices: keeping is filled and first, stopping is outlined and red.
    shape(scene, l.keep, colors.blue, CLEAR, 10.0, 0.0);
    if d.focus == Focus::Keep {
        ring(scene, l.keep, 10.0, colors);
    }
    text(
        scene,
        [l.keep[0] + 18.0, l.keep[1] + 10.0, l.keep[2] - 90.0, 22.0],
        d.keep_title(),
        colors.on_blue,
        16.0,
        true,
    );
    text(
        scene,
        [l.keep[0] + 18.0, l.keep[1] + 36.0, l.keep[2] - 36.0, 20.0],
        Dialog::KEEP_NOTE,
        colors.on_blue_muted,
        13.0,
        false,
    );
    shape(scene, l.stop, colors.inset, colors.border, 10.0, 0.0);
    if d.focus == Focus::Stop {
        ring(scene, l.stop, 10.0, colors);
    }
    text(
        scene,
        [l.stop[0] + 18.0, l.stop[1] + 10.0, l.stop[2] - 90.0, 22.0],
        Dialog::STOP_TITLE,
        pal.danger,
        16.0,
        true,
    );
    for (n, line) in d.stop_lines().iter().enumerate() {
        text(
            scene,
            [
                l.stop[0] + 18.0,
                l.stop[1] + 36.0 + 20.0 * n as f32,
                l.stop[2] - 36.0,
                20.0,
            ],
            line,
            colors.muted,
            13.0,
            false,
        );
    }
    // The focused choice shows the key that presses it.
    let focused = match d.focus {
        Focus::Keep => Some(l.keep),
        Focus::Stop => Some(l.stop),
        _ => None,
    };
    if let Some(r) = focused {
        let chip = [r[0] + r[2] - 64.0, r[1] + 12.0, 46.0, 22.0];
        let ink = if d.focus == Focus::Keep {
            colors.on_blue_muted
        } else {
            colors.muted
        };
        shape(scene, chip, CLEAR, ink, 6.0, 0.0);
        text(
            scene,
            [chip[0] + 7.0, chip[1], 40.0, chip[3]],
            "Enter",
            ink,
            11.0,
            false,
        );
    }

    // Footer: the settings link, Esc and Cancel.
    if d.focus == Focus::Settings {
        ring(
            scene,
            [l.link[0], l.link[1] + 6.0, 190.0, l.link[3] - 12.0],
            6.0,
            colors,
        );
    }
    text(
        scene,
        [l.link[0], l.link[1], l.link[2], l.link[3]],
        "Change this in Settings",
        colors.blue_text,
        14.0,
        false,
    );
    shape(scene, l.cancel, colors.inset, colors.border, 8.0, 0.0);
    if d.focus == Focus::Cancel {
        ring(scene, l.cancel, 8.0, colors);
    }
    text(
        scene,
        [l.cancel[0] + 24.0, l.cancel[1], l.cancel[2], l.cancel[3]],
        "Cancel",
        colors.primary,
        14.0,
        true,
    );
    let esc = [l.cancel[0] - 50.0, l.cancel[1] + 6.0, 38.0, 22.0];
    shape(scene, esc, CLEAR, colors.border, 6.0, 0.0);
    text(
        scene,
        [esc[0] + 8.0, esc[1], 34.0, esc[3]],
        "esc",
        colors.muted,
        11.0,
        false,
    );
}
