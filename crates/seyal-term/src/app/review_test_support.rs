//! What the review tests share: the comment box, read and driven as a person does.

use super::super::panels::review_composer::{Composer, Place};
use super::super::panels::review_sheet::SendSheet;
use super::*;
use crate::app::keyboard::KeyInput;
use winit::keyboard::{Key as WinitKey, NamedKey};

/// The open comment box.
pub(super) fn boxed(app: &App) -> &Composer {
    app.panels
        .review
        .composer
        .as_ref()
        .filter(|c| c.open)
        .expect("the comment box")
}

/// What the box will ask of Core, but for the text.
pub(super) fn box_params(app: &App) -> Value {
    match &boxed(app).place {
        Place::New { params, .. } => Value::Object(params.clone()),
        Place::Edit { id, .. } => json!({"id": id}),
    }
}

pub(super) fn input(key: WinitKey, text: Option<&str>) -> KeyInput {
    KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    }
}

/// Types `words` key by key.
pub(super) fn type_words(app: &mut App, words: &str) {
    for c in words.chars() {
        let key = if c == ' ' {
            WinitKey::Named(NamedKey::Space)
        } else {
            WinitKey::Character(c.to_string().into())
        };
        app.handle_key(&input(key, Some(&c.to_string())));
    }
}

/// Presses and releases the button in the middle of `rect`.
pub(super) fn click_rect(app: &mut App, rect: [f32; 4]) {
    let (x, y) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(x * app.scale),
        f64::from(y * app.scale),
    ));
    app.left_press();
    app.left_release();
}

/// The Send sheet.
pub(super) fn sheet(app: &App) -> &SendSheet {
    app.panels.review.sheet.as_ref().expect("the send sheet")
}

/// Says a send is on its way under `ticket`, from the sheet when one is up.
pub(super) fn sent_as(app: &mut App, ticket: u64) {
    let repo = app.panels.review.repo.clone();
    if let Some(sheet) = app.panels.review.sheet.as_mut() {
        sheet.busy = true;
        sheet.ticket = Some(ticket);
    }
    app.panels.review.sending.retain(|s| s.repo != repo);
    app.panels
        .review
        .sending
        .push(crate::app::panels::Sending { ticket, repo });
}
