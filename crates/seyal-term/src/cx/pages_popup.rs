//! The small list over a page: its keys, its wheel, and opening and closing it.

use super::*;

pub(super) fn popup_key(app: &mut App, key: &WinitKey) {
    let Some(mut popup) = app.cx.pages.0.borrow().popup.clone() else {
        return;
    };
    let last = popup.items.len().saturating_sub(1);
    match key {
        WinitKey::Named(NamedKey::ArrowDown) => popup.at = (popup.at + 1).min(last),
        WinitKey::Named(NamedKey::ArrowUp) => popup.at = popup.at.saturating_sub(1),
        WinitKey::Named(NamedKey::Enter) => {
            app.cx.pages.0.borrow_mut().popup = None;
            if let Some((_, cmd)) = popup.items.get(popup.at) {
                run(app, cmd.clone(), popup.from);
            }
            redraw(app);
            return;
        }
        WinitKey::Named(NamedKey::Escape | NamedKey::Backspace) => {
            app.cx.pages.0.borrow_mut().popup = None;
            redraw(app);
            return;
        }
        _ => return,
    }
    popup.first =
        crate::app::kit::keep_in_view(popup.first, popup.at, popup.items.len(), paint::POPUP_ROWS);
    app.cx.pages.0.borrow_mut().popup = Some(popup);
    redraw(app);
}

/// The wheel over an open popup: whole rows. False when none is open.
pub(in crate::app::cx) fn popup_wheel(app: &mut App, by: isize) -> bool {
    let visible = reads::visible(app);
    let point = app.logical_pointer();
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let area = state.area;
        let Some(popup) = state.popup.as_mut().filter(|p| p.scope == visible) else {
            return false;
        };
        let count = popup.items.len();
        popup.first = crate::app::kit::wheel_window(popup.first, count, paint::POPUP_ROWS, by);
        let shown = count.min(paint::POPUP_ROWS);
        let under = paint::popup_row(popup, area, point);
        popup.at = crate::app::kit::lit_after_wheel(popup.at, popup.first, shown, under);
    }
    redraw(app);
    true
}

/// Closes the open list, whatever opened it: its page is left or covered.
pub(in crate::app::cx) fn close_popup(app: &mut App) {
    app.cx.pages.0.borrow_mut().popup = None;
}

pub(super) fn open_popup(app: &mut App, title: &str, items: Vec<(String, Cmd)>, from: UiRect) {
    let scope = reads::visible(app);
    if !items.is_empty() {
        app.cx.pages.0.borrow_mut().popup = Some(Popup {
            title: title.to_owned(),
            items,
            at: 0,
            first: 0,
            from,
            scope,
        });
    }
}
