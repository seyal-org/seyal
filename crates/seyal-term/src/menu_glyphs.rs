//! The small line glyphs of menu rows that the chrome icon set (`chrome::Icon`) does not have:
//! pen, folder, copy, trash and the title bar. Drawn from strokes and frames, 14 pt, in the ink
//! the row passes (so they follow the lens).

use super::gpu::{UiColor, UiScene, UiShape};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Glyph {
    Pen,
    Folder,
    Copy,
    Trash,
    TitleBar,
    /// A text file: three lines.
    Lines,
    /// The Connections view's sections: two servers in a rack.
    Servers,
    Star,
    Clock,
    /// A terminal prompt.
    Prompt,
    /// A ring of six with a hub: a cluster.
    Kube,
    /// Two arrows, one each way: a forward.
    Arrows,
    Key,
    Robot,
    Download,
    Upload,
    Lock,
    /// An `i` in a ring.
    Info,
    Check,
}

pub(super) fn draw(scene: &mut UiScene, [x, y]: [f32; 2], glyph: Glyph, color: UiColor) {
    let start = scene.len();
    let stroke = |scene: &mut UiScene, a: [f32; 2], b: [f32; 2]| {
        scene.shape(UiShape::stroke(
            [x + a[0], y + a[1]],
            [x + b[0], y + b[1]],
            1.5,
            color,
        ));
    };
    let frame = |scene: &mut UiScene, rect: [f32; 4], radius: f32| {
        scene.shape(UiShape {
            rect: [x + rect[0], y + rect[1], rect[2], rect[3]],
            border: color,
            border_width: Some(1.4),
            radii: [radius; 4],
            ..UiShape::default()
        });
    };
    match glyph {
        Glyph::Pen => {
            stroke(scene, [-4.0, 4.0], [3.5, -3.5]);
            stroke(scene, [-5.0, 5.5], [-3.5, 4.5]);
            stroke(scene, [1.0, 5.5], [5.5, 5.5]);
        }
        Glyph::Folder => {
            frame(scene, [-6.0, -4.0, 12.0, 9.0], 2.0);
            stroke(scene, [-6.0, -4.0], [-2.0, -4.0]);
        }
        Glyph::Copy => {
            frame(scene, [-2.0, -6.0, 8.0, 8.0], 2.0);
            frame(scene, [-6.0, -2.0, 8.0, 8.0], 2.0);
        }
        Glyph::Trash => {
            frame(scene, [-4.0, -2.0, 8.0, 8.0], 1.5);
            stroke(scene, [-6.0, -3.5], [6.0, -3.5]);
            stroke(scene, [-2.0, -5.5], [2.0, -5.5]);
        }
        Glyph::Lines => {
            stroke(scene, [-5.5, -4.0], [5.5, -4.0]);
            stroke(scene, [-5.5, 0.0], [5.5, 0.0]);
            stroke(scene, [-5.5, 4.0], [2.5, 4.0]);
        }
        Glyph::Servers => {
            frame(scene, [-6.0, -6.0, 12.0, 5.5], 1.5);
            frame(scene, [-6.0, 0.5, 12.0, 5.5], 1.5);
            stroke(scene, [-3.5, -3.25], [-3.4, -3.25]);
            stroke(scene, [-3.5, 3.25], [-3.4, 3.25]);
        }
        Glyph::Star => {
            let point = |i: u8| {
                let angle = f32::from(i) * std::f32::consts::PI / 5.0;
                let r = if i.is_multiple_of(2) { 5.8 } else { 2.6 };
                [r * angle.sin(), 0.5 - r * angle.cos()]
            };
            for i in 0..10 {
                stroke(scene, point(i), point((i + 1) % 10));
                stroke(scene, [0.0, 0.5], point(i));
            }
        }
        Glyph::Clock => {
            frame(scene, [-6.0, -6.0, 12.0, 12.0], 6.0);
            stroke(scene, [0.0, -3.0], [0.0, 0.0]);
            stroke(scene, [0.0, 0.0], [2.5, 1.5]);
        }
        Glyph::Prompt => {
            stroke(scene, [-5.0, -3.5], [-1.5, 0.0]);
            stroke(scene, [-1.5, 0.0], [-5.0, 3.5]);
            stroke(scene, [0.5, 4.0], [5.5, 4.0]);
        }
        Glyph::Kube => {
            let point = |i: u8| {
                let angle = f32::from(i) * std::f32::consts::PI / 3.0;
                [6.5 * angle.sin(), -6.5 * angle.cos()]
            };
            for i in 0..6 {
                stroke(scene, point(i), point((i + 1) % 6));
            }
            frame(scene, [-2.0, -2.0, 4.0, 4.0], 2.0);
        }
        Glyph::Arrows => {
            stroke(scene, [-5.5, -2.5], [5.0, -2.5]);
            stroke(scene, [2.5, -5.0], [5.5, -2.5]);
            stroke(scene, [5.5, -2.5], [2.5, 0.0]);
            stroke(scene, [5.5, 2.5], [-5.0, 2.5]);
            stroke(scene, [-2.5, 0.0], [-5.5, 2.5]);
            stroke(scene, [-5.5, 2.5], [-2.5, 5.0]);
        }
        Glyph::Key => {
            frame(scene, [-7.0, -3.0, 6.0, 6.0], 3.0);
            stroke(scene, [-1.0, 0.0], [6.0, 0.0]);
            stroke(scene, [6.0, 0.0], [6.0, 3.0]);
            stroke(scene, [3.0, 0.0], [3.0, 2.5]);
        }
        Glyph::Robot => {
            frame(scene, [-6.0, -3.0, 12.0, 9.0], 2.5);
            stroke(scene, [0.0, -6.0], [0.0, -3.5]);
            stroke(scene, [-2.5, 1.0], [-2.4, 1.0]);
            stroke(scene, [2.5, 1.0], [2.4, 1.0]);
        }
        Glyph::Download | Glyph::Upload => {
            let (tip, wing) = if glyph == Glyph::Download {
                (2.0, -1.0)
            } else {
                (-5.5, -2.5)
            };
            stroke(scene, [0.0, -5.5], [0.0, 2.0]);
            stroke(scene, [-3.0, wing], [0.0, tip]);
            stroke(scene, [0.0, tip], [3.0, wing]);
            stroke(scene, [-5.0, 5.5], [5.0, 5.5]);
        }
        Glyph::Lock => {
            frame(scene, [-3.0, -6.0, 6.0, 8.0], 3.0);
            scene.shape(UiShape {
                rect: [x - 5.0, y - 1.5, 10.0, 7.5],
                fill: color,
                border_width: Some(0.0),
                radii: [1.5; 4],
                ..UiShape::default()
            });
        }
        Glyph::Info => {
            frame(scene, [-6.0, -6.0, 12.0, 12.0], 6.0);
            stroke(scene, [0.0, -0.5], [0.0, 3.0]);
            stroke(scene, [0.0, -3.0], [0.1, -3.0]);
        }
        Glyph::Check => {
            stroke(scene, [-4.0, 0.2], [-1.3, 3.0]);
            stroke(scene, [-1.3, 3.0], [4.2, -3.0]);
        }
        Glyph::TitleBar => {
            frame(scene, [-7.0, -5.5, 14.0, 11.0], 2.5);
            stroke(scene, [-7.0, -2.0], [7.0, -2.0]);
        }
    }
    scene.transform_from(start, [x, y], 0.0, super::icon_metrics::LINE_SCALE);
}
