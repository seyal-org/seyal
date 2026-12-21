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
        Glyph::TitleBar => {
            frame(scene, [-7.0, -5.5, 14.0, 11.0], 2.5);
            stroke(scene, [-7.0, -2.0], [7.0, -2.0]);
        }
    }
    scene.transform_from(start, [x, y], 0.0, super::icon_metrics::LINE_SCALE);
}
