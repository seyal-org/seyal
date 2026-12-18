//! The hand-drawn glyphs of process tiles: a few strokes on a 16 x 16 grid, drawn from the same
//! primitives as the other chrome icons. A manifest entry names a glyph; an unknown name draws
//! the shell prompt.

use super::chrome::shape;
use super::gpu::{UiColor, UiScene, UiShape};

/// One stroke on the 16 x 16 grid.
#[derive(Clone, Copy)]
enum Stroke {
    /// A line between two points.
    Line(f32, f32, f32, f32),
    /// A rounded rectangle outline: x, y, width, height, radius.
    Rect(f32, f32, f32, f32, f32),
    /// A circle outline: centre and radius.
    Ring(f32, f32, f32),
}
use Stroke::{Line, Rect, Ring};

const HEX: [Stroke; 6] = [
    Line(8.0, 2.5, 13.0, 5.2),
    Line(13.0, 5.2, 13.0, 10.8),
    Line(13.0, 10.8, 8.0, 13.5),
    Line(8.0, 13.5, 3.0, 10.8),
    Line(3.0, 10.8, 3.0, 5.2),
    Line(3.0, 5.2, 8.0, 2.5),
];

/// The glyph names the manifest can use.
#[cfg(test)]
pub(crate) const GLYPHS: [&str; 25] = [
    "shell",
    "git",
    "build",
    "agent",
    "test",
    "logs",
    "folder",
    "bench",
    "node",
    "remote",
    "vm",
    "bell",
    "alert",
    "command",
    "python",
    "go",
    "ruby",
    "java",
    "k8s",
    "editor",
    "db",
    "monitor",
    "cloud",
    "container",
    "run",
];

