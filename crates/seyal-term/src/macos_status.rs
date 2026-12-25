//! The macOS menu-bar icon (an `NSStatusItem`, through `tray-icon`, a safe Rust API). Its menu is
//! built from `menu_model::status_menu` and rebuilt only when what it shows changes; nothing here
//! polls or runs on a timer. A click is posted to the winit loop like any menu item.
//!
//! It lives in the window's process: with the window minimised, hidden, on another Space or behind
//! another app it is there; once the window has closed and the process has ended it is gone.

use super::macos_menu::menu_item;
use super::menu_model::{StatusEntry, StatusState, glyph, status_menu, status_title};
use muda::{IsMenuItem, Menu, PredefinedMenuItem};
use std::cell::RefCell;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Pixels of the template image (18 points at 2x).
const GLYPH_PX: u32 = 36;

struct Shown {
    icon: TrayIcon,
    state: StatusState,
    /// Redraw the menu even when the state is the one shown (a checkmark flips when clicked).
    stale: bool,
}

thread_local! {
    /// The one owner of the icon; dropping it removes it from the menu bar.
    static ICON: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Removes the icon. Nothing is built or compared while it is off.
pub(crate) fn remove() {
    ICON.with(|cell| *cell.borrow_mut() = None);
}

/// Makes the next `update` rebuild the menu whatever the state says.
pub(crate) fn invalidate() {
    ICON.with(|cell| {
        if let Some(shown) = cell.borrow_mut().as_mut() {
            shown.stale = true;
        }
    });
}

/// Shows the icon with this state. A state equal to the one shown
/// changes nothing. Main thread only.
pub(crate) fn update(state: &StatusState) {
    ICON.with(|cell| {
        let mut cell = cell.borrow_mut();
        match cell.as_mut() {
            Some(shown) if shown.state == *state && !shown.stale => {}
            Some(shown) => {
                shown.stale = false;
                shown.icon.set_menu(Some(Box::new(build_menu(state))));
                shown.icon.set_title(Some(status_title(state)));
                let _ = shown.icon.set_tooltip(Some(tooltip(state)));
                shown.state = state.clone();
            }
            None => {
                let Ok(icon) = Icon::from_rgba(glyph(GLYPH_PX), GLYPH_PX, GLYPH_PX) else {
                    return;
                };
                let built = TrayIconBuilder::new()
                    .with_icon_templated(icon)
                    .with_menu(Box::new(build_menu(state)))
                    .with_tooltip(tooltip(state))
                    .with_title(status_title(state))
                    .build();
                if let Ok(icon) = built {
                    *cell = Some(Shown {
                        icon,
                        state: state.clone(),
                        stale: false,
                    });
                }
            }
        }
    });
}

/// The hover text of the icon.
fn tooltip(state: &StatusState) -> String {
    match state.needs_you {
        0 => seyal_client::channel::APP_NAME.to_owned(),
        1 => format!("{} \u{2014} 1 needs you", seyal_client::channel::APP_NAME),
        n => format!("{} \u{2014} {n} need you", seyal_client::channel::APP_NAME),
    }
}

fn build_menu(state: &StatusState) -> Menu {
    let menu = Menu::new();
    for entry in status_menu(state) {
        let built: Box<dyn IsMenuItem> = match &entry {
            StatusEntry::Separator => Box::new(PredefinedMenuItem::separator()),
            StatusEntry::Text(text) => Box::new(muda::MenuItem::new(text, false, None)),
            StatusEntry::Item(item) => menu_item(item).1,
        };
        let _ = menu.append(built.as_ref());
    }
    menu
}
