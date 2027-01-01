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

pub(in crate::app) fn has_state_mark(status: Status) -> bool {
    matches!(
        status,
        Status::AwaitingInput
            | Status::Approval
            | Status::Failed
            | Status::OnHold
            | Status::Working
            | Status::Waiting
            | Status::Completed
            | Status::Lost
    )
}

/// A size-scaled lifecycle shape. Only the seven reported agent states have a mark.
pub(in crate::app) fn state_mark(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    status: Status,
    size: MarkSize,
    colors: ChromeColors,
) {
    state_mark_ink(scene, [x, y], status, size, colors.status_color(status));
}

/// Legacy Core reports a count alongside its background wait rather than a Waiting state.
pub(in crate::app) fn lifecycle_mark(status: Status) -> Option<Status> {
    match status {
        Status::Background(_) => Some(Status::Waiting),
        other => has_state_mark(other).then_some(other),
    }
}

pub(in crate::app) fn state_mark_ink(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    status: Status,
    size: MarkSize,
    ink: UiColor,
) {
    if !has_state_mark(status) {
        return;
    }
    let d = size.points();
    let s = d / 10.0;
    // Match the existing chrome icons' round-ended 1.5 pt stroke, scaled with the footprint.
    let stroke = 1.5 * s;
    let line = |scene: &mut UiScene, a: (f32, f32), b: (f32, f32)| {
        scene.shape(UiShape::stroke(
            [x + a.0 * s, y + a.1 * s],
            [x + b.0 * s, y + b.1 * s],
            stroke,
            ink,
        ));
    };
    let circle = |scene: &mut UiScene| {
        scene.shape(UiShape {
            rect: [x - 4.0 * s, y - 4.0 * s, 8.0 * s, 8.0 * s],
            border: ink,
            border_width: Some(stroke),
            radii: [4.0 * s; 4],
            ..UiShape::default()
        });
    };
    match status {
        Status::AwaitingInput | Status::Approval => {
            line(scene, (0.0, -4.0), (0.0, 1.5));
            scene.shape(UiShape {
                rect: [x - 0.85 * s, y + 3.1 * s, 1.7 * s, 1.7 * s],
                fill: ink,
                radii: [0.85 * s; 4],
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
        Status::Working => {
            // The scene renderer has a round-capped segment but no arc. Short, overlapping
            // segments sample a single 300-degree circular stroke (not a polygonal zig-zag);
            // their caps blend continuously at both device scales without a new GPU contract.
            let steps = 20;
            let start = -std::f32::consts::FRAC_PI_2;
            let sweep = std::f32::consts::PI * 5.0 / 3.0;
            let point = |n: i32| {
                let a = start + sweep * n as f32 / steps as f32;
                (4.0 * a.cos(), 4.0 * a.sin())
            };
            for n in 0..steps {
                line(scene, point(n), point(n + 1));
            }
        }
        Status::Waiting => {
            circle(scene);
            line(scene, (0.0, 0.0), (0.0, -2.4));
            line(scene, (0.0, 0.0), (2.1, 1.4));
        }
        Status::Completed => {
            line(scene, (-4.0, 0.0), (-1.0, 3.0));
            line(scene, (-1.0, 3.0), (4.0, -3.0));
        }
        Status::Lost => {
            circle(scene);
            line(scene, (-2.9, 2.8), (-4.5, 3.8));
            line(scene, (-4.5, 3.8), (-3.8, 1.7));
        }
        _ => unreachable!("non-agent states returned above"),
    }
}