fn strokes(name: &str) -> Vec<Stroke> {
    match name {
        "git" => vec![
            Ring(5.0, 4.0, 1.5),
            Ring(5.0, 12.0, 1.5),
            Ring(11.0, 6.0, 1.5),
            Line(5.0, 5.5, 5.0, 10.5),
            Line(11.0, 7.5, 10.0, 9.2),
            Line(10.0, 9.2, 5.0, 10.6),
        ],
        "build" => {
            let mut v = HEX.to_vec();
            v.extend([
                Line(3.0, 5.2, 8.0, 7.9),
                Line(8.0, 7.9, 13.0, 5.2),
                Line(8.0, 7.9, 8.0, 13.5),
            ]);
            v
        }
        "node" => {
            let mut v = HEX.to_vec();
            v.push(Line(8.0, 6.0, 8.0, 10.0));
            v
        }
        "agent" => vec![
            Line(8.0, 2.5, 9.3, 6.7),
            Line(9.3, 6.7, 13.5, 8.0),
            Line(13.5, 8.0, 9.3, 9.3),
            Line(9.3, 9.3, 8.0, 13.5),
            Line(8.0, 13.5, 6.7, 9.3),
            Line(6.7, 9.3, 2.5, 8.0),
            Line(2.5, 8.0, 6.7, 6.7),
            Line(6.7, 6.7, 8.0, 2.5),
        ],
        "test" => vec![
            Line(6.0, 2.5, 10.0, 2.5),
            Line(6.5, 2.5, 6.5, 6.5),
            Line(6.5, 6.5, 3.6, 12.0),
            Line(3.6, 12.0, 4.4, 13.5),
            Line(4.4, 13.5, 11.6, 13.5),
            Line(11.6, 13.5, 12.4, 12.0),
            Line(12.4, 12.0, 9.5, 6.5),
            Line(9.5, 6.5, 9.5, 2.5),
            Line(5.0, 10.0, 11.0, 10.0),
        ],
        "logs" => vec![
            Line(3.0, 4.5, 13.0, 4.5),
            Line(3.0, 8.0, 10.0, 8.0),
            Line(3.0, 11.5, 12.0, 11.5),
        ],
        "folder" => vec![Rect(2.5, 4.0, 11.0, 9.0, 1.6), Line(2.5, 6.5, 13.5, 6.5)],
        "bench" => vec![
            Line(3.0, 13.0, 3.0, 9.0),
            Line(6.5, 13.0, 6.5, 5.0),
            Line(10.0, 13.0, 10.0, 7.5),
            Line(13.0, 13.0, 13.0, 3.0),
        ],
        "remote" => vec![
            Rect(2.5, 3.5, 11.0, 9.0, 2.0),
            Line(5.0, 7.5, 6.5, 8.7),
            Line(6.5, 8.7, 5.0, 10.0),
            Line(8.0, 10.0, 11.0, 10.0),
        ],
        "bell" => vec![
            Line(3.5, 11.5, 12.5, 11.5),
            Line(4.8, 11.5, 5.2, 6.8),
            Line(11.2, 11.5, 10.8, 6.8),
            Line(5.2, 6.8, 6.5, 4.0),
            Line(6.5, 4.0, 9.5, 4.0),
            Line(9.5, 4.0, 10.8, 6.8),
            Line(7.0, 13.5, 9.0, 13.5),
        ],
        "alert" => vec![
            Line(8.0, 3.0, 13.5, 13.0),
            Line(13.5, 13.0, 2.5, 13.0),
            Line(2.5, 13.0, 8.0, 3.0),
            Line(8.0, 6.8, 8.0, 9.6),
            Line(8.0, 11.2, 8.0, 11.4),
        ],
        "command" => vec![
            Rect(5.5, 5.5, 5.0, 5.0, 0.5),
            Ring(4.2, 4.2, 1.8),
            Ring(11.8, 4.2, 1.8),
            Ring(4.2, 11.8, 1.8),
            Ring(11.8, 11.8, 1.8),
        ],
        "vm" => vec![
            Rect(2.5, 3.0, 11.0, 7.5, 1.6),
            Line(6.0, 13.0, 10.0, 13.0),
            Line(8.0, 10.5, 8.0, 13.0),
        ],
        "python" => vec![
            Rect(3.0, 2.5, 7.0, 6.5, 2.2),
            Rect(6.0, 7.0, 7.0, 6.5, 2.2),
            Line(5.2, 5.0, 5.3, 5.0),
            Line(10.7, 11.0, 10.8, 11.0),
        ],
        "go" => vec![
            Line(2.5, 5.5, 6.0, 5.5),
            Line(2.5, 10.5, 6.0, 10.5),
            Line(4.5, 8.0, 12.5, 8.0),
            Line(9.5, 4.8, 12.5, 8.0),
            Line(12.5, 8.0, 9.5, 11.2),
        ],
        "ruby" => vec![
            Line(5.0, 3.5, 11.0, 3.5),
            Line(11.0, 3.5, 13.5, 6.5),
            Line(13.5, 6.5, 8.0, 13.0),
            Line(8.0, 13.0, 2.5, 6.5),
            Line(2.5, 6.5, 5.0, 3.5),
            Line(2.5, 6.5, 13.5, 6.5),
        ],
        "java" => vec![
            Rect(3.0, 6.5, 7.5, 6.5, 1.8),
            Ring(11.0, 9.2, 2.0),
            Line(5.2, 2.5, 5.2, 4.5),
            Line(8.2, 2.5, 8.2, 4.5),
        ],
        "k8s" => vec![
            Ring(8.0, 8.0, 5.0),
            Ring(8.0, 8.0, 1.2),
            Line(8.0, 3.0, 8.0, 6.6),
            Line(8.0, 9.4, 8.0, 13.0),
            Line(3.0, 8.0, 6.6, 8.0),
            Line(9.4, 8.0, 13.0, 8.0),
        ],
        "editor" => vec![
            Line(3.5, 12.5, 4.5, 9.5),
            Line(4.5, 9.5, 10.5, 3.5),
            Line(10.5, 3.5, 12.5, 5.5),
            Line(12.5, 5.5, 6.5, 11.5),
            Line(6.5, 11.5, 3.5, 12.5),
        ],
        "db" => vec![
            Rect(3.5, 2.5, 9.0, 3.4, 1.7),
            Rect(3.5, 6.3, 9.0, 3.4, 1.7),
            Rect(3.5, 10.1, 9.0, 3.4, 1.7),
        ],
        "monitor" => vec![
            Line(2.5, 8.5, 5.0, 8.5),
            Line(5.0, 8.5, 6.5, 4.0),
            Line(6.5, 4.0, 9.0, 12.5),
            Line(9.0, 12.5, 10.5, 8.5),
            Line(10.5, 8.5, 13.5, 8.5),
        ],
        "cloud" => vec![
            Ring(6.2, 7.0, 2.8),
            Ring(10.0, 8.0, 2.4),
            Line(4.5, 12.5, 11.5, 12.5),
            Line(3.4, 9.0, 3.4, 11.4),
            Line(12.6, 10.0, 12.6, 11.4),
        ],
        "container" => vec![
            Rect(2.5, 7.5, 3.0, 3.0, 0.6),
            Rect(6.5, 7.5, 3.0, 3.0, 0.6),
            Rect(10.5, 7.5, 3.0, 3.0, 0.6),
            Rect(6.5, 3.5, 3.0, 3.0, 0.6),
            Line(2.5, 12.8, 13.5, 12.8),
        ],
        "run" => vec![
            Line(5.0, 3.5, 12.5, 8.0),
            Line(12.5, 8.0, 5.0, 12.5),
            Line(5.0, 12.5, 5.0, 3.5),
        ],
        // The shell prompt, also the stand-in for any unknown name.
        _ => vec![
            Line(4.0, 5.0, 7.0, 8.0),
            Line(7.0, 8.0, 4.0, 11.0),
            Line(8.5, 11.5, 12.0, 11.5),
        ],
    }
}

