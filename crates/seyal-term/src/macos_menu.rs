//! macOS app menu. It keeps what the system gives a window (Services, Hide, Quit) and adds
//! **Settings…**, which opens the same Settings sheet as the palette's "Settings…" row.
//!
//! The menu is built with `muda` (a safe Rust menu API) so this crate adds no `unsafe`. A click
//! arrives on AppKit's main thread; the handler only posts a `UserEvent` to the winit loop, which
//! opens the sheet on the UI thread like any other event. Cmd+Q is freed from the Quit item so the
//! window sees it as a key press and can ask what to do with running work (`quit_flow.rs`). The
//! Quit item itself stays, so the menu bar still reads "Quit Seyal"; choosing it, or Dock > Quit,
//! still ends this window's process directly, which leaves the service and its shells running.
//! Settings… has no key equivalent: Cmd+, is "previous workspace" in the keymap.

/// What a menu item asks the window to do.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAction {
    OpenSettings,
}

#[cfg(any(target_os = "macos", test))]
const SETTINGS_ID: &str = "seyal.menu.settings";

/// The window action for a menu item id, `None` for the system's own items.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn action_for(id: &str) -> Option<MenuAction> {
    (id == SETTINGS_ID).then_some(MenuAction::OpenSettings)
}

/// Installs the app menu once and sends each Seyal item's action to `send`. Call on the main
/// thread after the application has finished launching (the first `resumed`).
#[cfg(target_os = "macos")]
pub(crate) fn install(send: impl Fn(MenuAction) + Send + Sync + 'static) {
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use std::cell::RefCell;

    thread_local! {
        /// The one owner of the installed menu; AppKit holds only what it was handed.
        static INSTALLED: RefCell<Option<Menu>> = const { RefCell::new(None) };
    }
    if INSTALLED.with(|m| m.borrow().is_some()) {
        return;
    }
    let name = app_name();
    let settings = MenuItem::with_id(SETTINGS_ID, "Settings\u{2026}", true, None);
    let hide = format!("Hide {name}");
    let quit = format!("Quit {name}");
    let app = Submenu::with_items(
        &name,
        true,
        &[
            &settings,
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::services(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(Some(&hide)),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::quit(Some(&quit)),
        ],
    );
    let Ok(app) = app else {
        return;
    };
    let Ok(menu) = Menu::with_items(&[&app]) else {
        return;
    };
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if let Some(action) = action_for(&event.id().0) {
            send(action);
        }
    })));
    menu.init_for_nsapp();
    INSTALLED.with(|m| *m.borrow_mut() = Some(menu));
}

/// The name the system menu already shows ("Quit <name>"), so the labels stay the same.
#[cfg(target_os = "macos")]
fn app_name() -> String {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;

    let quit_title = MainThreadMarker::new().and_then(|mtm| {
        let menu = NSApplication::sharedApplication(mtm).mainMenu()?;
        menu.itemArray().iter().find_map(|top| {
            top.submenu()?.itemArray().iter().find_map(|item| {
                (item.action() == Some(sel!(terminate:))).then(|| item.title().to_string())
            })
        })
    });
    quit_title
        .and_then(|t| t.strip_prefix("Quit ").map(str::to_owned))
        .unwrap_or_else(|| "Seyal".to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn release_quit_shortcut() {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::ns_string;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return;
    };
    for top in menu.itemArray() {
        let Some(submenu) = top.submenu() else {
            continue;
        };
        for item in submenu.itemArray() {
            if item.action() == Some(sel!(terminate:)) {
                item.setKeyEquivalent(ns_string!(""));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn release_quit_shortcut() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_item_opens_settings_and_system_items_are_left_alone() {
        assert_eq!(action_for(SETTINGS_ID), Some(MenuAction::OpenSettings));
        assert_eq!(action_for(""), None);
        assert_eq!(action_for("quit"), None);
    }
}
