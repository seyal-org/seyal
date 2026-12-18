//! Draws the request card and the paste prompt from their layouts (`request_layout.rs`).

use super::{App, Colors, UiColor, UiScene, UiText, nonempty, paint_text, shape};
use crate::app::kit::ButtonKind;
use crate::app::request_card::Risk;
use crate::app::request_layout::{Item, Laid, Tone};

fn light(colors: &Colors) -> bool {
    colors.surface[0] > 200
}

fn risk_color(risk: Risk, colors: &Colors) -> UiColor {
    let light = light(colors);
    match (risk, light) {
        (Risk::Low, true) => [27, 125, 62, 255],
        (Risk::Low, false) => [110, 205, 140, 255],
        (Risk::Medium, true) => [160, 92, 16, 255],
        (Risk::Medium, false) => [240, 170, 80, 255],
        (Risk::High | Risk::Unrated, true) => [190, 40, 52, 255],
        (Risk::High | Risk::Unrated, false) => [240, 120, 128, 255],
    }
}

pub(super) fn color(tone: Tone, colors: &Colors) -> UiColor {
    match tone {
        Tone::Primary => colors.primary,
        Tone::Muted => colors.muted,
        Tone::Accent => colors.blue,
        Tone::OnAccent => colors.on_blue,
        Tone::Danger => risk_color(Risk::High, colors),
        Tone::Inset => colors.inset,
        Tone::Border => colors.border,
        Tone::Tint => colors.blue_tint,
        Tone::Risk(r) => risk_color(r, colors),
    }
}

/// Paints a layout. Text is ASCII Seyal laid out to fit, so the renderer must not cut it.
fn paint(scene: &mut UiScene, laid: &Laid, colors: &Colors) {
    super::dialog_surface(scene, laid.panel, colors);
    for item in &laid.items {
        match item {
            Item::Box {
                rect,
                fill,
                border,
                radius,
                shadow,
            } => {
                shape(
                    scene,
                    *rect,
                    color(*fill, colors),
                    color(*border, colors),
                    *radius,
                    *shadow,
                );
            }
            Item::Button {
                rect,
                label,
                primary,
                focused,
                enabled,
            } => super::button(
                scene,
                *rect,
                label,
                if *primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                *focused,
                !*enabled,
                colors,
            ),
            Item::Text {
                rect,
                text,
                size,
                bold,
                tone,
                caret,
            } => {
                if nonempty(*rect) {
                    paint_text(
                        scene,
                        UiText {
                            rect: *rect,
                            text: text.clone(),
                            color: color(*tone, colors),
                            size: *size,
                            weight: *bold,
                            caret: *caret,
                            must_fit: true,
                            ..Default::default()
                        },
                    );
                }
            }
        }
    }
}

/// The request in front: records that this frame showed it whole (so Allow may answer it).
pub(super) fn draw_request(
    app: &App,
    scene: &mut UiScene,
    width: f32,
    height: f32,
    colors: &Colors,
) {
    let Some(request) = app.eligible_request() else {
        let panel = super::Panel::centered(width, height, 532.0, 76.0);
        panel.draw(scene, colors);
        super::heading(scene, panel.band(0.0, 24.0), "Pending Request", colors);
        super::text(
            scene,
            panel.band(30.0, super::ROW),
            "No pending requests",
            colors.muted,
            14.0,
            false,
        );
        return;
    };
    let (card, laid) = app.lay_out_card(request, width, height);
    {
        let mut drawn = app.drawn_approval.borrow_mut();
        if laid.reviewable {
            let id = card.id.as_str();
            // The wait starts at the first frame that showed it whole.
            if drawn.as_ref().is_none_or(|(d, _)| d != id) {
                *drawn = Some((id.to_owned(), std::time::Instant::now()));
            }
        } else {
            *drawn = None;
        }
    }
    paint(scene, &laid, colors);
}

pub(super) fn draw_paste(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(summary) = &app.paste_summary else {
        return;
    };
    let laid = crate::app::paste_card::lay_out(summary, app.paste_focus, (width, height));
    paint(scene, &laid, colors);
}
