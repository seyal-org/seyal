//! The failed-task card of a run's Summary (see `panels/failed_task.rs`).

use super::*;
use crate::app::appearance::Status;
use crate::app::kit::{ButtonKind, ButtonState};
use crate::app::panels::failed_task::{Choice, FailedTask};

pub(super) fn draw(
    scene: &mut UiScene,
    card: Rect,
    failure: &FailedTask,
    pointer: Point,
    colors: ChromeColors,
) {
    let tone = colors.status_color(if failure.waiting {
        Status::Waiting
    } else {
        Status::Failed
    });
    let mut wash = tone;
    wash[3] = if colors.dark { 40 } else { 36 };
    scene.shape(UiShape {
        rect: card,
        fill: wash,
        border: tone,
        border_width: Some(1.0),
        radii: [10.0; 4],
        ..UiShape::default()
    });
    text(
        scene,
        [card[0] + 12.0, card[1] + 10.0, card[2] - 24.0, 20.0],
        &failure.headline(),
        12.5,
        colors.text,
        TextStyle {
            semibold: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    for (index, (line, quiet)) in failure.notes(card[2]).iter().enumerate() {
        text(
            scene,
            [
                card[0] + 12.0,
                card[1] + 30.0 + index as f32 * 14.0,
                card[2] - 24.0,
                14.0,
            ],
            line,
            10.5,
            if *quiet { t3(colors) } else { t2(colors) },
            TextStyle::default(),
        );
    }
    for (choice, rect) in failure.choices(card) {
        let hot = contains(rect, pointer);
        let enabled = failure.enabled(choice);
        match choice {
            Choice::Retry | Choice::Give | Choice::Now => {
                kit::pill_button(
                    scene,
                    rect,
                    match choice {
                        Choice::Retry => "Try Again",
                        Choice::Now => "Start Now",
                        _ => "Give to Another Agent\u{2026}",
                    },
                    if choice == Choice::Retry {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    ButtonState {
                        hot: hot && enabled,
                        disabled: !enabled,
                        ..ButtonState::default()
                    },
                    None,
                    colors,
                );
            }
            Choice::Start(index) => {
                if hot {
                    row_wash(scene, rect, colors);
                }
                text(
                    scene,
                    rect,
                    &failure.start_label(index),
                    11.5,
                    tokens::accent_ink(colors.accent, colors.dark),
                    TextStyle {
                        medium: true,
                        middle: true,
                        ..TextStyle::default()
                    },
                );
            }
        }
    }
}