/// Draws `name` centred on `centre`, filling a square of `extent` points.
pub(crate) fn draw(
    scene: &mut UiScene,
    [cx, cy]: [f32; 2],
    extent: f32,
    name: &str,
    color: UiColor,
) {
    let scale = extent / 16.0;
    let stroke = (1.6 * scale).max(1.0);
    let at = |x: f32, y: f32| [cx + (x - 8.0) * scale, cy + (y - 8.0) * scale];
    let dot = |scene: &mut UiScene, [x, y]: [f32; 2]| {
        shape(
            scene,
            [x - stroke * 0.5, y - stroke * 0.5, stroke, stroke],
            stroke * 0.5,
            color,
            [0; 4],
        );
    };
    for s in strokes(name) {
        match s {
            Line(x0, y0, x1, y1) => {
                let (a, b) = (at(x0, y0), at(x1, y1));
                if (a[0] - b[0]).abs() < 0.01 || (a[1] - b[1]).abs() < 0.01 {
                    let (left, right) = (a[0].min(b[0]), a[0].max(b[0]));
                    let (top, bottom) = (a[1].min(b[1]), a[1].max(b[1]));
                    shape(
                        scene,
                        [
                            left - stroke * 0.5,
                            top - stroke * 0.5,
                            right - left + stroke,
                            bottom - top + stroke,
                        ],
                        stroke * 0.5,
                        color,
                        [0; 4],
                    );
                } else {
                    let steps = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()) * 2.0)
                        .ceil()
                        .max(1.0);
                    for i in 0..=steps as usize {
                        let t = i as f32 / steps;
                        dot(scene, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                    }
                }
            }
            Rect(x, y, w, h, r) => {
                let [px, py] = at(x, y);
                scene.shape(UiShape {
                    rect: [px, py, w * scale, h * scale],
                    border: color,
                    border_width: Some(stroke),
                    radii: [r * scale; 4],
                    ..UiShape::default()
                });
            }
            Ring(x, y, r) => {
                let [px, py] = at(x - r, y - r);
                scene.shape(UiShape {
                    rect: [px, py, 2.0 * r * scale, 2.0 * r * scale],
                    border: color,
                    border_width: Some(stroke),
                    radii: [r * scale; 4],
                    ..UiShape::default()
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_glyph_draws_inside_its_box_and_unknown_names_draw_the_prompt() {
        for name in GLYPHS.iter().copied().chain(["unknown"]) {
            let mut scene = UiScene::default();
            draw(&mut scene, [50.0, 50.0], 16.0, name, [255; 4]);
            let shapes = scene.shapes();
            assert!(!shapes.is_empty(), "{name}");
            for s in shapes {
                assert!(
                    s.rect[0] >= 41.0
                        && s.rect[1] >= 41.0
                        && s.rect[0] + s.rect[2] <= 59.0
                        && s.rect[1] + s.rect[3] <= 59.0,
                    "{name}: {:?}",
                    s.rect
                );
            }
        }
        let mut a = UiScene::default();
        let mut b = UiScene::default();
        draw(&mut a, [0.0; 2], 16.0, "nonsense", [255; 4]);
        draw(&mut b, [0.0; 2], 16.0, "shell", [255; 4]);
        assert_eq!(a.shapes().len(), b.shapes().len());
    }
}
