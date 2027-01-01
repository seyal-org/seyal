//! Draws the request card and the paste prompt from their layouts (`request_layout.rs`).

use super::{App, Colors, UiColor, UiScene, UiText, nonempty, paint_text, shape};
use crate::app::kit::ButtonKind;
use crate::app::request_card::Risk;
use crate::app::request_layout::{Item, Laid, Tone};
use crate::app::tokens;

fn light(colors: &Colors) -> bool {
    colors.surface[0] > 200
}

fn risk_color(risk: Risk, colors: &Colors) -> UiColor {
    use crate::app::tokens::{RiskTone, risk_ink};
    let tone = match risk {
        Risk::Low => RiskTone::Low,
        Risk::Medium => RiskTone::Medium,
        Risk::High | Risk::Unrated => RiskTone::High,
    };
    risk_ink(tone, !light(colors))
}

pub(super) fn color(tone: Tone, colors: &Colors) -> UiColor {
    match tone {
        Tone::Primary => colors.primary,
        Tone::Muted => colors.muted,
        Tone::Accent => tokens::on_fill(colors.chrome.accent).0,
        Tone::AccentText => tokens::accent_ink(colors.chrome.accent, colors.chrome.dark),
        Tone::OnAccent => tokens::ON_LENS,
        Tone::Danger => risk_color(Risk::High, colors),
        Tone::Inset => colors.inset,
        Tone::Border => colors.border,
        Tone::Tint => tokens::accent_tint(colors.surface, colors.chrome.accent),
        Tone::Risk(r) => risk_color(r, colors),
    }
}

/// Paints a layout. Text is ASCII Seyal laid out to fit, so the renderer must not cut it.
fn paint(
    scene: &mut UiScene,
    laid: &Laid,
    colors: &Colors,
    answer: Option<crate::app::field_editor::Line<'_>>,
) {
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
                if *caret && let Some(answer) = answer {
                    answer.draw(scene, *rect, *size, "", colors.chrome);
                    continue;
                }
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

pub(super) fn draw_layout_picker(app: &App, scene: &mut UiScene) {
    app.draw_layout_picker(scene);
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
    paint(scene, &laid, colors, Some(app.answer_line()));
}

pub(super) fn draw_paste(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(summary) = &app.paste_summary else {
        return;
    };
    let laid = crate::app::paste_card::lay_out(summary, app.paste_focus, (width, height));
    paint(scene, &laid, colors, None);
}
