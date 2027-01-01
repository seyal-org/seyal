//! One lifecycle mark for compact chrome. Core chooses the state; this module only draws it.
use super::*;

/// The mark's logical-point footprint in each chrome surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum MarkSize {
    List,
    Tab,
    Rail,
    Pane,
    Menu,
}

impl MarkSize {
    pub(in crate::app) fn points(self) -> f32 {
        match self {
            Self::List | Self::Menu => 9.0,
            Self::Tab => 10.0,
            Self::Rail => 11.0,
            Self::Pane => 12.0,
        }
    }
}

/// Draw nothing for an absent report. Never turn absence into a visible "Unknown".
pub(in crate::app) fn state_mark_option(
    scene: &mut UiScene,
    center: [f32; 2],
    status: Option<Status>,
    size: MarkSize,
    colors: ChromeColors,
) {
    if let Some(status) = status {
        state_mark(scene, center, status, size, colors);
    }
}

/// A size-scaled, non-colour lifecycle shape. The seven projected Core states each have a
/// different silhouette; legacy statuses use the closest equivalent without inventing reports.
pub(in crate::app) fn state_mark(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    status: Status,
    size: MarkSize,
    colors: ChromeColors,
) {
    let d = size.points();
    let s = d / 10.0;
    let ink = colors.status_color(status);
    let line = |scene: &mut UiScene, a: (f32, f32), b: (f32, f32)| {
        scene.shape(UiShape::stroke(
            [x + a.0 * s, y + a.1 * s],
            [x + b.0 * s, y + b.1 * s],
            (1.8 * s).max(1.2),
            ink,
        ));
    };
    let circle = |scene: &mut UiScene| {
        scene.shape(UiShape {
            rect: [x - 4.0 * s, y - 4.0 * s, 8.0 * s, 8.0 * s],
            border: ink,
            border_width: Some((1.8 * s).max(1.2)),
            radii: [4.0 * s; 4],
            ..UiShape::default()
        });
    };
    match status {
        Status::AwaitingInput | Status::Approval => {
            line(scene, (0.0, -4.0), (0.0, 1.0));
            scene.shape(UiShape {
                rect: [x - s, y + 3.0 * s, 2.0 * s, 2.0 * s],
                fill: ink,
                radii: [s; 4],
                ..UiShape::default()
            });
        }
        Status::Failed => {
            line(scene, (-3.5, -3.5), (3.5, 3.5));
            line(scene, (-3.5, 3.5), (3.5, -3.5));
        }
        Status::OnHold => {
            line(scene, (-2.0, -3.5), (-2.0, 3.5));
            line(scene, (2.0, -3.5), (2.0, 3.5));
        }
        Status::Working | Status::Running => {
            // An open three-quarter arc, rather than a filled activity dot.
            for (a, b) in [
                ((0.0, -4.0), (3.0, -2.5)),
                ((3.0, -2.5), (4.0, 1.0)),
                ((4.0, 1.0), (1.5, 3.7)),
                ((1.5, 3.7), (-2.0, 3.4)),
            ] {
                line(scene, a, b);
            }
        }
        Status::Waiting | Status::Background(_) | Status::Idle | Status::Stale => {
            circle(scene);
            line(scene, (0.0, -2.0), (0.0, 0.0));
            line(scene, (0.0, 0.0), (2.0, 1.5));
        }
        Status::Completed | Status::Succeeded => {
            line(scene, (-4.0, 0.0), (-1.0, 3.0));
            line(scene, (-1.0, 3.0), (4.0, -3.0));
        }
        Status::Lost | Status::Exited => {
            circle(scene);
            line(scene, (-3.0, 1.5), (-4.5, 4.5));
            line(scene, (-4.5, 4.5), (-1.5, 4.0));
        }
    }
}
